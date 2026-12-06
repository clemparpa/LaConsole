# Phases de reconstruction — spec méta

> Statut : **adopté le 2 décembre 2026**. Ce document remplace l'ancienne
> feuille de route (`ROADMAP.md`) et le plan `nono` / WSL2 de l'ancienne
> spécification (`spec/`), supprimées par la décision D5.8.

## Objectif

Une console sûre, pilotée par un agent en **mode automatique** (aucun accord
humain commande par commande), qui sait :

1. explorer un repo sans jamais en sortir ni lire un secret ;
2. lancer les commandes du projet autorisées par l'humain (`npm test`…) dans
   un environnement confiné ;
3. modifier le code du repo sans toucher aux zones protégées ;

sur **Windows et macOS**.

## Principe : repartir d'une base réduite

On repart volontairement **plus bas** que l'existant. Le code actuel (parser,
`resolve()`, sinks, commandes) est réutilisé, mais chaque capacité n'est
réactivée qu'à la phase où elle est sûre et testée. Chaque phase livre une
capacité **utilisable**, démontrée par une démo reproductible.

## Mode de fonctionnement

Chaque phase suit le même cycle, sans exception :

```text
1. État des lieux     →  2. Arbitrage des décisions  →  3. Implémentation  →  4. Démo et clôture
   (ce qui marche,         (toutes les questions de       (petites PR,          (critères de sortie
    ce qui ne marche pas)   design et métier tranchées)    CI verte)             vérifiés)
```

### 1. État des lieux avant chaque phase

- Rédigé **avant** de commencer la phase, à partir du code de `main` (commit
  cité), pas de mémoire.
- Fichier : `docs/phases/etat-des-lieux/NN-<titre>.md`, où `NN` est le numéro
  de la phase qui va démarrer (`01-depart.md` avant la phase 1,
  `02-avant-phase-2.md`, …, `09-final.md` après la phase 8).
- Contenu obligatoire :
  - commit de référence et date ;
  - **ce qui marche**, vérifié (test, commande lancée) et non supposé ;
  - **ce qui ne marche pas**, avec le niveau de gravité ;
  - **ce qui a changé** depuis l'état des lieux précédent ;
  - l'état de la CI (PR et nightly) ;
  - les écarts entre la doc et le code ;
  - ce que cela implique pour la phase qui démarre.
- Distinguer ce qui est **vérifié** (lancé, testé) de ce qui est **lu** dans le
  code.
- **Dépôt public** : décrire les défauts de sécurité par leur effet (« `grep`
  récursif lit les fichiers sensibles »), jamais par une recette
  d'exploitation. Les preuves détaillées restent hors du dépôt.

### 2. Arbitrage des décisions avant chaque implémentation

- Aucune implémentation ne commence tant que les décisions de design et
  métier de la phase ne sont pas **tranchées par l'humain**.
- Fichier : `docs/phases/decisions/phase-N.md`.
- Pour chaque question : le contexte, les options, une recommandation, puis
  la **décision**, sa date et son motif.
- Une question découverte en cours d'implémentation fait **stopper** la partie
  concernée : elle est ajoutée au fichier, tranchée, puis le travail reprend.
- Une décision déjà prise peut être rouverte, mais explicitement, avec une
  nouvelle entrée datée.

### 3. Implémentation

- Une PR par sujet, petite, testable, CI verte (gate : `cargo fmt --check`,
  `clippy -D warnings`, `cargo test`).
- Tout défaut connu de la phase devient d'abord un **test qui échoue**, puis
  il est corrigé.
- Docs (`docs/`) mises à jour dans la PR qui change le comportement.

### 4. Démo et clôture

- La phase est close quand **tous ses critères de sortie** sont vérifiés, y
  compris la démo sur Windows et sur macOS.
- La clôture déclenche l'état des lieux de la phase suivante.

## Les phases

