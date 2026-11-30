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
