# AGENTS.md — instructions pour les agents travaillant sur ce dépôt

## Début de session

Avant tout travail, lire la documentation du projet :

- `docs/` — vue d'ensemble succincte du projet ;
- `spec/` — spécification complète et autonome (protocole, architecture, commandes, sécurité, tests, structure) ;
- `ROADMAP.md` — feuille de route (une PR indépendante et testable par étape).

## Mode de fonctionnement par phases

Le travail suit les phases de [docs/phases/README.md](docs/phases/README.md) :

1. **Avant chaque phase**, un état des lieux complet (ce qui marche, ce qui ne marche pas) dans `docs/phases/etat-des-lieux/`.
2. **Avant toute implémentation**, toutes les questions de design et métier de la phase sont tranchées par l'humain dans `docs/phases/decisions/phase-N.md`. Ne jamais trancher seul : proposer des options et une recommandation, puis attendre la décision.
3. Une question nouvelle en cours de route : arrêter la partie concernée et la faire trancher.

## Avant chaque PR

Mettre à jour la documentation (`docs/`, `spec/`, `ROADMAP.md`) pour qu'elle reflète les changements de la PR.
