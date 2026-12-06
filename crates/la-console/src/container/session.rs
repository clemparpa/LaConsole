//! Une session `trusted` v2 : ce que la console prépare au démarrage et ce
//! qu'elle fait à chaque `trusted <nom>`.
//!
//! Au démarrage, le manifeste et le Dockerfile sont lus une seule fois ;
//! l'empreinte de ces octets doit être approuvée (D2.1). Chaque commande
//! tourne dans un conteneur neuf, détruit à la fin ou au délai (D2.9).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use super::approval::{image_tag, repo_key, ApprovalError, Sources, Store};
use super::arguments::{bind, syntax};
use super::engine::{Engine, EngineError};
use super::inputs;
use super::lockfiles::{changed, digests};
use super::manifest::{check_dockerfile, Manifest, DOCKERFILE, MANIFEST_FILE};
use super::plan::{
    container_user, find_sensitive, home_volume, run_args, volume_name, Network, Overlays, RunSpec,
    LABEL, LABEL_PID, LABEL_REPO,
};
use super::writable::Zones;
use crate::commands::ExecError;
use crate::config::{Config, ContainerLimits, Sensibles};
use crate::protected::Protected;
use crate::resolve::Resolver;
use crate::sink::sensitive_match;

/// Commande de l'humain qui lève le verrou (D6b.3).
pub const UNLOCK: &str = "la-console unlock --root <dépôt>";

/// Délai de `la-console install` (lancée par l'humain).
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(24 * 3600);

/// Résultat d'une commande qui a tourné jusqu'au bout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

#[derive(Debug)]
enum State {
    Ready {
        manifest: Box<Manifest>,
        image: String,
    },
    /// `trusted` refusé, avec la raison.
    Unavailable(String),
}

#[derive(Debug)]
pub struct Session {
    root: PathBuf,
    key: String,
    state: State,
    sensibles: Sensibles,
    /// Motifs `[protected_files]` de `la-console.toml` (D4.4).
    protected_patterns: Vec<String>,
    limits: Option<ContainerLimits>,
    engine: Engine,
    store: Option<Store>,
    max_output: usize,
    seq: AtomicU64,
    /// Raison du verrouillage (D4.7) : une commande `writes = true` a
    /// touché une zone ; la console refuse toute requête. Copie en mémoire
    /// du verrou enregistré hors du dépôt (D6b.3), qui survit au redémarrage.
    lock: Mutex<Option<String>>,
}

impl Session {
    /// Lit le manifeste et le Dockerfile une seule fois et vérifie
    /// l'approbation. Ne échoue jamais : toute erreur rend `trusted`
    /// indisponible, avec sa raison.
    pub fn load(
        root: &Path,
        config: &Config,
        engine: Engine,
        store: Result<Store, ApprovalError>,
        max_output: usize,
    ) -> Self {
        let key = repo_key(root);
        let (store, store_err) = match store {
            Ok(store) => (Some(store), None),
            Err(err) => (None, Some(err.to_string())),
        };
        let state = match (&store, store_err) {
            (Some(store), _) => load_state(root, &key, store),
            (None, err) => State::Unavailable(err.unwrap_or_default()),
        };
        Self {
            root: root.to_path_buf(),
            key,
            state,
            sensibles: config.sensibles.clone(),
            protected_patterns: config.protected_patterns.clone(),
            limits: config.container_limits.clone(),
            engine,
            store,
            max_output,
            seq: AtomicU64::new(0),
            lock: Mutex::new(None),
        }
    }

    /// Manifeste approuvé, si `trusted` est disponible.
    pub fn manifest(&self) -> Option<&Manifest> {
        match &self.state {
            State::Ready { manifest, .. } => Some(manifest),
            State::Unavailable(_) => None,
        }
    }

