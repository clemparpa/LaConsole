# AGENTS.md — instructions pour les agents travaillant sur ce dépôt

## Début de session

Avant tout travail, lire la documentation, qui fait foi (décision D5.8) :

- [docs/README.md](docs/README.md) — ce que fait la console, ses commandes,
  ses règles de lecture, d'écriture et de `trusted` ;
- [docs/securite.md](docs/securite.md) — modèle de menaces, confinement,
  limites connues ;
- [docs/tests.md](docs/tests.md) — vérifications locales, niveaux de test, CI ;
- [docs/phases/README.md](docs/phases/README.md) — plan par phases, états des
  lieux et décisions.

## Mode de fonctionnement par phases

1. **Avant chaque phase**, un état des lieux complet (ce qui marche, ce qui ne
   marche pas) dans `docs/phases/etat-des-lieux/`.
2. **Avant toute implémentation**, toutes les questions de design et métier
   de la phase sont tranchées par l'humain dans
   `docs/phases/decisions/phase-N.md`. Ne jamais trancher seul : proposer des
   options et une recommandation, puis attendre la décision.
3. Une question nouvelle en cours de route : arrêter la partie concernée et
   la faire trancher.

## Règles du dépôt

- Dépôt public : un défaut se décrit par son effet, sans recette
  d'exploitation.
- La console ne détient jamais de secret ; les faux jetons des tests sont
  construits à l'exécution.
- `trusted.toml` ne change qu'avec l'approbation de l'humain
  (`la-console approve`).
- Avant chaque commit : `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`.
- La documentation (`docs/`) est mise à jour dans le commit qui change le
  comportement.
