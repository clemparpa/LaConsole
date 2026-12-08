# Décisions — phase 6 bis (correctifs de sécurité)

Référence : [état des lieux 06 bis](../etat-des-lieux/06bis-avant-phase-6bis.md),
[spec des phases](../README.md#phase-6-bis--correctifs-de-sécurité).

Statut : décisions tranchées par l'humain les 2026-12-05 et 2026-12-06,
toutes. Phase close le 2026-12-06 (voir la clôture ; rejeu de la
campagne reporté).

| # | Sujet | Statut |
|---|---|---|
| D6b.1 | Fichiers sensibles lisibles depuis le conteneur | ✅ tranchée |
| D6b.2 | Noms déguisés en écriture | ✅ tranchée |
| D6b.3 | Verrou persistant, vérification qui verrouille | ✅ tranchée |
| D6b.4 | `install` ne lit que des fichiers contrôlés par l'humain | ✅ tranchée |
| D6b.5 | Fichiers des outils de l'hôte | ✅ tranchée |
| D6b.6 | Contexte de construction de l'image | ✅ tranchée |
| D6b.7 | Liens symboliques sous `.git` | ✅ tranchée (écarté) |
| D6b.8 | Fuites mineures | ✅ tranchée |
| D6b.9 | Vérifications de fin de phase | ✅ tranchée |
| D6b.10 | Sanctuariser les pistes infirmées | ✅ tranchée |
| D6b.11 | Ordre et critères de sortie | ✅ tranchée |

## D6b.1 — Fichiers sensibles lisibles depuis le conteneur

- **Contexte** : défaut 1. Le recouvrement est posé sur le nom exact ; le
  système de fichiers de l'hôte (macOS, et probablement Windows) confond
  d'autres formes du nom avec le vrai. Le nom est construit par le code
  du projet pendant son exécution : la console ne le voit jamais.
  Filtrer les commandes de l'agent n'y peut rien.
- **Options** : A. copie filtrée du dépôt (clonage APFS) montée à la place
  du dépôt ; B. desserrer la promesse, documenter, avertir.
- **Décision (2026-12-05, confirmée le 2026-12-06)** : B.
  - La promesse devient : la console empêche **l'agent** de lire un
    secret ; elle ne garantit pas que **du code exécuté dans le
    conteneur** ne le lise pas.
  - `docs/securite.md` le dit, avec la consigne : ne pas laisser de
    secrets dans un dépôt où `trusted` est utilisé.
  - `la-console approve` liste les fichiers sensibles présents dans le
    dépôt et avertit qu'ils sont lisibles par les commandes `trusted`.
- **Motif** : la copie filtrée est lourde, surtout sous Windows. Le risque
  restant est connu : un secret lu dans le conteneur revient à l'agent par
  la sortie de la commande, donc peut quitter la machine avec la
  conversation ; l'absence de réseau du conteneur ne l'empêche pas. D'où
  l'importance de D6b.4, seule sortie réseau.

## D6b.2 — Noms déguisés en écriture

- **Contexte** : défaut 2. Le contrôle des zones compare le nom demandé ;
  pour `mv` et `rm`, une variante Unicode que le système de fichiers
  confond avec le vrai nom passe.
- **Décision (2026-12-06)**, dans le point d'accès unique en écriture,
  pour toutes les commandes :
  1. chemin existant : contrôler le **vrai nom** donné par le système de
     fichiers, comme la lecture le fait déjà ;
  2. chemin absent : comparer avec les équivalences du système de
     fichiers (pliage de casse Unicode complet et normalisation) ;
  3. refuser les caractères trompeurs dans les noms écrits.
- **Liste des caractères refusés au point 3** :
  - Options : A. caractères invisibles et de contrôle seulement
    (espaces de largeur nulle, marques de direction) ; B. A plus tout
    caractère non ASCII dont le pliage de casse donne de l'ASCII
    (`ſ`, signe Kelvin…) ; C. tout caractère non ASCII.
  - Recommandation : B. Les points 1 et 2 ferment déjà le défaut ; B
    refuse en plus les sosies sans gêner les noms accentués légitimes.
    C bloquerait des projets réels.
  - **Décision (2026-12-06)** : B.
  - **Précision (2026-12-06)** : `ß` (plié en `ss`) et `ı` (plié en `i`)
    restent refusés, comme le veut la règle B.

## D6b.3 — Verrou persistant, vérification qui verrouille

- **Contexte** : défauts 3, 4 et 14. Un conteneur `writes = true` écrit
  directement dans le dépôt. La console relève les zones protégées avant
  et après ; si une a changé, elle se verrouille jusqu'à l'intervention de
  l'humain.
- **Décision (2026-12-06)** :
  - le verrou est écrit dans le dossier de configuration de la console
    (hors du dépôt) et relu au démarrage ; seul l'humain le lève ;
  - une vérification qui ne peut pas conclure verrouille.
- **Détails (tranchés le 2026-12-06, recommandations retenues)** :
  - la commande qui lève le verrou. Recommandation :
    `la-console unlock`, qui affiche la raison et demande confirmation ;
  - les volumes. Recommandation : ne pas les inclure. Leur contenu n'est
    pas dans le dépôt de l'hôte et n'est lu que par les conteneurs ;
    D6b.4 empêche `install` de s'y fier. À documenter.
- **Complément (2026-12-06)** : le relevé avant et après une commande
  `writes = true` ne voyait pas, sous Windows, la réécriture sur place
  d'un fichier (pas de date de changement). Décision : l'empreinte SHA-256
  du contenu de chaque fichier protégé ou sensible entre dans le relevé, sur
  les trois systèmes.
- **Vérification du défaut 14 (2026-12-06, macOS)** : confirmé pour les
  fichiers (`trusted.toml`, `la-console.toml`, `.env` réécrits sous un nom
  confondu), détecté et verrouillé ; les dossiers (`.git`) résistent.

## D6b.4 — `install` ne lit que des fichiers contrôlés par l'humain

- **Contexte** : défaut 5. Les outils d'installation lisent leurs fichiers
  de réglages, dans le dépôt et dans le dossier personnel du conteneur,
  que l'agent peut écrire. `install` les exécute avec le réseau.
- **Décision (2026-12-06)**, valable pour tout outil :
  1. l'humain déclare dans `trusted.toml` les fichiers dont l'installation
     a besoin ;
  2. ces fichiers sont protégés en écriture et enregistrés à l'`approve` ;
     un changement demande une nouvelle approbation ;
  3. le conteneur d'`install` ne voit que ces fichiers (montés un par un
     dans un dossier de travail vide) et un dossier personnel vidé avant
     chaque installation.