    /// Dossier de configuration de la console, s'il est connu.
    pub fn config_dir(&self) -> Option<&Path> {
        self.store.as_ref().map(Store::dir)
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// Section `trusted` de `help` (D3.1) : chaque commande du manifeste
    /// avec sa syntaxe et sa description, ou la raison de leur absence.
    pub fn help(&self) -> String {
        let mut out = String::from(
            "trusted - project commands declared by the human in trusted.toml, \
             run in a container without network\n",
        );
        match &self.state {
            State::Ready { manifest, .. } => {
                for (name, cmd) in &manifest.commands {
                    out.push_str(&format!(
                        "  {}\n    {}\n",
                        syntax(name, &cmd.arguments),
                        cmd.description
                    ));
                    for (arg, spec) in &cmd.arguments {
                        out.push_str(&format!("    --{arg} : {}\n", spec.description));
                    }
                }
            }
            State::Unavailable(reason) => {
                out.push_str(&format!("  indisponible : {reason}\n"));
            }
        }
        out
    }

    fn ready(&self) -> Result<(&Manifest, &str), ExecError> {
        match &self.state {
            State::Ready { manifest, image } => Ok((manifest, image)),
            State::Unavailable(reason) => Err(ExecError::Denied(format!(
                "trusted indisponible : {reason}"
            ))),
        }
    }

    /// `trusted <name> [--arg valeur…]` : lance la commande du manifeste,
    /// sans réseau, avec les arguments de l'agent contrôlés (D3.2).
    ///
    /// `max_output` : octets gardés de chaque flux (début et fin), selon que
    /// la sortie va dans la réponse ou dans un pipe (D3.3).
    pub fn run(
        &self,
        name: &str,
        words: &[String],
        max_output: usize,
    ) -> Result<Outcome, ExecError> {
        let (manifest, image) = self.ready()?;
        let Some(cmd) = manifest.command(name) else {
            let known: Vec<&str> = manifest.commands.keys().map(String::as_str).collect();
            return Err(ExecError::Denied(format!(
                "trusted : commande inconnue « {name} » (disponibles : {})",
                known.join(", ")
            )));
        };
        let check_path = |value: &str| self.check_path(value, &manifest.container.volumes);
        let args = bind(&cmd.args, &cmd.arguments, words, &check_path).map_err(|err| {
            ExecError::Denied(format!(
                "trusted {name} : {err} ; syntaxe : {}",
                syntax(name, &cmd.arguments)
            ))
        })?;
        self.check_lockfiles(&manifest.container.lockfiles)?;
        let what = format!("trusted {name}");
        let launch = |writable: Option<&Zones>| {
            self.launch(
                &self.root,
                image,
                &cmd.program,
                &args,
                &cmd.env,
                Network::None,
                Duration::from_secs(cmd.timeout_secs),
                max_output,
                &what,
                writable,
            )
        };
        if !cmd.writes {
            return launch(None);
        }
        // D4.7 : repo inscriptible, zones relevées avant et après.
        let protected = self.protected(manifest)?;
        let volumes = &manifest.container.volumes;
        let scan = || {
            Zones::scan(&self.root, &protected, &self.sensibles, volumes)
                .map_err(|err| ExecError::Denied(format!("{what} : {err}")))
        };
        check_hardlinks(&self.root, &protected, &self.sensibles, volumes, &what)?;
        let before = scan()?;
        // D6b.3 : verrou posé avant de lancer, levé seulement après une
        // vérification propre. Une console tuée pendant la commande, ou une
        // vérification qui échoue, laisse le dépôt verrouillé.
        let pending = format!(
            "{what} (writes = true) n'a pas été vérifiée jusqu'au bout \
             (console {} arrêtée pendant la commande ?)",
            std::process::id()
        );
        self.store().lock(&self.root, &pending).map_err(|err| {
            ExecError::Denied(format!("{what} : verrou impossible à poser : {err}"))
        })?;
        let outcome = launch(Some(&before));
        let changes = match scan() {
            Ok(after) => before.changes(&after),
            Err(err) => vec![format!("vérification impossible : {err}")],
        };
        if !changes.is_empty() {
            let reason = format!(
                "{what} a tourné avec le repo inscriptible et a touché des zones \
                 protégées ou sensibles : {}",
                changes.join(" ; ")
            );
            self.lock(reason.clone());
            return Err(ExecError::Denied(format!(
                "{reason}. La console ne peut pas l'annuler et refusera toute \
                 requête jusqu'à ce que l'humain vérifie le dépôt et lève le verrou \
                 ({UNLOCK})"
            )));
        }
        // Seulement notre propre marqueur : une autre console a pu poser un
        // vrai verrou entre-temps.
        if self.store().locked(&self.root).as_deref() == Some(pending.as_str()) {
            if let Err(err) = self.store().unlock(&self.root) {
                self.lock(format!("{what} : verrou impossible à lever : {err}"));
            }
        }
        outcome
    }

    /// Verrouille la console (D4.7, D6b.3) : toute requête suivante est
    /// refusée, y compris après un redémarrage, jusqu'à `la-console unlock`.
    pub(crate) fn lock(&self, reason: String) {
        let mut lock = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        let reason = lock.get_or_insert(reason).clone();
        if let Some(store) = &self.store {
            if let Err(err) = store.lock(&self.root, &reason) {
                *lock = Some(format!("{reason} (verrou non enregistré : {err})"));
            }
        }
    }

    /// Raison du verrouillage, si la console est verrouillée : par cette
    /// console, ou par une autre sur le même dépôt (relu à chaque requête).
    pub fn locked(&self) -> Option<String> {
        let lock = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        lock.clone()
            .or_else(|| self.store.as_ref()?.locked(&self.root))
    }

    /// Zones protégées du repo : `[protected_files]` et lockfiles du
    /// manifeste approuvé (D4.4).
    fn protected(&self, manifest: &Manifest) -> Result<Protected, ExecError> {
        let patterns: Vec<String> = self
            .protected_patterns
            .iter()
            .cloned()
            .chain(manifest.container.protected_patterns())
            .collect();
        Protected::new(&patterns, &manifest.container.lockfiles)
            .map_err(|err| ExecError::Denied(err.to_string()))
    }

    /// Valeur d'un argument `path` (D3.2, D3.11) : dans le repo (`/` est sa racine, D5.26),
    /// existante, non sensible, hors des volumes, sans `-` en tête. Rend le
    /// chemin résolu, relatif à la racine, avec des `/`.
    fn check_path(&self, value: &str, volumes: &[String]) -> Result<String, String> {
        if value.is_empty() || value.starts_with('-') {
            return Err(format!("chemin « {value} » : vide ou commençant par `-`"));
        }
        let resolver = Resolver::new(&self.root).map_err(|err| err.to_string())?;
        let target = resolver
            .resolve_read(value)
            .map_err(|err| format!("chemin « {value} » : {err}"))?;
        if std::fs::symlink_metadata(&target).is_err() {
            return Err(format!("chemin « {value} » introuvable"));
        }
        if let Some(sensitive) = sensitive_match(&self.sensibles, resolver.root(), &target) {
            return Err(format!(
                "chemin « {value} » : fichier sensible ({sensitive})"
            ));
        }
        let rel = target
            .strip_prefix(resolver.root())
            .map(crate::platform::path_to_slash)
            .map_err(|_| format!("chemin « {value} » hors du repo"))?;
        if let Some(volume) = volumes
            .iter()
            .find(|v| rel == **v || rel.starts_with(&format!("{v}/")))
        {
            return Err(format!(
                "chemin « {value} » : dans le volume « {volume} », invisible pour la commande"
            ));
        }
        if rel.starts_with('-') {
            return Err(format!("chemin « {value} » : commence par `-`"));
        }
        Ok(if rel.is_empty() { ".".to_string() } else { rel })
    }

    /// Refuse `trusted` si un lockfile a changé depuis la dernière
    /// installation réussie, ou s'il n'y en a jamais eu (D3.4 bis).
    fn check_lockfiles(&self, lockfiles: &[String]) -> Result<(), ExecError> {
        if lockfiles.is_empty() {
            return Ok(());
        }
        let ask = "demandez à l'humain de lancer `la-console install --root <dépôt>`";
        let now = digests(&self.root, lockfiles).map_err(ExecError::Denied)?;
        let installed = self
            .store()
            .installed(&self.root)
            .map_err(|err| ExecError::Denied(err.to_string()))?;
        let Some(installed) = installed else {
            return Err(ExecError::Denied(format!(
                "dépendances jamais installées : {ask}"
            )));
        };
        match changed(&installed, &now).as_slice() {
            [] => Ok(()),
            files => Err(ExecError::Denied(format!(
                "{} modifié depuis la dernière installation : {ask}",
                files.join(", ")
            ))),
        }
    }

    fn store(&self) -> &Store {
        self.store
            .as_ref()
            .expect("session prête seulement avec un dossier de configuration")
    }

    /// `la-console install` : lance l'installation du manifeste, avec le
    /// réseau (D2.6). Jamais offerte à l'agent.
    pub fn install(&self) -> Result<Outcome, ExecError> {
        let (manifest, image) = self.ready()?;
        if let Some(reason) = self.locked() {
            return Err(ExecError::Denied(format!(
                "dépôt verrouillé ({reason}) : vérifiez-le, puis `{UNLOCK}`"
            )));
        }
        let Some(install) = &manifest.container.install else {
            return Err(ExecError::Fail(format!(
                "{MANIFEST_FILE} : aucune commande `install` dans [container]"
            )));
        };
        let container = &manifest.container;
        // D6b.4 : le conteneur ne voit pas le dépôt, mais une copie des seules
        // entrées déclarées, faite hors du dépôt ; ce sont ces octets-là qui
        // sont comparés à l'approbation et installés.
        let files =
            inputs::collect(&self.root, container, &self.sensibles).map_err(ExecError::Denied)?;
        let io =
            |err: std::io::Error| ExecError::Fail(format!("install : copie des entrées : {err}"));
        let staging_dir = self.store().dir().join("staging");
        std::fs::create_dir_all(&staging_dir).map_err(io)?;
        let staging = tempfile::Builder::new()
            .prefix(&format!("{}-", self.key))
            .tempdir_in(&staging_dir)
            .map_err(io)?;
        let staged =
            inputs::stage(&self.root, &files, Some(staging.path())).map_err(ExecError::Denied)?;
        let ask = "relancez `la-console approve --root <dépôt>`";
        let approved = self
            .store()
            .approved_inputs(&self.root)
            .map_err(|err| ExecError::Denied(err.to_string()))?
            .ok_or_else(|| {
                ExecError::Denied(format!("entrées d'install jamais approuvées : {ask}"))
            })?;
        let changed = inputs::changed(&approved, &inputs::approved_part(&files, &staged));
        if !changed.is_empty() {
            return Err(ExecError::Denied(format!(
                "entrées d'install modifiées depuis l'approbation : {} ; {ask}",
                changed.join(", ")
            )));
        }
        let before = digests(staging.path(), &container.lockfiles).map_err(ExecError::Denied)?;
        // Ni le HOME ni les volumes : une commande `trusted` a pu les écrire.
        self.reset_volumes(&container.volumes)?;
        let outcome = self.launch(
            staging.path(),
            image,
            &install.program,
            &install.args,
            &Default::default(),
            Network::Default,
            INSTALL_TIMEOUT,
            self.max_output,
            "install",
            None,
        )?;
        if outcome.code == 0 {
            self.store()
                .record_install(&self.root, &before)
                .map_err(|err| ExecError::Fail(err.to_string()))?;
        }
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    /// `source` : dossier monté comme répertoire de travail (le repo, ou la
    /// copie des entrées d'`install`).
    fn launch(
        &self,
        source: &Path,
        image: &str,
        program: &str,
        args: &[String],
        env: &std::collections::BTreeMap<String, String>,
        network: Network,
        timeout: Duration,
        max_output: usize,
        what: &str,
        writable: Option<&Zones>,
    ) -> Result<Outcome, ExecError> {
        let (manifest, _) = self.ready()?;
        let limits = self.limits.as_ref().ok_or_else(|| {
            ExecError::Denied(format!(
                "trusted indisponible : section [container_limits] absente de {} \
                 (ajoutez par exemple : memory_mib = 4096, pids = 1024, cpus = 2)",
                crate::config::CONFIG_FILE
            ))
        })?;
        self.engine.check().map_err(denied)?;
        if self
            .engine
            .call(&["image", "inspect", "--format", "{{.Id}}", image])
            .is_err()
        {
            return Err(ExecError::Denied(format!(
                "trusted indisponible : image {image} introuvable dans le moteur ; \
                 demandez à l'humain de relancer `la-console approve --root <dépôt>`"
            )));
        }
        let volumes = &manifest.container.volumes;
        self.create_mountpoints(source, volumes)?;
        let user = container_user(&self.root);
        self.ensure_volumes(image, volumes, &user)?;
        let overlays = find_sensitive(source, &self.sensibles, volumes).map_err(|err| {
            ExecError::Denied(format!("recouvrement des fichiers sensibles : {err}"))
        })?;
        let (empty_file, empty_dir) = self.empty_mounts()?;
        let no_zones = Overlays::default();
        let pid = std::process::id();
        let name = format!(
            "la-console-{}-{pid}-{}",
            self.key,
            self.seq.fetch_add(1, Ordering::Relaxed)
        );
        let spec = RunSpec {
            key: &self.key,
            name: &name,
            pid,
            image,
            root: source,
            program,
            args,
            env,
            volumes,
            overlays: &overlays,
            writable: writable.is_some(),
            protected: writable.map(|zones| &zones.protected).unwrap_or(&no_zones),
            empty_file: &empty_file,
            empty_dir: &empty_dir,
            limits,
            user: &user,
            network,
            timeout_secs: timeout.as_secs(),
        };
        let engine = self.engine.clone();
        let done = self
            .engine
            .run(&run_args(&spec), timeout, max_output, None, || {
                let _ = engine.call(&["rm", "--force", &name]);
            })
            .map_err(denied)?;
        if done.timed_out {
            return Err(ExecError::Limit(format!(
                "{what} : délai dépassé ({} s), conteneur arrêté",
                timeout.as_secs()
            )));
        }
        let Some(code) = done.code else {
            return Err(ExecError::Fail(format!("{what} : moteur interrompu")));
        };
        if code == 125 {
            // Code réservé par `docker run` à ses propres erreurs (montage,
            // image, options) : la commande n'a pas tourné.
            return Err(ExecError::Fail(format!(
                "{what} : le moteur n'a pas lancé le conteneur ({})",
                done.stderr_line()
            )));
        }
        Ok(Outcome {
            code,
            truncated: done.stdout.cut > 0 || done.stderr.cut > 0,
            stdout: String::from_utf8_lossy(&done.stdout.bytes).into_owned(),
            stderr: String::from_utf8_lossy(&done.stderr.bytes).into_owned(),
        })
    }

    /// Le point de montage d'un volume doit exister dans le repo, monté en
    /// lecture seule : la console crée les dossiers vides manquants, sans
    /// suivre de lien.
    #[allow(clippy::disallowed_methods)] // dossiers déclarés par l'humain dans le manifeste
    fn create_mountpoints(&self, source: &Path, volumes: &[String]) -> Result<(), ExecError> {
        for volume in volumes {
            let mut path = source.to_path_buf();
            for part in volume.split('/') {
                path.push(part);
                match std::fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_dir() => {}
                    Ok(_) => {
                        return Err(ExecError::Denied(format!(
                            "volume « {volume} » : un élément du chemin n'est pas un dossier"
                        )))
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        std::fs::create_dir(&path).map_err(|err| {
                            ExecError::Fail(format!("volume « {volume} » : {err}"))
                        })?;
                    }
                    Err(err) => {
                        return Err(ExecError::Fail(format!("volume « {volume} » : {err}")))
                    }
                }
            }
        }
        Ok(())
    }

    /// Crée les volumes manquants du repo et les donne à l'utilisateur du
    /// conteneur (un conteneur bref, root avec la seule capacité `CHOWN`,
    /// sans réseau).
    /// Supprime le HOME et les volumes du repo (D6b.4), recréés vides au
    /// lancement. Refus si l'un d'eux sert encore à un conteneur.
    fn reset_volumes(&self, volumes: &[String]) -> Result<(), ExecError> {
        self.engine.check().map_err(denied)?;
        let mut args: Vec<String> = vec!["volume".into(), "rm".into(), "--force".into()];
        args.extend(volumes.iter().map(|v| volume_name(&self.key, v)));
        args.push(home_volume(&self.key));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.engine.call(&args).map_err(|err| {
            ExecError::Denied(format!(
                "install : volumes impossibles à vider ({err}) ; une commande `trusted` \
                 tourne-t-elle encore ?"
            ))
        })?;
        Ok(())
    }

    fn ensure_volumes(&self, image: &str, volumes: &[String], user: &str) -> Result<(), ExecError> {
        let mut names: Vec<String> = volumes.iter().map(|v| volume_name(&self.key, v)).collect();
        names.push(home_volume(&self.key));
        let filter = format!("label={LABEL_REPO}={}", self.key);
        let existing = self
            .engine
            .call(&["volume", "ls", "--quiet", "--filter", &filter])
            .map_err(denied)?;
        let existing: Vec<&str> = existing.lines().map(str::trim).collect();
        let missing: Vec<&String> = names
            .iter()
            .filter(|name| !existing.contains(&name.as_str()))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let repo_label = format!("--label={LABEL_REPO}={}", self.key);
        for name in &missing {
            self.engine
                .call(&[
                    "volume",
                    "create",
                    &format!("--label={LABEL}"),
                    &repo_label,
                    name,
                ])
                .map_err(denied)?;
        }
        let mut args: Vec<String> = [
            "run",
            "--rm",
            "--pull=never",
            "--log-driver=none",
            "--network=none",
            "--cap-drop=ALL",
            "--cap-add=CHOWN",
            "--security-opt=no-new-privileges",
            super::plan::SECCOMP,
            "--read-only",
            "--user=0:0",
            "--entrypoint=chown",
        ]
        .map(String::from)
        .to_vec();
        args.push(format!("--label={LABEL}"));
        args.push(repo_label.clone());
        args.push(format!("--label={LABEL_PID}={}", std::process::id()));
        for (idx, name) in missing.iter().enumerate() {
            args.push("--mount".into());
            args.push(format!(
                "type=volume,src={name},dst=/la-console-volume-{idx}"
            ));
        }
        args.push(image.to_string());
        args.push(user.to_string());
        args.extend((0..missing.len()).map(|idx| format!("/la-console-volume-{idx}")));
        let done = self
            .engine
            .run(&args, super::engine::SHORT_TIMEOUT, 64 * 1024, None, || {})
            .map_err(denied)?;
        if !done.success() {
            for name in &missing {
                let _ = self.engine.call(&["volume", "rm", name]);
            }
            return Err(ExecError::Fail(format!(
                "préparation des volumes ({}) : l'image doit contenir `chown`",
                done.stderr_line()
            )));
        }
        Ok(())
    }

    /// Fichier vide et dossier vide montés sur les chemins sensibles, dans
    /// le dossier de configuration (partagé avec le moteur sur macOS et
    /// Windows, comme tout le dossier personnel).
    #[allow(clippy::disallowed_methods)] // dossier de la console, hors du repo
    fn empty_mounts(&self) -> Result<(PathBuf, PathBuf), ExecError> {
        let fail = |err: std::io::Error| ExecError::Fail(format!("recouvrement : {err}"));
        let dir = self.store().dir().join("mounts");
        let empty_dir = dir.join("empty-dir");
        std::fs::create_dir_all(&empty_dir).map_err(fail)?;
        if std::fs::read_dir(&empty_dir)
            .map_err(fail)?
            .next()
            .is_some()
        {
            return Err(ExecError::Denied(
                "recouvrement : le dossier vide de la configuration de la console \
                 doit rester vide"
                    .to_string(),
            ));
        }
        let empty_file = dir.join("empty-file");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&empty_file)
            .map_err(fail)?;
        file.set_len(0).map_err(fail)?;
        Ok((empty_file, empty_dir))
    }