| Phase | Capacité livrée | En une phrase |
|---|---|---|
| 1 | Lire | L'agent explore un repo sans en sortir ni lire un secret |
| 2 | Tester | L'agent lance les tests du projet dans un conteneur |
| 3 | Toutes les commandes du projet | Le repo déclare ses commandes, l'agent les utilise seul |
| 4 | Modifier | L'agent corrige le code sans toucher aux zones protégées |
| 5 | Confort | L'agent travaille aussi naturellement qu'avec un shell |
| 6 | Git en lecture | L'agent lit l'état et l'historique git sans rien déclarer |
| 6 bis | Correctifs de sécurité | Les évasions trouvées par la campagne macOS sont fermées et testées |
| 6 ter | Livrer avec pi | On installe pi avec la console en quelques commandes ; l'agent n'accède au dépôt que par la console |
| 7 | Outils du harness | L'agent lit et modifie par les outils Read et Edit de son harness |
| 8 | Sondes | L'agent exécute du code jetable pour inspecter le projet, dans un bac à sable |

### Phase 1 — Lire

**Livré** : une console en lecture seule, sur Windows et macOS. L'agent liste,
lit et cherche dans le repo. Il ne sort jamais du `root` et ne lit jamais un
fichier sensible, même en recherche récursive.

**Périmètre**

- Actif : `ls`, `cat`, `head`, `tail`, `grep`, `wc` et les filtres de flux en
  lecture (`sort`, `uniq`, `cut`, `tr`, `json`), le pipe simple, `help`.
- Désactivé : `trusted`, toute écriture (`sed -i`, `sub`, `tee`, `echo >`,
  redirections de sortie), `http`.
- Solidifié : accès aux fichiers par un point unique, liste de fichiers
  sensibles par défaut, ouverture sans course sur les liens symboliques,
  masquage des secrets dans tous les messages, noms réservés Windows.

**Décisions à trancher** (`decisions/phase-1.md`)

- Contenu de la liste par défaut des fichiers sensibles, et règles de
  correspondance (casse, motifs).
- Comportement sur un fichier sensible : refus explicite ou fichier ignoré en
  recherche récursive.
- Désactivation des commandes retirées : suppression, option de compilation
  ou réglage à l'exécution.
- Liens multiples (`node_modules` sous pnpm) : acceptés si la cible est dans
  le `root`, ou refusés.
- Fichiers trop gros dans un `grep` récursif : ignorés avec un avertissement,
  ou échec.
- Moyen technique contre la course : `cap-std` ou ouverture relative maison.
- Rôle du masquage des secrets : filet de sécurité conservé ou retiré.

**Critères de sortie**

- Démo : sur un repo contenant `.env`, clés et liens piégés, aucune tentative
  de lecture hors du `root` ou d'un fichier sensible n'aboutit.
- Tous les défauts de lecture de l'état des lieux 01 sont couverts par des
  tests de non-régression.
- CI verte sur Linux, macOS et Windows ; nightly vert.

### Phase 2 — Tester

**Livré** : l'agent lance **la** commande de test du projet, déclarée dans
`trusted.toml`. Elle s'exécute dans un conteneur sans réseau qui ne voit que
le repo. La sortie complète remonte (stdout et stderr), y compris quand les
tests échouent.

**Périmètre**

- Manifeste v2 minimal : une commande, sans shell (`program` + `args`).
- Backend conteneur : montage du repo, `node_modules` en volume séparé,
  `trusted.toml` et `.git/` en lecture seule, fichiers sensibles masqués,
  durcissement, réseau coupé, limites mémoire et processus.
- Installation des dépendances dans le conteneur, déclenchée selon la décision
  prise.
- Approbation du manifeste par l'humain.
- Lecture parallèle de stdout et stderr, arrêt garanti de tous les processus.

**Décisions à trancher** (`decisions/phase-2.md`)

- Approbation du manifeste : version commitée (`HEAD:trusted.toml`),
  approbation stockée hors du repo, ou les deux.
- Format du manifeste v2 (champs de la phase 2 seulement).
- macOS : conteneur aussi (un seul backend) ou Seatbelt.
- Docker, Podman, ou les deux ; comportement si aucun n'est installé.
- Image par défaut (version de Node, navigateur pour les tests).
- Qui déclenche l'installation des dépendances en phase 2 (humain ou
  automatique) et avec quel réseau.
