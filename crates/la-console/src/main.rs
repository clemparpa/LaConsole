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
}

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

fn main() {
    let cli = Cli::parse();
    if let Some(CliCommand::Init { root }) = cli.command {
        match la_console::config::init(&root) {
            Ok(path) => {
                eprintln!(
                    "{} écrit. Relisez la liste des fichiers sensibles avant de lancer la console.",
                    path.display()
                );
                return;
            }
            Err(err) => fail(err),
        }
    }
    let root = cli.root.expect("clap impose --root sans sous-commande");
    let root = std::fs::canonicalize(&root)
        .unwrap_or_else(|err| fail(format!("cannot resolve root {}: {err}", root.display())));
    let config = la_console::config::Config::load(&root).unwrap_or_else(|err| fail(err));
    let opts = la_console::console::Options {
        timeout_secs: cli.timeout_secs,
        max_output_bytes: cli.max_output_bytes,
        // Phase 1 : `trusted` indisponible (D1.5), aucun manifeste chargé.
        trusted_file: None,
        trusted_sha256: None,
        sensibles: config.sensibles,
        // D1.9 : masquage par format ; la console ne détient aucun secret.
        secret_formats: config.secret_formats,
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    if let Err(err) = la_console::console::run(&root, &opts, stdin.lock(), stdout.lock()) {
        fail(err);
    }
}