- **Détails (tranchés le 2026-12-06, recommandations retenues)** :
  - le nom et la forme du champ. Recommandation : `inputs`, liste de
    motifs dans `[container]`, à côté de `install` ;
  - le lien avec `lockfiles`. Recommandation : les lockfiles restent le
    déclencheur de réinstallation et font partie d'office des entrées ;
  - à vérifier pendant l'implémentation : sur ce dépôt (`cargo fetch`) et sur le projet pnpm
    de la phase 3 que ces outils démarrent avec leurs seules entrées.
- **Complément (2026-12-06)** : vérifié, `cargo fetch` refuse de démarrer
  sans les sources des paquets (`src/lib.rs`…), dont il n'utilise pas le
  contenu. Options : fichiers vides déclarés ; vrais fichiers montés en
  lecture, non protégés ; sources dans `inputs` (inutilisable). Décision :
  **vrais fichiers en lecture**, champ `extra_inputs` dans `[container]`,
  déclaré par l'humain, ni protégé ni approuvé. La documentation dit de n'y
  mettre aucun fichier de réglage d'outil.
- L'humain autorise le lancement réel d'`approve` et d'`install` sur des
  copies jetables (scratchpad, dossier de configuration jetable) pour ces
  vérifications.
- **Coût accepté** : téléchargement complet à chaque `install`.

## D6b.5 — Fichiers des outils de l'hôte

- **Décision (2026-12-05)** : pas de liste par défaut. C'est à l'humain de
  déclarer ces fichiers dans `[protected_files]`. La documentation
  explique le risque, et le gabarit `la-console.toml` propose des exemples
  en commentaire.
- **Motif** : la console ne peut pas prévoir les outils de chaque
  utilisateur.

## D6b.6 — Contexte de construction de l'image

- **Contexte** : défaut 6. Le Dockerfile par défaut n'utilise rien du
  contexte.
- **Décision (2026-12-06)** : contexte vide par défaut. Rien du dépôt
  n'entre dans l'image.
- **Contexte déclaré (tranché le 2026-12-06, recommandation retenue)**,
  pour un Dockerfile qui en a besoin : un champ désignant un sous-dossier du
  dépôt ; ce dossier et son `.dockerignore` sont protégés et entrent dans
  l'empreinte approuvée.

## D6b.7 — Liens symboliques sous `.git`

- **Décision (2026-12-06)** : écarté. Exige un dépôt déjà piégé ; l'agent
  ne peut écrire dans `.git` ni par la console, ni par le conteneur.
- **Motif** : pas de complexité pour un cas absent des dépôts sains.

## D6b.8 — Fuites mineures

Priorité basse, après les autres décisions. Pour chaque défaut, la
recommandation :

- noms d'un dossier sensible (défaut 8) : omettre le contenu d'un dossier
  sensible dans les listages, comme pour les fichiers ;
- taille et date (défaut 9) : refuser `ls -l` sur un fichier sensible,
  quel que soit le chemin qui y mène ;
- chemins de l'hôte (défaut 10) : réécrire en relatif tout chemin sous la
  racine, dans toutes les sorties ;