- Cycle de vie du conteneur : un par commande ou un par session.
- Liste exacte des chemins montés en lecture seule et masqués.
- Forme de la réponse : stdout et stderr séparés ou fusionnés, troncature,
  code de sortie.

**Critères de sortie**

- Démo (dogfooding) : sur ce dépôt, `trusted test` lance `cargo test` dans le
  conteneur, en succès puis en échec, sur macOS (démo Windows reportée,
  décision D2.14) ; tests réels du conteneur en CI sur Linux. Aucun traitement
  propre à une chaîne d'outils : ce qui marche pour `cargo` doit marcher
  pour `npm`, `pytest`, etc.
- Démo : un script de test piégé (`build.rs`, test Rust, ou `package.json`)
  ne lit rien hors du repo, n'écrit ni dans `.git/` ni dans la config de la
  console, et ne joint pas le réseau.
- Sans moteur de conteneur, `trusted` est refusé avec un message clair.

### Phase 3 — Toutes les commandes du projet

**Livré** : un repo déclare plusieurs commandes (`build`, `lint`, `test` sur un
fichier précis…). L'agent les utilise sans intervention humaine, y compris
après un changement de dépendances.

**Périmètre**

- Plusieurs commandes par manifeste, arguments typés (chemin, choix dans une
  liste, nombre…).
- Réinstallation automatique des dépendances quand le lockfile change.
- Réseau `loopback` sur des ports déclarés.
- `trusted` en tête de pipe (`trusted test | grep …`), y compris en échec.

**Décisions à trancher** (`decisions/phase-3.md`)

- Types d'arguments proposés et règles de validation.
- Réseau pendant l'installation des dépendances et risque accepté.
- Où tourne une API locale appelée par les tests.
- Valeurs par défaut des limites (mémoire, processus, durée).
- Sémantique du pipe quand la commande échoue.
- Image par repo : champ `image`, Dockerfile du repo protégé, ou image unique.

**Critères de sortie**

- Démo : sur ce dépôt (`cargo build`, `cargo clippy`, `cargo test`) et sur
  un projet d'une autre chaîne d'outils, l'agent enchaîne construire,
  linter, tester sans intervention. Projet de l'autre chaîne : Node avec
  pnpm (décision D3.9).
- Démo : un changement de lockfile (déclaré dans le manifeste) fait refuser
  `trusted` avec un message qui demande `la-console install` à l'humain ;
  après l'installation, les tests passent (décisions D3.4 et D3.4 bis).

### Phase 4 — Modifier

**Livré** : l'agent crée, modifie, déplace et supprime des fichiers du repo,
de façon atomique, sans jamais toucher aux zones protégées.

**Périmètre**

- Opérations d'écriture réactivées ou nouvelles (`write`, `sed -i`, `mkdir`,
  `mv`, `rm`, redirections).
- Écriture atomique (fichier temporaire puis renommage) : un échec ne vide
  jamais un fichier.
- Liste de zones protégées en écriture, appliquée par la console et par le
  conteneur.
- Quota d'écriture par requête.

**Décisions à trancher** (`decisions/phase-4.md`)

- Forme de l'écriture : opération JSON dédiée, commandes de style shell, ou
  les deux.
- `rm` en mode automatique : suppression réelle, corbeille, ou interdite.
- Liste par défaut des zones protégées en écriture.
- Sort de `sub` (doublon de `sed -i`).
- Valeur du quota d'écriture.

**Critères de sortie**

- Démo : l'agent corrige un test rouge de bout en bout (lire, modifier,
  relancer) sur Windows et macOS.
- Aucune écriture sur une zone protégée n'aboutit, par aucune commande.

### Phase 5 — Confort

**Livré** : l'agent travaille aussi naturellement qu'avec un shell : quotes
correctes, enchaînements, recherche de fichiers, appels à une API locale.

**Périmètre**

- Un seul lexeur, quotes conformes au shell, `;` avec sorties cumulées.
- `find`, et éventuellement `git` en lecture seule.
- `http` réactivé : boucle locale, ports déclarés, proxy ignoré.
- Ménage : dépendances, champs morts, docs, licence.

**Décisions à trancher** (`decisions/phase-5.md`)

