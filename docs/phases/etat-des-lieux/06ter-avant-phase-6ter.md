# État des lieux 06 ter — avant la phase 6 ter (livrer avec pi)

Date : 2026-12-07. Commit de référence : `063ecc0` (clôture de la phase
6 bis), branche `refondation`. PR brouillon #48, non fusionnée dans `main`.

Légende : **vérifié** = constaté en lançant une commande le 2026-12-07 ;
**lu** = constaté dans le code ou la documentation, non exécuté.

## But

Qu'une personne installe pi avec la console en quelques commandes, et que
l'agent de pi n'accède au dépôt **que par la console**, sans réglage à
penser.

## Côté LaConsole

- **Aucune release** (vérifié) : `.github/workflows/` ne contient que
  `ci.yml` et `nightly.yml`. Le binaire s'obtient seulement en compilant
  le dépôt.
- **Protocole** (lu, `docs/README.md`) : `la-console --root <dépôt>`, une
  requête JSON par ligne sur stdin, une réponse JSON par ligne. La console
  est sans état entre deux requêtes. Elle tourne sur macOS, Linux et
  Windows natif ; `trusted` exige un moteur de conteneurs.
- **Prérequis par dépôt** (lu) : `la-console.toml`, écrit par
  `la-console init` ; la console ne démarre pas sans lui.
- **Nom npm** (vérifié) : `la-console` et `laconsole` sont libres sur le
  registre npm. npm refuse les majuscules dans un nouveau nom.

## Côté pi (version 1.1.0 installée, vérifié)

- **Paquets** (lu, `docs/packages.md` et un paquet installé) : un paquet
  npm qui déclare ses extensions dans le champ `"pi"` de son
  `package.json`, installé par `pi install npm:<nom>`.
- **Outils** (lu, `docs/extensions.md`) : une extension déclare ses outils
  (`registerTool`) et choisit l'ensemble actif déclaré au modèle
  (`setActiveTools`). Un gestionnaire `tool_call` peut bloquer tout appel
  d'outil, y compris les appels imbriqués (scripts `codemode`) ; s'il
  échoue, l'appel est bloqué par défaut.
- **Options en ligne de commande** (vérifié, `pi --help`) :
  `--no-builtin-tools`, `--no-mcp`, `--no-extensions`, `--tools`.
- **Confiance projet** (lu, `docs/security.md`) : un dossier `.pi/` du
  projet (extensions, réglages, serveurs MCP) est chargé si l'humain fait
  confiance au projet. Une extension peut prendre cette décision
  (événement `project_trust`).
- **Hors de toute garantie** (lu) : pi et ses extensions tournent avec les
  droits de l'utilisateur ; `AGENTS.md` et `CLAUDE.md` sont lus quelle que
  soit la confiance.

## Risques propres à l'intégration

1. **Outil natif resté actif** : si read, bash, edit, write ou un outil
   MCP reste disponible, l'agent contourne la console. L'enfermement doit
   venir de l'extension, pas d'une option que l'humain doit penser à
   taper.
2. **Dossier `.pi/` écrit par l'agent** : l'agent peut créer
   `.pi/extensions/…` dans le dépôt par la console ; à la session
   suivante, pi le chargerait si le projet est de confiance, avec les
   droits de l'utilisateur.
3. **Binaire téléchargé** : l'extension récupère un exécutable ; une
   empreinte vérifiée et une version fixée sont indispensables.
4. **Autres extensions installées** : elles tournent dans le même
   processus que pi, hors de la garantie de la console.
5. **Instructions du dépôt** : `AGENTS.md` modifiable par l'agent influence
   les sessions suivantes (injection de consignes, pas d'accès disque).

## Questions à trancher

Voir [decisions/phase-6ter.md](../decisions/phase-6ter.md).
