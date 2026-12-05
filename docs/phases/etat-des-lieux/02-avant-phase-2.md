# État des lieux 02 — avant la phase 2

Date : 2026-12-03. Commit de référence : `6bb07a4` (branche `refondation`,
PR brouillon #48, non fusionnée dans `main`).

Légende : **vérifié** = lancé ou testé le 2026-12-03 ; **lu** = constaté dans
le code, non exécuté.

Ce document décrit les défauts par leur effet. Il ne donne aucune recette
d'exploitation (dépôt public).

## Résumé

| Objectif | État |
|---|---|
| Explorer un repo sans en sortir ni lire un secret | **Atteint** en lecture seule, sur Linux, macOS et Windows (vérifié par la CI) |
| Lancer les commandes du projet autorisées par l'humain | Désactivé (phase 2) |
| Modifier le code sans toucher aux zones protégées | Désactivé (phase 4) |

La phase 1 livre une console en lecture seule. `trusted`, `http` et toute
écriture répondent `denied: commande indisponible`.

## Ce qui marche (vérifié)

**Qualité et outillage**

- `cargo fmt --check`, `cargo clippy -D warnings` propres.
- 478 tests verts et 17 ignorés sur macOS en local ; CI de PR verte sur
  Linux, macOS et Windows (tous les fichiers de tests exécutés sous
  Windows ; détail dans la section CI).
- Nightly lancée à la main sur `refondation` : verte. Fuzz `resolve_path` et
  `parse_input` 30 minutes chacun sans erreur ; mutation : 88,6 % (320
  mutants détectés, 31 non détectés, 10 non compilables, 10 en timeout ;
  seuil 80 %).
- Ouverture directe de fichier interdite hors du point d'accès, contrôlée
  par `clippy` (`disallowed-methods`).

**Configuration**

- `la-console init` écrit `la-console.toml` ; la console refuse de démarrer
  sans lui.
- Liste par défaut des fichiers sensibles (format `.gitignore`, insensible à
  la casse) et formats de jetons masqués, tous modifiables.

**Lecture sans fuite** — démonstration du dossier piège (D1.11), à chaque
exécution des tests, sur les 3 systèmes :

- `.env`, `.ENV`, `.env.local`, clés, `secrets.json`, `.aws/` : refusés,
  nommés ou en parcours (`grep -r`, `--all`, globs) ;
- liens vers l'extérieur, vers `.env`, vers le dossier personnel : refusés ;
- globs qui sortent du `root` : refusés avant expansion ;
- course entre vérification et ouverture : aucune lecture extérieure sur
  2 000 essais avec remplacement concurrent (`cap-std` ; test Linux et
  macOS seulement) ;
- FIFO : refusée sans bloquer ; noms Windows piégés (`CON`, `NUL`, `COM1`,
  `.env.`, `".env "`, flux `:`) : refusés sur le runner Windows ;
- jeton écrit en dur dans un fichier ordinaire : masqué, messages d'erreur
  compris.

**Utilisabilité** — session scriptée sur ce dépôt (D1.14) sans refus
injustifié : `ls`, `cat`, `head`, `grep -r`, `grep -c` sur glob, pipes,
`wc`.

- Fichiers à liens multiples (`node_modules` sous pnpm) lisibles.
- `grep` : fichier de plus de 10 Mio ignoré avec une mention en parcours
  (récursif ou glob), `limit` s'il est nommé ; binaire sans effet de bord.
- Glob sans correspondance : « aucun fichier ne correspond », code 1.
- Requête non UTF-8 ou non JSON : réponse d'erreur, la console continue.

## Ce qui ne marche pas

### Sécurité

Aucun défaut de lecture connu. Les défauts de sécurité de l'état des lieux 01
qui concernent `trusted`, l'écriture et `http` sont **inactifs** : le code est
toujours dans le dépôt mais n'est pas atteignable. Ils restent à traiter dans
les phases qui réactivent ces commandes.

| Sujet | Gravité | |
|---|---|---|
| Masquage des secrets contournable par transformation (`sed`, `tr`…) : c'est un filet, pas une garantie (décision D1.9) | Accepté | vérifié |
| Nom court Windows 8.3 d'un fichier sensible : même règle que les autres noms, mais pas de test dédié | Faible | lu |

### Fonctionnel

| Sujet | Gravité | |
|---|---|---|
| `a; b` et `a && b` ne renvoient que la sortie de `b` | Gênant | vérifié |
| `$` dans des quotes simples refusé (`grep 'foo$'`) | Gênant | vérifié |
| `#` en début de mot traité comme un commentaire (`echo #x` → ligne vide) | Faible | vérifié |
| Options usuelles absentes (`ls -l`, `head -5`, `sort -n`, `sed -n`) | Faible | vérifié |
| Pas de `find`, `pwd` | Faible | vérifié |
| `sed` : le message d'erreur propose `-i`, désactivé en phase 1 | Faible | vérifié |

### Tests de mutation

Les 31 mutants non détectés sont des tests trop faibles, pas des défauts
constatés :

| Endroit | Mutants | Commentaire |
|---|---|---|
| `parse.rs`, `pipe_has_stream_forbidden`, `pipe_has_misplaced_trusted` | 10 | Gardes de pipe pour `trusted` et `tee`, inatteignables en phase 1 (liste d'autorisation D1.5). À couvrir quand ces commandes reviennent |
| `parse.rs`, `lex` | 13 | Bornes et compteurs du lexeur |
| `parse.rs`, `is_valid_var_name` | 3 | Noms de variables |
| `parse.rs`, `expand_globs` | 3 | Expansion des globs |
| `resolve.rs`, `canonical_within` | 1 | Garde de la boucle de remontée |

## Changements depuis l'état des lieux précédent

Toutes les décisions de `docs/phases/decisions/phase-1.md` (D1.1 à D1.14)
sont implémentées, avec les interprétations tranchées le 2026-12-03 :

- console en lecture seule (D1.5), par liste d'autorisation ;
- `la-console.toml` et `la-console init` (D1.1, D1.2, D1.3, D1.12, D1.13) ;
- point d'accès unique : `cap-std`, nom réel contrôlé, fichiers spéciaux
  refusés, `:` refusé, liens multiples acceptés (D1.4, D1.6, D1.8, D1.10) ;
- `grep` 10 Mio, glob = parcours, globs confinés (D1.4, D1.7) ;
- masquage par format dans toutes les sorties (D1.9) ;
- dossier piège et dogfooding (D1.11, D1.14) ;
- nightly réparée : cible de fuzz à jour, mutants bornés à 4 Gio de mémoire ;
- fins de ligne LF sur tous les systèmes (`.gitattributes`).

## CI

- **CI de PR** (#48), sur `6bb07a4` : verte sur Linux et Windows. Le job
  macOS n'a pas obtenu de runner GitHub et a été annulé ; macOS est vert sur
  le run précédent (`ffedf62`, seul `.gitattributes` a changé depuis) et en
  local.
- **Nightly** sur `refondation` (lancée à la main) : verte.
- **Nightly planifiée** : rouge. GitHub la lance avec le workflow de `main`,
  qui n'a pas les correctifs. Décision du 2026-12-03 : elle redeviendra verte
  à la fusion de `refondation`.
- `main` non protégée, pas de fichier `LICENSE` : reportés par l'utilisateur.

## Écarts entre doc et code

- `docs/README.md` : à jour pour la phase 1.
- `spec/` (`platforms.md`, `sandbox-backend.md`, `security.md`…),
  `ROADMAP.md`, `AGENTS.md` : décrivent encore `nono` et WSL2, et des
  commandes désactivées. À reprendre au fil des phases.
- `docs/etat-des-lieux-2026-11-24.md` : ancien état des lieux, hors de
  `docs/phases/`.

## Conséquences pour la phase 2

1. Clôturer la phase 1 : fusion de `refondation` dans `main` (nightly
   planifiée verte ensuite).
2. Les défauts de sécurité de `trusted` listés dans l'état des lieux 01
   (aucun confinement, fichiers lancés modifiables, empreinte du manifeste,
   arguments, processus survivants, mémoire non bornée, stderr bloquant)
   sont le cœur de la phase 2.
3. Réactiver `trusted` ajoutera des cas aux gardes de pipe : couvrir alors les
   mutants non détectés de `pipe_has_stream_forbidden` et
   `pipe_has_misplaced_trusted`.
4. Le moteur de conteneur (Docker ou Podman) devra être lancé sur la machine
   de développement pour les tests de la phase 2 : accord de l'utilisateur
   nécessaire.
5. Décisions à trancher avant d'implémenter : `docs/phases/README.md`,
   phase 2, détaillées dans `docs/phases/decisions/phase-2.md`.