- Sémantique exacte des quotes et des variables.
- Client HTTP (`ureq` ou `reqwest`) et ports autorisés.
- Périmètre de `git` en lecture seule.
- Backend Seatbelt pour macOS sans Docker : oui ou non.

**Critères de sortie**

- Démo : une session agent complète sur un vrai projet sans commande refusée
  à tort.
- Docs à jour.

### Phase 6 — Git en lecture

Ajoutée le 2026-12-05 (décisions de cadrage D6.1 et D6.2).

**Livré** : une commande `git` intégrée à la console, en lecture seule,
sans déclaration dans `trusted.toml` ni moteur de conteneurs : `status`,
`log`, `diff`, `show`, `blame`, `grep`, `ls-files`, `ls-tree`, `branch`,
`tag`, `rev-parse`, `rev-list --count`, `merge-base`, `describe`,
`shortlog -s` (D6.7).

**Décisions** (`decisions/phase-6.md`) : D6.1 à D6.26, toutes tranchées.

**Statut** : close le 2026-12-05 (démo sur macOS, démo Windows reportée ;
voir la clôture dans `decisions/phase-6.md`).

**Critères de sortie** (D6.18) : tests sur dépôts de test (fichier
sensible dans l'historique, `.git` qui pointe dehors, configuration
piégée, renommage d'un fichier sensible, worktrees liés) ; CI verte sur
Linux, macOS et Windows ; démo : une session agent rédige l'état des
lieux 07 avec `git` intégré, sans `trusted`.

### Phase 6 bis — Correctifs de sécurité

Ajoutée le 2026-12-05, après une campagne de tests d'évasion sur macOS
(commit `25580e3`, bancs jetables). Les preuves détaillées restent hors du
dépôt ; les défauts sont décrits ici par leur effet.

**Livré** : chaque défaut confirmé ou plausible de la campagne est fermé,
d'abord écrit comme un test qui échoue, puis corrigé.

**Périmètre**, par ordre de priorité :

1. **Recouvrement des fichiers sensibles dans le conteneur** : une
   variante de casse ou Unicode du nom d'un fichier sensible lit le vrai
   fichier depuis le conteneur. Orientation du 2026-12-05 : la promesse
   est desserrée plutôt que corrigée. Le conteneur ne garantit pas que du
   code hostile ne lise pas un secret du dépôt ; c'est documenté, et
   l'humain est averti des fichiers sensibles présents.
2. **Zones protégées en écriture** (critique) : le déplacement et la
   suppression acceptent une variante Unicode du nom d'une zone protégée
   ou d'un fichier sensible.
3. **Verrou et vérification après un conteneur en écriture** (haute) : le
   verrou est perdu au redémarrage de la console ; la vérification
   après-coup peut échouer sans verrouiller, et ne couvre pas les volumes.
4. **Installation avec réseau** (haute) : `install` relit une
   configuration écrite par l'agent, dans le dépôt ou dans un volume
   persistant.
5. **Fichiers repris par les outils de l'hôte** : réglages d'agent,
   d'éditeur, hooks git, CI… sont modifiables par l'agent. Pas de liste
   par défaut : c'est à l'humain de les déclarer dans `[protected_files]`
   (orientation donnée le 2026-12-05) ; la documentation le signale.
6. **Contexte de construction de l'image** (haute, non testé) : l'agent
   peut modifier ce qui entre dans l'image lors d'un `approve` (tout le
   dépôt sert de contexte, filtré par un `.dockerignore` non protégé).
7. **Fuites mineures** (moyenne à basse) : noms des fichiers d'un dossier
   sensible, métadonnées d'un fichier sensible, chemins absolus de l'hôte
   dans les réponses, existence de chemins hors racine, lockfiles non
   protégés avant approbation, en-têtes HTTP transmis tels quels.

**En fin de phase**, vérifications complémentaires retenues parmi les
pistes non testées :

- table des variantes de noms qu'APFS confond (casse, `ß`, signe Kelvin,
  NFC/NFD), qui sert aussi aux tests des points 1 et 2 ;
- tests dans le dépôt : redirection HTTP vers un autre port, arguments
  typés `int` et `choice` aux limites ;