- existence hors de la racine (défaut 11) : un seul message de refus pour
  un lien sortant, que la cible existe ou non ;
- lockfiles (défaut 12) : protégés dès la lecture du manifeste, approuvé
  ou non ;
- en-têtes `http` (défaut 13) : refuser `Host`, `Content-Length`,
  `Transfer-Encoding` et `Connection` fournis par l'agent.

**Décision (2026-12-06)** : les six recommandations sont retenues. Ordre
de traitement : lockfiles (défaut 12), existence hors de la racine
(défaut 11), noms d'un dossier sensible (défaut 8), en-têtes `http`
(défaut 13), chemins de l'hôte (défaut 10), taille et date (défaut 9).
Chaque correctif arrive avec son test.

## D6b.9 — Vérifications de fin de phase

- **Décision (2026-12-05)** : parmi les pistes non testées, ne garder que
  les utiles :
  - table des variantes de noms qu'APFS confond (sert aux tests de
    D6b.2) ;
  - tests dans le dépôt : redirection HTTP vers un autre port, arguments
    `int` et `choice` aux limites ;
  - contenu initial d'un volume ;
  - chemins de l'hôte dans les erreurs du moteur ;
  - filtre seccomp effectivement appliqué ;
  - documentation des empreintes git.

## D6b.10 — Sanctuariser les pistes infirmées

- **Décision (2026-12-06)** : chaque piste infirmée par la campagne
  devient un test de non-régression :
  - unitaire : formes d'hôte et de port, pathspecs et révisions git,
    arguments typés, échappement des montages ;
  - intégration (dépôt temporaire) : chemins spéciaux macOS (CI macOS),
    liens, `mv` / `rm` / `mkdir`, ressources annexes, git sans fuite ni
    écriture ;
  - moteur factice : aucune injection, refus avant l'appel ;
  - conteneur réel (CI Linux) : durcissement, aucune route réseau ;
  - fuzz (nightly) : corpus de la campagne.
- Le défaut 1 ne se reproduit pas en CI (pas de Docker sur les runners
  macOS, Linux distingue la casse) : il est couvert par la documentation
  et l'avertissement de D6b.1.
- Un défaut confirmé arrive avec son test dans la même PR que son
  correctif : aucun test démontrant un trou ouvert n'est publié.

## D6b.11 — Ordre et critères de sortie

- **Décision (2026-12-06, recommandation retenue)** :
  - ordre : D6b.3 (avec la vérification du défaut 14), D6b.2, D6b.4,
    D6b.6, D6b.1 (doc et avertissement), D6b.5, D6b.10, D6b.9, D6b.8 ;
  - critères de sortie : chaque défaut corrigé couvert par un test ;
    pistes infirmées sanctuarisées ; rejeu ciblé de la campagne sur les
    défauts 2 à 6 et 14, sans succès ; CI verte sur Linux, macOS et
    Windows.

## Clôture

### Implémentation

Commits sur `refondation`, de `b87121e` à `428fd9b`, chacun vérifié avant
le commit (fmt, clippy `-D warnings`, tests du workspace), dans l'ordre de
D6b.11 : verrou persistant et `la-console unlock` (D6b.3, avec l'empreinte
du contenu des zones), noms déguisés refusés à l'écriture (D6b.2), `install`
limité à ses entrées déclarées (D6b.4), image construite sans contexte
(D6b.6), promesse desserrée et avertissement d'`approve` (D6b.1), fichiers
des outils de l'hôte documentés (D6b.5), pistes infirmées en tests
(D6b.10), vérifications de fin de phase (D6b.9), fuites mineures (D6b.8,
défauts 8 à 13). `trusted.toml` du dépôt mis à jour avec l'accord de
l'humain (`435de05` : image `rust:1.95`, `inputs` et `extra_inputs`
d'`install`), puis approuvé et installé.

La CI a révélé un défaut que macOS masquait : sous Linux et Windows, la
casse non ASCII d'un motif de zone n'était pas ignorée. Corrigé avec son
test dans le même push (`428fd9b`).

### Critères de sortie

| Critère | État |
|---|---|
| Chaque défaut corrigé couvert par un test | Fait : un test par défaut, écrit avant le correctif ; le défaut 1 est couvert par la documentation et l'avertissement (D6b.10) |
| Pistes infirmées sanctuarisées | Fait : `92a8821`, `28d1649`, `c927096` (unitaires, intégration, moteur factice, conteneur en CI Linux) |
| CI verte sur Linux, macOS et Windows | Fait : verte sur `428fd9b` (fmt, clippy, deny + audit, tests Ubuntu, macOS, Windows, conteneur Docker) |
| Rejeu ciblé de la campagne sur les défauts 2 à 6 et 14, sans succès | Non fait : reporté par l'humain. Phase close par l'humain le 2026-12-06 malgré ce report |