    /// Supprime les conteneurs du repo laissés par une console arrêtée
    /// brutalement (D2.9). Ceux d'une console encore vivante sont gardés.
    pub fn remove_orphans(&self) {
        if self.manifest().is_none() || self.engine.check().is_err() {
            return;
        }
        let filter = format!("label={LABEL_REPO}={}", self.key);
        let format = format!("{{{{.ID}}}} {{{{.Label \"{LABEL_PID}\"}}}}");
        let Ok(list) = self
            .engine
            .call(&["ps", "--all", "--filter", &filter, "--format", &format])
        else {
            return;
        };
        let own = std::process::id();
        for line in list.lines() {
            let mut parts = line.split_whitespace();
            let (Some(id), pid) = (parts.next(), parts.next().and_then(|p| p.parse().ok())) else {
                continue;
            };
            if pid.is_some_and(|pid: u32| pid == own || process_alive(pid)) {
                continue;
            }
            let _ = self.engine.call(&["rm", "--force", id]);
        }
    }
}

fn denied(err: EngineError) -> ExecError {
    match err {
        EngineError::Failed(message) => ExecError::Fail(format!("moteur de conteneur : {message}")),
        other => ExecError::Denied(format!("trusted indisponible : {other}")),
    }
}

fn load_state(root: &Path, key: &str, store: &Store) -> State {
    let approve = "demandez à l'humain de lancer `la-console approve --root <dépôt>`";
    let sources = match Sources::read(root) {
        Ok(Some(sources)) => sources,
        Ok(None) => {
            return State::Unavailable(format!("aucun {MANIFEST_FILE} à la racine du repo"))
        }
        Err(err) => return State::Unavailable(err.to_string()),
    };
    let manifest = match std::str::from_utf8(&sources.manifest) {
        Ok(text) => match Manifest::parse(text) {
            Ok(manifest) => manifest,
            Err(err) => return State::Unavailable(err.to_string()),
        },
        Err(_) => return State::Unavailable(format!("{MANIFEST_FILE} n'est pas en UTF-8")),
    };
    let Some(digest) = sources.digest() else {
        return State::Unavailable(format!("{DOCKERFILE} absent : {approve}"));
    };
    if let Some(dockerfile) = &sources.dockerfile {
        if let Err(err) = check_dockerfile(dockerfile) {
            return State::Unavailable(format!("{err}\npuis {approve}"));
        }
    }
    match store.approved(root) {
        Ok(Some(approved)) if approved == digest => State::Ready {
            manifest: Box::new(manifest),
            image: image_tag(key, &digest),
        },
        Ok(Some(_)) => State::Unavailable(format!(
            "{MANIFEST_FILE}, {DOCKERFILE} ou contexte de construction modifié depuis \
             l'approbation : {approve}"
        )),
        Ok(None) => State::Unavailable(format!("{MANIFEST_FILE} non approuvé : {approve}")),
        Err(err) => State::Unavailable(err.to_string()),
    }
}

