# Sécurité de la-console

## Modèle de menaces

La console est exposée à un **agent non fiable** : toute commande reçue peut
être adversariale. Objectifs : empêcher toute lecture/écriture hors du `root`,
empêcher toute exécution non whitelistée, empêcher la persistance de secrets
sur disque, et empêcher qu'une sortie contamine l'interprétation côté appelant.

## Confinement par path root

- Le `root` est résolu en chemin canonique **une seule fois** au démarrage
  (`std::fs::canonicalize`), puis toutes les opérations travaillent
  exclusivement avec des chemins relatifs au root.
- Toute résolution de chemin utilisateur passe par une fonction unique
  `resolve(root, input) -> Result<PathBuf, Denied>` qui :
  - rejette les chemins absolus (sauf s'ils sont sous le root canonique) ;
  - rejette tout segment `..` après normalisation logique (composants
    `ParentDir`) ;
  - **résout les symlinks** (`fs::canonicalize` sur le parent existant le plus
    proche, puis vérification que le résultat reste préfixe du root canonique) ;
  - rejette les hardlinks pointant hors du root (vérification via
    `st_dev`/`st_ino`, ou en refusant la création de liens et en ne suivant les
    liens existants qu'après canonicalisation) ;
  - rejette fail-closed les chemins absolus de style Windows sur **toutes**
    les plateformes (`platform::looks_like_windows_path`, cf.
    `spec/platform.md`) : drive letter `C:…`, préfixe UNC/verbatim `\\…`,
    et sur Windows tout `:` (NTFS ADS `file:stream`) ; sur unix, tout
    backslash est refusé (`\` n'y est jamais un séparateur) — sur Windows les
    chemins relatifs natifs `src\a.rs` restent valides ;
  - identité de fichier cross-OS via `platform.rs` : unix `st_dev`/`st_ino`/`nlink`,
    Windows volume serial + file index + `nNumberOfLinks` (`winapi-util` via
    `GetFileInformationByHandle`) — résiduel Windows : sur ReFS l'index de fichier
    64 bits n'est pas garanti unique.
- Règle d'or : **jamais de `Path::join` direct sur l'input utilisateur** sans
  passer par `resolve`. Aucune exception.

### Niveaux de confinement

- **v1 : logique pur Rust** (`resolve()` + canonicalize + tests d'évasion en CI),
  marche partout sans privilèges. Un bug dans `resolve()` = évasion totale, donc
  tests agressifs obligatoires.
- **v2 par plateforme (planifié — voir [platforms.md](platforms.md))** : backend
  de confinement OS par spawn, retenu = crate **`nono`** (nolabs-ai, Apache-2.0)
  via une couche d'abstraction unique `src/sandbox_backend.rs` — Linux :
  **landlock** (noyau ≥ 5.13) ; macOS : **seatbelt** ; Windows : console lancée
  dans **WSL2** (VM utilitaire ; ponts host — interop `.exe`, `/mnt/c`, réseau
  NAT, socket docker — désactivés sauf déclaration explicite). Fail-closed :
  backend indisponible = `denied`, jamais de mode dégradé, aucun privilège
  requis. Le mode serveur (user namespace + chroot via `unshare`) a été
  **supprimé** (décision 2026-11-24) au profit de ce backend par spawn.
  **Scope v2 (décision 2026-11-27, plan [sandbox-backend.md](sandbox-backend.md))**
  : FS + exec par spawn et réseau `none` (défaut) / `loopback` ; `proxy`,
  `mem_bytes`, `max_write_bytes`, `cpus` et le lanceur WSL2 sont reportés à
  une v3 et restent `denied` fail-closed entre-temps.
- **✅ Décision v2 livrée : retrait des `ulimit`** du shell des commandes trusted —
  remplacés par les limites **par entrée** du manifeste TOML. En v2, seul
  `network = "none"`/`"loopback"` est appliqué par le backend OS (`nono`, plan
  [sandbox-backend.md](sandbox-backend.md)) ; `network = "proxy"`,
  `max_write_bytes`, `mem_bytes`, `cpus` restent refusés `denied` fail-closed
  (reportés v3, décision 2026-11-27), plus le timeout wall-clock + kill
  appliqués par la console elle-même (cf. [platforms.md](platforms.md) §4).
  Raison du retrait des `ulimit` : `ulimit -v` n'existe pas sur
  macOS et borne l'address space virtuel, pas la RSS réelle.

## Fichiers sensibles (phase 1, décisions D1.1 à D1.4)

- Déclarés dans `la-console.toml`, section `[sensitive_files]`, à la racine
  du dépôt. C'est **la seule liste** : rien n'est codé en dur en plus. La
  liste de base est écrite par `la-console init` et reste modifiable.
- Motifs au format `.gitignore` (crate `ignore`), comparés **sans tenir
  compte de la casse**, sur le chemin relatif au root ; un dossier sensible
  couvre tout son contenu ; `!motif` rend un fichier lisible.
- Le contrôle porte sur le chemin demandé **et** sur le nom réel du fichier
  ouvert (lien symbolique, casse, formes Windows), dans le point d'accès
  unique (`access.rs`).
- Fichier nommé explicitement : `denied`. Parcours (`grep` récursif, globs) :
  fichier ignoré, « N fichiers sensibles ignorés » sur stderr. `ls` affiche
  le nom sans ouvrir le fichier ; entrer dans un dossier sensible est refusé.

## Secrets (phase 1, décision D1.9)

- La console **ne détient aucun secret** : le masquage par valeur
  (`--secrets-file`) est retiré.
- Un secret ne peut atteindre l'agent que par la sortie de la console. Les
  protections : liste des fichiers sensibles ; environnement minimal ;
  masquage par format ; en phase 2, conteneur sans secrets ni réseau pour
  `trusted`.
- **Masquage par format** : `la-console.toml`, sections
  `[secret_masking.formats.<nom>]` (`pattern`, `enabled`). Appliqué par la
  console à toute réponse (stdout et stderr, messages d'erreur compris) :
  chaque correspondance devient `[secret masqué : <nom>]`. Formats par
  défaut : bloc de clé privée, jetons GitHub, clés AWS, Slack, Stripe live,
  Anthropic, OpenAI, Google, npm ; JWT exclus. Une expression qui accepte le
  texte vide est refusée.
- C'est un **filet, pas une garantie** : une transformation (`sed`, `tr`)
  peut produire une chaîne qui ne ressemble plus au format.
- Pas de masquage dans les flux internes entre commandes (pipes) : il porte
  sur la réponse finale.

## Vecteurs d'évasion prioritaires à tester

`..`, symlinks (créés avant/après canonicalize — race TOCTOU), chemins
absolus, unicode, trailing slashes, `//`, NUL bytes, hardlinks. Voir
[testing.md](testing.md) pour la stratégie de test associée.

## Bornes (à confirmer au fil du développement)

- profondeur max de `ls`, nb max d'entrées, taille max par fichier ;
- nb max de matchs de glob, quota disque du root ;
- timeout par commande, taille max de sortie (`max_output_bytes`).

## Principes

- **Fail-closed** : au doute, refuser.
- Une seule fonction de résolution de chemins, testée agressivement.
- Aucun `unsafe` en v1.
- Pas de dépendances réseau dans la console (sauf `http` whitelisté vers
  localhost, voir [commands.md](commands.md)).
