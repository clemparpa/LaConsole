# Tests

La console est une fonction « ligne JSON → réponse JSON » : presque tout se
teste sans infrastructure.

## Boucle locale

| Vérification | Commande |
|---|---|
| Format | `cargo fmt --all -- --check` |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` |
| Tests | `cargo test --workspace` |
| Conteneur (moteur démarré) | `LA_CONSOLE_DOCKER_TESTS=1 cargo test -p la-console --test phase2_trusted` |

Les essais à la main se font sur un dépôt jetable, avec un dossier de
configuration jetable (`LA_CONSOLE_CONFIG_DIR`).

## Niveaux

- **Unitaires** : dans chaque module, avec `tempfile`.
- **Propriétés (`proptest`)** sur les invariants de sécurité : `resolve` ne
  renvoie jamais rien hors du root ; le parseur ne produit jamais de
  sous-exécution, ni `trusted` après un `|`.
- **Évasion** (`tests/evasion.rs`) : `..`, liens symboliques, chemins
  absolus, Unicode, `//`, `/` final, NUL, liens durs, formes Windows.
- **Bout en bout** : le vrai binaire (`CARGO_BIN_EXE_la-console`) sur un
  root temporaire, lignes JSON sur stdin, réponse contrôlée.
- **Conteneur** : tests réels de `trusted` (`tests/phase2_trusted.rs`),
  sautés sans moteur, lancés par la CI sur Linux.
- **Fuzz** (`cargo fuzz`, dossier `fuzz/`) : cibles `parse_input` et
  `resolve_path`. Un plantage trouvé devient un test de régression.
- **Mutation** (`cargo mutants`) sur `resolve.rs` et `parse.rs` : un mutant
  qui survit signale un trou dans les tests.

## CI

- **À chaque PR** (`.github/workflows/ci.yml`) : fmt, clippy, tests sur
  Ubuntu, macOS et Windows, tests du conteneur sur Ubuntu avec Docker,
  `cargo deny` et `cargo audit`.
- **Nightly** (`.github/workflows/nightly.yml`) : fuzz de 30 minutes par
  cible, mutation avec un score minimal de 80 %.
