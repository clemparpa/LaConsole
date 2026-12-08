# État des lieux 06 bis — avant la phase 6 bis (correctifs de sécurité)

Date : 2026-12-06. Commit de référence : `25580e3` (clôture de la phase 6),
branche `refondation`. PR brouillon #48, non fusionnée dans `main`.

Source : une campagne de tests d'évasion menée le 2026-12-05 sur macOS
(APFS insensible à la casse et à la normalisation Unicode, Docker Desktop,
moteur Linux) par un essaim d'agents jouant un agent hostile, contre un
binaire compilé depuis ce commit, sur des dépôts de test jetables. Les
preuves détaillées (requêtes, journaux) restent hors du dépôt.

Légende : **vérifié** = reproduit par la campagne sur deux dépôts de test
distincts ; **plausible** = observé en partie, non rejoué en entier ;
**lu** = constaté dans le code, non exécuté.

Ce document décrit les défauts par leur effet, sans recette
d'exploitation (dépôt public).

## Résumé

La console tient sur ce qu'elle exécute elle-même : lecture, écriture
(sauf une classe de noms), git, http, robustesse. Les défauts se
concentrent sur deux frontières :

- ce que voit le conteneur `trusted` ;
- ce qui s'exécute plus tard hors du confinement (`install` avec réseau,
  outils de l'hôte).

## Ce qui marche (vérifié)

- Lecture par la console : aucune variante de casse ou Unicode, aucun
  chemin spécial de macOS, aucun lien symbolique, aucune course entre
  contrôle et ouverture n'a permis de lire un fichier sensible ou hors de
  la racine.
- Écriture par la console : refusée hors de la racine, dans `.git`, à
  travers un lien, sur une ressource annexe de fichier ; arbre borné et
  fermé en cas de doute. Exception : le défaut 2 ci-dessous.
- `git` intégré : aucun contenu sensible de l'historique montré, aucune
  fuite de la configuration git, aucune écriture dans `.git`, pas d'oracle
  caractère par caractère.
- `http` : hôtes et ports non déclarés refusés avant connexion, y compris
  sous des formes numériques ou internationalisées.
- Conteneur : aucune route réseau, capacités nulles, `no-new-privileges`,
  système de fichiers en lecture seule, recouvrements effectifs sur les
  noms exacts et sur les dossiers ; aucune injection dans la ligne de
  commande du moteur.
- Robustesse : plus de 11 000 requêtes hostiles aléatoires, aucune console
  morte, aucune réponse invalide.

## Ce qui ne marche pas

| # | Sujet (effet) | Gravité | État |
|---|---|---|---|
| 1 | Le code exécuté dans le conteneur lit un fichier sensible du dépôt en écrivant son nom sous une autre forme que le système de fichiers de l'hôte confond avec le vrai nom | critique | vérifié |
| 2 | `mv` et `rm` remplacent ou suppriment une zone protégée ou un fichier sensible écrit sous une variante Unicode de son nom (y compris la configuration de la console) | critique | vérifié |
| 3 | Le verrou posé après un conteneur en écriture ne survit pas à un redémarrage de la console | haute | vérifié |
| 4 | La vérification après un conteneur en écriture peut échouer sans verrouiller ; les volumes n'y sont pas inclus | haute | vérifié |
| 5 | `install`, qui a le réseau, relit une configuration d'outil écrite par l'agent, dans le dépôt ou dans le dossier personnel persistant du conteneur | haute | vérifié |
| 6 | Le contexte de construction de l'image est tout le dépôt, filtré par un `.dockerignore` que l'agent peut modifier | haute | lu |
| 7 | Les fichiers repris par les outils de l'hôte (réglages d'agent et d'éditeur, hooks, CI…) sont modifiables par l'agent | à décider | vérifié |
| 8 | Noms des fichiers d'un dossier sensible visibles par certains listages | moyenne | vérifié |
| 9 | Taille et date d'un fichier sensible visibles | moyenne | vérifié |
| 10 | Chemins absolus de l'hôte dans certaines réponses | moyenne | vérifié |
| 11 | Le message de refus d'un lien sortant révèle si la cible existe | basse | vérifié |
| 12 | Lockfiles déclarés non protégés tant que le manifeste n'est pas approuvé | moyenne | vérifié |
| 13 | `http` transmet tels quels certains en-têtes de transport | moyenne | plausible |
| 14 | Un conteneur en écriture peut probablement modifier une zone protégée par le même biais que le défaut 1 ; la vérification après coup doit le détecter | haute | lu, à vérifier |
| 15 | Liens symboliques placés sous `.git` suivis hors de la racine | basse | vérifié ; écarté (exige un dépôt déjà piégé) |

Précisions lues dans le code :

- défaut 6 : le Dockerfile par défaut n'utilise aucun fichier du contexte
  (seule une copie depuis une autre image) ;
- défaut 14 : la vérification relève, pour chaque zone protégée
  existante, son identité et sa date de changement ; une réécriture
  devrait donc être vue, si la vérification aboutit.

## Non testé par la campagne

Retenu pour la fin de phase : table des variantes de noms qu'APFS
confond, redirection HTTP vers un autre port, arguments typés `int` et
`choice` aux limites, contenu initial d'un volume, chemins de l'hôte dans
les erreurs du moteur, filtre seccomp observé absent dans le conteneur,
documentation des empreintes git.

Jugé inutile à tester (le correctif ou la décision le couvre) : chaîne
complète par liens durs, panique puis relance, attaquant concurrent dans
un conteneur, relais HTTP réel, contexte d'image piégé.

Hors périmètre : Windows (campagne prévue après les correctifs ; le
défaut 1 y est probable, Windows confondant lui aussi la casse).

## Changements depuis l'état des lieux précédent

Aucun changement de code depuis `25580e3`. Seule nouveauté : les
résultats de la campagne.

## CI

Verte sur `25580e3` (Linux, macOS, Windows, conteneur, fmt, clippy,
deny + audit).

## Écarts entre doc et code

- `docs/securite.md` promet que le conteneur ne lit aucun fichier
  sensible : faux pour du code hostile sur macOS (défaut 1).
- La doc ne signale pas que les fichiers des outils de l'hôte ne sont pas
  protégés par défaut (défaut 7).

## Conséquences pour la phase 6 bis

- Décisions : [decisions/phase-6bis.md](../decisions/phase-6bis.md).
- Chaque défaut corrigé arrive avec son test, dans la même PR que le
  correctif.
- Chaque piste infirmée par la campagne devient un test de
  non-régression.
- Le défaut 14 est vérifié en tout début de phase : il conditionne
  l'importance du défaut 4.