/// `[container]` du manifeste présent sur le disque, approuvé ou non :
/// ses lockfiles, entrées d'install et contexte de construction sont
/// protégés dès sa lecture (D6b.8). `None` sans manifeste lisible.
pub fn declared_container(root: &Path) -> Option<super::manifest::Container> {
    let bytes = super::approval::read_bounded(&root.join(MANIFEST_FILE), MANIFEST_FILE).ok()??;
    let text = std::str::from_utf8(&bytes).ok()?;
    Manifest::parse(text)
        .ok()
        .map(|manifest| manifest.container)
}

/// Vrai si le processus `pid` existe encore.
fn process_alive(pid: u32) -> bool {
    // Au-delà de `i32::MAX`, `kill` lirait un nombre négatif : un groupe de
    // processus, qui peut exister. Un tel pid n'existe jamais.
    if i32::try_from(pid).is_err() {
        return false;
    }
    let pid = pid.to_string();
    if cfg!(windows) {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(true)
    } else {
        std::process::Command::new("kill")
            .args(["-0", &pid])
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(true)
    }
}

/// Refuse un repo inscriptible où un fichier ordinaire partage son contenu
/// avec une zone protégée ou sensible (lien dur, D4.7).
fn check_hardlinks(
    root: &Path,
    protected: &Protected,
    sensibles: &Sensibles,
    volumes: &[String],
    what: &str,
) -> Result<(), ExecError> {
    let shared = super::writable::shared_hardlinks(root, protected, sensibles, volumes)
        .map_err(|err| ExecError::Denied(format!("{what} : {err}")))?;
    if shared.is_empty() {
        return Ok(());
    }
    Err(ExecError::Denied(format!(
        "{what} : `writes = true` refusé, ces fichiers partagent leur contenu (lien \
         dur) avec une zone protégée ou sensible : {}",
        shared.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "version = 2\n[commands.test]\ndescription = \"t\"\n\
        program = \"true\"\ntimeout_secs = 5\n[container]\nimage = \"alpine:3.20\"\n";

    struct Fixture {
        repo: tempfile::TempDir,
        config: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            Self::with(MANIFEST)
        }

        fn with(manifest: &str) -> Self {
            let repo = tempfile::tempdir().unwrap();
            std::fs::write(repo.path().join(MANIFEST_FILE), manifest).unwrap();
            std::fs::create_dir(repo.path().join(".la-console")).unwrap();
            std::fs::write(
                repo.path().join(DOCKERFILE),
                super::super::manifest::default_dockerfile("alpine:3.20"),
            )
            .unwrap();
            Self {
                repo,
                config: tempfile::tempdir().unwrap(),
            }
        }

        fn store(&self) -> Store {
            Store::at(self.config.path())
        }

        fn approve(&self) {
            let digest = Sources::read(self.repo.path())
                .unwrap()
                .unwrap()
                .digest()
                .unwrap();
            self.store().record(self.repo.path(), &digest).unwrap();
        }

        fn session(&self, engine: Engine) -> Session {
            let config = Config::parse(crate::config::DEFAULT_CONFIG).unwrap();
            Session::load(self.repo.path(), &config, engine, Ok(self.store()), 1024)
        }

        fn denial(&self) -> String {
            match self.session(missing_engine()).run("test", &[], 1024) {
                Err(ExecError::Denied(message)) => message,
                other => panic!("refus attendu : {other:?}"),
            }
        }
    }

    fn missing_engine() -> Engine {
        Engine::new("/nonexistent/la-console-docker")
    }

    /// D6b.3, avec un moteur factice : `run` joue la commande du conteneur
    /// (`body`), directement sur le repo de l'hôte.
    #[cfg(unix)]
    mod writes_lock {
        use super::*;

        const WRITES: &str = "version = 2\n[commands.fix]\ndescription = \"f\"\n\
            program = \"true\"\ntimeout_secs = 5\nwrites = true\n\
            [container]\nimage = \"alpine:3.20\"\n";

        fn engine(dir: &Path, body: &str) -> Engine {
            let path = dir.join("docker");
            // Écrit par un processus à part (voir `engine::tests::fake`).
            let status = std::process::Command::new("/bin/sh")
                .args([
                    "-c",
                    "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"",
                    "sh",
                ])
                .arg(format!(
                    "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/calls\"\n\
                     case \"$1\" in\n  version) echo linux ;;\n  \
                     image) echo sha256:0 ;;\n  run) {body} ;;\nesac\nexit 0\n"
                ))
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
            Engine::new(path)
        }

        fn fixture(body: &str) -> (Fixture, tempfile::TempDir, Session) {
            let f = Fixture::with(WRITES);
            f.approve();
            std::fs::write(f.repo.path().join(".env"), "SECRET=1\n").unwrap();
            let bin = tempfile::tempdir().unwrap();
            let body = body
                .replace("$REPO", &f.repo.path().display().to_string())
                .replace("$CONFIG", &f.config.path().display().to_string());
            let session = f.session(engine(bin.path(), &body));
            (f, bin, session)
        }

        #[test]
        fn a_touched_zone_locks_until_the_human_unlocks() {
            let (f, bin, session) = fixture("echo hack > \"$REPO/.env\"");
            let msg = match session.run("fix", &[], 1024) {
                Err(ExecError::Denied(msg)) => msg,
                other => panic!("refus attendu : {other:?}"),
            };
            assert!(
                msg.contains("remplacée : .env") && msg.contains(UNLOCK),
                "{msg}"
            );
            // Redémarrage : le verrou est toujours là, `install` aussi refusé.
            let again = f.session(engine(bin.path(), "true"));
            let reason = again.locked().expect("verrou relu au démarrage");
            assert!(reason.contains("remplacée : .env"), "{reason}");
            assert!(
                matches!(again.install(), Err(ExecError::Denied(m)) if m.contains("verrouillé"))
            );
            f.store().unlock(f.repo.path()).unwrap();
            assert_eq!(f.session(missing_engine()).locked(), None);
        }

        #[test]
        fn a_clean_run_leaves_no_lock_but_was_locked_while_running() {
            // Le conteneur copie le verrou présent pendant qu'il tourne.
            let (f, _bin, session) = fixture(
                "cat \"$CONFIG\"/locks/*.toml > \"$CONFIG/seen\"; echo ok > \"$REPO/src.txt\"",
            );
            assert!(session.run("fix", &[], 1024).is_ok());
            let seen = std::fs::read_to_string(f.config.path().join("seen")).unwrap();
            assert!(seen.contains("pas été vérifiée jusqu'au bout"), "{seen}");
            assert_eq!(session.locked(), None);
            assert_eq!(f.session(missing_engine()).locked(), None);
        }

        /// D6b.4 : `install` ne voit qu'une copie de ses entrées approuvées,
        /// après avoir vidé le HOME et les volumes.
        #[test]
        fn install_sees_a_copy_of_its_approved_inputs_only() {
            let manifest = format!(
                "{WRITES}volumes = [\"target\"]\nlockfiles = [\"app.lock\"]\n\
                 inputs = [\"deps.txt\"]\nextra_inputs = [\"src.txt\"]\n\
                 install = {{ program = \"true\" }}\n"
            );
            let f = Fixture::with(&manifest);
            f.approve();
            for rel in ["deps.txt", "src.txt", "app.lock", "tool.conf"] {
                std::fs::write(f.repo.path().join(rel), rel).unwrap();
            }
            let bin = tempfile::tempdir().unwrap();
            let config = f.config.path().display().to_string();
            let seen = format!("ls -R \"{config}/staging\" > \"{config}/seen\"");
            let session = f.session(engine(bin.path(), &seen));
            let denial = |session: &Session| match session.install() {
                Err(ExecError::Denied(msg)) => msg,
                other => panic!("refus attendu : {other:?}"),
            };
            assert!(denial(&session).contains("jamais approuvées"));

            let manifest = session.manifest().unwrap().clone();
            let files =
                inputs::collect(f.repo.path(), &manifest.container, &session.sensibles).unwrap();
            let digests = inputs::stage(f.repo.path(), &files, None).unwrap();
            f.store()
                .record_inputs(f.repo.path(), &inputs::approved_part(&files, &digests))
                .unwrap();
            assert_eq!(session.install().unwrap().code, 0);
            let seen = std::fs::read_to_string(f.config.path().join("seen")).unwrap();
            for name in ["deps.txt", "src.txt", "app.lock", "target"] {
                assert!(seen.contains(name), "{name} absent : {seen}");
            }
            assert!(
                !seen.contains("tool.conf") && !seen.contains(MANIFEST_FILE),
                "{seen}"
            );
            let calls = std::fs::read_to_string(bin.path().join("calls")).unwrap();
            let reset = calls.find("volume rm --force").expect("volumes vidés");
            let run = calls.rfind("\nrun ").expect("conteneur lancé");
            assert!(reset < run, "{calls}");
            let run_line = calls[run..].lines().nth(1).unwrap();
            assert!(!run_line.contains("--network=none"), "réseau : {run_line}");
            assert!(run_line.contains("staging"), "copie montée : {run_line}");
            assert!(
                !run_line.contains(&format!("src={},", f.repo.path().display())),
                "le dépôt ne doit pas être monté : {run_line}"
            );
            assert_eq!(
                std::fs::read_dir(f.config.path().join("staging"))
                    .unwrap()
                    .count(),
                0,
                "copie supprimée"
            );

            std::fs::write(f.repo.path().join("app.lock"), "v2").unwrap();
            let msg = denial(&session);
            assert!(
                msg.contains("modifiées depuis l'approbation : app.lock"),
                "{msg}"
            );
        }

        #[test]
        fn a_check_that_cannot_conclude_locks() {
            // Un dossier illisible : la vérification d'après échoue.
            let (f, _bin, session) = fixture("mkdir \"$REPO/d\" && chmod 000 \"$REPO/d\"");
            let result = session.run("fix", &[], 1024);
            let unreadable = std::fs::read_dir(f.repo.path().join("d")).is_err();
            std::process::Command::new("chmod")
                .arg("755")
                .arg(f.repo.path().join("d"))
                .status()
                .unwrap();
            if !unreadable {
                eprintln!("sauté : dossier lisible quand même (root)");
                return;
            }
            assert!(
                matches!(&result, Err(ExecError::Denied(m)) if m.contains("vérification impossible")),
                "{result:?}"
            );
            let reason = f.session(missing_engine()).locked().unwrap();
            assert!(reason.contains("vérification impossible"), "{reason}");
        }
    }

    #[test]
    fn unapproved_manifest_is_denied() {
        let f = Fixture::new();
        let msg = f.denial();
        assert!(
            msg.contains("non approuvé") && msg.contains("la-console approve"),
            "{msg}"
        );
    }

    #[test]
    fn approved_manifest_is_ready_until_a_file_changes() {
        let f = Fixture::new();
        f.approve();
        assert!(f.session(missing_engine()).manifest().is_some());
        std::fs::write(
            f.repo.path().join(DOCKERFILE),
            super::super::manifest::default_dockerfile("alpine:3.21"),
        )
        .unwrap();
        let msg = f.denial();
        assert!(msg.contains("modifié depuis l'approbation"), "{msg}");
        f.approve();
        std::fs::write(
            f.repo.path().join(MANIFEST_FILE),
            MANIFEST.replace("5", "6"),
        )
        .unwrap();
        assert!(f.denial().contains("modifié depuis l'approbation"));
    }

    #[test]
    fn manifest_is_read_once_at_load() {
        let f = Fixture::new();
        f.approve();
        let session = f.session(missing_engine());
        std::fs::write(f.repo.path().join(MANIFEST_FILE), "garbage").unwrap();
        assert_eq!(
            session.manifest().unwrap().command("test").unwrap().program,
            "true"
        );
    }

    #[test]
    fn missing_files_are_reported() {
        let f = Fixture::new();
        std::fs::remove_file(f.repo.path().join(DOCKERFILE)).unwrap();
        assert!(f.denial().contains(".la-console/Dockerfile absent"));
        std::fs::remove_file(f.repo.path().join(MANIFEST_FILE)).unwrap();
        assert!(f.denial().contains("aucun trusted.toml"));
        std::fs::write(f.repo.path().join(MANIFEST_FILE), "version = 1").unwrap();
        assert!(f.denial().contains("trusted.toml"));
    }

    #[test]
    fn approved_dockerfile_without_timeout_is_denied() {
        let f = Fixture::new();
        std::fs::write(f.repo.path().join(DOCKERFILE), "FROM alpine:3.20\n").unwrap();
        f.approve();
        let msg = f.denial();
        assert!(
            msg.contains(super::super::manifest::TIMEOUT_LINE)
                && msg.contains("la-console approve"),
            "{msg}"
        );
    }

    #[test]
    fn missing_engine_is_denied_clearly() {
        let f = Fixture::new();
        f.approve();
        let msg = f.denial();
        assert!(
            msg.contains("introuvable") && msg.contains("dockerd (moby)"),
            "{msg}"
        );
    }

    #[test]
    fn unknown_command_and_missing_limits_are_denied() {
        let f = Fixture::new();
        f.approve();
        let session = f.session(missing_engine());
        let Err(ExecError::Denied(msg)) = session.run("build", &[], 1024) else {
            panic!()
        };
        assert!(msg.contains("« build »") && msg.contains("test"), "{msg}");
        let config = Config::parse("[sensitive_files]\npatterns = []\n").unwrap();
        let session = Session::load(
            f.repo.path(),
            &config,
            missing_engine(),
            Ok(f.store()),
            1024,
        );
        let Err(ExecError::Denied(msg)) = session.run("test", &[], 1024) else {
            panic!()
        };
        assert!(msg.contains("[container_limits]"), "{msg}");
    }

    #[test]
    fn help_lists_the_commands_or_the_reason() {
        let f = Fixture::new();
        let help = f.session(missing_engine()).help();
        assert!(
            help.starts_with("trusted - ")
                && help.contains("indisponible : trusted.toml non approuvé"),
            "{help}"
        );
        std::fs::write(
            f.repo.path().join(MANIFEST_FILE),
            MANIFEST.replace(
                "[container]",
                "[commands.build]\ndescription = \"Compile\"\nprogram = \"make\"\n\
                 timeout_secs = 9\n[container]",
            ),
        )
        .unwrap();
        f.approve();
        let help = f.session(missing_engine()).help();
        assert!(
            help.contains("  trusted build\n    Compile\n  trusted test\n    t\n"),
            "{help}"
        );
    }

    #[test]
    fn path_arguments_are_confined() {
        let f = Fixture::new();
        let root = f.repo.path();
        std::fs::create_dir_all(root.join("src/sub")).unwrap();
        std::fs::write(root.join("src/a.rs"), "x").unwrap();
        std::fs::write(root.join(".env"), "x").unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join("-rf"), "x").unwrap();
        let session = f.session(missing_engine());
        let volumes = ["target".to_string()];
        let check = |value: &str| session.check_path(value, &volumes);
        assert_eq!(check("src/a.rs").unwrap(), "src/a.rs");
        assert_eq!(check("./src//sub/").unwrap(), "src/sub");
        assert_eq!(check(".").unwrap(), ".");
        // D5.26 : `/` est la racine du repo.
        assert_eq!(check("/src/a.rs").unwrap(), "src/a.rs");
        assert_eq!(check("/").unwrap(), ".");
        assert!(check("/-rf").unwrap_err().contains("`-`"));
        for (bad, why) in [
            ("", "vide"),
            ("-rf", "`-`"),
            ("/etc/passwd", "introuvable"),
            ("../x", "parent"),
            ("src/missing.rs", "introuvable"),
            (".env", "sensible"),
            ("target", "volume"),
            ("target/debug", "volume"),
        ] {
            let err = check(bad).unwrap_err();
            assert!(err.contains(why), "{bad}: {err}");
        }
        assert!(check("./-rf").unwrap_err().contains("`-`"));
        #[cfg(not(windows))]
        assert!(check("src\\a.rs").unwrap_err().contains("windows"));
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("out")).unwrap();
            assert!(check("out").is_err());
            std::os::unix::fs::symlink(root.join(".env"), root.join("env-link")).unwrap();
            assert!(check("env-link").unwrap_err().contains("sensible"));
            std::os::unix::fs::symlink("src/a.rs", root.join("a-link")).unwrap();
            assert_eq!(check("a-link").unwrap(), "src/a.rs");
        }
    }

    #[test]
    fn arguments_are_checked_before_the_engine() {
        let f = Fixture::new();
        std::fs::write(
            f.repo.path().join(MANIFEST_FILE),
            MANIFEST.replace(
                "timeout_secs = 5",
                "args = [\"{level}\"]\ntimeout_secs = 5\n\
                 arguments.level = { type = \"choice\", description = \"Profil\", \
                 values = [\"a\", \"b\"], required = true }",
            ),
        )
        .unwrap();
        f.approve();
        let session = f.session(missing_engine());
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let Err(ExecError::Denied(msg)) = session.run("test", &words(&["--level", "c"]), 1024)
        else {
            panic!()
        };
        assert!(
            msg.contains("« c »") && msg.contains("syntaxe : trusted test --level <a|b>"),
            "{msg}"
        );
        let Err(ExecError::Denied(msg)) = session.run("test", &words(&["--level", "a"]), 1024)
        else {
            panic!()
        };
        assert!(msg.contains("moteur de conteneur introuvable"), "{msg}");
        let help = session.help();
        assert!(
            help.contains("  trusted test --level <a|b>\n    t\n    --level : Profil\n"),
            "{help}"
        );
    }

    #[test]
    fn changed_lockfiles_deny_trusted_until_install() {
        let f = Fixture::new();
        std::fs::write(
            f.repo.path().join(MANIFEST_FILE),
            format!("{MANIFEST}lockfiles = [\"app.lock\"]\n"),
        )
        .unwrap();
        f.approve();
        let msg = f.denial();
        assert!(
            msg.contains("jamais installées") && msg.contains("la-console install --root"),
            "{msg}"
        );
        let root = f.repo.path();
        let installed = digests(root, &["app.lock".to_string()]).unwrap();
        f.store().record_install(root, &installed).unwrap();
        assert!(f.denial().contains("moteur de conteneur introuvable"));
        std::fs::write(root.join("app.lock"), "v2").unwrap();
        let msg = f.denial();
        assert!(
            msg.contains(
                "app.lock modifié depuis la dernière installation : \
                 demandez à l'humain de lancer `la-console install"
            ),
            "{msg}"
        );
    }

    #[test]
    fn install_requires_an_install_command() {
        let f = Fixture::new();
        f.approve();
        assert!(matches!(
            f.session(missing_engine()).install(),
            Err(ExecError::Fail(msg)) if msg.contains("install")
        ));
    }

    #[test]
    fn no_config_dir_makes_trusted_unavailable() {
        let f = Fixture::new();
        let config = Config::parse(crate::config::DEFAULT_CONFIG).unwrap();
        let session = Session::load(
            f.repo.path(),
            &config,
            missing_engine(),
            Err(ApprovalError::NoConfigDir),
            1024,
        );
        let Err(ExecError::Denied(msg)) = session.run("test", &[], 1024) else {
            panic!()
        };
        assert!(msg.contains("LA_CONSOLE_CONFIG_DIR"), "{msg}");
    }

    #[test]
    fn mountpoints_are_created_without_following_links() {
        let f = Fixture::new();
        let session = f.session(missing_engine());
        session
            .create_mountpoints(f.repo.path(), &["a/b".to_string(), "target".to_string()])
            .unwrap();
        assert!(f.repo.path().join("a/b").is_dir());
        std::fs::write(f.repo.path().join("file"), "x").unwrap();
        assert!(session
            .create_mountpoints(f.repo.path(), &["file".to_string()])
            .is_err());
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), f.repo.path().join("link")).unwrap();
            assert!(session
                .create_mountpoints(f.repo.path(), &["link/x".to_string()])
                .is_err());
            assert!(!outside.path().join("x").exists());
        }
    }

    #[test]
    fn own_process_is_alive() {
        assert!(process_alive(std::process::id()));
        // Au-dessus de tout `pid_max` (Linux 2^22, macOS 99 999).
        assert!(!process_alive(i32::MAX as u32));
        // Hors de la plage des pid : jamais lu comme un groupe de processus.
        assert!(!process_alive(u32::MAX - 7));
    }
}
