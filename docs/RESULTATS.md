# Résultats des mesures

## Tranche 1 : surcoût du format v1 provisoire (D-033, D-037)

### Verdict

**Mauvais** (histoire 52 du PRD #2 ; D-033, D-047). L'enveloppe d'une `obs` de 64 o en
signature unitaire fait **206 o**, au-dessus du seuil de 196 o (trame de 200 o moins 4 o
d'étiquette de trame). Seule une `obs` de 32 o tient (174 o en unitaire, 175 o en lot de 1,
177 o en preuve de 1). Aucun `state` ne tient, même à 32 o (211 o).

### Ligne de base

Il n'y a pas de ligne de base naïve dans cette tranche (D-037 l'écarte). **La tranche 1 est la
ligne de base de la tranche 2** : ses chiffres, relevés par le même script avec les mêmes
constantes de référence (D-073), sont ceux que les leviers devront battre.

### Conditions

- Commit mesuré : `264e3f51cb0bb540783f851d779864d6d2a7e866` (arbre propre ; le script de
  rejeu est dans ce commit, ce fichier est ajouté après).
- Machine : windows x86_64, 28 threads logiques ; CPU `Intel64 Family 6 Model 183 Stepping 1,
  GenuineIntel`.
- Compilateur : `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profils `release` (exemple) et `bench`.
- `ed25519-dalek` : `{ version = "3", default-features = false, features = ["fast", "zeroize"] }`
  (feature `batch` absente, D-079).
- Temps : chaque opération chronométrée seule (`Instant`), 5 exécutions de 1 000 mesures ;
  médiane et p99 calculés sur les 5 000 mesures regroupées. Pour une mesure de groupe (`open_all`,
  scellement et ouverture d'un lot entier), mesure = temps du groupe divisé par N.
- Rejeu : `scripts/mesures-tranche-1.sh` (écrit `target/mesures/tranche-1/tailles.txt` et
  `temps.txt`). Rien d'autre ne tournait sur la machine. Les tailles sont déterministes. Les
  temps varient d'une session à l'autre : une première session, faite avant celle du tableau,
  donne des médianes à moins de 2 % près (signature, ouverture, lots) sauf le scellement d'une
  preuve à N=50 (`state` 32 o : 121 us contre 138 us), et des p99 plus bruités.

### Tailles

Enveloppe en octets, surcoût = enveloppe moins contenu (lot : part par opération ; preuve : médiane
sur les positions, `max` = maximum). « tient » : enveloppe <= 196 o ; « trames » : nombre de
trames de 200 o (lot entier, ⌈enveloppe / 196⌉).

| classe | contenu (o) | forme | N | enveloppe (o) | surcoût/op (o) | max (o) | tient | trames |
|---|---|---|---|---|---|---|---|---|
| obs | 32 | unit | 1 | 174 | 142.0 | - | oui | - |
| obs | 32 | lot | 1 | 175 | 143.0 | - | oui | 1 |
| obs | 32 | preuve | 1 | 177 | 145.0 | 145 | oui | - |
| obs | 32 | lot | 10 | 1120 | 80.0 | - | non | 6 |
| obs | 32 | preuve | 10 | 313 | 281.0 | 281 | non | - |
| obs | 32 | lot | 50 | 5321 | 74.4 | - | non | 28 |
| obs | 32 | preuve | 50 | 383 | 350.0 | 351 | non | - |
| obs | 64 | unit | 1 | 206 | 142.0 | - | non | - |
| obs | 64 | lot | 1 | 207 | 143.0 | - | non | 2 |
| obs | 64 | preuve | 1 | 209 | 145.0 | 145 | non | - |
| obs | 64 | lot | 10 | 1440 | 80.0 | - | non | 8 |
| obs | 64 | preuve | 10 | 345 | 281.0 | 281 | non | - |
| obs | 64 | lot | 50 | 6921 | 74.4 | - | non | 36 |
| obs | 64 | preuve | 50 | 415 | 350.0 | 351 | non | - |
| obs | 256 | unit | 1 | 399 | 143.0 | - | non | - |
| obs | 256 | lot | 1 | 400 | 144.0 | - | non | 3 |
| obs | 256 | preuve | 1 | 402 | 146.0 | 146 | non | - |
| obs | 256 | lot | 10 | 3370 | 81.0 | - | non | 18 |
| obs | 256 | preuve | 10 | 538 | 282.0 | 282 | non | - |
| obs | 256 | lot | 50 | 16571 | 75.4 | - | non | 85 |
| obs | 256 | preuve | 50 | 608 | 351.0 | 352 | non | - |
| state | 32 | unit | 1 | 211 | 179.0 | - | non | - |
| state | 32 | lot | 1 | 212 | 180.0 | - | non | 2 |
| state | 32 | preuve | 1 | 214 | 182.0 | 182 | non | - |
| state | 32 | lot | 10 | 1490 | 117.0 | - | non | 8 |
| state | 32 | preuve | 10 | 350 | 318.0 | 318 | non | - |
| state | 32 | lot | 50 | 7171 | 111.4 | - | non | 37 |
| state | 32 | preuve | 50 | 420 | 387.0 | 388 | non | - |
| state | 64 | unit | 1 | 243 | 179.0 | - | non | - |
| state | 64 | lot | 1 | 244 | 180.0 | - | non | 2 |
| state | 64 | preuve | 1 | 246 | 182.0 | 182 | non | - |
| state | 64 | lot | 10 | 1810 | 117.0 | - | non | 10 |
| state | 64 | preuve | 10 | 382 | 318.0 | 318 | non | - |
| state | 64 | lot | 50 | 8771 | 111.4 | - | non | 45 |
| state | 64 | preuve | 50 | 452 | 387.0 | 388 | non | - |
| state | 256 | unit | 1 | 436 | 180.0 | - | non | - |
| state | 256 | lot | 1 | 437 | 181.0 | - | non | 3 |
| state | 256 | preuve | 1 | 439 | 183.0 | 183 | non | - |
| state | 256 | lot | 10 | 3740 | 118.0 | - | non | 20 |
| state | 256 | preuve | 10 | 575 | 319.0 | 319 | non | - |
| state | 256 | lot | 50 | 18421 | 112.4 | - | non | 94 |
| state | 256 | preuve | 50 | 645 | 388.0 | 389 | non | - |

Lecture : le surcoût de la forme unitaire est de 142 à 143 o pour une `obs` et de 179 à 180 o pour
un `state`. Le lot entier ramène la part par opération à 74 o (`obs`, N=50) et 111 o (`state`,
N=50), mais l'enveloppe ne tient plus dans une trame. La preuve d'inclusion coûte plus cher que
l'unitaire dès N=10 (281 o pour une `obs`, 350 o à N=50).

### Temps par opération

Microsecondes, médiane et p99 sur 5 x 1 000 mesures. `seal` et `open` sont l'unitaire ;
`open_all` ouvre N enveloppes unitaires (temps divisé par N) ; « lot entier » est divisé par N ;
« une preuve » est le coût d'une enveloppe de preuve entière (le banc appelle `seal_batch_proof`
sur le lot de N, non divisé par N).

| classe | contenu (o) | opération | médiane (us) | p99 (us) |
|---|---|---|---|---|
| obs | 32 | signature unitaire (seal) | 18.70 | 22.30 |
| obs | 32 | ouverture unitaire (open) | 47.10 | 61.10 |
| obs | 32 | vérification groupée open_all, N=10 | 47.24 | 67.27 |
| obs | 32 | scellement lot entier, N=10 | 3.37 | 4.26 |
| obs | 32 | ouverture lot entier, N=10 | 6.10 | 6.75 |
| obs | 32 | scellement d'une preuve, lot N=10 | 31.90 | 38.20 |
| obs | 32 | ouverture d'une preuve, lot N=10 | 48.70 | 61.00 |
| obs | 32 | vérification groupée open_all, N=50 | 47.99 | 55.45 |
| obs | 32 | scellement lot entier, N=50 | 1.90 | 2.43 |
| obs | 32 | ouverture lot entier, N=50 | 2.42 | 3.02 |
| obs | 32 | scellement d'une preuve, lot N=50 | 99.70 | 114.90 |
| obs | 32 | ouverture d'une preuve, lot N=50 | 48.90 | 54.50 |
| state | 32 | signature unitaire (seal) | 18.90 | 22.50 |
| state | 32 | ouverture unitaire (open) | 47.70 | 53.70 |
| state | 32 | vérification groupée open_all, N=10 | 47.45 | 61.65 |
| state | 32 | scellement lot entier, N=10 | 3.56 | 4.41 |
| state | 32 | ouverture lot entier, N=10 | 6.23 | 7.20 |
| state | 32 | scellement d'une preuve, lot N=10 | 33.40 | 39.50 |
| state | 32 | ouverture d'une preuve, lot N=10 | 48.40 | 54.40 |
| state | 32 | vérification groupée open_all, N=50 | 48.48 | 58.12 |
| state | 32 | scellement lot entier, N=50 | 2.09 | 2.85 |
| state | 32 | ouverture lot entier, N=50 | 2.60 | 2.98 |
| state | 32 | scellement d'une preuve, lot N=50 | 138.20 | 233.50 |
| state | 32 | ouverture d'une preuve, lot N=50 | 49.50 | 85.70 |
| obs | 64 | signature unitaire (seal) | 18.80 | 30.30 |
| obs | 64 | ouverture unitaire (open) | 47.30 | 56.50 |
| obs | 64 | vérification groupée open_all, N=10 | 47.45 | 58.95 |
| obs | 64 | scellement lot entier, N=10 | 3.40 | 4.05 |
| obs | 64 | ouverture lot entier, N=10 | 6.15 | 6.87 |
| obs | 64 | scellement d'une preuve, lot N=10 | 32.60 | 42.50 |
| obs | 64 | ouverture d'une preuve, lot N=10 | 48.50 | 53.80 |
| obs | 64 | vérification groupée open_all, N=50 | 48.11 | 53.79 |
| obs | 64 | scellement lot entier, N=50 | 1.98 | 2.46 |
| obs | 64 | ouverture lot entier, N=50 | 2.51 | 2.88 |
| obs | 64 | scellement d'une preuve, lot N=50 | 104.20 | 132.80 |
| obs | 64 | ouverture d'une preuve, lot N=50 | 49.50 | 60.80 |
| state | 64 | signature unitaire (seal) | 18.80 | 23.10 |
| state | 64 | ouverture unitaire (open) | 47.20 | 68.30 |
| state | 64 | vérification groupée open_all, N=10 | 47.73 | 58.82 |
| state | 64 | scellement lot entier, N=10 | 3.53 | 4.80 |
| state | 64 | ouverture lot entier, N=10 | 6.20 | 7.56 |
| state | 64 | scellement d'une preuve, lot N=10 | 33.50 | 41.40 |
| state | 64 | ouverture d'une preuve, lot N=10 | 48.20 | 52.80 |
| state | 64 | vérification groupée open_all, N=50 | 48.55 | 57.37 |
| state | 64 | scellement lot entier, N=50 | 2.10 | 2.73 |
| state | 64 | ouverture lot entier, N=50 | 2.61 | 3.28 |
| state | 64 | scellement d'une preuve, lot N=50 | 121.50 | 159.70 |
| state | 64 | ouverture d'une preuve, lot N=50 | 49.40 | 55.00 |
| obs | 256 | signature unitaire (seal) | 19.00 | 23.40 |
| obs | 256 | ouverture unitaire (open) | 47.90 | 56.40 |
| obs | 256 | vérification groupée open_all, N=10 | 47.93 | 63.30 |
| obs | 256 | scellement lot entier, N=10 | 3.63 | 4.26 |
| obs | 256 | ouverture lot entier, N=10 | 6.43 | 7.45 |
| obs | 256 | scellement d'une preuve, lot N=10 | 34.80 | 41.60 |
| obs | 256 | ouverture d'une preuve, lot N=10 | 49.00 | 59.20 |
| obs | 256 | vérification groupée open_all, N=50 | 48.86 | 56.95 |
| obs | 256 | scellement lot entier, N=50 | 2.19 | 2.54 |
| obs | 256 | ouverture lot entier, N=50 | 2.74 | 4.35 |
| obs | 256 | scellement d'une preuve, lot N=50 | 141.50 | 171.30 |
| obs | 256 | ouverture d'une preuve, lot N=50 | 49.60 | 55.30 |
| state | 256 | signature unitaire (seal) | 19.10 | 23.10 |
| state | 256 | ouverture unitaire (open) | 47.60 | 52.40 |
| state | 256 | vérification groupée open_all, N=10 | 47.84 | 55.17 |
| state | 256 | scellement lot entier, N=10 | 3.74 | 4.43 |
| state | 256 | ouverture lot entier, N=10 | 6.56 | 8.52 |
| state | 256 | scellement d'une preuve, lot N=10 | 35.70 | 43.00 |
| state | 256 | ouverture d'une preuve, lot N=10 | 49.40 | 57.80 |
| state | 256 | vérification groupée open_all, N=50 | 49.03 | 56.33 |
| state | 256 | scellement lot entier, N=50 | 2.33 | 2.89 |
| state | 256 | ouverture lot entier, N=50 | 2.82 | 3.48 |
| state | 256 | scellement d'une preuve, lot N=50 | 144.00 | 167.20 |
| state | 256 | ouverture d'une preuve, lot N=50 | 49.30 | 59.40 |

### Les quatre chiffres clés

1. **Surcoût par opération** : 142 o (`obs` sans parent) et 179 o (`state` à un parent) en
   unitaire ; 74 o et 111 o en lot entier de 50. Une `obs` de 64 o fait 206 o : verdict mauvais.
2. **Octets de rattrapage** : non mesurés (hors périmètre de la tranche 1, pas de ligne de base).
3. **Délai Flash sous charge** : non mesuré (hors périmètre de la tranche 1). Seul le coût CPU
   est connu : signature 18,7 à 19,1 us, ouverture 47,1 à 47,9 us (médianes, unitaire).
4. **Pertes et reconvergence HYDRIS seul vs avec la brique** : non mesurées (hors périmètre de
   la tranche 1). Aucun chiffre n'est avancé.

### Ce que les chiffres disent d'inattendu

- **La vérification groupée n'apporte rien** : `open_all` coûte 47,2 à 49,0 us par enveloppe,
  comme `open` (47,1 à 47,9 us). C'est la conséquence de D-079 (`open_all` vérifie chaque
  signature en strict, `verify_batch` écarté) : le gain espéré par D-024 n'existe pas, et la
  vérification reste la part dominante du coût CPU (environ 2,5 fois la signature). D-079
  prévoit de rouvrir le sujet avec ces chiffres (piste `ed25519-zebra`).
- **Le lot entier amortit fortement le CPU** : 1,9 à 2,3 us par opération à N=50 en scellement,
  2,4 à 2,8 us en ouverture, contre 19 et 47 us en unitaire. Mais le lot ne tient pas dans une
  trame.
- **Émettre une preuve coûte cher** : 100 à 144 us à N=50 (médiane), contre 19 us en unitaire.
- Les p99 de l'ouverture unitaire (52 à 68 us) vont jusqu'à 1,45 fois la médiane ; quelques p99
  isolés plus hauts (par exemple 233 us pour un scellement de preuve) relèvent du bruit de
  mesure sur une machine de bureau, sans cause identifiée dans le code.


## Tranche 2 : surcoût après les leviers (D-080, D-096)

### Verdict

**La cible D-080 est atteinte** en régime établi, aucune hypothèse n'est invalidée. En signature
unitaire, la forme compressée à identifiant court de nom fait **161 o** pour une `obs` de 64 o
et **163 o** pour un `state` à 2 parents de 32 o (seuil 196 o : 35 o et 33 o de marge). Les
estimations de D-088 (163 o et 165 o) sont tenues, à 2 o près en mieux. La ligne « nom complet »
(D-096, D-092) tient aussi : l'`obs` de 64 o fait **175 o** avec le nom de référence (22 o) et
**194 o** avec un nom de 40 o, le plus long permis (2 o de marge). Le `state` à 2 parents de
32 o à nom complet fait 180 o (196 o avec un nom de 40 o, juste au seuil).

Deux limites de la portée de ce verdict. Il vaut pour la forme **compressée** : la forme
canonique, celle qui est signée et hachée (D-081), ne change pas de taille (206 o et 245 o,
elle ne tient toujours pas). Et « régime établi » veut dire que le résolveur connaît déjà
l'auteur, le nom et les parents extérieurs, par des tables de hachage : la mesure ne contient
pas le coût d'un vrai journal ni d'un registre, ni le coût d'amorçage (premier message d'un
auteur ou d'un nom, rattrapage), qui relève des tranches suivantes.

### Ligne de base

La tranche 1 (section précédente). Son commit `264e3f5` est **rejoué dans la même session**,
sur la même machine, par le même script : les rapports « tranche 2 / tranche 1 » ne mélangent
donc pas deux séances. Les tailles de la tranche 1 sont celles de la colonne « canonique ».

### Conditions

- Commit mesuré : `a3dcdf07272e31f419e24fb2a16c6220e8a6a3d2` (arbre propre, branche
  `issue-87-mesure-tranche-2` rebasée sur `5d2d8cb`, donc avec D-105 et `docs/FORMAT.md`). Le
  commit suivant n'ajoute que ce fichier. Une première mesure complète, faite avant ce rebase
  (sur `47a6486`), donne les mêmes tailles et des temps à moins de 3 % près, sauf l'ouverture
  d'une preuve compressée (voir plus bas).
- Machine, compilateur, `ed25519-dalek` : ceux de la tranche 1 (windows x86_64, 28 threads
  logiques, `Intel64 Family 6 Model 183`, `rustc 1.100.0`, `fast` + `zeroize`, pas de `batch`).
- Temps : 5 exécutions de 1 000 mesures, **une graine par exécution** (`0x07` à `0x0b` : le
  signataire, donc la clé et les signatures, change d'une exécution à l'autre ; `0x07` est
  la graine de la tranche 1) ; médiane et p99 sur les 5 000 mesures regroupées. Les mesures de
  groupe sont divisées par N, comme en tranche 1. Le résolveur « régime établi » est une table
  de hachage par auteur, par préfixe de parent, et le `NameDictionary` de `mx-crypto`.
- **Épinglage (écart de méthode avec la tranche 1)** : sur ce processeur hybride, deux
  tentatives sans épinglage ont vu le planificateur Windows déplacer le banc, au milieu de
  l'exécution, sur un coeur lent : signature de 19 us à 107 us, ouverture de 47 us à 303 us (x5,6),
  y compris pour le banc de la tranche 1 rejoué. Ces tentatives sont écartées. Le script lance
  désormais le banc en priorité haute, épinglé sur un fil par coeur performant (masque `0x5555`,
  `scripts/pin-windows.ps1`) ; les deux bancs (tranche 1 rejouée, tranche 2) sont mesurés ainsi. Sur une autre machine,
  `MX_AFFINITY` doit être adapté ; hors Windows le script appelle `cargo bench` tel quel.
- Rejeu : `scripts/mesures-tranche-2.sh` (écrit `target/mesures/tranche-2/tailles.txt`,
  `temps.txt`, `temps-tranche-1.txt`), puis `scripts/comparer-temps.sh` (tableaux Markdown de
  comparaison, tous les temps de la tranche 1 en regard). Durée : environ 15 minutes. Rien d'autre ne
  doit tourner. Les tailles sont déterministes et vérifiées par `cargo test -p mx-crypto --test
  surcout_compressed` ; chaque forme compressée est rouverte et comparée à l'opération d'origine
  avant d'être comptée.
- Résolution : le tableau complet des tailles (3 classes, 3 contenus, noms de 22/24 o et de
  40 o, lots de 1, 10 et 50, preuves) est dans `tailles.txt` ; ne sont reproduits ici que les
  opérations de D-033 qui servent au verdict (`obs` de 64 o) et les deux nouvelles (`state`
  à 1 parent, `state` à 2 parents de 32 o).

### Surcoût avant et après chaque levier

Enveloppe en octets, en signature unitaire, nom de référence (22 o pour l'`obs`, 24 o pour le
`state`). Chaque colonne retire le levier de son titre de la précédente ; l'ordre est celui de
D-096. Les octets de chaque levier sont isolés par différence sur des `state` de 32 o à 0 et à
2 parents (`state_with_parents`), puis la somme est comparée à la mesure de la forme complète
(une colonne qui ne retombe pas sur la mesure est signalée « ÉCART » ; aucune ne l'est).

| opération | avant (T1) | + SHA-256 (D-087) | + parents tronqués (D-085) | + empreinte d'auteur (D-084) | + identifiant court de nom (D-086) |
|---|---|---|---|---|---|
| `obs` 64 o, 0 parent | 206 | 206 | 206 | 175 | **161** |
| `state` 32 o, 1 parent | 211 | 211 | 194 | 163 | 146 |
| `state` 32 o, 2 parents | 245 | 245 | 211 | 180 | **163** |

Octets retirés : SHA-256 **0 o** (le condensat reste de 32 o : le levier n'est pas un gain de
taille, mais le changement qui précède les vecteurs régénérés) ; chaque parent tronqué **17 o**
(le surcoût d'un parent passe de 34 o à 17 o) ; empreinte d'auteur, net de l'en-tête de la forme
compressée, **31 o** ; identifiant court de nom **14 o** (nom de 22 o) à **17 o** (nom de 24 o),
et surtout indépendant de la longueur du nom : 161 o que le nom en fasse 22 ou 40.

### Tailles

« tient » : enveloppe <= 196 o ; « trames » : ⌈enveloppe / 196⌉ pour un lot entier ; pour une
preuve, surcoût médian sur les positions et enveloppe au maximum sur les positions.

| classe | contenu (o) | nom | forme | N | enveloppe (o) | surcoût/op (o) | tient | trames |
|---|---|---|---|---|---|---|---|---|
| obs | 64 | ref | canonique (T1) | 1 | 206 | 142.0 | non | - |
| obs | 64 | ref | compressée, nom complet | 1 | 175 | 111.0 | oui | - |
| obs | 64 | ref | compressée, identifiant court | 1 | 161 | 97.0 | oui | - |
| obs | 64 | 40 o | canonique (T1) | 1 | 225 | 161.0 | non | - |
| obs | 64 | 40 o | compressée, nom complet | 1 | 194 | 130.0 | oui | - |
| obs | 64 | 40 o | compressée, identifiant court | 1 | 161 | 97.0 | oui | - |
| state | 32 | ref | canonique (T1) | 1 | 211 | 179.0 | non | - |
| state | 32 | ref | compressée, nom complet | 1 | 163 | 131.0 | oui | - |
| state | 32 | ref | compressée, identifiant court | 1 | 146 | 114.0 | oui | - |
| state | 32 | 40 o | canonique (T1) | 1 | 227 | 195.0 | non | - |
| state | 32 | 40 o | compressée, nom complet | 1 | 179 | 147.0 | oui | - |
| state | 32 | 40 o | compressée, identifiant court | 1 | 146 | 114.0 | oui | - |
| state2 | 32 | ref | canonique (T1) | 1 | 245 | 213.0 | non | - |
| state2 | 32 | ref | compressée, nom complet | 1 | 180 | 148.0 | oui | - |
| state2 | 32 | ref | compressée, identifiant court | 1 | 163 | 131.0 | oui | - |
| state2 | 32 | 40 o | canonique (T1) | 1 | 261 | 229.0 | non | - |
| state2 | 32 | 40 o | compressée, nom complet | 1 | 196 | 164.0 | oui | - |
| state2 | 32 | 40 o | compressée, identifiant court | 1 | 163 | 131.0 | oui | - |
| obs | 64 | ref | lot, nom complet | 1 | 177 | 113.0 | oui | 1 |
| obs | 64 | ref | lot, identifiant court | 1 | 163 | 99.0 | oui | 1 |
| obs | 64 | ref | preuve, nom complet | 1 | 179 | 115.0 | oui | - |
| obs | 64 | ref | preuve, identifiant court | 1 | 165 | 101.0 | oui | - |
| obs | 64 | ref | lot, nom complet | 10 | 1140 | 50.0 | non | 6 |
| obs | 64 | ref | lot, identifiant court | 10 | 1000 | 36.0 | non | 6 |
| obs | 64 | ref | preuve, nom complet | 10 | 315 | 251.0 | non | - |
| obs | 64 | ref | preuve, identifiant court | 10 | 301 | 237.0 | non | - |
| obs | 64 | ref | lot, nom complet | 50 | 5421 | 44.4 | non | 28 |
| obs | 64 | ref | lot, identifiant court | 50 | 4721 | 30.4 | non | 25 |
| obs | 64 | ref | preuve, nom complet | 50 | 385 | 320.0 | non | - |
| obs | 64 | ref | preuve, identifiant court | 50 | 371 | 306.0 | non | - |
| state2 | 32 | ref | lot, nom complet | 1 | 182 | 150.0 | oui | 1 |
| state2 | 32 | ref | lot, identifiant court | 1 | 165 | 133.0 | oui | 1 |
| state2 | 32 | ref | preuve, nom complet | 1 | 184 | 152.0 | oui | - |
| state2 | 32 | ref | preuve, identifiant court | 1 | 167 | 135.0 | oui | - |
| state2 | 32 | ref | lot, nom complet | 10 | 1190 | 87.0 | non | 7 |
| state2 | 32 | ref | lot, identifiant court | 10 | 1020 | 70.0 | non | 6 |
| state2 | 32 | ref | lot chaîné, identifiant court | 10 | 1020 | 70.0 | non | 6 |
| state2 | 32 | ref | preuve, nom complet | 10 | 320 | 288.0 | non | - |
| state2 | 32 | ref | preuve, identifiant court | 10 | 303 | 271.0 | non | - |
| state2 | 32 | ref | lot, nom complet | 50 | 5671 | 81.4 | non | 29 |
| state2 | 32 | ref | lot, identifiant court | 50 | 4821 | 64.4 | non | 25 |
| state2 | 32 | ref | lot chaîné, identifiant court | 50 | 4821 | 64.4 | non | 25 |
| state2 | 32 | ref | preuve, nom complet | 50 | 390 | 357.0 | non | - |
| state2 | 32 | ref | preuve, identifiant court | 50 | 373 | 340.0 | non | - |

Lecture : en unitaire, le surcoût passe de 142 o à 97 o pour l'`obs` (-32 %) et de 213 o à
131 o pour le `state` à 2 parents (-38 %). Les lots et les preuves gagnent les mêmes octets par
entrée, mais restent hors d'une trame dès N=10 : la compression ne change pas le constat de la
tranche 1 sur ces deux formes. Un lot chaîné (chaque `state` a pour parent le précédent, D-104)
fait la même taille qu'un lot dont les parents sont extérieurs (4 821 o à N=50 pour le
`state` à 2 parents).

### Temps de signature, de compression et d'ouverture

Microsecondes, médiane et p99 sur 5 x 1 000 mesures (5 graines). Tranche 1 rejouée (T1) et
tranche 2 (T2) dans la même séance, épinglées de la même façon. Un échantillon (le reste est dans
`comparaison.md`, produit par `scripts/comparer-temps.sh`) :

| opération | médiane T1 | médiane T2 | p99 T1 | p99 T2 |
|---|---|---|---|---|
| obs 64 o : signature unitaire (seal) | 18.70 | 18.60 | 22.20 | 22.20 |
| obs 64 o : ouverture unitaire (open) | 47.30 | 47.00 | 51.40 | 51.70 |
| obs 64 o : scellement lot entier, N=50 | 1.98 | 1.65 | 2.30 | 1.93 |
| obs 64 o : ouverture lot entier, N=50 | 2.51 | 2.18 | 3.31 | 2.31 |
| obs 64 o : scellement d'une preuve, lot N=50 | 93.70 | 77.00 | 107.90 | 88.80 |
| obs 64 o : ouverture d'une preuve, lot N=50 | 49.40 | 48.40 | 53.90 | 52.70 |
| state 32 o : signature unitaire (seal) | 18.80 | 18.70 | 22.60 | 22.30 |
| state 32 o : ouverture unitaire (open) | 47.70 | 47.00 | 54.30 | 51.30 |
| state 32 o : scellement lot entier, N=50 | 2.08 | 1.80 | 2.44 | 2.11 |
| state 32 o : ouverture lot entier, N=50 | 2.58 | 2.26 | 3.08 | 2.47 |
| state 32 o : scellement d'une preuve, lot N=50 | 95.60 | 80.80 | 110.10 | 93.10 |
| state 32 o : ouverture d'une preuve, lot N=50 | 49.60 | 48.20 | 56.70 | 52.70 |

Sur les 12 opérations unitaires (signature, ouverture) des six classes de la tranche 1, le rapport T2 / T1 des
médianes est de **0,98 à 1,00** : ni SHA-256 ni les changements de la tranche 2 ne changent le
coût de la signature (18,6 à 18,9 us) ni de l'ouverture unitaire (47,0 à 47,5 us). Les p99 sont
du même ordre (rapport de 0,76 à 1,01). Les 60 opérations de lot, de preuve et de vérification
groupée sont plus rapides en médiane dans 54 cas (rapport médian 0,92 ; de 0,61 à 1,00 ; par exemple
le scellement d'un lot entier de 50 `obs` de 64 o : 1,98 us contre 1,65 us ; la preuve de 50 :
93,7 us contre 77,0 us). La cause probable est SHA-256 (D-087), qui remplace BLAKE3 dans le
hachage des feuilles et des noeuds ; elle n'a pas été isolée (aucune mesure intermédiaire du
seul changement de hachage).

Les quatre variantes de la nouvelle classe `state` à 2 parents, sans équivalent en tranche 1 :

| opération | médiane (us) | p99 (us) |
|---|---|---|
| state2 32 o : ouverture d'une preuve, lot N=10 | 48.10 | 52.60 |
| state2 32 o : ouverture d'une preuve, lot N=50 | 48.30 | 52.60 |
| state2 32 o : ouverture lot entier, N=10 | 6.04 | 6.61 |
| state2 32 o : ouverture lot entier, N=50 | 2.35 | 3.46 |
| state2 32 o : ouverture unitaire (open) | 47.30 | 51.80 |
| state2 32 o : scellement d'une preuve, lot N=10 | 31.40 | 49.60 |
| state2 32 o : scellement d'une preuve, lot N=50 | 85.20 | 98.40 |
| state2 32 o : scellement lot entier, N=10 | 3.25 | 4.17 |
| state2 32 o : scellement lot entier, N=50 | 1.87 | 4.05 |
| state2 32 o : signature unitaire (seal) | 18.80 | 22.40 |
| state2 32 o : vérification groupée open_all, N=10 | 47.51 | 58.81 |
| state2 32 o : vérification groupée open_all, N=50 | 48.38 | 58.10 |

Compression et ouverture des formes compressées, régime établi :

| opération | médiane (us) | p99 (us) |
|---|---|---|
| obs 64 o : compression d'une preuve, nom court, lot N=10 | 0.40 | 0.40 |
| obs 64 o : compression d'une preuve, nom court, lot N=50 | 0.40 | 0.40 |
| obs 64 o : compression lot, nom court, N=10 | 0.21 | 0.26 |
| obs 64 o : compression lot, nom court, N=50 | 0.21 | 0.25 |
| obs 64 o : compression unitaire, nom complet | 0.20 | 0.30 |
| obs 64 o : compression unitaire, nom court | 0.20 | 0.30 |
| obs 64 o : ouverture compressée d'une preuve, nom court, lot N=10 | 53.60 | 57.90 |
| obs 64 o : ouverture compressée d'une preuve, nom court, lot N=50 | 53.90 | 58.50 |
| obs 64 o : ouverture compressée lot, nom court, N=10 | 7.71 | 8.32 |
| obs 64 o : ouverture compressée lot, nom court, N=50 | 7.11 | 12.83 |
| obs 64 o : ouverture compressée unitaire, nom complet | 47.50 | 51.50 |
| obs 64 o : ouverture compressée unitaire, nom court | 47.50 | 56.20 |
| state2 32 o : compression d'une preuve, nom court, lot N=10 | 0.40 | 0.50 |
| state2 32 o : compression d'une preuve, nom court, lot N=50 | 0.40 | 0.50 |
| state2 32 o : compression lot, nom court, N=10 | 0.28 | 0.33 |
| state2 32 o : compression lot, nom court, N=50 | 0.25 | 0.30 |
| state2 32 o : compression unitaire, nom complet | 0.20 | 0.30 |
| state2 32 o : compression unitaire, nom court | 0.30 | 0.30 |
| state2 32 o : ouverture compressée d'une preuve, nom court, lot N=10 | 54.10 | 58.80 |
| state2 32 o : ouverture compressée d'une preuve, nom court, lot N=50 | 54.40 | 58.90 |
| state2 32 o : ouverture compressée lot chaîné, nom court, N=10 | 9.31 | 10.15 |
| state2 32 o : ouverture compressée lot chaîné, nom court, N=50 | 9.21 | 14.70 |
| state2 32 o : ouverture compressée lot, nom court, N=10 | 9.38 | 10.41 |
| state2 32 o : ouverture compressée lot, nom court, N=50 | 9.15 | 14.89 |
| state2 32 o : ouverture compressée unitaire, nom complet | 48.30 | 52.30 |
| state2 32 o : ouverture compressée unitaire, nom court | 48.30 | 52.60 |

Lecture :

- **La compression est négligeable** : 0,2 à 0,4 us par opération, soit au plus environ 2 % de la
  signature (18,6 us). Ces valeurs sont à la résolution du chronomètre (`Instant`, 100 ns sous
  Windows) : lire « moins d'une demi-microseconde ».
- **L'ouverture unitaire compressée coûte celle de l'ouverture canonique** : 47,5 us (nom
  court comme nom complet) pour l'`obs` de 64 o, contre 47,0 us ; 48,3 us pour le `state` à 2
  parents, contre 47,3 us (+1 à 2 %). La résolution coûte une signature vérifiée (au plus 16,
  D-102), pas davantage ici, puisqu'il n'y a pas de collision. Les p99 (51,5 à 56,2 us) ont deux
  exécutions bruitées (89 et 80 us) sur l'`obs` de 64 o en nom court : médianes par exécution
  de 47,3 à 47,8 us.
- **L'ouverture d'une preuve compressée coûte 5 à 6 us de plus que l'ouverture canonique** :
  53,6 à 54,4 us contre 48,1 à 48,3 us (+11 %), p99 de 58 à 59 us contre 52,6 us. La mesure faite
  avant le rebase sur D-105 (#132) donnait 49,2 à 50,1 us : l'écart apparaît avec le contrôle
  d'ordre des préfixes, mais la cause n'a pas été isolée. À vérifier avant le gel.
- **L'ouverture d'un lot compressé est plus lente que celle d'un lot canonique** : 7,7 à
  9,4 us par entrée à N=10 contre 5,9 à 6,0 us (1,3 à 1,6 fois), 7,1 à 9,2 us à N=50 contre 2,2
  à 2,4 us (3,3 à 3,9 fois). Le canonique amortit la vérification de la signature sur le lot ;
  le compressé ne baisse pas avec N, ce qui désigne un coût par entrée (résolution, D-104). La
  cause n'a pas été isolée. Ce coût reste très inférieur à l'ouverture unitaire (47 us).

### Les quatre chiffres clés

1. **Surcoût par opération** : 142 o (`obs` sans parent) et 179 o (`state` à un parent) en
   unitaire ; 74 o et 111 o en lot entier de 50. Une `obs` de 64 o fait 206 o : verdict mauvais.
2. **Octets de rattrapage** : non mesurés (hors périmètre de la tranche 1, pas de ligne de base).
3. **Délai Flash sous charge** : non mesuré (hors périmètre de la tranche 1). Seul le coût CPU
   est connu : signature 18,7 à 19,1 us, ouverture 47,1 à 47,9 us (médianes, unitaire).
4. **Pertes et reconvergence HYDRIS seul vs avec la brique** : non mesurées (hors périmètre de
   la tranche 1). Aucun chiffre n'est avancé.

### Ce que les chiffres disent d'inattendu

- **La vérification groupée n'apporte rien** : `open_all` coûte 47,2 à 49,0 us par enveloppe,
  comme `open` (47,1 à 47,9 us). C'est la conséquence de D-079 (`open_all` vérifie chaque
  signature en strict, `verify_batch` écarté) : le gain espéré par D-024 n'existe pas, et la
  vérification reste la part dominante du coût CPU (environ 2,5 fois la signature). D-079
  prévoit de rouvrir le sujet avec ces chiffres (piste `ed25519-zebra`).
- **Le lot entier amortit fortement le CPU** : 1,9 à 2,3 us par opération à N=50 en scellement,
  2,4 à 2,8 us en ouverture, contre 19 et 47 us en unitaire. Mais le lot ne tient pas dans une
  trame.
- **Émettre une preuve coûte cher** : 100 à 144 us à N=50 (médiane), contre 19 us en unitaire.
- Les p99 de l'ouverture unitaire (52 à 68 us) vont jusqu'à 1,45 fois la médiane ; quelques p99
  isolés plus hauts (par exemple 233 us pour un scellement de preuve) relèvent du bruit de
  mesure sur une machine de bureau, sans cause identifiée dans le code.


## Tranche 2 : surcoût après les leviers (D-080, D-096)

### Verdict

**La cible D-080 est atteinte** en régime établi, aucune hypothèse n'est invalidée. En signature
unitaire, la forme compressée à identifiant court de nom fait **161 o** pour une `obs` de 64 o
et **163 o** pour un `state` à 2 parents de 32 o (seuil 196 o : 35 o et 33 o de marge). Les
estimations de D-088 (163 o et 165 o) sont tenues, à 2 o près en mieux. La ligne « nom complet »
(D-096, D-092) tient aussi : l'`obs` de 64 o fait **175 o** avec le nom de référence (22 o) et
**194 o** avec un nom de 40 o, le plus long permis (2 o de marge). Le `state` à 2 parents de
32 o à nom complet fait 180 o (196 o avec un nom de 40 o, juste au seuil).

Deux limites de la portée de ce verdict. Il vaut pour la forme **compressée** : la forme
canonique, celle qui est signée et hachée (D-081), ne change pas de taille (206 o et 245 o,
elle ne tient toujours pas). Et « régime établi » veut dire que le résolveur connaît déjà
l'auteur, le nom et les parents extérieurs, par des tables de hachage : la mesure ne contient
pas le coût d'un vrai journal ni d'un registre, ni le coût d'amorçage (premier message d'un
auteur ou d'un nom, rattrapage), qui relève des tranches suivantes.

### Ligne de base

La tranche 1 (section précédente). Son commit `264e3f5` est **rejoué dans la même session**,
sur la même machine, par le même script : les rapports « tranche 2 / tranche 1 » ne mélangent
donc pas deux séances. Les tailles de la tranche 1 sont celles de la colonne « canonique ».

### Conditions

- Commit mesuré : `a3dcdf07272e31f419e24fb2a16c6220e8a6a3d2` (arbre propre, branche
  `issue-87-mesure-tranche-2` rebasée sur `5d2d8cb`, donc avec D-105 et `docs/FORMAT.md`). Le
  commit suivant n'ajoute que ce fichier. Une première mesure complète, faite avant ce rebase
  (sur `47a6486`), donne les mêmes tailles et des temps à moins de 3 % près, sauf l'ouverture
  d'une preuve compressée (voir plus bas).
- Machine, compilateur, `ed25519-dalek` : ceux de la tranche 1 (windows x86_64, 28 threads
  logiques, `Intel64 Family 6 Model 183`, `rustc 1.100.0`, `fast` + `zeroize`, pas de `batch`).
- Temps : 5 exécutions de 1 000 mesures, **une graine par exécution** (`0x07` à `0x0b` : le
  signataire, donc la clé et les signatures, change d'une exécution à l'autre ; `0x07` est
  la graine de la tranche 1) ; médiane et p99 sur les 5 000 mesures regroupées. Les mesures de
  groupe sont divisées par N, comme en tranche 1. Le résolveur « régime établi » est une table
  de hachage par auteur, par préfixe de parent, et le `NameDictionary` de `mx-crypto`.
- **Épinglage (écart de méthode avec la tranche 1)** : sur ce processeur hybride, deux
  tentatives sans épinglage ont vu le planificateur Windows déplacer le banc, au milieu de
  l'exécution, sur un coeur lent : signature de 19 us à 107 us, ouverture de 47 us à 303 us (x5,6),
  y compris pour le banc de la tranche 1 rejoué. Ces tentatives sont écartées. Le script lance
  désormais le banc en priorité haute, épinglé sur un fil par coeur performant (masque `0x5555`,
  `scripts/pin-windows.ps1`) ; les deux bancs (tranche 1 rejouée, tranche 2) sont mesurés ainsi. Sur une autre machine,
  `MX_AFFINITY` doit être adapté ; hors Windows le script appelle `cargo bench` tel quel.
- Rejeu : `scripts/mesures-tranche-2.sh` (écrit `target/mesures/tranche-2/tailles.txt`,
  `temps.txt`, `temps-tranche-1.txt`), puis `scripts/comparer-temps.sh` (tableaux Markdown de
  comparaison, tous les temps de la tranche 1 en regard). Durée : environ 15 minutes. Rien d'autre ne
  doit tourner. Les tailles sont déterministes et vérifiées par `cargo test -p mx-crypto --test
  surcout_compressed` ; chaque forme compressée est rouverte et comparée à l'opération d'origine
  avant d'être comptée.
- Résolution : le tableau complet des tailles (3 classes, 3 contenus, noms de 22/24 o et de
  40 o, lots de 1, 10 et 50, preuves) est dans `tailles.txt` ; ne sont reproduits ici que les
  opérations de D-033 qui servent au verdict (`obs` de 64 o) et les deux nouvelles (`state`
  à 1 parent, `state` à 2 parents de 32 o).

### Surcoût avant et après chaque levier

Enveloppe en octets, en signature unitaire, nom de référence (22 o pour l'`obs`, 24 o pour le
`state`). Chaque colonne retire le levier de son titre de la précédente ; l'ordre est celui de
D-096. Les octets de chaque levier sont isolés par différence sur des `state` de 32 o à 0 et à
2 parents (`state_with_parents`), puis la somme est comparée à la mesure de la forme complète
(une colonne qui ne retombe pas sur la mesure est signalée « ÉCART » ; aucune ne l'est).

| opération | avant (T1) | + SHA-256 (D-087) | + parents tronqués (D-085) | + empreinte d'auteur (D-084) | + identifiant court de nom (D-086) |
|---|---|---|---|---|---|
| `obs` 64 o, 0 parent | 206 | 206 | 206 | 175 | **161** |
| `state` 32 o, 1 parent | 211 | 211 | 194 | 163 | 146 |
| `state` 32 o, 2 parents | 245 | 245 | 211 | 180 | **163** |

Octets retirés : SHA-256 **0 o** (le condensat reste de 32 o : le levier n'est pas un gain de
taille, mais le changement qui précède les vecteurs régénérés) ; chaque parent tronqué **17 o**
(le surcoût d'un parent passe de 34 o à 17 o) ; empreinte d'auteur, net de l'en-tête de la forme
compressée, **31 o** ; identifiant court de nom **14 o** (nom de 22 o) à **17 o** (nom de 24 o),
et surtout indépendant de la longueur du nom : 161 o que le nom en fasse 22 ou 40.

### Tailles

« tient » : enveloppe <= 196 o ; « trames » : ⌈enveloppe / 196⌉ pour un lot entier ; pour une
preuve, surcoût médian sur les positions et enveloppe au maximum sur les positions.

| classe | contenu (o) | nom | forme | N | enveloppe (o) | surcoût/op (o) | tient | trames |
|---|---|---|---|---|---|---|---|---|
| obs | 64 | ref | canonique (T1) | 1 | 206 | 142.0 | non | - |
| obs | 64 | ref | compressée, nom complet | 1 | 175 | 111.0 | oui | - |
| obs | 64 | ref | compressée, identifiant court | 1 | 161 | 97.0 | oui | - |
| obs | 64 | 40 o | canonique (T1) | 1 | 225 | 161.0 | non | - |
| obs | 64 | 40 o | compressée, nom complet | 1 | 194 | 130.0 | oui | - |
| obs | 64 | 40 o | compressée, identifiant court | 1 | 161 | 97.0 | oui | - |
| state | 32 | ref | canonique (T1) | 1 | 211 | 179.0 | non | - |
| state | 32 | ref | compressée, nom complet | 1 | 163 | 131.0 | oui | - |
| state | 32 | ref | compressée, identifiant court | 1 | 146 | 114.0 | oui | - |
| state | 32 | 40 o | canonique (T1) | 1 | 227 | 195.0 | non | - |
| state | 32 | 40 o | compressée, nom complet | 1 | 179 | 147.0 | oui | - |
| state | 32 | 40 o | compressée, identifiant court | 1 | 146 | 114.0 | oui | - |
| state2 | 32 | ref | canonique (T1) | 1 | 245 | 213.0 | non | - |
| state2 | 32 | ref | compressée, nom complet | 1 | 180 | 148.0 | oui | - |
| state2 | 32 | ref | compressée, identifiant court | 1 | 163 | 131.0 | oui | - |
| state2 | 32 | 40 o | canonique (T1) | 1 | 261 | 229.0 | non | - |
| state2 | 32 | 40 o | compressée, nom complet | 1 | 196 | 164.0 | oui | - |
| state2 | 32 | 40 o | compressée, identifiant court | 1 | 163 | 131.0 | oui | - |
| obs | 64 | ref | lot, nom complet | 1 | 177 | 113.0 | oui | 1 |
| obs | 64 | ref | lot, identifiant court | 1 | 163 | 99.0 | oui | 1 |
| obs | 64 | ref | preuve, nom complet | 1 | 179 | 115.0 | oui | - |
| obs | 64 | ref | preuve, identifiant court | 1 | 165 | 101.0 | oui | - |
| obs | 64 | ref | lot, nom complet | 10 | 1140 | 50.0 | non | 6 |
| obs | 64 | ref | lot, identifiant court | 10 | 1000 | 36.0 | non | 6 |
| obs | 64 | ref | preuve, nom complet | 10 | 315 | 251.0 | non | - |
| obs | 64 | ref | preuve, identifiant court | 10 | 301 | 237.0 | non | - |
| obs | 64 | ref | lot, nom complet | 50 | 5421 | 44.4 | non | 28 |
| obs | 64 | ref | lot, identifiant court | 50 | 4721 | 30.4 | non | 25 |
| obs | 64 | ref | preuve, nom complet | 50 | 385 | 320.0 | non | - |
| obs | 64 | ref | preuve, identifiant court | 50 | 371 | 306.0 | non | - |
| state2 | 32 | ref | lot, nom complet | 1 | 182 | 150.0 | oui | 1 |
| state2 | 32 | ref | lot, identifiant court | 1 | 165 | 133.0 | oui | 1 |
| state2 | 32 | ref | preuve, nom complet | 1 | 184 | 152.0 | oui | - |
| state2 | 32 | ref | preuve, identifiant court | 1 | 167 | 135.0 | oui | - |
| state2 | 32 | ref | lot, nom complet | 10 | 1190 | 87.0 | non | 7 |
| state2 | 32 | ref | lot, identifiant court | 10 | 1020 | 70.0 | non | 6 |
| state2 | 32 | ref | lot chaîné, identifiant court | 10 | 1020 | 70.0 | non | 6 |
| state2 | 32 | ref | preuve, nom complet | 10 | 320 | 288.0 | non | - |
| state2 | 32 | ref | preuve, identifiant court | 10 | 303 | 271.0 | non | - |
| state2 | 32 | ref | lot, nom complet | 50 | 5671 | 81.4 | non | 29 |
| state2 | 32 | ref | lot, identifiant court | 50 | 4821 | 64.4 | non | 25 |
| state2 | 32 | ref | lot chaîné, identifiant court | 50 | 4821 | 64.4 | non | 25 |
| state2 | 32 | ref | preuve, nom complet | 50 | 390 | 357.0 | non | - |
| state2 | 32 | ref | preuve, identifiant court | 50 | 373 | 340.0 | non | - |

Lecture : en unitaire, le surcoût passe de 142 o à 97 o pour l'`obs` (-32 %) et de 213 o à
131 o pour le `state` à 2 parents (-38 %). Les lots et les preuves gagnent les mêmes octets par
entrée, mais restent hors d'une trame dès N=10 : la compression ne change pas le constat de la
tranche 1 sur ces deux formes. Un lot chaîné (chaque `state` a pour parent le précédent, D-104)
fait la même taille qu'un lot dont les parents sont extérieurs (4 821 o à N=50 pour le
`state` à 2 parents).

### Temps de signature, de compression et d'ouverture

Microsecondes, médiane et p99 sur 5 x 1 000 mesures (5 graines). Tranche 1 rejouée (T1) et
tranche 2 (T2) dans la même séance, épinglées de la même façon. Un échantillon (le reste est dans
`comparaison.md`, produit par `scripts/comparer-temps.sh`) :

| opération | médiane T1 | médiane T2 | p99 T1 | p99 T2 |
|---|---|---|---|---|
| obs 64 o : signature unitaire (seal) | 18.70 | 18.60 | 22.20 | 22.20 |
| obs 64 o : ouverture unitaire (open) | 47.30 | 47.00 | 51.40 | 51.70 |
| obs 64 o : scellement lot entier, N=50 | 1.98 | 1.65 | 2.30 | 1.93 |
| obs 64 o : ouverture lot entier, N=50 | 2.51 | 2.18 | 3.31 | 2.31 |
| obs 64 o : scellement d'une preuve, lot N=50 | 93.70 | 77.00 | 107.90 | 88.80 |
| obs 64 o : ouverture d'une preuve, lot N=50 | 49.40 | 48.40 | 53.90 | 52.70 |
| state 32 o : signature unitaire (seal) | 18.80 | 18.70 | 22.60 | 22.30 |
| state 32 o : ouverture unitaire (open) | 47.70 | 47.00 | 54.30 | 51.30 |
| state 32 o : scellement lot entier, N=50 | 2.08 | 1.80 | 2.44 | 2.11 |
| state 32 o : ouverture lot entier, N=50 | 2.58 | 2.26 | 3.08 | 2.47 |
| state 32 o : scellement d'une preuve, lot N=50 | 95.60 | 80.80 | 110.10 | 93.10 |
| state 32 o : ouverture d'une preuve, lot N=50 | 49.60 | 48.20 | 56.70 | 52.70 |

Sur les 12 opérations unitaires (signature, ouverture) des six classes de la tranche 1, le rapport T2 / T1 des
médianes est de **0,98 à 1,00** : ni SHA-256 ni les changements de la tranche 2 ne changent le
coût de la signature (18,6 à 18,9 us) ni de l'ouverture unitaire (47,0 à 47,5 us). Les p99 sont
du même ordre (rapport de 0,76 à 1,01). Les 60 opérations de lot, de preuve et de vérification
groupée sont plus rapides en médiane dans 54 cas (rapport médian 0,92 ; de 0,61 à 1,00 ; par exemple
le scellement d'un lot entier de 50 `obs` de 64 o : 1,98 us contre 1,65 us ; la preuve de 50 :
93,7 us contre 77,0 us). La cause probable est SHA-256 (D-087), qui remplace BLAKE3 dans le
hachage des feuilles et des noeuds ; elle n'a pas été isolée (aucune mesure intermédiaire du
seul changement de hachage).

Les quatre variantes de la nouvelle classe `state` à 2 parents, sans équivalent en tranche 1 :

| opération | médiane (us) | p99 (us) |
|---|---|---|
| state2 32 o : ouverture d'une preuve, lot N=10 | 48.10 | 52.60 |
| state2 32 o : ouverture d'une preuve, lot N=50 | 48.30 | 52.60 |
| state2 32 o : ouverture lot entier, N=10 | 6.04 | 6.61 |
| state2 32 o : ouverture lot entier, N=50 | 2.35 | 3.46 |
| state2 32 o : ouverture unitaire (open) | 47.30 | 51.80 |
| state2 32 o : scellement d'une preuve, lot N=10 | 31.40 | 49.60 |
| state2 32 o : scellement d'une preuve, lot N=50 | 85.20 | 98.40 |
| state2 32 o : scellement lot entier, N=10 | 3.25 | 4.17 |
| state2 32 o : scellement lot entier, N=50 | 1.87 | 4.05 |
| state2 32 o : signature unitaire (seal) | 18.80 | 22.40 |
| state2 32 o : vérification groupée open_all, N=10 | 47.51 | 58.81 |
| state2 32 o : vérification groupée open_all, N=50 | 48.38 | 58.10 |

Compression et ouverture des formes compressées, régime établi :

| opération | médiane (us) | p99 (us) |
|---|---|---|
| obs 64 o : compression d'une preuve, nom court, lot N=10 | 0.40 | 0.40 |
| obs 64 o : compression d'une preuve, nom court, lot N=50 | 0.40 | 0.40 |
| obs 64 o : compression lot, nom court, N=10 | 0.21 | 0.26 |
| obs 64 o : compression lot, nom court, N=50 | 0.21 | 0.25 |
| obs 64 o : compression unitaire, nom complet | 0.20 | 0.30 |
| obs 64 o : compression unitaire, nom court | 0.20 | 0.30 |
| obs 64 o : ouverture compressée d'une preuve, nom court, lot N=10 | 53.60 | 57.90 |
| obs 64 o : ouverture compressée d'une preuve, nom court, lot N=50 | 53.90 | 58.50 |
| obs 64 o : ouverture compressée lot, nom court, N=10 | 7.71 | 8.32 |
| obs 64 o : ouverture compressée lot, nom court, N=50 | 7.11 | 12.83 |
| obs 64 o : ouverture compressée unitaire, nom complet | 47.50 | 51.50 |
| obs 64 o : ouverture compressée unitaire, nom court | 47.50 | 56.20 |
| state2 32 o : compression d'une preuve, nom court, lot N=10 | 0.40 | 0.50 |
| state2 32 o : compression d'une preuve, nom court, lot N=50 | 0.40 | 0.50 |
| state2 32 o : compression lot, nom court, N=10 | 0.28 | 0.33 |
| state2 32 o : compression lot, nom court, N=50 | 0.25 | 0.30 |
| state2 32 o : compression unitaire, nom complet | 0.20 | 0.30 |
| state2 32 o : compression unitaire, nom court | 0.30 | 0.30 |
| state2 32 o : ouverture compressée d'une preuve, nom court, lot N=10 | 54.10 | 58.80 |
| state2 32 o : ouverture compressée d'une preuve, nom court, lot N=50 | 54.40 | 58.90 |
| state2 32 o : ouverture compressée lot chaîné, nom court, N=10 | 9.31 | 10.15 |
| state2 32 o : ouverture compressée lot chaîné, nom court, N=50 | 9.21 | 14.70 |
| state2 32 o : ouverture compressée lot, nom court, N=10 | 9.38 | 10.41 |
| state2 32 o : ouverture compressée lot, nom court, N=50 | 9.15 | 14.89 |
| state2 32 o : ouverture compressée unitaire, nom complet | 48.30 | 52.30 |
| state2 32 o : ouverture compressée unitaire, nom court | 48.30 | 52.60 |

Lecture :

- **La compression est négligeable** : 0,2 à 0,4 us par opération, soit au plus environ 2 % de la
  signature (18,6 us). Ces valeurs sont à la résolution du chronomètre (`Instant`, 100 ns sous
  Windows) : lire « moins d'une demi-microseconde ».
- **L'ouverture unitaire compressée coûte celle de l'ouverture canonique** : 47,5 us (nom complet)
  et 49,4 us (nom court) pour l'`obs` de 64 o, contre 47,1 us ; 48,3 us pour le `state` à 2
  parents. Le surplus de l'`obs` est du bruit sur deux graines (médianes par exécution : 47,6 /
  58,95 / 58,0 / 47,8 / 47,5 us ; p99 de 71,7 us) : sur les trois exécutions calmes la médiane
  est de 47,5 à 47,8 us.
  La résolution coûte une signature vérifiée (au plus 16, D-102), pas davantage ici, puisqu'il n'y a
  pas de collision.
- **L'ouverture d'un lot compressé est plus lente que celle d'un lot canonique** : 8,2 à
  9,5 us par entrée à N=10 contre 5,9 à 6,1 us (1,4 à 1,6 fois), 7,1 à 9,3 us à N=50 contre 2,2
  à 2,3 us (3,3 à 4 fois). Le canonique amortit la vérification de la signature sur le lot ;
  le compressé ne baisse pas avec N, ce qui désigne un coût par entrée (résolution, D-104). La
  cause n'a pas été isolée. Ce coût reste très inférieur à l'ouverture unitaire (47 us).

### Les quatre chiffres clés

1. **Surcoût par opération** : `obs` de 64 o, 206 o (142 o de surcoût) en canonique, **161 o
   (97 o)** en compressé à identifiant court, 175 o (111 o) à nom complet. `state` à 2 parents de
   32 o : 245 o (213 o), **163 o (131 o)**, 180 o (148 o). Verdict D-080 : atteinte.
2. **Octets de rattrapage** : non mesurés (hors périmètre de la tranche 2 ; D-096 ne les
   demande pas). Aucun chiffre n'est avancé. Seul le coût d'amorçage est connu qualitativement :
   le premier message d'un auteur ou d'un nom est en forme complète (nom complet 175 o, nom de
   40 o 194 o).
3. **Délai Flash sous charge** : non mesuré (hors périmètre). Le coût CPU de la tranche 2 est
   le même que celui de la tranche 1 : signature 18,6 us, ouverture 47,0 us, compression
   inférieure à 0,5 us (médianes, `obs` de 64 o).
4. **Pertes et reconvergence HYDRIS seul vs avec la brique** : non mesurées (hors
   périmètre). Aucun chiffre n'est avancé.

### Ce que les chiffres disent d'inattendu

- **Le levier SHA-256 ne retire aucun octet** (D-087 : même longueur de condensat). Son effet
  est sur le temps (lots et preuves plus rapides), pas sur la taille.
- **La marge des cas les plus longs est faible** : `obs` de 64 o à nom complet de 40 o, 194 o
  (2 o de marge) ; `state` à 2 parents de 64 o, 195 o (1 o de marge) en forme courte. Au-delà,
  ces formes ne tiennent plus : la cible D-080 est atteinte pour 32 et 64 o, pas pour 256 o
  (354 o pour une `obs`).
- **L'ouverture d'un lot compressé** ne s'amortit pas avec N : 3,3 à 3,9 fois celle d'un lot
  canonique à N=50, et celle d'une preuve compressée coûte 11 % de plus que la canonique (voir
  ci-dessus).
- **Méthode** : sans épinglage des coeurs, la mesure de temps est inexploitable sur ce
  processeur hybride (x5 en cours d'exécution, y compris sur le commit de la tranche 1). Les
  temps de la tranche 1 de ce fichier n'ont pas ce défaut, leur séance étant restée sur les
  coeurs rapides, et la nouvelle mesure de la tranche 1 les confirme à moins de 2 % en unitaire.

## Tranche 2 : essai jetable de l'en-tête Zenoh (D-048)

### Constat

Ce qui est **mesuré**, en boucle locale UDP, avec les réglages de « Conditions » :

- **Fragmentation** : avec le `batch_size` par défaut (65535), un message Zenoh de 200 o de
  données de test part en un seul datagramme, sans fragmentation. Elle apparaît dès que `batch_size`
  est inférieur à 214 (voir plus bas).
- **Octets ajoutés par Zenoh** : de **10 o** par message Zenoh (expression de clé déclarée, sans
  horodatage Zenoh) à **65 o** (expression de clé de 34 caractères en texte, horodatage Zenoh,
  identifiant de 16 o), contre « environ 5 o » attendus (`docs/LIMITES.md`).
- **En-tête de transport complet** (octets ajoutés par Zenoh plus 28 o d'en-têtes UDP et IPv4,
  GLOSSARY) : de 38 o à 93 o. Une trame de lien UDP/IPv4 doit donc offrir **242 o** pour le cas de
  référence (expression de clé courte en texte, sans horodatage Zenoh), de 238 o à 293 o selon le
  cas. Les 214 o du cas de référence sont les octets Zenoh plus les 200 o de données de test, hors UDP et IP.
- **Expression de clé** : elle part en texte dans chaque message Zenoh quand le récepteur déclare
  un abonnement générique (`mx/obs/**`) ; elle est remplacée par un identifiant quand le
  récepteur déclare un abonnement sur l'expression de clé exacte. Côté émetteur,
  `declare_publisher` et `declare_keyexpr` ne changent pas les octets émis.

Ce qui reste **inconnu** et que cet essai ne tranche pas :

- l'abonnement exact côté récepteur dépend de l'adaptateur de la tranche 8 : si l'adaptateur
  s'abonne par motif générique, l'expression de clé part en texte à chaque message ;
- la tenue de la déclaration (donc de l'identifiant) sur un lien qui perd des messages : le proxy
  ne perd rien, rien n'est mesuré ;
- le regroupement de plusieurs messages Zenoh par trame de lien sous charge, TCP et QUIC.

Ces trois points sont renvoyés à la tranche 8 (transport Zenoh). Le gel se fait sur 200 o (D-046)
quel que soit ce résultat. L'orchestrateur conclut, et décide d'alerter ou non l'utilisateur
avant le gel (D-048).

Autre fait mesuré : l'horodatage Zenoh coûte 26 o avec l'identifiant Zenoh aléatoire par défaut
de 16 o, 11 o avec un identifiant de 1 o. Il est désactivé par défaut pour un pair
(`timestamping.enabled.peer: false`).

### Ligne de base

L'essai est un **contrôle** (D-048), pas une comparaison de méthodes : pas de ligne de base
naïve, pas de graines, pas de médiane ni de p99. Les tailles sont déterministes (100 datagrammes
identiques par cas). La référence est le chiffre de veille « environ 5 o d'en-tête minimal »
(`docs/LIMITES.md`, « Ce qui résiste ») : **10 o** ajoutés par Zenoh au minimum, soit 5 o de plus.

### Conditions

- Commit mesuré : `0c0e0493850ab1a4943265eaf3724e45b3795bfa` (ce commit ne contient pas le
  programme d'essai, hors dépôt par D-048 ; seul ce fichier est ajouté).
- Machine : windows x86_64 (Windows 11 Home 10.0.26300) ; CPU `Intel64 Family 6 Model 183
  Stepping 1, GenuineIntel`. Compilateur : `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil
  `release`.
- Zenoh `=1.10.2`, fonctionnalités par défaut plus `unstable` (nécessaire au mode « au mieux »,
  `Reliability::BestEffort`) ; `tokio` 1, fonctionnalités `full`.
- Méthode de comptage : le proxy journalise la taille de chaque datagramme UDP émis par B vers A,
  c'est-à-dire les octets réellement émis par la couche de lien de Zenoh, sans les 28 o
  d'en-tête IPv4 et UDP. Octets ajoutés par Zenoh = taille du datagramme moins 200 o. Un abonné
  avec rappel côté A compte les messages reçus : 100 sur 100 dans chaque cas.

### Octets ajoutés par Zenoh, par message Zenoh (200 o de données de test)

Longueurs témoins : `mx/obs/n1` (9 caractères) et `mx/obs/noeud-1/capteur-a/zone-nord` (34
caractères) ne servent qu'à fixer une longueur d'expression de clé ; elles ne préjugent pas des
expressions réelles (D-049 publie sous une expression de clé par destination). « déclarée » :
abonnement sur l'expression de clé exacte ; « texte » : abonnement `mx/obs/**`. Identifiant :
« 16 o » = défaut, « 1 o » = identifiant Zenoh fixé à un octet. L'en-tête de transport complet
ajoute 28 o (UDP et IPv4).

| expression de clé | forme | horodatage Zenoh | identifiant | datagramme (o) | ajoutés par Zenoh (o) | en-tête de transport complet, UDP/IPv4 (o) |
|---|---|---|---|---|---|---|
| courte (9) | déclarée | non | - | 210 | 10 | 38 |
| courte (9) | texte | non | - | 214 | 14 | 42 |
| courte (9) | déclarée | oui | 16 o | 236 | 36 | 64 |
| courte (9) | texte | oui | 16 o | 240 | 40 | 68 |
| courte (9) | déclarée | oui | 1 o | 221 | 21 | 49 |
| courte (9) | texte | oui | 1 o | 225 | 25 | 53 |
| longue (34) | déclarée | non | - | 210 | 10 | 38 |
| longue (34) | texte | non | - | 239 | 39 | 67 |
| longue (34) | déclarée | oui | 16 o | 236 | 36 | 64 |
| longue (34) | texte | oui | 16 o | 265 | 65 | 93 |
| longue (34) | déclarée | oui | 1 o | 221 | 21 | 49 |
| longue (34) | texte | oui | 1 o | 250 | 50 | 78 |

Lecture, **déduite** des deux longueurs d'expression de clé mesurées (9 et 34 caractères), pas
mesurée sur d'autres longueurs : octets ajoutés par Zenoh = 10 o (déclarée) ou 5 o plus la
longueur de l'expression de clé (texte), plus 26 o ou 11 o d'horodatage Zenoh.

### Trame de lien nécessaire pour 200 o, avec ou sans fragmentation

Cas : expression de clé courte en texte, sans horodatage Zenoh, `batch_size` réglé sur les deux
sessions. Les tailles sont celles des datagrammes UDP, hors en-têtes UDP et IPv4.

| `batch_size` | datagrammes par message Zenoh | octets émis | fragmentation |
|---|---|---|---|
| 65535 (défaut) | 1 de 214 o | 214 | non |
| 214 | 1 de 214 o | 214 | non |
| 213 | 2 : 213 o + 7 o | 220 | oui |
| 200 | 2 : 200 o + 20 o | 220 | oui |

- **Trame de lien nécessaire** : pour un message Zenoh de 200 o, un datagramme de 210 o au
  minimum (expression de clé déclarée, sans horodatage Zenoh), 214 o pour le cas de référence,
  265 o au pire mesuré ; en UDP/IPv4, 28 o de plus (242 o pour le cas de référence). Avec
  `batch_size` = 200, Zenoh fragmente le message Zenoh de 200 o, pour 6 o de plus au total
  (220 o contre 214 o). Cela rejoint la règle de D-046 : l'adaptateur refuse de démarrer si une
  trame de `frame_bytes` plus son en-tête de transport ne passe pas sans fragmentation.
- Le seuil de fragmentation est mesuré pour le cas de référence seul (214 o). Qu'il monte avec
  l'horodatage Zenoh ou une expression de clé plus longue en texte est **déduit** des tailles de
  datagramme du premier tableau, pas mesuré.

### Refaire l'essai

Le code est jeté (D-048) ; cette description doit suffire à le réécrire.

- **Dépendances** : `zenoh = { version = "=1.10.2", features = ["unstable"] }` et
  `tokio = { version = "1", features = ["full"] }`, dans un paquet à part avec son propre
  `[workspace]` vide, hors du dépôt.
- **Deux sessions** A et B, ouvertes par `zenoh::open` dans le même processus, avec ces
  réglages (`Config::insert_json5`, clé puis valeur) :
  - `mode` = `"peer"` ; `scouting/multicast/enabled` = `false` ; `scouting/gossip/enabled` =
    `false` ;
  - A : `listen/endpoints` = `["udp/127.0.0.1:P"]`, `connect/endpoints` = `[]` ;
  - B : `listen/endpoints` = `[]`, `connect/endpoints` = `["udp/127.0.0.1:P+1"]` (le proxy) ;
  - `timestamping/enabled` = `true` ou `false`, valeur scalaire qui remplace le défaut
    `{ router: true, peer: false, client: false }`, sur les deux sessions ;
  - identifiant de 1 o : `id` = `"1a"` pour A et `"1b"` pour B (un octet chacun, deux
    identifiants distincts ; `"0a"` est refusé, zéros de tête interdits) ; sinon `id` absent
    (16 o aléatoires) ;
  - `transport/link/tx/batch_size` = n, uniquement pour les cas de fragmentation, sur les deux
    sessions.
- **Proxy UDP** (même processus) : une prise liée à `127.0.0.1:P+1` et une prise de renvoi
  connectée à `127.0.0.1:P`. Chaque datagramme reçu de B est réémis tel quel, un pour un, vers
  A, après avoir noté sa taille ; chaque datagramme reçu de A est renvoyé à l'adresse de B vue
  en dernier. Aucune perte, aucun regroupement, aucun retard ajouté. Seule la direction B vers A
  est comptée, hors en-têtes IP et UDP.
- **Abonné** sur A, avec rappel qui incrémente un compteur : `declare_subscriber("mx/obs/**")`
  pour la forme « texte », `declare_subscriber` sur l'expression de clé exacte publiée pour la
  forme « déclarée ».
- **Émission** depuis B, après 2 s d'attente de la connexion : forme « texte », `put` de la
  session sur l'expression de clé en texte ; forme « déclarée », `declare_publisher` sur
  l'expression de clé exacte puis `put` du publieur. Dans les deux cas :
  `congestion_control(CongestionControl::Drop)` et `reliability(Reliability::BestEffort)` (mode
  « au mieux »). Données de test : 200 o à `0x5a`. Une seconde d'attente après la déclaration, puis
  le journal du proxy est vidé (les messages d'ouverture et de déclaration ne comptent pas).
- **Mesure** : 100 messages Zenoh, chacun suivi de 5 ms d'attente (un message par datagramme),
  puis 500 ms d'attente ; on relève le nombre de datagrammes par taille et le compteur de A. Un
  processus et des ports neufs par cas.
- **Variantes** : voir les deux tableaux (forme déclarée ou texte, horodatage Zenoh, identifiant
  de 16 o ou de 1 o, `batch_size` 214, 213 et 200). L'expression de clé `declare_keyexpr` côté
  émetteur, essayée avec l'abonnement générique, donne les mêmes tailles que `put` seul.

### Ce que les chiffres disent d'inattendu

- **Déclarer l'expression de clé côté publieur ne change pas les octets** : seul l'abonnement exact du
  récepteur réduit les octets ajoutés par Zenoh. Un adaptateur qui s'abonne par motif générique
  paie l'expression de clé en texte à chaque message Zenoh.
- **Le minimum mesuré (10 o ajoutés par Zenoh) vaut le double du chiffre de veille** (« environ
  5 o »), avant même les 28 o d'UDP et IPv4.

## Tranche 2 : étude HLC des faux rejets sous partition longue (L-4, D-090)

### Verdict

**L'estimation de `docs/LIMITES.md` (L-4) est trop optimiste d'un facteur 2 environ sur le délai.**
Elle annonce « environ 3 jours » avant que deux nœuds honnêtes dépassent 5 s d'écart. Le calcul
ne compte la dérive que d'une horloge ; or **les deux dérivent** : à ±20 ppm l'écart maximal est de
2 × 20 ppm, soit 3,46 s par jour, et le plafond de 5 000 ms est franchi dès **1,45 jour**. Mesuré :

- à ±20 ppm, **0 faux rejet à 1 jour** (borne dure : 3 456 ms), mais **à 2 jours** 3,33 % des
  paires (émetteur, récepteur) honnêtes sont rejetées (médiane ; p99 10,83 %) et 18,75 % des
  émetteurs ont au moins une écriture honnête rejetée (médiane ; p99 50 %) ;
- à 3 jours (le chiffre de L-4) : 13,33 % des paires (p99 21,67 %), 43,75 % des émetteurs ;
- à 10 jours : 37,08 % des paires (p99 40,42 %), 81,25 % des émetteurs (p99 93,75 %) ;
- le taux plafonne (environ 45 % à ±50 ppm) parce que la dérive est bornée : un nœud n'est rejeté
  que par les pairs plus lents que lui d'au moins 5 s.

**Contagion : l'avance se propage, mais l'effet dominant est le faux rejet, pas la propagation.**
Un pair qui envoie l'HLC le plus avancé admis (maintenant + 5 000 ms) à un seul nœud honnête lui
donne **5 000 ms d'avance** (médiane et p99, à toute durée) ; sans dérive, elle atteint les 15
autres nœuds. Dès que les horloges diffèrent d'une milliseconde, tout récepteur plus lent rejette
ce nœud : l'avance touche moins de nœuds (médiane 7 sur 15 à 1 jour et ±5 ppm, 1 sur 15 à 4 jours
et ±20 ppm) et le taux de faux rejets monte, de **0 % à 12,79 %** des paires à 1 jour et ±5 ppm
(p99 18,89 %). Le plafond de 5 000 ms ne laisse donc pas de marge : un nœud honnête qui a repris
une avance de 4,9 s (médiane de l'avance honnête maximale dès 2 jours à ±20 ppm : 4 920 ms)
n'en a plus contre le pair suivant.

### Ligne de base

Pas de ligne de base naïve : la mesure porte sur la règle actuelle (plafond fixe de 5 000 ms,
`DEFAULT_MAX_DRIFT_MS`). Aucune règle n'est changée ; la règle est décidée en tranche 4 avec ces
chiffres (D-090). Pour la contagion, la ligne de base est le **témoin** : mêmes horloges, mêmes
graines, sans le pair en avance (colonnes « sans »). Les « rejets sans » du témoin portent sur 3
rondes, où l'avance honnête s'accumule : ils dépassent le taux du premier échange (premier
tableau) quand les écarts sont grands.

### Conditions

- Commit mesuré : `825303384482ec6f6f8e08b6d4dcd9117451ab76` (arbre propre ; le script de rejeu
  est dans ce commit, ce fichier est ajouté après).
- Machine : windows x86_64, 28 threads logiques. Compilateur : `rustc 1.100.0 (0ef1bc386
  2026-11-09)`, profil `release`.
- Rejeu : `bash scripts/mesures-etude-hlc.sh` (écrit `target/mesures/etude-hlc/etude.txt`, 20 s ;
  équivalent : `cargo run --release -p mx-core --example etude_hlc`). Aucun argument ni variable :
  tout est fixé dans `crates/mx-core/examples/etude_hlc/main.rs`. Deux rejeux donnent des fichiers
  identiques octet pour octet.
- **Graines : 0 à 999** (1 000 graines par ligne). Médiane et p99 sur les 1 000 valeurs par
  graine, au rang le plus proche (médiane = 500e valeur, p99 = 990e). « moy » : moyenne des 1 000
  graines.
- Modèle : 16 nœuds synchronisés à l'instant 0, puis **sans aucune synchronisation** pendant 1 à
  10 jours (0 à 10 pour la contagion). Dérive de chaque nœud constante, tirée uniformément dans
  [-D, +D], D = 5, 20 ou 50 ppm (le tirage ne dépend ni de D ni de la durée : mêmes nœuds, même
  rang de dérive). Horloge locale = temps réel × (1 + dérive), à la milliseconde.
- Faux rejet : à la reprise, chaque nœud écrit (`Hlc::local_write`), puis chacun des 15 autres
  reçoit cet HLC par `Hlc::receive` avec le plafond de 5 000 ms ; `DriftExceeded` est un faux
  rejet (l'écriture est honnête). « Paires » = rejetées / 240 paires ordonnées. « Émetteurs » =
  part des 16 nœuds dont l'écriture est rejetée par au moins un pair. Chaque récepteur part de
  son état après sa propre écriture ; un HLC accepté le fait avancer.
- Contagion : même scénario, mais un pair hostile envoie à **un** nœud honnête tiré au hasard
  l'HLC `maintenant_du_récepteur + 5 000 ms` (accepté, plafond non dépassé), puis **3 rondes**
  d'échanges honnêtes complets et instantanés, comme ci-dessus. « Avance max » = plus grand écart,
  parmi les nœuds, entre les millisecondes de l'HLC et l'horloge locale. « Nœuds touchés » = nœuds
  honnêtes, hors la cible, dont l'HLC dépasse celui du témoin. « Rejets » = paires rejetées sur
  les 3 rondes (720 paires).
- Limites du modèle : dérive linéaire et constante (ni température ni saut d'horloge),
  synchronisation parfaite au départ, une seule reprise, topologie complète sans retard, aucune
  resynchronisation en cours de partition, un seul pair en avance. L'étude dit ce que l'API `Hlc`
  fait de ces horloges ; elle ne dit pas la fréquence réelle des partitions de plusieurs jours.

### Tableaux

#### Faux rejets honnêtes, dérive ±5 ppm

| jours | paires rejetées % méd | p99 | moy | émetteurs rejetés % méd | p99 |
|---|---|---|---|---|---|
| 1 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| 2 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| 3 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| 4 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| 5 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| 6 | 0.00 | 0.83 | 0.06 | 0.00 | 12.50 |
| 7 | 1.25 | 5.83 | 1.46 | 12.50 | 31.25 |
| 8 | 3.33 | 10.83 | 3.75 | 18.75 | 50.00 |
| 9 | 5.83 | 14.58 | 6.24 | 31.25 | 56.25 |
| 10 | 8.33 | 18.33 | 8.73 | 37.50 | 62.50 |

#### Faux rejets honnêtes, dérive ±20 ppm

| jours | paires rejetées % méd | p99 | moy | émetteurs rejetés % méd | p99 |
|---|---|---|---|---|---|
| 1 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 |
| 2 | 3.33 | 10.83 | 3.75 | 18.75 | 50.00 |
| 3 | 13.33 | 21.67 | 13.10 | 43.75 | 68.75 |
| 4 | 20.42 | 26.67 | 20.14 | 56.25 | 81.25 |
| 5 | 25.83 | 30.83 | 25.10 | 68.75 | 87.50 |
| 6 | 29.17 | 34.17 | 28.73 | 68.75 | 87.50 |
| 7 | 31.67 | 35.83 | 31.46 | 75.00 | 93.75 |
| 8 | 34.17 | 37.92 | 33.58 | 75.00 | 93.75 |
| 9 | 35.42 | 39.17 | 35.24 | 81.25 | 93.75 |
| 10 | 37.08 | 40.42 | 36.63 | 81.25 | 93.75 |

#### Faux rejets honnêtes, dérive ±50 ppm

| jours | paires rejetées % méd | p99 | moy | émetteurs rejetés % méd | p99 |
|---|---|---|---|---|---|
| 1 | 8.33 | 18.33 | 8.73 | 37.50 | 62.50 |
| 2 | 25.83 | 30.83 | 25.10 | 68.75 | 87.50 |
| 3 | 32.92 | 37.08 | 32.61 | 75.00 | 93.75 |
| 4 | 37.08 | 40.42 | 36.63 | 81.25 | 93.75 |
| 5 | 39.17 | 42.92 | 39.11 | 81.25 | 93.75 |
| 6 | 41.25 | 44.17 | 40.86 | 87.50 | 93.75 |
| 7 | 42.50 | 45.00 | 42.09 | 87.50 | 93.75 |
| 8 | 43.33 | 45.83 | 43.03 | 87.50 | 93.75 |
| 9 | 44.17 | 46.67 | 43.82 | 87.50 | 93.75 |
| 10 | 44.58 | 47.08 | 44.44 | 87.50 | 93.75 |

#### Contagion d'un pair en avance, dérive ±5 ppm

| jours | avance max sans (ms) méd | p99 | avance max avec (ms) méd | p99 | nœuds touchés /15 méd | p99 | rejets sans % moy | rejets avec % moy | p99 |
|---|---|---|---|---|---|---|---|---|---|
| 0 | 0 | 0 | 5000 | 5000 | 15 | 15 | 0.00 | 0.00 | 0.00 |
| 1 | 770 | 853 | 5000 | 5000 | 7 | 15 | 0.00 | 12.79 | 18.89 |
| 2 | 1541 | 1707 | 5000 | 5000 | 7 | 15 | 0.00 | 12.79 | 18.89 |
| 3 | 2311 | 2560 | 5000 | 5000 | 7 | 15 | 0.00 | 12.79 | 18.89 |
| 4 | 3082 | 3414 | 5000 | 5000 | 7 | 15 | 0.00 | 12.79 | 18.89 |
| 5 | 3852 | 4267 | 5000 | 5000 | 7 | 15 | 0.00 | 12.79 | 18.89 |
| 6 | 4621 | 4991 | 5000 | 5000 | 7 | 15 | 0.57 | 13.06 | 21.11 |
| 7 | 4895 | 4998 | 5000 | 5000 | 5 | 15 | 7.17 | 16.61 | 26.81 |
| 8 | 4920 | 5000 | 5000 | 5000 | 4 | 13 | 13.01 | 20.09 | 29.58 |
| 9 | 4933 | 4999 | 5000 | 5000 | 3 | 12 | 17.59 | 23.01 | 31.81 |
| 10 | 4941 | 4998 | 5000 | 5000 | 2 | 11 | 20.94 | 25.31 | 33.61 |

#### Contagion d'un pair en avance, dérive ±20 ppm

| jours | avance max sans (ms) méd | p99 | avance max avec (ms) méd | p99 | nœuds touchés /15 méd | p99 | rejets sans % moy | rejets avec % moy | p99 |
|---|---|---|---|---|---|---|---|---|---|
| 0 | 0 | 0 | 5000 | 5000 | 15 | 15 | 0.00 | 0.00 | 0.00 |
| 1 | 3082 | 3414 | 5000 | 5000 | 7 | 15 | 0.00 | 12.79 | 18.89 |
| 2 | 4920 | 5000 | 5000 | 5000 | 4 | 13 | 13.01 | 20.09 | 29.58 |
| 3 | 4945 | 4997 | 5000 | 5000 | 2 | 10 | 25.83 | 28.94 | 35.42 |
| 4 | 4935 | 4998 | 5000 | 5000 | 1 | 8 | 31.90 | 33.73 | 38.89 |
| 5 | 4933 | 4994 | 5000 | 5000 | 1 | 7 | 35.16 | 36.41 | 40.42 |
| 6 | 4924 | 4998 | 5000 | 5000 | 1 | 6 | 37.30 | 38.24 | 41.94 |
| 7 | 4911 | 4996 | 5000 | 5000 | 1 | 5 | 38.73 | 39.53 | 43.06 |
| 8 | 4894 | 4991 | 5000 | 5000 | 1 | 5 | 39.79 | 40.50 | 43.89 |
| 9 | 4899 | 4993 | 5000 | 5000 | 1 | 4 | 40.60 | 41.25 | 44.44 |
| 10 | 4890 | 4994 | 5000 | 5000 | 1 | 4 | 41.27 | 41.87 | 45.00 |

#### Contagion d'un pair en avance, dérive ±50 ppm

| jours | avance max sans (ms) méd | p99 | avance max avec (ms) méd | p99 | nœuds touchés /15 méd | p99 | rejets sans % moy | rejets avec % moy | p99 |
|---|---|---|---|---|---|---|---|---|---|
| 0 | 0 | 0 | 5000 | 5000 | 15 | 15 | 0.00 | 0.00 | 0.00 |
| 1 | 4941 | 4998 | 5000 | 5000 | 2 | 11 | 20.94 | 25.31 | 33.61 |
| 2 | 4933 | 4994 | 5000 | 5000 | 1 | 7 | 35.16 | 36.41 | 40.42 |
| 3 | 4899 | 4990 | 5000 | 5000 | 1 | 5 | 39.33 | 40.06 | 43.33 |
| 4 | 4890 | 4994 | 5000 | 5000 | 1 | 4 | 41.27 | 41.87 | 45.00 |
| 5 | 4839 | 4990 | 5000 | 5000 | 0 | 4 | 42.53 | 43.03 | 45.69 |
| 6 | 4796 | 4977 | 5000 | 5000 | 0 | 4 | 43.46 | 43.88 | 46.39 |
| 7 | 4808 | 4990 | 5000 | 5000 | 0 | 4 | 44.18 | 44.54 | 46.94 |
| 8 | 4770 | 4977 | 5000 | 5000 | 0 | 4 | 44.73 | 45.05 | 47.22 |
| 9 | 4782 | 4977 | 5000 | 5000 | 0 | 3 | 45.19 | 45.48 | 47.64 |
| 10 | 4752 | 4968 | 5000 | 5000 | 0 | 3 | 45.59 | 45.87 | 47.92 |