- contenu initial d'un volume déclaré (fichier de l'hôte recopié ou non) ;
- erreurs du moteur de conteneurs : aucun chemin de l'hôte dans les
  messages ;
- filtre seccomp effectivement appliqué au conteneur ;
- documentation des empreintes git (inhérent à git).

**Sanctuariser les pistes infirmées** : chaque piste que la campagne a
infirmée devient un test de non-régression (unitaire, intégration, ou
conteneur en CI Linux), pour qu'un changement futur ne la rouvre pas.

Hors périmètre : campagne Windows, prévue après les correctifs.

**Statut** : close le 2026-12-06 (CI verte sur Linux, macOS et Windows ;
rejeu ciblé de la campagne reporté ; voir la clôture dans
`decisions/phase-6bis.md`).

**Décisions à trancher** (`decisions/phase-6bis.md`) : moyen de correction
pour chaque point, liste du point 5.

Écarté le 2026-12-05 : liens symboliques placés sous `.git` (exige un
dépôt déjà piégé, l'agent ne peut pas écrire dans `.git`).

**Critères de sortie** : tous les défauts confirmés couverts par un test de
non-régression ; rejeu ciblé de la campagne sur les pistes confirmées, sans
succès ; CI verte sur Linux, macOS et Windows.

### Phase 6 ter — Livrer avec pi

Ajoutée le 2026-12-07, avant la phase 7 : un vrai harness branché sert de
banc de test pour décider des outils Read et Edit sur des faits.

**Livré** : un paquet npm `la-console` (extension pi) et des binaires
publiés en release (macOS, Windows). `pi install npm:la-console`, puis
l'agent de pi n'a accès au dépôt que par la console.

**Décisions** (`decisions/phase-6ter.md`) : D6t.1 à D6t.9 tranchées,
D6t.10 à trancher.

**Critères de sortie** (D6t.5) : installation sur une machine vierge,
macOS et Windows, puis une session pi qui corrige un test rouge sans
accès hors de la console ; journal relu ; CI verte.

### Phase 7 — Outils du harness

Ajoutée le 2026-12-04 (décision D5.11, qui reprend D4.2) ; décalée après
la phase git le 2026-12-05 (D6.2).

**Livré** : l'agent lit et modifie le repo par les outils Read et Edit de
son harness, avec les mêmes garanties que la console (confinement, fichiers
sensibles, zones protégées).

**Décisions à trancher** (`decisions/phase-7.md`) : outil par outil, à
partir des questions de l'état des lieux 06, reprises dans l'état des
lieux 07.

**Critères de sortie** : à fixer avec les décisions.

### Phase 8 — Sondes

Ajoutée le 2026-12-05 (D6.3).

**Livré** : l'agent exécute du code qu'il écrit lui-même (sondes,
inspection du code en profondeur) dans un bac à sable, sans approbation
du code par l'humain : la garantie vient de l'isolation seule.

**Décisions à trancher** (`decisions/phase-8.md`) : à détailler le moment
venu ; base retenue en D6.3.

**Critères de sortie** : à fixer avec les décisions ; état des lieux final
rédigé (`09-final.md`).

## Arborescence

```text
docs/phases/
├── README.md                    ← ce document
├── etat-des-lieux/
│   ├── 01-depart.md
│   ├── 02-avant-phase-2.md
│   ├── …
│   └── 09-final.md
└── decisions/
    ├── phase-1.md
    ├── …
    └── phase-8.md
```

## Gabarits

### État des lieux

```markdown
# État des lieux NN — <titre>

Date : AAAA-MM-JJ. Commit de référence : `<sha>`.

## Résumé
## Ce qui marche (vérifié)
## Ce qui ne marche pas
| Sujet | Gravité | Vérifié ou lu |
## Changements depuis l'état des lieux précédent
## CI
## Écarts entre doc et code
## Conséquences pour la phase N
```

### Décisions

```markdown
# Décisions — phase N

## DN.1 — <question>
- Contexte :
- Options :
- Recommandation :
- **Décision** : <tranchée le AAAA-MM-JJ par …> / en attente
- Motif :
```
