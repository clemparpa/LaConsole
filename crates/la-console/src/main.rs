use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "la-console",
    version,
    about = "Confined fake console for AI agents",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<CliCommand>,
    /// Racine du dépôt ; elle doit contenir `la-console.toml`.
    #[arg(long, value_name = "PATH", required = true)]
    root: Option<PathBuf>,
    #[arg(long, value_name = "N", default_value_t = la_console::commands::DEFAULT_COMMAND_TIMEOUT_SECS)]
    timeout_secs: u64,
    #[arg(long, value_name = "N")]
    max_output_bytes: Option<usize>,
}

#[derive(Subcommand)]
enum CliCommand {
    /// Écrit le `la-console.toml` de base à la racine du dépôt (refus s'il
    /// existe déjà).
    Init {
        #[arg(long, value_name = "PATH")]
        root: PathBuf,
    },
    /// Affiche `trusted.toml` et `.la-console/Dockerfile` (créé s'il manque),
    /// construit l'image puis enregistre leur empreinte hors du repo.
    /// Réservée à l'humain : l'agent ne peut pas la lancer.
    Approve {
        #[arg(long, value_name = "PATH")]
        root: PathBuf,
        /// Approuver sans poser la question.
        #[arg(long)]
        yes: bool,
    },
    /// Lance la commande `install` du manifeste dans le conteneur, avec le
    /// réseau, pour remplir les volumes. Réservée à l'humain.
    Install {
        #[arg(long, value_name = "PATH")]
        root: PathBuf,
    },
    /// Affiche la raison du verrou posé après une commande `writes = true`,
    /// puis le lève après confirmation. Réservée à l'humain.
    Unlock {
        #[arg(long, value_name = "PATH")]
        root: PathBuf,
    },
    /// Supprime les volumes du repo dans le moteur de conteneur.
    Clean {
        #[arg(long, value_name = "PATH")]
        root: PathBuf,
        /// Supprime aussi les images du repo (`approve` les reconstruit).
        #[arg(long)]
        images: bool,
    },
}

fn canonical_root(root: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(root)
        .unwrap_or_else(|err| fail(format!("cannot resolve root {}: {err}", root.display())))
}

fn admin(command: CliCommand) {
    use la_console::container::{admin, approval::Store, engine::Engine};
    let engine = Engine::from_env();
    match command {
        CliCommand::Init { root } => match la_console::config::init(&root) {
            Ok(path) => eprintln!(
                "{} écrit. Relisez la liste des fichiers sensibles avant de lancer la console.",
                path.display()
            ),
            Err(err) => fail(err),
        },
        CliCommand::Approve { root, yes } => {
            let root = canonical_root(&root);
            let config = la_console::config::Config::load(&root).unwrap_or_else(|err| fail(err));
            let store = Store::locate().unwrap_or_else(|err| fail(err));
            let mut confirm = || {
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer).is_ok() && admin::is_yes(&answer)
            };
            match admin::approve(
                &root,
                &engine,
                &store,
                &config.sensibles,
                yes,
                &mut std::io::stderr(),
                &mut confirm,
            ) {
                Ok(admin::Approved::Done { .. }) => {}
                Ok(admin::Approved::Declined) => std::process::exit(1),
                Err(err) => fail(err),
            }
        }
        CliCommand::Install { root } => {
            let root = canonical_root(&root);
            let config = la_console::config::Config::load(&root).unwrap_or_else(|err| fail(err));
            let session = la_console::container::session::Session::load(
                &root,
                &config,
                engine,
                Store::locate(),
                la_console::sink::DEFAULT_MAX_OUTPUT_BYTES,
            );
            match session.install() {
                Ok(outcome) => {
                    // Même masquage que pour l'agent (D2.6).
                    print!("{}", config.secret_formats.mask(&outcome.stdout));
                    eprint!("{}", config.secret_formats.mask(&outcome.stderr));
                    if outcome.code != 0 {
                        std::process::exit(outcome.code.clamp(1, 255));
                    }
                }
                Err(err) => fail(err),
            }
        }
        CliCommand::Unlock { root } => {
            let root = canonical_root(&root);
            let store = Store::locate().unwrap_or_else(|err| fail(err));
            let mut confirm = || {
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer).is_ok() && admin::is_yes(&answer)
            };
            match admin::unlock(&root, &store, &mut std::io::stderr(), &mut confirm) {
                Ok(admin::Unlocked::Declined) => std::process::exit(1),
                Ok(_) => {}
                Err(err) => fail(err),
            }
        }
        CliCommand::Clean { root, images } => {
            let root = canonical_root(&root);
            let cleaned = admin::clean(&root, &engine, images).unwrap_or_else(|err| fail(err));
            let list = |names: &[String]| match names {
                [] => "aucun".to_string(),
                names => names.join(", "),
            };
            eprintln!("Volumes supprimés : {}", list(&cleaned.volumes));
            if images {
                eprintln!("Images supprimées : {}", list(&cleaned.images));
            }
        }
    }
}

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

fn main() {
    let cli = Cli::parse();
    if let Some(command) = cli.command {
        admin(command);
        return;
    }
    let root = cli.root.expect("clap impose --root sans sous-commande");
    let root = std::fs::canonicalize(&root)
        .unwrap_or_else(|err| fail(format!("cannot resolve root {}: {err}", root.display())));
    let config = la_console::config::Config::load(&root).unwrap_or_else(|err| fail(err));
    // Phase 2 : manifeste et Dockerfile lus une seule fois ici (D2.1).
    let container = std::sync::Arc::new(la_console::container::session::Session::load(
        &root,
        &config,
        la_console::container::engine::Engine::from_env(),
        la_console::container::approval::Store::locate(),
        cli.max_output_bytes
            .unwrap_or(la_console::sink::DEFAULT_MAX_OUTPUT_BYTES),
    ));
    // Conteneurs laissés par une console arrêtée brutalement (D2.9).
    let cleaner = container.clone();
    std::thread::spawn(move || cleaner.remove_orphans());
    // D4.4, D6b.4, D6b.6 : lockfiles, entrées d'install et contexte de
    // construction du manifeste approuvé, s'il y en a un.
    let (lockfiles, from_manifest) = container
        .manifest()
        .map(|manifest| {
            (
                manifest.container.lockfiles.clone(),
                manifest.container.protected_patterns(),
            )
        })
        .unwrap_or_default();
    let patterns: Vec<String> = config
        .protected_patterns
        .iter()
        .cloned()
        .chain(from_manifest)
        .collect();
    let protected = la_console::protected::Protected::new(&patterns, &lockfiles)
        .unwrap_or_else(|err| fail(err));
    let opts = la_console::console::Options {
        timeout_secs: cli.timeout_secs,
        max_output_bytes: cli.max_output_bytes,
        sensibles: config.sensibles,
        protected,
        max_request_write_bytes: config.write_limits.max_bytes_per_request(),
        // D1.9 : masquage par format ; la console ne détient aucun secret.
        secret_formats: config.secret_formats,
        http_ports: config.http_ports,
        container: Some(container),
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    if let Err(err) = la_console::console::run(&root, &opts, stdin.lock(), stdout.lock()) {
        fail(err);
    }
}
