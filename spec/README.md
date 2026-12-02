# Spécification de la-console

> **État** : le projet se reconstruit par phases
> ([docs/phases/README.md](../docs/phases/README.md)). La phase 1 livre une
> console en lecture seule ; `trusted`, l'écriture et `http` décrits ici sont
> indisponibles jusqu'aux phases 2 à 4. `nono` et WSL2 sont abandonnés au
> profit d'un conteneur pour `trusted` (phase 2). L'état réel est décrit dans
> [docs/README.md](../docs/README.md) et dans les états des lieux.

**la-console** est une fausse console : un programme volontairement très limité
et très sûr, destiné à être piloté par un agent (IA) sans risque de sortie de
son périmètre. L'agent envoie des commandes en texte, la console répond en JSON.

Ce dossier est la spécification complète et autonome du projet : il peut être
copié tel quel dans le dépôt public du projet.

## Objectifs

1. **Périmètre absolu** : tout accès fichier est confiné sous un `root` donné.
   Aucune commande ne doit pouvoir lire/écrire hors de ce root, par quelque moyen
   que ce soit (`..`, symlinks, chemins absolus, encodages, etc.).
2. **Opérations limitées** : seules quelques commandes whitelistées sont
   disponibles, plus des commandes « trusted » définies et validées par un humain.
3. **Fail-closed** : au doute, refuser. Aucun « chemin rapide ».

## Principes directeurs

- La console n'est pas « une boucle qui exécute des commandes » : c'est un
  **pipeline de validation composable** appliqué à trois niveaux (entrée,
  chemins, sortie).
- Toute donnée qui entre, touche au disque, ou sort passe par une validation
  explicite.
- Aucun `unsafe` en v1.
- Pas de dépendance réseau dans la console.
- Une seule fonction de résolution de chemins, testée agressivement.

## Sommaire

| Document | Contenu |
|---|---|
| [protocol.md](protocol.md) | Interface externe : CLI, protocole ligne par ligne stdin/stdout, format JSON des réponses |
| [architecture.md](architecture.md) | Pipeline de validation à 3 niveaux, interface d'écriture unique (Sink) |
| [commands.md](commands.md) | Whitelist des commandes, commandes trusted, règles de parsing |
| [plugins.md](plugins.md) | Brouillon v2 : intégration agent (pi, etc.) — commandes autorisées épinglées (manifeste TOML `trusted.toml` prévu), composabilité, confinement par backend OS natif |
| [platforms.md](platforms.md) | Brouillon v2 : plan multi-plateforme — backend unique crate `nono` (seatbelt macOS / WSL2 Windows / landlock Linux), retrait des `ulimit`, inventaire du code spécifique Linux |
| [sandbox-backend.md](sandbox-backend.md) | Plan d'implémentation du backend de confinement OS par spawn — crate `nono` via `src/sandbox_backend.rs` + helper `__sandbox_helper` ; scope v2 (FS/exec + réseau `none`/`loopback`), report v3 (`proxy`, `mem_bytes`, `max_write_bytes`, `cpus`) |
| [platform.md](platform.md) | Phase 1 multi-plateforme : couche d'abstraction OS `platform.rs` (inventaire par OS, API, mapping du code existant, stratégie de tests, CI Windows) — primitives seules, fail-closed sur Windows natif, sans backend seatbelt/WSL2/landlock |
| [whitelist-expansion.md](whitelist-expansion.md) | Élargir la whitelist pour l'ergonomie agent : filtres de flux `head`/`tail`/`sort`/`uniq`/`wc`/`cut`/`tr`, flags `grep` `-v`/`-i`/`-c`…, `sed` sur flux, `json` et `tee` ✅ implémentés |
| [security.md](security.md) | Modèle de menaces, confinement (`resolve()`), fichiers sensibles, masquage des secrets, vecteurs d'évasion |
| [testing.md](testing.md) | Stratégie de test et outillage : fmt, clippy, tests unitaires, proptest, e2e, fuzzing, mutation testing, CI |
| [structure.md](structure.md) | Structure du dépôt et dépendances figées |
