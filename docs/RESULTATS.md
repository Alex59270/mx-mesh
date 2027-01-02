# Résultats des mesures

## Classe 0 : état actuel (2027-01-01)

Les sections datées plus bas gardent chaque mesure à sa date ; celle-ci donne la dernière, avec
`#521` et `#715`. `main` : `83bf8093` ; « assemblé » : `71e745f3`. Même machine, même dossier des
sources (la Flash en dépend). Flash : `mesure-taille-classe0.sh`. Pile :
`mesures-mcu.sh`, Renode de l'hôte, pas de carte, cas `8x20`, `12x20`, `20x12` de graine 1.

| classe 0 | `main` | assemblé | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000, D-250) | 446 756 | 433 788 | -12 968 |
| pic de pile, `8x20`, `12x20`, `20x12` (o, plafond 24 576, D-194) | 22 444 | 22 508 | +64 |
| pic de pile, essai de profondeur, 160 passes (o) | 19 420 | 19 460 | +40 |

Aucune de ces passes ne reçoit ni ne redonne une écriture retirée : pour la réception, voir `#521`,
R1 et R3, mesurées avant cet assemblage.

## Registre reçu par un nœud de classe 0 (#704, D-278, 2027-01-02)

Délais **simulés** (`mx-sim`, petit nœud de classe 0, cadence de 15 par seconde, reconnaissance à
un tiers de jeton). Registre de 50 et 200 opérations : 50 et 250 kbit/s et 1 Mbit/s, 0 et 10 % de
pertes, 1 et 4 voisins, graines 101 à 110 (240 passes par cas). Registre de 32 opérations : 50 et
250 kbit/s et 1 Mbit/s, sans perte, un seul voisin, graines 101 à 120 (60 passes par cas).
« Reçu » : passes où le nœud finit par tenir tout le registre ; « avant » : sans #704.

| cas | avant : reçu | après : reçu | après : médiane | après : p99 | après : pire |
|---|---:|---:|---:|---:|---:|
| une révocation manquante, 50 et 200 | 146/240 | 240/240 | 130 s | 340 s | 430 s |
| une révocation manquante, 32 | 52/60 | 60/60 | 0,2 s | 280 s | 280 s |
| nœud neuf, 50 et 200 | 67/240 | 240/240 | 320 s | 760 s | 1 120 s |
| nœud neuf, 32 | 20/60 | 60/60 | 220 s | 310 s | 310 s |

La révocation manquante de 50 et 200 opérations, par cas (mêmes passes, 60 par ligne) : 94 passes
sur 240 en moins de 10 s. Les cas lents attendent un renvoi ; le nombre de voisins, la taille du
registre et le débit comptent.

| voisins | opérations | médiane | 9e décile | pire | reçue en moins de 10 s |
|---:|---:|---:|---:|---:|---:|
| 1 | 50 | 0,4 s | 280 s | 310 s | 49/60 |
| 1 | 200 | 160 s | 280 s | 430 s | 28/60 |
| 4 | 50 | 130 s | 130 s | 250 s | 11/60 |
| 4 | 200 | 150 s | 150 s | 270 s | 6/60 |

Avec un seul voisin et 200 opérations, le débit sépare les passes : 20/20 en moins de 10 s à
50 kbit/s (médiane 2,7 s), 4/20 à 250 kbit/s et à 1 Mbit/s (médiane 280 s).

Une alerte `Flash` écrite pendant un envoi n'attend pas sa fin (simulé) : au plus 1,2 s pendant
l'amorçage à pleine vitesse, et 100 ms pendant un envoi cadencé (`registry_class0`, 6 alertes,
1 Mbit/s, 200 opérations).

Flash et pile **mesurées** (même machine, même dossier des sources ; Renode, pas de carte ; cas
`8x20`, `12x20`, `20x12` de graine 1).

| classe 0 | `main` | reconnaissance | et cadence |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000) | 436 448 | 439 696 | 440 332 |
| pic de pile (o, plafond 24 576) | 22 628 | 22 708 | 22 740 |

## Tranche 1 : surcoût du format v1 en forme canonique (D-033, D-037)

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

- Commit mesuré : `024d3dde18cf0eadf3d52feea1a97e1ae484daeb` (arbre propre, branche
  `issue-87-mesure-tranche-2` rebasée sur `aa98c47` : D-105, D-083 et `docs/FORMAT.md` y sont).
  Le commit suivant n'ajoute que ce fichier. Deux mesures précédentes, sur `47a6486` et sur
  `5d2d8cb` (avant D-083, #131), donnent les mêmes tailles et les mêmes temps hors ouverture
  (voir « Ce que les chiffres disent d'inattendu »). La branche a été rebasée trois fois :
  `main` bougeait pendant le travail.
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
  `scripts/pin-windows.ps1`) ; les deux bancs (tranche 1 rejouée, tranche 2) sont mesurés ainsi.
  Sur une autre machine, `MX_AFFINITY` doit être adapté ; hors Windows le script appelle
  `cargo bench` tel quel.
- Rejeu : `scripts/mesures-tranche-2.sh` (écrit `target/mesures/tranche-2/tailles.txt`,
  `temps.txt`, `temps-tranche-1.txt`), puis `scripts/comparer-temps.sh` (tableaux Markdown de
  comparaison, tous les temps de la tranche 1 en regard). Durée : environ 15 minutes. Rien d'autre
  ne doit tourner. Les tailles sont déterministes et vérifiées par `cargo test -p mx-crypto --test
  surcout_compressed` ; chaque forme compressée est rouverte et comparée à l'opération d'origine
  avant d'être comptée.
- Périmètre des tableaux : le tableau complet des tailles (3 classes, 3 contenus, noms de 22/24 o
  et de 40 o, lots de 1, 10 et 50, preuves) est dans `tailles.txt` ; ne sont reproduits ici que les
  opérations de D-033 qui servent au verdict (`obs` de 64 o) et les deux nouvelles (`state`
  à 1 parent, `state` à 2 parents de 32 o).

### Surcoût avant et après chaque levier

Enveloppe en octets, en signature unitaire, nom de référence (22 o pour l'`obs`, 24 o pour le
`state`). Chaque colonne retire le levier de son titre de la précédente ; l'ordre est celui de
D-096. Les octets de chaque levier sont isolés par différence sur des `state` de 32 o à 0 et à
2 parents (`state_with_parents`), puis la somme est comparée à la mesure de la forme complète
(une colonne qui ne retombe pas sur la mesure est signalée « ÉCART » ; aucune ne l'est).

| opération | avant (T1) | + SHA-256 (D-087) | + parents tronqués (D-084) | + empreinte d'auteur (D-085) | + identifiant court de nom (D-086) |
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
| obs 64 o : signature unitaire (seal) | 18.70 | 18.50 | 22.30 | 22.00 |
| obs 64 o : ouverture unitaire (open) | 47.00 | 50.90 | 51.50 | 55.30 |
| obs 64 o : scellement lot entier, N=50 | 1.99 | 1.67 | 2.32 | 1.96 |
| obs 64 o : ouverture lot entier, N=50 | 2.51 | 2.27 | 2.70 | 2.47 |
| obs 64 o : scellement d'une preuve, lot N=50 | 93.70 | 77.20 | 112.10 | 88.30 |
| obs 64 o : ouverture d'une preuve, lot N=50 | 49.30 | 52.30 | 53.80 | 56.70 |
| state 32 o : signature unitaire (seal) | 18.80 | 18.70 | 22.40 | 22.20 |
| state 32 o : ouverture unitaire (open) | 47.40 | 50.90 | 51.70 | 56.20 |
| state 32 o : scellement lot entier, N=50 | 2.08 | 1.81 | 2.46 | 2.11 |
| state 32 o : ouverture lot entier, N=50 | 2.59 | 2.35 | 3.09 | 2.51 |
| state 32 o : scellement d'une preuve, lot N=50 | 95.90 | 81.20 | 124.20 | 93.90 |
| state 32 o : ouverture d'une preuve, lot N=50 | 49.40 | 52.10 | 83.30 | 59.60 |

Sur les 12 opérations unitaires (signature, ouverture) des six classes de la tranche 1 :

- **signature : rapport T2 / T1 de 0,99** (18,5 à 18,9 us contre 18,6 à 19,1 us) : ni SHA-256 ni
  les autres changements ne la touchent ;
- **ouverture : rapport de 1,07 à 1,09** (50,8 à 51,4 us contre 46,8 à 47,6 us, soit +3,9 us,
  +8 %), p99 de 0,74 à 1,09 (bruit). Une mesure faite sur `5d2d8cb` donnait 47,0 us : l'ouverture
  s'est donc dégradée de 3,9 us entre ces deux arbres. La seule modification de `mx-crypto` qui
  touche ce chemin est `36aec90` (D-083, #131) : `UsableKey` recomprime le point pour refuser un
  encodage non canonique de la clé publique, à chaque ouverture. Cette attribution est la plus
  probable (diff relu, un seul changement sur le chemin chaud) ; elle n'a pas été isolée par une
  mesure avec et sans ce commit.

Sur les 60 opérations de lot, de preuve et de vérification groupée, le rapport médian est de
0,97 (de 0,73 à 1,09) et 30 sont plus rapides. Le scellement d'un lot entier de 50 `obs` de
64 o passe de 1,99 us à 1,67 us, la preuve de 50 de 93,7 us à 77,2 us (rapports médians de
0,85 et 0,84 sur toutes les classes à N=50) : c'est SHA-256 (D-087), qui remplace BLAKE3 dans <!-- historique: D-087 -->
le hachage des feuilles et des noeuds. Les **ouvertures** de preuve (rapport 1,05 à 1,07) et la
vérification groupée (1,08) vérifient chaque signature et ont la même hausse que l'ouverture
unitaire ; l'ouverture d'un lot entier, qui n'en vérifie qu'une, est à 0,79 (N=50).

Les quatre variantes de la nouvelle classe `state` à 2 parents, sans équivalent en tranche 1 :

| opération | médiane (us) | p99 (us) |
|---|---|---|
| state2 32 o : ouverture d'une preuve, lot N=10 | 52.00 | 56.50 |
| state2 32 o : ouverture d'une preuve, lot N=50 | 52.30 | 56.60 |
| state2 32 o : ouverture lot entier, N=10 | 6.48 | 7.00 |
| state2 32 o : ouverture lot entier, N=50 | 2.44 | 2.65 |
| state2 32 o : ouverture unitaire (open) | 51.10 | 55.70 |
| state2 32 o : scellement d'une preuve, lot N=10 | 32.10 | 36.50 |
| state2 32 o : scellement d'une preuve, lot N=50 | 86.20 | 97.80 |
| state2 32 o : scellement lot entier, N=10 | 3.33 | 3.93 |
| state2 32 o : scellement lot entier, N=50 | 1.89 | 2.20 |
| state2 32 o : signature unitaire (seal) | 18.80 | 22.30 |
| state2 32 o : vérification groupée open_all, N=10 | 51.42 | 52.88 |
| state2 32 o : vérification groupée open_all, N=50 | 52.03 | 52.72 |

Compression et ouverture des formes compressées, régime établi :

| opération | médiane (us) | p99 (us) |
|---|---|---|
| obs 64 o : compression d'une preuve, nom court, lot N=10 | 0.40 | 0.50 |
| obs 64 o : compression d'une preuve, nom court, lot N=50 | 0.40 | 0.50 |
| obs 64 o : compression lot, nom court, N=10 | 0.24 | 0.29 |
| obs 64 o : compression lot, nom court, N=50 | 0.24 | 0.28 |
| obs 64 o : compression unitaire, nom complet | 0.20 | 0.30 |
| obs 64 o : compression unitaire, nom court | 0.20 | 0.30 |
| obs 64 o : ouverture compressée d'une preuve, nom court, lot N=10 | 53.90 | 58.40 |
| obs 64 o : ouverture compressée d'une preuve, nom court, lot N=50 | 53.90 | 58.60 |
| obs 64 o : ouverture compressée lot, nom court, N=10 | 8.21 | 8.79 |
| obs 64 o : ouverture compressée lot, nom court, N=50 | 7.04 | 13.02 |
| obs 64 o : ouverture compressée unitaire, nom complet | 51.30 | 55.70 |
| obs 64 o : ouverture compressée unitaire, nom court | 51.30 | 57.10 |
| state2 32 o : compression d'une preuve, nom court, lot N=10 | 0.50 | 0.80 |
| state2 32 o : compression d'une preuve, nom court, lot N=50 | 0.40 | 0.50 |
| state2 32 o : compression lot, nom court, N=10 | 0.32 | 0.38 |
| state2 32 o : compression lot, nom court, N=50 | 0.28 | 0.34 |
| state2 32 o : compression unitaire, nom complet | 0.20 | 0.30 |
| state2 32 o : compression unitaire, nom court | 0.30 | 0.30 |
| state2 32 o : ouverture compressée d'une preuve, nom court, lot N=10 | 54.20 | 91.10 |
| state2 32 o : ouverture compressée d'une preuve, nom court, lot N=50 | 54.50 | 59.10 |
| state2 32 o : ouverture compressée lot chaîné, nom court, N=10 | 9.64 | 14.37 |
| state2 32 o : ouverture compressée lot chaîné, nom court, N=50 | 9.35 | 15.64 |
| state2 32 o : ouverture compressée lot, nom court, N=10 | 9.79 | 10.74 |
| state2 32 o : ouverture compressée lot, nom court, N=50 | 9.26 | 15.49 |
| state2 32 o : ouverture compressée unitaire, nom complet | 52.00 | 56.50 |
| state2 32 o : ouverture compressée unitaire, nom court | 52.10 | 58.80 |

Lecture :

- **La compression est négligeable** : 0,2 à 0,4 us par opération, soit moins de 2 % de la
  signature (18,5 us). Ces valeurs sont à la résolution du chronomètre (`Instant`, 100 ns sous
  Windows) : lire « moins d'une demi-microseconde ».
- **L'ouverture unitaire compressée coûte celle de l'ouverture canonique** : 51,3 us (nom court
  comme nom complet) pour l'`obs` de 64 o contre 50,9 us ; 52,0 à 52,1 us pour le `state` à 2
  parents contre 51,1 us (+1 %). La résolution coûte une signature vérifiée (au plus 16,
  D-102), pas davantage ici, puisqu'il n'y a pas de collision.
- **L'ouverture d'une preuve compressée** : 53,9 us (`obs`) et 54,2 à 54,5 us (`state` à 2
  parents) contre 52,3 us à N=50, soit +1,6 à +2,2 us (+3 à 4 %).
- **L'ouverture d'un lot compressé est plus lente que celle d'un lot canonique** : 8,2 à
  9,8 us par entrée à N=10 contre 6,3 à 6,5 us (1,3 à 1,5 fois), 7,0 à 9,3 us à N=50 contre 2,3
  à 2,4 us (3,0 à 3,9 fois). Le canonique amortit la vérification de la signature sur le lot ;
  le compressé ne baisse pas avec N, ce qui désigne un coût par entrée (résolution, D-104). La
  cause n'a pas été isolée. Ce coût reste très inférieur à l'ouverture unitaire (51 us).

### Les quatre chiffres clés

1. **Surcoût par opération** : `obs` de 64 o, 206 o (142 o de surcoût) en canonique, **161 o
   (97 o)** en compressé à identifiant court, 175 o (111 o) à nom complet. `state` à 2 parents de
   32 o : 245 o (213 o), **163 o (131 o)**, 180 o (148 o). Verdict D-080 : atteinte.
2. **Octets de rattrapage** : non mesurés (hors périmètre de la tranche 2 ; D-096 ne les
   demande pas). Aucun chiffre n'est avancé. Seul le coût d'amorçage est connu qualitativement :
   le premier message d'un auteur ou d'un nom est en forme complète (nom complet 175 o, nom de
   40 o 194 o).
3. **Délai Flash sous charge** : non mesuré (hors périmètre). Le coût CPU de la tranche 2 est
   presque le même que celui de la tranche 1 : signature 18,5 us, ouverture 50,9 us (47,0 us avant
   le contrôle de canonicité de la clé, voir plus bas), compression inférieure à 0,5 us (médianes,
   `obs` de 64 o).
4. **Pertes et reconvergence HYDRIS seul vs avec la brique** : non mesurées (hors
   périmètre). Aucun chiffre n'est avancé.

### Ce que les chiffres disent d'inattendu

- **Le levier SHA-256 ne retire aucun octet** (D-087 : même longueur de condensat). Son effet
  est sur le temps (scellement des lots et des preuves plus rapide de 15 %), pas sur la taille.
- **La marge des cas les plus longs est faible** : `obs` de 64 o à nom complet de 40 o, 194 o
  (2 o de marge) ; `state` à 2 parents de 64 o, 195 o (1 o de marge) en forme courte. Au-delà,
  ces formes ne tiennent plus : la cible D-080 est atteinte pour 32 et 64 o, pas pour 256 o
  (354 o pour une `obs`).
- **L'ouverture a perdu 3,9 us (+8 %) entre deux arbres de la tranche** : de 47,0 us à 50,9 us,
  probablement par le contrôle de canonicité de la clé publique (D-083, #131), qui dépasse le gain
  de SHA-256 sur l'ouverture d'une preuve (1,05 à 1,07 fois T1). Le coût est mesuré, pas jugé : il
  est petit devant la cible de la tranche (taille), mais il s'ajoute à chaque ouverture.
- **L'ouverture d'un lot compressé** ne s'amortit pas avec N : 3,0 à 3,9 fois celle d'un lot
  canonique à N=50.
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
  cas. Les 214 o du cas de référence sont les octets Zenoh plus les 200 o de données de test, hors
  UDP et IP.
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

- **Déclarer l'expression de clé côté publieur ne change pas les octets** : seul l'abonnement exact
  du récepteur réduit les octets ajoutés par Zenoh. Un adaptateur qui s'abonne par motif générique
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

## Tranche 3 : insertion vérification comprise sur le chemin FrameReceived (D-060, D-119)

### Verdict

**Une affirmation de la version précédente (avant #156) est invalidée, une autre n'est pas
tranchée, et un recul est établi pour le `state` en lot de 50.**

1. **L'anomalie `state2` N = 1 (#159) est toujours sans défaut de code, mais son explication par
   la machine n'est pas reconfirmée : le ralentissement ne s'est pas produit.** Rejoués en deux
   séances, le banc `anomalie` donne 54,5 us épinglé et 54,6 à 55,4 us **sans** épinglage ni
   priorité haute, plat sur 30 s (`anomalie-phases-libre.txt`). La version précédente voyait une
   marche à ~345 us après ~3 s dans ce même cas. Le code n'y est pour rien dans les deux
   situations (une combinaison, une vérification, 54,5 us) ; que la marche vienne du
   planificateur Windows reste l'explication la plus probable, mais elle ne se vérifie plus
   aujourd'hui, et l'avertissement « tout `cargo bench` sans priorité haute est inexploitable »
   n'est **pas confirmé** par ce rejeu. Le script épingle toujours : c'est la précaution à garder.
2. **« Le moteur ajoute 2 à 3 us, 4 à 7 % en formes 0 et 2 » : non tranché.** Sur `main` (3c2a70b,
   #156 et #172 fusionnés) le moteur ajoute +1,8 à +4,2 us en forme 0 et +2,3 à +5,1 us en forme 2,
   selon la séance (3 à 10 %). La séance 1, hors cellules écartées (voir « Séances »), reste proche
   de l'ancienne mesure (forme 0 : +1,8 à +3,3 us contre +2,2 à +2,8) ; la séance 2 est plus haute.
   Comme une même cellule varie de 1 à 3 us d'une séance à l'autre sans changement de code, une
   hausse n'est ni établie ni écartée pour les formes 0 et 2. **Seul le `state` en lot de 50 a
   reculé, dans les deux séances** : environ 173 000 et 175 000 ops/s contre 229 000.

Sur le sujet de la tranche, le résultat reste : **la signature domine en forme 0 et en forme 2
(51 à 52 us sur 54 à 57), et seul le lot de 50 rend le moteur significatif.** Le moteur insère
**17 400 à 18 400 ops/s en forme 0 et en forme 2** (séance 2 ; 16 200 à 18 400 en
séance 1, cellules écartées exclues), **173 000 à 226 000 ops/s en lot de 50**
(12 fois plus en `obs`, 10 fois en `state`) ; la forme 2 ne gagne rien sur la forme 0 (une
preuve = une vérification de signature entière).

### Ligne de base

L'ouverture `mx-crypto` seule, sur l'enveloppe déjà décodée (D-119) : `open` (forme 0),
`open_batch` (forme 1), `open_proof` (forme 2), mêmes opérations, mêmes graines. Une ligne
intermédiaire, `decode+base`, ajoute `decode_frame` de `mx-engine` pour séparer le décodage de la
trame du reste du moteur. Il n'y a pas de ligne de base « naïve » à part : D-119 fixe la
comparaison moteur / ouverture seule.

### Conditions

- Commit mesuré : `3c2a70ba20060b9c2f73fd3b15cfc45689552edf` (`main` après #199 et #200, arbre
  propre, relevé par le banc : `arbre modifié : non`). #156, #171 et #172 sont fusionnés : le moteur
  garde des opérations en attente de parents (D-123) ; le chemin mesuré n'en contient aucune.
- Banc : `crates/mx-sim/benches/insertion.rs` ; `crates/mx-sim/benches/anomalie.rs` pour
  l'anomalie. Aucun fichier du cœur touché.
- Machine : windows x86_64 (10.0.26300), Intel Core i7-14700HX, 28 threads logiques,
  `rustc 1.100.0`,
  `ed25519-dalek` 3 (`fast` + `zeroize`). Banc lancé par `scripts/pin-windows.ps1` (priorité haute,
  masque `0x5555`, coeurs performants). Condition visée : aucune autre charge sur la machine ; le
  script ne le vérifie pas, et la perturbation de la séance 1 n'est pas expliquée.
- Ancienne mesure (celle que cette section remplace) : commit `a90e22d` (banc d'insertion, #159),
  section visible dans l'historique de `docs/RESULTATS.md`.
- Note du 2026-12-29 (#664) : **les chiffres `state` d'insertion de la tranche 3, rejeux compris,
  ne se comparent pas directement à ceux du banc actuel.** Ils portaient sur un contenu brut de
  64 o, que le moteur refuse aujourd'hui (`NonCanonical`) ; le banc met désormais dans chaque
  `state` une mutation registre canonique de ces 64 o, soit 68 o. Les `obs` restent à 64 o. Aucune
  nouvelle campagne n'a été faite.
- Données : contenu de 64 o ; `obs` sur `/t1/c42/obs/track/7f3a`, `state` en chaîne (chaque `state`
  a pour parent le précédent) sur `/t1/c42/state/track/7f3a` ; HLC de 2026-01-01 et `now` égal à cet
  instant ; N opérations d'un même auteur enrôlé. Forme 0 : N trames unitaires, N appels de
  `handle`. Forme 1 : une trame de lot. Forme 2 : N trames de preuve. Aucune trame limitée à 200 o.
- Mesure : un moteur neuf (registre, `MemStore` vide, dictionnaire, horloge) avant chaque mesure,
  hors chronométrage ; événements clonés hors chronométrage ; le banc vérifie que chaque opération
  est `Inserted`. Temps = durée du groupe / N. **5 exécutions de 1 000 mesures, une graine par
  exécution (`0x07` à `0x0b`)** ; médiane et p99 sur les 5 000 mesures regroupées ; ops/s = 1 /
  temps par opération (le « p99 » en ops/s est le débit au temps p99).
- Commande : `bash scripts/mesures-tranche-3.sh [sortie]` (défaut `target/mesures/tranche-3` ;
  réglages par défaut `MX_RUNS=5`, `MX_MEASURES=1000`, `MX_SECONDS=30`, `MX_AFFINITY=21845`), puis
  `bash scripts/tableaux-tranche-3.sh <sortie>/insertion.txt`. Environ 5 minutes par séance.

### Séances

Deux séances complètes, même commit, même commande, l'une après l'autre. **Le tableau ci-dessous
est la séance 2, retenue après coup** parce que la séance 1 a une ligne de base visiblement
perturbée : **toute la cellule `obs` forme 2 l'est, moteur compris** (base de 62,9 à 70,4 us contre
51 à 52 us partout ailleurs ; moteur de 72,3 et 74,2 us à N = 1 et 10, contre environ 55 ; p99 de la
base de 111 à 138 us), d'où un « moteur plus rapide que la base » à N = 50 (-14 %), qui n'a pas de
sens. Ces trois cellules sont écartées des plages des chiffres clés, comme les deux cellules de la
forme 1 à N = 1 de la séance 1 (+7,9 et +8,1 us contre +3,7 et +4,2 us en séance 2). Les autres
cellules de la séance 1 sont plus proches de l'ancienne mesure (forme 0 : +1,8 à +3,3 us). Les
sorties brutes de la séance 1 ne sont pas dans le dépôt (`target/mesures/` est ignoré par git) :
elles restent dans le `target/mesures/tranche-3` du worktree de mesure ; seule la comparaison
ci-dessous les résume. L'écart moteur / base d'une même cellule varie donc de 1 à 3 us d'une
séance à l'autre sans changement de code, comme déjà vu en tranche 3 (2,1 à
6,7 us) : cause non établie. Comparaison des deux séances (us par opération, médianes) :

| classe | forme | N | moteur, séance 1 | moteur, séance 2 | écart, séance 1 | écart, séance 2 |
|---|---|---|---|---|---|---|
| obs | 0 | 1 | 54.50 | 55.00 | +2.00 (+4 %) | +4.00 (+8 %) |
| obs | 0 | 10 | 54.53 | 54.27 | +2.12 (+4 %) | +3.15 (+6 %) |
| obs | 0 | 50 | 55.03 | 54.85 | +2.13 (+4 %) | +3.13 (+6 %) |
| obs | 1 | 1 | 60.00 | 55.80 | +8.10 (+16 %) | +4.20 (+8 %) |
| obs | 1 | 10 | 9.12 | 8.59 | +2.80 (+44 %) | +2.29 (+36 %) |
| obs | 1 | 50 | 4.54 | 4.43 | +1.96 (+76 %) | +2.14 (+93 %) |
| obs | 2 | 1 | 72.30 | 55.30 | +9.40 (+15 %) | +4.00 (+8 %) |
| obs | 2 | 10 | 74.15 | 55.93 | +3.75 (+5 %) | +3.84 (+7 %) |
| obs | 2 | 50 | 60.76 | 56.58 | -9.68 (-14 %) | +4.14 (+8 %) |
| state | 0 | 1 | 54.30 | 54.30 | +1.80 (+3 %) | +3.30 (+6 %) |
| state | 0 | 10 | 54.98 | 54.80 | +2.47 (+5 %) | +3.61 (+7 %) |
| state | 0 | 50 | 56.29 | 56.08 | +3.27 (+6 %) | +4.23 (+8 %) |
| state | 1 | 1 | 59.90 | 55.30 | +7.90 (+15 %) | +3.70 (+7 %) |
| state | 1 | 10 | 9.70 | 9.07 | +3.30 (+52 %) | +2.69 (+42 %) |
| state | 1 | 50 | 5.79 | 5.71 | +3.08 (+114 %) | +3.31 (+138 %) |
| state | 2 | 1 | 58.70 | 54.80 | +2.30 (+4 %) | +3.40 (+7 %) |
| state | 2 | 10 | 60.33 | 56.26 | +3.43 (+6 %) | +4.34 (+8 %) |
| state | 2 | 50 | 61.87 | 57.56 | +4.46 (+8 %) | +5.13 (+10 %) |

### Ops/s d'insertion, moteur contre ligne de base (séance 2)

Temps par opération (us) et débit d'insertion (ops/s = 1 / temps).

| classe | forme | N | base méd | moteur méd | écart méd | base p99 | moteur p99 | ops/s base (méd) | ops/s moteur (méd) | ops/s moteur (p99) |
|---|---|---|---|---|---|---|---|---|---|---|
| obs | 0 | 1 | 51.00 | 55.00 | +4.00 (+8 %) | 56.50 | 60.10 | 19608 | 18182 | 16639 |
| obs | 0 | 10 | 51.12 | 54.27 | +3.15 (+6 %) | 57.17 | 61.24 | 19562 | 18426 | 16329 |
| obs | 0 | 50 | 51.72 | 54.85 | +3.13 (+6 %) | 54.88 | 60.61 | 19335 | 18232 | 16499 |
| obs | 1 | 1 | 51.60 | 55.80 | +4.20 (+8 %) | 56.30 | 60.90 | 19380 | 17921 | 16420 |
| obs | 1 | 10 | 6.30 | 8.59 | +2.29 (+36 %) | 6.82 | 9.22 | 158730 | 116414 | 108460 |
| obs | 1 | 50 | 2.29 | 4.43 | +2.14 (+93 %) | 3.40 | 5.54 | 436681 | 225734 | 180505 |
| obs | 2 | 1 | 51.30 | 55.30 | +4.00 (+8 %) | 56.00 | 61.10 | 19493 | 18083 | 16367 |
| obs | 2 | 10 | 52.09 | 55.93 | +3.84 (+7 %) | 56.23 | 68.31 | 19198 | 17879 | 14639 |
| obs | 2 | 50 | 52.44 | 56.58 | +4.14 (+8 %) | 55.71 | 61.64 | 19069 | 17674 | 16223 |
| state | 0 | 1 | 51.00 | 54.30 | +3.30 (+6 %) | 55.50 | 59.10 | 19608 | 18416 | 16920 |
| state | 0 | 10 | 51.19 | 54.80 | +3.61 (+7 %) | 54.19 | 58.22 | 19535 | 18248 | 17176 |
| state | 0 | 50 | 51.85 | 56.08 | +4.23 (+8 %) | 54.58 | 61.15 | 19286 | 17832 | 16353 |
| state | 1 | 1 | 51.60 | 55.30 | +3.70 (+7 %) | 56.00 | 59.80 | 19380 | 18083 | 16722 |
| state | 1 | 10 | 6.38 | 9.07 | +2.69 (+42 %) | 6.85 | 9.68 | 156740 | 110254 | 103306 |
| state | 1 | 50 | 2.40 | 5.71 | +3.31 (+138 %) | 2.61 | 7.61 | 416667 | 175131 | 131406 |
| state | 2 | 1 | 51.40 | 54.80 | +3.40 (+7 %) | 55.80 | 59.60 | 19455 | 18248 | 16779 |
| state | 2 | 10 | 51.92 | 56.26 | +4.34 (+8 %) | 53.74 | 58.53 | 19260 | 17775 | 17085 |
| state | 2 | 50 | 52.43 | 57.56 | +5.13 (+10 %) | 55.97 | 61.35 | 19073 | 17373 | 16300 |

### Où va l'écart moteur / base (séance 2)

Médianes, us par opération.

| classe | forme | N | base | + décodage de la trame | + moteur (reste) | moteur |
|---|---|---|---|---|---|---|
| obs | 0 | 1 | 51.00 | +1.10 | +2.90 | 55.00 |
| obs | 0 | 10 | 51.12 | +1.25 | +1.90 | 54.27 |
| obs | 0 | 50 | 51.72 | +1.27 | +1.86 | 54.85 |
| obs | 1 | 1 | 51.60 | +1.40 | +2.80 | 55.80 |
| obs | 1 | 10 | 6.30 | +0.73 | +1.56 | 8.59 |
| obs | 1 | 50 | 2.29 | +0.65 | +1.49 | 4.43 |
| obs | 2 | 1 | 51.30 | +1.40 | +2.60 | 55.30 |
| obs | 2 | 10 | 52.09 | +1.93 | +1.91 | 55.93 |
| obs | 2 | 50 | 52.44 | +2.32 | +1.82 | 56.58 |
| state | 0 | 1 | 51.00 | +1.20 | +2.10 | 54.30 |
| state | 0 | 10 | 51.19 | +1.41 | +2.20 | 54.80 |
| state | 0 | 50 | 51.85 | +1.42 | +2.81 | 56.08 |
| state | 1 | 1 | 51.60 | +1.40 | +2.30 | 55.30 |
| state | 1 | 10 | 6.38 | +0.87 | +1.82 | 9.07 |
| state | 1 | 50 | 2.40 | +0.84 | +2.47 | 5.71 |
| state | 2 | 1 | 51.40 | +1.40 | +2.00 | 54.80 |
| state | 2 | 10 | 51.92 | +2.06 | +2.28 | 56.26 |
| state | 2 | 50 | 52.43 | +2.40 | +2.73 | 57.56 |

Lecture (séances 1 et 2, médianes) :

- **Décodage de la trame** : 1,1 à 1,6 par trame unitaire, 0,65 à 0,9 par opération en lot, 1,4 à
  2,4 pour une preuve (croît avec N comme le chemin de Merkle). Stable d'une séance à l'autre, et
  proche de l'ancienne mesure.
- **Reste du moteur** : 0,6 à 2,9 us par opération selon la séance (0,6 à 1,8 en séance 1 hors
  cellules perturbées, 1,5 à 2,9 en séance 2). La version précédente donnait 0,9 à 1,6. La part
  qui a grandi n'est pas isolée : les étapes prises une à une (registre, horloge, dictionnaire,
  `MemStore`) ne sont plus relevées par le banc, et aucune ne sépare l'effet de #156 (attente de
  parents, D-123) de celui de #172 (empreinte des trames non vérifiées, D-121). Hypothèse non
  testée : le coût de ces deux fonctions sur le chemin sans parents manquants.
- **`state` en lot** : le seul écart reproductible dans les deux séances. En lot de 50, le `state`
  passe de 229 000 (ancienne mesure) à 173 000 et 175 000 ops/s ; le « reste » du moteur passe de
  1,1 à 2,2 et 2,5 us. L'`obs` en lot de 50 reste proche (243 000 avant, 220 000 et 226 000
  aujourd'hui).
- **Ce qui domine** : en forme 0 et en forme 2, la signature (51 à 52 us sur 54 à 57). En lot de
  50, la signature est amortie à 2,3 à 2,7 us ; décodage plus moteur valent 2,0 à 2,1 us en `obs`
  (autant qu'elle) et 3,1 à 3,3 us en `state` (plus qu'elle) : c'est le seul régime où le moteur
  est un coût significatif.
- **p99** : de 58 à 68 us pour le moteur en forme 0, 1 (N = 1) et 2 en séance 2 ; un p99 isolé se
  lit mal (séance 1 : p99 de 107 à 138 us sur `obs` forme 2, cellule perturbée).

### L'anomalie `state2`, N = 1 (#159) : non reproduite

Boucle : `MX_PHASES=1` sur le banc `anomalie`, médiane par seconde de l'ouverture compressée d'un
lot de N = 1 `state2` pendant 30 s, épinglé (`anomalie-phases-epingle.txt`) puis sans réglage
(`anomalie-phases-libre.txt`, priorité normale).

| séance | épinglé, médiane par seconde (us) | sans réglage, médiane par seconde (us) |
|---|---|---|
| 1 | 54,5 à 54,6 | 54,9 à 55,4 |
| 2 | 54,5 à 54,6 | 54,6 à 54,7 |

- Le banc `anomalie` donne, pour `state2` à 2 parents, `open_compressed_batch` à 54,5 us (`obs` :
  53,8 us), avec 1 appel d'auteur, 1 de nom, 2 de parent, 1 candidat chacun : une seule
  combinaison, une seule vérification. Le code n'explique donc pas 345 us.
- Aucune marche à ~340 us n'est apparue en 2 x 30 s sans réglage. La version précédente en avait vu
  6 sur 6 (priorité normale, après ~3 s). Ce qui a changé sur la machine n'est pas établi.
- Conséquence : les chiffres de la PR #164 restent non fiables en valeur absolue (ils ont été
  relevés sans épinglage et ont montré la marche), mais la cause, planificateur ou autre, ne se
  rejoue plus. Le ticket #159 peut se fermer sur « cause côté machine, non reproductible
  aujourd'hui ».

### Les quatre chiffres clés

1. **Surcoût par opération** (moteur contre ouverture `mx-crypto` seule, médiane, séances 1 et 2) :
   **+1,8 à +4,2 us (3 à 8 %) en forme 0**, **+2,3 à +5,1 us (4 à 10 %) en forme 2**, +2,3 à +3,3 us
   (36 à 52 %) en lot de 10, **+2,0 à +3,3 us (76 à 138 %) en lot de 50** (plages de
   médianes des deux séances, **à l'exclusion** de toute la cellule `obs` forme 2 de la séance 1 et
   des deux cellules forme 1, N = 1 de la séance 1, +7,9 et +8,1 us contre +3,7 et +4,2 us en
   séance 2 : voir « Séances »). Le surcoût en octets sur le fil est celui de la tranche 2 (D-105) :
   cette mesure ne le change pas.
2. **Octets de rattrapage** : non mesurés (hors périmètre de la tranche 3, D-119). Aucun chiffre.
3. **Délai Flash sous charge** : non mesuré (le moteur n'a pas d'ordonnanceur, tranche 5). Seul
   le coût CPU d'une insertion est connu : 54 à 56 us en forme 0 (médiane), p99 58 à 61 us.
4. **Pertes et reconvergence HYDRIS seul vs avec la brique** : non mesurées (hors périmètre).
   Aucun chiffre.

### Ce que les chiffres disent d'inattendu

- **Le lot amortit la signature, pas le moteur.** À N = 50 la signature vaut 2,3 us par opération
  et le moteur autant ou plus : 173 000 à 226 000 ops/s au lieu des 370 000 à 437 000 de
  l'ouverture seule. Le gain du lot sur la forme 0 reste de 10 à 12 fois, mais un travail sur le
  débit d'insertion en lot porte sur le décodage et le journal, pas sur la cryptographie.
- **La forme 2 n'accélère rien** : une preuve vérifie une signature de racine par trame, donc
  autant qu'une opération en forme 0, avec un décodage plus long.
- **Le `state` en lot de 50 a reculé depuis #156 et #172** (229 000 puis 173 000 et 175 000 ops/s,
  dans les deux séances) ; pour les formes 0 et 2, la hausse du surcoût est non tranchée. Cause du
  recul non isolée : un banc des étapes privées de `mx-engine` ou un profileur la donnerait.
- **Méthode** : l'écart d'une séance à l'autre atteint 1 à 3 us sur une même cellule et une base
  peut être perturbée (séance 1, `obs` forme 2). Une seule séance ne suffit pas à lire un écart de
  2 us ; `scripts/mesures-tranche-3.sh` rejoue tout et `anomalie-phases-*.txt` garde la preuve de
  l'état de la machine à chaque séance.
- **Limites de portée** : le chemin mesuré ne contient ni opération en attente de parents (D-123),
  ni formes compressées 3 à 5 au niveau du moteur (leur ouverture est mesurée en tranche 2), ni
  `redb` (store mémoire seul), ni fragmentation de trame.

### Rejeu pré-T4 après #213, #214 et #216 (PR #225, ajout forme compressée 3 sur store 10 000 ops)

#### Verdict

**Deux résultats partiels ou inattendus, rapportés en premier :**

1. **Lot de 50 `state` : amélioration partielle (+4 %), pas encore de retour aux 229 000 ops/s.**
   `state` forme 1 N = 50 passe de **175 131 ops/s** (5,71 us, p99 7,61 us = 131 406 ops/s sur
   `3c2a70b`) à **182 482 ops/s** (5,48 us, p99 7,31 us = 136 799 ops/s). Deux causes expliquent
   l'écart résiduel avec les 229 000 ops/s d'avant #156/#172 (`a90e22d`) :
   - **#215 (PR #223) n'est pas encore fusionnée dans cette branche** : `Engine::ingest` exécute
     toujours `verified.clone()` à chaque opération ingérée ;
   - **`MemStore::heads(&entity)`** est appelé par `mx_dag::insert_detecting` (détection
     d'équivoque, #156) à chaque insertion de `state` et parcourt linéairement tout
     `state_ops[entity]` : sur un lot chaîné de 50 `state` d'une même entité, le coût croît en
     $O(N^2)$ sur la taille du lot. À l'inverse, `obs` forme 1 N = 50 (qui ne passe pas par
     `heads`) progresse de 225 734 à **232 558 ops/s** (4,30 us, p99 5,23 us = 191 205 ops/s).
2. **Forme compressée 3 sur store pré-rempli de 10 000 opérations : aucun goulot sur la résolution
   par préfixe (#213) ni sur le décodage 1 passe (#216), mais un goulot $O(K)$ est découvert dans
   `MemStore::heads` lorsque les 10 000 opérations appartiennent à la même entité.**
   - **Store de 10 000 opérations multi-entités** (9 999 opérations sur des entités distinctes +
     chaîne `state` sur l'entité mesurée ; isole `Store::ops_by_prefix` sur 10 000 entrées) :
     `base` **55,40 us** (18 051 ops/s), `decode+base` **56,40 us** (+1,00 us), `moteur`
     **60,30 us** (**16 584 ops/s**, p99 76,90 us = **13 004 ops/s**). L'écart moteur / base est
     de **+4,90 us (+9 %)**, dans le même ordre de grandeur que la forme 0 (+5 à +7 %) :
     `ops_by_prefix` indexé sur `BTreeSet<OpId>` (#213) et le décodage 1 passe (#216) n'introduisent
     aucun goulot.
   - **Store de 10 000 opérations sur une seule entité** (`state forme 3 (1e) N=1 moteur`) :
     `moteur` **305,80 us** (**3 270 ops/s**, p99 331,40 us = **3 018 ops/s**, soit +245,5 us,
     ×5,1). Ce coût vient de `MemStore::heads` qui filtre linéairement `state_ops[entity]` contre
     `cited` à chaque insertion `state`, pas de la forme 3. Un maintien incrémental des têtes par
     entité dans `MemStore` fait l'objet d'une issue dédiée.

#### Conditions

- Commit mesuré : `264e7b15b88344d94f3e71747b5579855f226dd5` (branche
  `refactor/216-wire-envelope-seam`, inclut #213, #214 et #216 ; n'inclut pas #215 / PR #223).
  Seul `crates/mx-sim/benches/insertion.rs` était modifié pour ajouter la forme 3 sur store de
  10 000 opérations (`arbre modifié : oui`), aucun fichier du cœur touché.
- Machine : windows x86_64, Intel64 Family 6 Model 183 Stepping 1 (Intel Core i7-14700HX, 28
  threads logiques), `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `ed25519-dalek` 3 (`fast` +
  `zeroize`), profil `bench`.
- Épinglage : `scripts/pin-windows.ps1` (priorité haute, masque d'affinité `21845` = `0x5555`).
- Échantillons : **5 graines (`0x07` à `0x0b`)** ; `MX_RUNS=5`, `MX_MEASURES=1000` (5 000 mesures
  regroupées pour les formes 0, 1 et 2), `MX_FORM3_MEASURES=200` (1 000 mesures regroupées pour la
  forme 3 : store pré-rempli de 10 000 opérations par graine puis 200 insertions chaînées forme 3
  à nom court, store croissant de 10 000 à 10 199 opérations ; toutes les insertions vérifiées
  `Ingestion::Inserted` par `check_inserted_form3`). Pour la forme 3, `base` mesure
  `open_compressed` seul avec résolveur `HashMap` / `NameDictionary`, `decode+base` ajoute
  `decode_frame`, `moteur` mesure `Engine::handle(FrameReceived)` sur le store de 10 000
  opérations.
- Commande reproductible (PowerShell, depuis la racine du dépôt) :
  ```powershell
  $env:MX_RUNS = "5"; $env:MX_MEASURES = "1000"; $env:MX_FORM3_MEASURES = "200"
  cargo bench -p mx-sim --bench insertion --no-run
  $exe = (Get-ChildItem target\release -Recurse -Filter "insertion-*.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
  powershell -NoProfile -File scripts\pin-windows.ps1 $exe 21845 | Set-Content -Encoding utf8 target\mesures\tranche-3\insertion.txt
  bash scripts/tableaux-tranche-3.sh target/mesures/tranche-3/insertion.txt
  ```
  Durée observée : 3 min 36 s.

#### Ops/s d'insertion, moteur contre ligne de base (rejeu #216)

Temps par opération (us) et débit d'insertion (ops/s = 1 / temps), médiane et p99 sur les mesures
regroupées des 5 graines. La ligne `state | 3 | 1` correspond au store pré-rempli de 10 000
opérations multi-entités ; la ligne `state (1e) | 3 | 1` au store pré-rempli de 10 000 opérations
sur une seule entité.

| classe | forme | N | base méd | moteur méd | écart méd | base p99 | moteur p99 | ops/s base (méd) | ops/s moteur (méd) | ops/s moteur (p99) |
|---|---|---|---|---|---|---|---|---|---|---|
| obs | 0 | 1 | 51.40 | 54.60 | +3.20 (+6 %) | 56.00 | 59.80 | 19455 | 18315 | 16722 |
| obs | 0 | 10 | 51.53 | 54.17 | +2.64 (+5 %) | 53.93 | 58.67 | 19406 | 18460 | 17044 |
| obs | 0 | 50 | 52.19 | 54.73 | +2.54 (+5 %) | 56.36 | 60.75 | 19161 | 18272 | 16461 |
| obs | 1 | 1 | 52.00 | 55.30 | +3.30 (+6 %) | 56.30 | 63.10 | 19231 | 18083 | 15848 |
| obs | 1 | 10 | 6.32 | 8.53 | +2.21 (+35 %) | 7.11 | 9.29 | 158228 | 117233 | 107643 |
| obs | 1 | 50 | 2.28 | 4.30 | +2.02 (+89 %) | 2.99 | 5.23 | 438596 | 232558 | 191205 |
| obs | 2 | 1 | 51.30 | 55.00 | +3.70 (+7 %) | 55.40 | 59.90 | 19493 | 18182 | 16694 |
| obs | 2 | 10 | 52.04 | 56.29 | +4.25 (+8 %) | 53.98 | 60.65 | 19216 | 17765 | 16488 |
| obs | 2 | 50 | 52.42 | 56.97 | +4.55 (+9 %) | 54.87 | 61.02 | 19077 | 17553 | 16388 |
| state | 0 | 1 | 51.40 | 54.20 | +2.80 (+5 %) | 55.80 | 59.00 | 19455 | 18450 | 16949 |
| state | 0 | 10 | 51.62 | 54.66 | +3.04 (+6 %) | 57.10 | 63.06 | 19372 | 18295 | 15858 |
| state | 0 | 50 | 52.29 | 55.98 | +3.69 (+7 %) | 55.62 | 61.31 | 19124 | 17864 | 16311 |
| state | 1 | 1 | 52.10 | 55.20 | +3.10 (+6 %) | 56.40 | 60.90 | 19194 | 18116 | 16420 |
| state | 1 | 10 | 6.42 | 8.85 | +2.43 (+38 %) | 7.00 | 9.48 | 155763 | 112994 | 105485 |
| state | 1 | 50 | 2.41 | 5.48 | +3.07 (+127 %) | 3.08 | 7.31 | 414938 | 182482 | 136799 |
| state | 2 | 1 | 51.40 | 54.90 | +3.50 (+7 %) | 55.80 | 59.80 | 19455 | 18215 | 16722 |
| state | 2 | 10 | 51.89 | 56.22 | +4.33 (+8 %) | 54.27 | 58.81 | 19272 | 17787 | 17004 |
| state | 2 | 50 | 52.41 | 57.61 | +5.20 (+10 %) | 54.76 | 61.71 | 19080 | 17358 | 16205 |
| state | 3 | 1 | 55.40 | 60.30 | +4.90 (+9 %) | 77.30 | 76.90 | 18051 | 16584 | 13004 |
| state (1e) | 3 | 1 | 55.40 | 305.80 | +250.40 (+452 %) | 77.30 | 331.40 | 18051 | 3270 | 3018 |

#### Décomposition de l'écart moteur / base (rejeu #216)

Médianes, us par opération.

| classe | forme | N | base | + décodage de la trame | + moteur (reste) | moteur |
|---|---|---|---|---|---|---|
| obs | 0 | 1 | 51.40 | +1.10 | +2.10 | 54.60 |
| obs | 0 | 10 | 51.53 | +1.23 | +1.41 | 54.17 |
| obs | 0 | 50 | 52.19 | +1.19 | +1.35 | 54.73 |
| obs | 1 | 1 | 52.00 | +1.30 | +2.00 | 55.30 |
| obs | 1 | 10 | 6.32 | +0.79 | +1.42 | 8.53 |
| obs | 1 | 50 | 2.28 | +0.70 | +1.32 | 4.30 |
| obs | 2 | 1 | 51.30 | +1.40 | +2.30 | 55.00 |
| obs | 2 | 10 | 52.04 | +2.25 | +2.00 | 56.29 |
| obs | 2 | 50 | 52.42 | +2.61 | +1.94 | 56.97 |
| state | 0 | 1 | 51.40 | +1.20 | +1.60 | 54.20 |
| state | 0 | 10 | 51.62 | +1.41 | +1.63 | 54.66 |
| state | 0 | 50 | 52.29 | +1.42 | +2.27 | 55.98 |
| state | 1 | 1 | 52.10 | +1.40 | +1.70 | 55.20 |
| state | 1 | 10 | 6.42 | +0.87 | +1.56 | 8.85 |
| state | 1 | 50 | 2.41 | +0.84 | +2.23 | 5.48 |
| state | 2 | 1 | 51.40 | +1.40 | +2.10 | 54.90 |
| state | 2 | 10 | 51.89 | +2.11 | +2.22 | 56.22 |
| state | 2 | 50 | 52.41 | +2.44 | +2.76 | 57.61 |
| state | 3 | 1 | 55.40 | +1.00 | +3.90 | 60.30 |
| state (1e) | 3 | 1 | 55.40 | +1.00 | +249.40 | 305.80 |

### Rejeu après l'index incrémental des têtes (#231, tranche 4)

#### Verdict

`MemStore::heads` ne coûte plus O(K). Sur le store pré-rempli de 10 000 opérations d'**une seule
entité** (`state forme 3 (1e) N=1 moteur`), l'insertion passe de **384,00 us** (2 604 ops/s, p99
414,00 us = 2 415 ops/s) à **70,20 us** (**14 245 ops/s**, p99 87,80 us = 11 390 ops/s) : ×5,5 plus
rapide en médiane, ×4,7 au p99. Le surcoût de l'entité unique sur l'entité multiple, mesuré dans la
même séance, passe de **×5,0** (384,00 us contre 76,90 us) à **×1,0** (70,20 us contre 70,50 us) :
le goulot O(K) découvert au rejeu pré-T4 est supprimé. Ce rapport est indépendant de la dérive de
la machine entre les deux séances.

Deux réserves :

- **Dérive de la machine entre les deux séances.** Les lignes `obs` et `state` formes 0 à 2, que
  l'index ne touche pas, montent de 54 à 67 us (médiane) entre la séance « avant » et la séance
  « après » (une autre session travaillait sur la machine). Les débits absolus de la séance
  « après » sont donc plutôt bas ; seule la comparaison au sein d'une séance (rapport entité
  unique / entité multiple) est fiable. Le gain absolu
  (384 vers 70 us) est supérieur à la dérive (+13 us).
- **Le lot de 50 `state` chaînés ne bouge pas** : `state forme 1 N = 50` moteur reste à 5,86 us
  (avant) contre 5,98 us (après), dans le bruit. L'hypothèse du rejeu pré-T4 (« $O(N^2)$ sur le lot
  de 50 ») n'est pas confirmée : à 50 opérations par entité le parcours linéaire était déjà
  négligeable ; l'écart restant avec les 229 000 ops/s d'avant #156/#172 a une autre cause.

#### Conditions

- Avant : commit `3c51011` (`origin/main`, arbre propre) ; après : même commit avec l'index des
  têtes (`mx-store-mem`), seule modification du cœur. Banc inchangé :
  `crates/mx-sim/benches/insertion.rs`.
- Machine, compilateur, features et épinglage : identiques au rejeu pré-T4 (windows x86_64, Intel
  Core i7-14700HX, `rustc 1.100.0`, `scripts/pin-windows.ps1`, masque `21845`).
- Échantillons : **5 graines (`0x07` à `0x0b`)**, `MX_RUNS=5`, `MX_MEASURES=1000`,
  `MX_FORM3_MEASURES=200` (1 000 mesures regroupées pour la forme 3 : store pré-rempli de 10 000
  opérations par graine, puis 200 insertions chaînées de forme 3 à nom court, de 10 000 à 10 199
  opérations). Médiane et p99 sur les mesures regroupées.
- Les deux séances se suivent sur la même machine, binaires `bench` compilés avant et après le
  changement ; « avant » d'abord, « après » ensuite (pas d'alternance : voir la réserve).
- Commande (PowerShell, depuis la racine du dépôt), une fois par binaire :
  ```powershell
  $env:MX_RUNS = "5"; $env:MX_MEASURES = "1000"; $env:MX_FORM3_MEASURES = "200"
  cargo bench -p mx-sim --bench insertion --no-run
  $exe = (Get-ChildItem target\release -Recurse -Filter "insertion-*.exe" | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
  powershell -NoProfile -File scripts\pin-windows.ps1 $exe 21845 | Set-Content -Encoding utf8 insertion.txt
  ```

#### Tableau

Temps par opération (us) et débit (ops/s = 1 / temps), moteur (`Engine::handle(FrameReceived)`).

| ligne | avant méd | avant p99 | après méd | après p99 | ops/s avant (méd) | ops/s après (méd) |
|---|---|---|---|---|---|---|
| `state` forme 3, store de 10 000 opérations multi-entités | 76.90 | 86.30 | 70.50 | 84.30 | 13004 | 14184 |
| `state` forme 3, store de 10 000 opérations d'**une** entité | **384.00** | **414.00** | **70.20** | **87.80** | **2604** | **14245** |
| `state` forme 1, N = 50 (même entité) | 5.86 | 10.12 | 5.98 | 8.71 | 170648 | 167336 |
| contrôle : `obs` forme 0, N = 1 (non touché) | 53.90 | 58.60 | 66.60 | 75.10 | 18553 | 15015 |

Médianes par graine de la ligne d'entité unique : avant [383.60 381.35 383.70 388.75 382.45], après
[70.20 70.30 70.20 70.20 70.20] (aucun recouvrement entre les deux séances).

## Tranche 4 : coût du recalcul après révocation à horizon (D-138, D-142)

Mesure d'hôte, non de carte (D-142) : `cargo test --release`, un test jetable (non conservé)
qui reçoit les opérations d'un auteur, puis la révocation d'horizon plus petit que toutes
sauf la première opération de chaque entité, et chronomètre l'événement `FrameReceived` de
la révocation. Une seule exécution, `MemStore`, entités `state` en registre, chaîne causale
de 1 ou 20 opérations ; avec 20, tous les états changent (pire cas de publication).

| entités de l'auteur | opérations par entité | durée de l'événement | actions rendues |
|---|---|---|---|
| 64 | 1 | 0,61 ms | 0 |
| 64 | 20 | 0,56 ms | 64 |
| 1 000 | 1 | 1,77 ms | 0 |
| 1 000 | 20 | 9,11 ms | 1 000 |

Lecture : le coût suit le nombre d'opérations stockées des entités de l'auteur (relecture du
journal et reconstruction du CRDT), pas le nombre d'entités publiées. Le profil de classe 0
retient 64 noms (`EngineConfig::class_0`) : 0,6 ms sur l'hôte pour 64 entités de 20
opérations. Le facteur hôte/microcontrôleur n'est pas mesuré ; à un facteur 100 supposé, 64
entités coûtent de l'ordre de 60 ms et 1 000 entités de 20 opérations près d'une seconde. Le
cache d'états borné de D-142 n'existe pas encore : tant qu'il manque, une classe 0 qui
détient des milliers d'entités d'un même auteur peut geler sur ce recalcul, et un ticket
l'étalera alors sur plusieurs `Tick` (D-138). Aucun gel constaté à la mesure d'hôte : pas de
ticket ouvert par cette PR.
Mise à jour (#241, D-160) : le cache d'états borné existe depuis #239 et la section suivante le
mesure ; avec lui, `T_recalc` est 12 fois plus long (7,1 ms pour 64 entités de 20 opérations) et
le gel est constaté (#275).

## Tranche 4 : profil de classe 0 sur l'hôte et compilation croisée no_std (D-142, D-138, #241)

### Verdict

**Une hypothèse tombe en premier : « le cache d'états borné de la classe 0 ne change que la
mémoire, pas le coût du recalcul de révocation » (D-142 : « le résultat ne dépend pas de la taille
du cache »).** Le résultat n'en dépend pas, mais le temps, si : avec `EngineConfig::class_0()`
(cache
de 8 entités), `T_recalc` est **12 fois plus long** que sans borne, à chaque taille mesurée et dans
les 3 séances (64 entités de 20 opérations : 7,1 ms contre 0,57 ms ; 1 000 : 126 ms contre 10,5 ms).
La première mesure de la section précédente (0,56 ms pour 64 entités) n'avait pas de cache borné.
Le pic de tas passager du recalcul (`M_transitoire`) ne dépend pas du cache : 139 Ko pour 64
entités de l'auteur révoqué, 560 Ko pour 256, soit 2,2 Ko par entité. Le recalcul gèle donc la
classe 0 (critère et seuil ci-dessous) : l'issue #275 est ouverte pour l'étaler (D-138, D-160).

- **Mémoire (`M_moteur`)** : le moteur de classe 0 retient **20,0 Ko** hors journal, que l'auteur
  détienne 64 entités d'une opération, 64 de 20 ou 256 de 20 (20,0 / 20,0 / 20,7 Ko). Sans borne il
  retient 95 Ko (64 entités) et 383 Ko (256) : le cache borné tient sa promesse de mémoire. Le pic
  hors journal (`M_pic - M_journal`) vaut 159 Ko à 64 entités (20,0 Ko retenus + 139 Ko passagers).
- **Débit d'admission (`D_adm`)** : 8 500 à 8 850 trames/s de classe 0 contre 12 800 à 13 800 sans
  plafond, dans l'ordre le plus défavorable au cache (un tour des 64 entités à chaque opération) ;
  dans l'ordre par rafale d'une entité, classe 0 et ligne de base sont **non tranchés** (écart entre
  séances 340 à 1 130 trames/s, écart mesuré de -490 à +360). Un `Tick` qui vérifie 3 trames dure
  213
  à 289 us (`T_tick`) : le plafond de 3 vérifications borne la pause d'un `Tick`.
- **Cache de 8** : conservé, ni confirmé ni infirmé comme optimum. Il n'a aucun effet sur
  l'admission (même `T_adm` de 1 à 32 entités), et sur `T_recalc` il ne paie que s'il couvre
  presque tout l'ensemble actif (8 : 7,0 ms ; 16 : 6,1 ms ; 32 : 4,3 ms ; 64 : 0,59 ms). 64
  entités en
  cache coûtent 96 Ko au lieu de 20 Ko. Voir « Taille du cache ».
- **Compilation croisée no_std** : les 10 crates du cœur se construisent seuls, sans feature par
  défaut, pour `thumbv7em-none-eabihf` (Cortex-M4F) et `thumbv6m-none-eabi` (Cortex-M0, sans CAS
  atomique) : 20 sur 20. La même commande échoue sur un crate non `no_std` (`mx-store-mem`).

### Grandeurs nommées (la tranche 6 les réutilise, D-151)

| nom | définition | unité | où |
|---|---|---|---|
| `T_recalc` | durée de l'événement `FrameReceived` de la révocation, vérification de sa signature comprise, `MemStore`, auteur de `E` entités de `n` opérations, horizon qui garde la première opération de chaque entité | ms | exemple `mesures_classe0` |
| `T_adm` | durée d'admission d'une trame : son `FrameReceived` plus sa part des `Tick` qui suivent | us | idem |
| `T_tick` | durée d'un `Tick` qui traite des trames en attente (classe 0 seulement) | us | idem |
| `D_adm` | débit d'admission : trames admises par seconde de temps d'hôte (`Instant`), une valeur par graine | trames/s | idem |
| `M_pic` | pic de tas au-dessus de l'état de départ, de la première trame à la fin du recalcul | o | outil `tools/mesure-alloc` |
| `M_stable` | tas retenu après l'admission, avant la révocation | o | idem |
| `M_journal` | tas du même journal seul : les mêmes opérations, ouvertes comme le moteur les ouvre, dans un `MemStore` | o | idem |
| `M_moteur` | `M_stable - M_journal` : tas retenu par le moteur hors journal | o | idem |
| `M_transitoire` | `M_pic - M_stable` : surplus passager, ici celui du recalcul | o | idem |

Les opérations sont des registres `state` à parents en chaîne par entité, payload de 16 o. Ordre
`RoundRobin` : une opération de chaque entité, puis la suivante (pire cas du cache LRU). Ordre
`Burst` : toutes celles d'une entité, puis l'entité suivante (meilleur cas). Les trames arrivent
par rafales de 16 (`unverified_wait_capacity` de la classe 0). Avec le plafond de 3 vérifications,
les trames au-delà attendent, puis des `Tick` successifs les traitent jusqu'à ce que le moteur ne
demande plus de `Tick` immédiat. `T_recalc` de la classe 0 est mesuré après un `Tick` à vide : sans
lui, la révocation arrive plafond épuisé et attend le `Tick` suivant (voir « Ce que les chiffres
disent d'inattendu »). Le seuil de gel est provisoire (D-244) : un gel est un seul
événement qui dépasse 100 ms une fois le facteur 100 hôte/microcontrôleur appliqué. Ce facteur
n'est pas mesuré (D-142 : mesure d'hôte, non de carte) ; il est repris de la section précédente.

### Ligne de base

Ligne de base naïve : `EngineConfig::default()` (aucun plafond de vérifications, cache d'états non
borné), mêmes opérations, mêmes graines. Méthode de la tranche : `EngineConfig::class_0()`.

### Conditions

- Commit mesuré : `7a05582d706ba44b05b7ca67fe4399bb0218f64d` (arbre propre ; ce fichier et la
  documentation sont ajoutés après, aucun code ne change).
- Machine : windows x86_64, 28 threads logiques ; CPU `Intel64 Family 6 Model 183 Stepping 1,
  GenuineIntel` ; `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil `release`.
- Temps : banc épinglé par `scripts/pin-windows.ps1` (priorité haute, masque `0x5555`). Un essai
  non épinglé a donné des temps changeant d'un facteur 3 en cours d'exécution (`T_adm` de 59 us
  à 184 us pour deux réglages équivalents, cache de 64 et cache illimité) et n'est pas retenu. Une
  seule mesure par graine et par
  réglage ; médiane et p99 sur les graines (`T_recalc`) ou sur toutes les trames de toutes les
  graines (`T_adm`, `T_tick`).
- Graines : 10 (5 pour 1 000 entités de 20 opérations). La graine change la clé de l'auteur et les
  payloads, donc les signatures ; l'aléa de temps reste celui de la machine. **Le p99 sur 10 (ou 5)
  valeurs est le maximum** : une borne, pas une queue estimée. Pour `D_adm`, plus grand = meilleur :
  le « p99 » est le meilleur cas, la queue lente est dans le p99 de `T_adm`.
- Séances : 3 (`scripts/mesures-seances.sh`), archivées sous `target/mesures/seances-classe0/`
  (non versionné). **Séance 3 perturbée sur les lignes `base` d'admission** (`D_adm` base 12 769
  trames/s contre 13 804 et 13 833 ; `T_adm` base 77,8 us contre 71,9 et 71,7), cause non trouvée ;
  ses sorties sont gardées et comptées dans les écarts. Deux autres jeux ont été écartés et
  gardés : `seances-classe0-invalide` (le banc perdait des trames, voir plus bas) et
  `seances-classe0-avant-correction-journal` (`M_journal` calculé avec des opérations non
  ouvertes).
- Mémoire : `tools/mesure-alloc`, un `GlobalAlloc` de comptage (octets vivants et maximum) qui
  délègue à `System`. Déterministe : les 3 séances donnent des sorties identiques (écart 0).
  Outil hors workspace (voir « Limites »).
- Rejeu complet : `MX_COMMANDE=scripts/mesures-classe0.sh MX_FICHIER=temps.txt MX_SEANCES=3
  scripts/mesures-seances.sh` (de l'ordre de 25 minutes ; `MX_SEEDS`,
  `MX_PART=recalc|admission|cache`,
  `MX_MEMOIRE=0`). Une séance : `scripts/mesures-classe0.sh [dossier]` (écrit `temps.txt` et
  `memoire.txt`). Compilation croisée : `sh scripts/no-std-croise.sh`. Rien de cela n'est dans
  `scripts/ci.sh`.

### T_recalc (ms), médiane par séance S1 / S2 / S3 ; entre crochets, l'écart max - min entre séances

| entités x opérations | ligne de base | classe 0 | rapport |
|---|---|---|---|
| 8 x 20 | 0,15 / 0,12 / 0,14 [0,04] | 0,15 / 0,12 / 0,15 [0,03] | non tranché (écart mesuré 0,00 à 0,01) |
| 64 x 1 | 0,21 / 0,17 / 0,21 [0,04] | 0,27 / 0,23 / 0,28 [0,06] | non tranché (écart mesuré 0,06 à 0,07, entre séances 0,04 à 0,06) |
| 64 x 20 | 0,57 / 0,47 / 0,60 [0,12] | 7,06 / 7,19 / 7,06 [0,13] | x 12 |
| 256 x 20 | 2,38 / 2,48 / 2,39 [0,10] | 30,5 / 31,6 / 30,3 [1,3] | x 13 |
| 1 000 x 1 | 1,96 / 2,01 / 1,94 [0,07] | 2,99 / 2,98 / 2,91 [0,09] | x 1,5 (+1,0 ms, sans action publiée) |
| 1 000 x 20 | 10,5 / 10,5 / 10,7 [0,2] | 125,9 / 126,4 / 124,3 [2,1] | x 12 |

p99 de classe 0, par séance : 64 x 20 : 7,7 / 8,8 / 7,9 (écart 1,1) ; 256 x 20 : 32,2 / 32,8 /
32,0 ;
1 000 x 20 : 135,6 / 130,5 / 127,3 (écart 8,4). Avec 1 000 x 20 et un facteur 100 supposé, le pire
recalcul de classe 0 vaut de l'ordre de 12 s dans un seul événement ; 64 x 20, de l'ordre de 0,7 s.

### Admission, 64 entités x 20 opérations (1 280 trames)

| mesure | ligne de base S1 / S2 / S3 [écart] | classe 0 S1 / S2 / S3 [écart] | lecture |
|---|---|---|---|
| `T_adm` RoundRobin, médiane (us) | 71,9 / 71,7 / 77,8 [6,0] | 105,0 / 105,8 / 108,1 [3,1] | +33 us (+46 %), tranché |
| `T_adm` RoundRobin, p99 (us) | 86 / 104 / 103 [17] | 184 / 229 / 193 [45] | classe 0 plus lente dans chaque séance |
| `D_adm` RoundRobin (trames/s) | 13 804 / 13 833 / 12 769 [1 064] | 8 846 / 8 481 / 8 453 [393] | -36 %, tranché |
| `T_adm` Burst, médiane (us) | 71,9 / 71,4 / 77,6 [6,2] | 73,3 / 73,3 / 74,7 [1,5] | non tranché (+1,4, +1,9, -2,8) |
| `D_adm` Burst (trames/s) | 13 457 / 13 906 / 12 777 [1 129] | 13 200 / 13 542 / 13 269 [342] | non tranché |
| `T_tick` RoundRobin, médiane (us) | | 288,8 / 293,8 / 294,9 [6,1] | p99 577 / 772 / 645 |
| `T_tick` Burst, médiane (us) | | 213,1 / 213,5 / 216,5 [3,4] | p99 625 / 231 / 236 |

Lecture : le coût de la classe 0 vient du cache. Sous `RoundRobin` chaque opération vise une entité
déjà évincée (64 entités, cache de 8) et le moteur la reconstruit depuis le journal (+33 us par
trame, pour des chaînes de 10 opérations en moyenne) ; sous `Burst` le cache sert et le plafond de 3
vérifications ne coûte rien mesurable. Un `Tick` de 3 vérifications dure 213 us (71 us par
signature vérifiée) ; il monte à 289 us quand le cache échoue.

### Mémoire (o, classe 0 ; `base` entre parenthèses pour `M_moteur` et `M_transitoire`)

| entités x opérations | `M_pic` | `M_stable` | `M_journal` | `M_moteur` | `M_transitoire` |
|---|---|---|---|---|---|
| 8 x 20 | 178 493 | 160 118 | 146 572 | 13 546 (12 778) | 18 375 (18 375) |
| 64 x 1 | 146 416 | 138 206 | 118 180 | 20 026 (95 234) | 8 210 (8 234) |
| 64 x 20 | 1 325 789 | 1 186 486 | 1 166 460 | 20 026 (95 234) | 139 207 (139 207) |
| 256 x 20 | 5 244 613 | 4 683 910 | 4 663 164 | 20 746 (382 754) | 559 503 (559 503) |

Le journal est un `MemStore` d'hôte (de l'ordre de 900 o par opération) : il ne représente pas le
stockage d'un microcontrôleur, d'où `M_moteur` et `M_pic - M_journal` pour le budget de RAM. Écart
entre séances : 0 sur chaque ligne. Le p99 de `M_pic` dépasse la médiane de 4 Ko au plus (la taille
des trames varie un peu selon la graine).

### Taille du cache (classe 0, 64 entités x 20 opérations, ordre RoundRobin)

| capacité | `M_moteur` | `T_recalc` médiane S1 / S2 / S3 (ms) | `T_adm` médiane (us) |
|---|---|---|---|
| 1 | 12 242 | 8,19 / 8,11 / 8,27 | 104,2 / 104,4 / 105,8 |
| 2 | 13 354 | 7,64 / 7,90 / 8,30 | |
| 4 | 15 578 | 7,58 / 7,88 / 7,91 | 102,3 / 100,6 / 105,9 |
| **8 (classe 0)** | **20 026** | **6,96 / 7,00 / 7,04** | **104,3 / 104,7 / 106,1** |
| 16 | 32 042 | 6,07 / 6,12 / 6,07 | 104,8 / 106,7 / 106,9 |
| 32 | 52 858 | 4,26 / 4,21 / 4,28 | 107,0 / 101,6 / 106,7 |
| 64 | 96 002 | 0,59 / 0,51 / 0,59 | 73,5 / 73,6 / 74,8 |
| illimité | 96 002 | 0,54 / 0,54 / 0,56 | 73,5 / 73,6 / 74,9 |

Sous l'ordre `Burst` le cache ne change pas `T_adm` (73 us de 1 à illimité). `T_recalc` décroît
presque linéairement avec la part d'entités hors cache (environ 0,11 ms par entité reconstruite) et
chaque entité en cache coûte 1,3 Ko. De 8 à 16 : -13 % pour +12 Ko, plus grand que l'écart entre
séances (0,05 à 0,09 ms) dans les 3 séances. **La valeur 8 reste inchangée** : aucun point
intermédiaire ne se détache, et seul un cache qui couvre l'ensemble actif (64) supprime le surcoût,
pour +76 Ko. Le bon levier est l'étalement du recalcul (#275), pas la taille du cache.

### Compilation croisée no_std

`sh scripts/no-std-croise.sh` : `cargo build --release --target <cible> -p <crate> --no-default-
features`
pour chacun des 10 crates du cœur (`CORE` de `xtask/src/rules.rs`) et chacune des cibles
`thumbv7em-none-eabihf` et `thumbv6m-none-eabi` (installées par `rustup target add`). Résultat : 20
`OK`, 0 `ECHEC`. Preuve que la commande peut échouer : `MX_CRATES=mx-store-mem
MX_CIBLES=thumbv7em-none-eabihf sh scripts/no-std-croise.sh` échoue (46 erreurs, `std` absent).
Le cœur exige `alloc` (D-158, L-18) : la construction pour `thumbv6m-none-eabi` ne dit pas qu'un
Cortex-M0 sans allocateur global est supporté, il ne l'est pas en v1. Ce n'est que la
construction : rien n'est lié ni exécuté, la taille du code et la mesure sur carte sont hors
périmètre.

### Ce que les chiffres disent d'inattendu

- Le cache borné multiplie `T_recalc` par 12 (hypothèse de D-142 invalidée, voir Verdict).
- Le pic de tas du recalcul (2,2 Ko par entité révoquée) est le vrai risque de RAM de la classe 0,
  pas le tas retenu (20 Ko). Cause non investiguée : hypothèse, le recalcul matérialise les états
  et les actions de toutes les entités de l'auteur avant de les rendre.
- Deux erreurs de banc trouvées et corrigées en route (méthode `diagnosing-bugs`, boucle : un test
  d'exemple qui vérifie le nombre d'actions publiées) : (1) la révocation arrivait plafond de 3
  épuisé par le dernier `Tick` et attendait le `Tick` suivant (0 action publiée, `T_recalc`
  trompeur) ; (2) un nombre de `Tick` calculé au lieu d'un `Tick` tant que le moteur en demande
  un laissait des trames en attente, évincées ensuite (60 entités republiées sur 64). Les tests
  `class_0_loses_no_frame_of_a_large_workload` et
  `revocation_republishes_every_entity_that_loses_operations`
  verrouillent les deux ; le banc échoue maintenant (`assert`) si une révocation ne republie pas
  toutes les entités touchées. Une première `M_journal` construite avec des opérations non ouvertes
  faisait croire à 92 o par opération retenus par le moteur : faux, le journal de référence est
  désormais construit comme le moteur l'ouvre.

### Limites

- Mesure d'hôte, non de carte (D-142) : aucun facteur hôte/microcontrôleur mesuré, le facteur 100
  est
  une hypothèse reprise de la section précédente ; le seuil de gel de 100 ms est
  provisoire (D-244).
- Le journal est un `MemStore` ; `redb` et le stockage flash ne sont pas mesurés. Un seul auteur
  révoqué,
  un seul lien, aucune perte : la tranche 6 ajoute la dimension réseau.
- Tailles de recalcul mesurées : 1 280, 5 120 et 20 000 opérations ; D-151 demande 1 000, 10 000 et
  100 000 opérations en tranche 6 : il suffit d'étendre la liste des couples (entités, opérations)
  de
  `recalc()` dans l'exemple.
- `tools/mesure-alloc` est le seul porteur d'un `unsafe impl GlobalAlloc` : hors workspace, comme
  `fuzz/`, parce que `unsafe_code = "forbid"` l'interdit ailleurs. Il n'est pas dans
  `scripts/ci.sh` ni
  dans la CI et peut donc se dégrader sans alerte ; le garder compilable est à décider.

## Tranche 4 : taille d'un delta et croissance des CRDT `state` (D-140, D-060, R-10, L-5, #240)

### Verdict

**Une hypothèse tombe en premier : « l'état des CRDT `state` grossit sans fin » (R-10, L-5) n'est
pas vérifiée à livraison complète.** L'état matérialisé suit les éléments vivants (de 1,5 à 3,3
marqueurs retenus par élément vivant à N = 1 000, p99 jusqu'à 5,2) et plafonne quand l'univers
d'éléments est borné (charge « roulement »). Ce qui grossit sans borne, linéairement, est le
**journal** : de 176 à 211 o par opération, pour 9 à 15 o de contenu, quel que soit le nombre
d'éléments vivants. La croissance de l'état sous un nœud perdu ou un très long retard, que R-10
vise, n'est **pas** mesurée ici (voir « Limites »).

- **Taille d'un delta** (`payload_bytes`, définition ci-dessous) : de 2 % (retrait de clé d'une
  carte) à 10 % (ajout d'un élément à une carte d'ensembles) de l'état publié, médiane ; **un
  registre LWW n'y gagne rien** : le delta fait 1,11 fois l'état (40 o contre 36 o), puisque la
  mutation porte la valeur entière plus son étiquette. Le p99 du rapport d'un retrait vaut 11 : un
  ensemble ou une carte d'un seul élément retiré publie 1 o (`[]`) pour un delta de 11 o.
- **Courbe** : 30 graines, 3 nœuds, 8 entités, 1 000 opérations, livraison complète par injection.
  L'état reconstruit depuis le journal est égal à l'état publié par le moteur sur chaque point de
  chaque graine (la mesure échoue sinon).
- **Écart entre séances : 0** sur les 748 lignes (mesure déterministe : mêmes graines, mêmes
  chiffres), donc chaque chiffre ci-dessous est une conclusion au sens de la règle de jugement.
- **Pas de comparaison aux tranches 1 à 3** : c'est la première mesure de CRDT, il n'y a pas de
  ligne de base antérieure. Seul le coût du journal se rapproche des tranches 1 et 2 : 176 à 211 o
  par opération stockée est l'ordre de grandeur de l'enveloppe unitaire d'un `state` (211 o pour un
  contenu de 32 o en tranche 1).

### Grandeur mesurée : `payload_bytes`

`payload_bytes` est la taille en octets du contenu CBOR d'une mutation (`Mutation::encode`), sans
enveloppe, sans signature ni trame. Elle se compare à la taille de l'état publié
(`Snapshot::value`) de la même entité après la mutation. Elle **ne mesure pas le fil** : le coût
d'un delta sur le fil, enveloppe et trame comprises, est `bytes_tx` (tranche 6, D-152), que la
tranche 6 reprend sans la confondre avec `payload_bytes`. Entrée du glossaire : « Taille de delta ».

Lecture à ne pas faire : un delta de 11 o dans une enveloppe d'environ 200 o (colonne « journal
o / op » ci-dessous) coûte plus qu'un ensemble médian publié de 136 à 154 o. Le gain des deltas
sur le fil dépend de `bytes_tx`, non mesuré ici.

### Ligne de base

Naïve : retransmettre l'état publié entier à chaque mutation (rapport 1,0 par définition). La
méthode : retransmettre le contenu de la mutation seul (`payload_bytes`). Mêmes entités, mêmes
graines pour les deux.

### Conditions

- Commit mesuré : `1ee445b4d9e79b42536ae5196e25fff5ae07b2c6` (arbre propre ; l'exemple et le
  script sont dans ce commit, ce fichier est ajouté après).
- Machine : windows x86_64, 28 threads logiques ; CPU `Intel64 Family 6 Model 183 Stepping 1,
  GenuineIntel`. Compilateur : `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil `release`.
- Rejeu : `scripts/mesures-crdt.sh` (écrit `target/mesures/crdt/mesures.txt`), environ 40 s.
  Plusieurs séances : `MX_COMMANDE=scripts/mesures-crdt.sh MX_FICHIER=mesures.txt
  MX_SEANCES=2 scripts/mesures-seances.sh` (archive sous `target/mesures/seances-<date>/`,
  `comparatif.md`). Deux séances jouées ce jour-là, puis un rejeu sur le commit propre : trois
  sorties identiques ligne à ligne. Aucune séance perturbée, aucune écartée.
- Code : exemple `mx-sim` `mesures_crdt` (`crates/mx-sim/examples/mesures_crdt/`), hors du cœur ;
  aucun code de production n'a été modifié. Variables : `MX_SEEDS` (30), `MX_PART` (`delta` ou
  `croissance`).
- Statistiques : médiane et p99 au rang le plus proche (comme `etude_hlc`). Tailles de delta :
  échantillon regroupé de 30 graines x 1 000 entités. Courbe : une valeur par graine et par
  point, médiane et p99 sur les 30 graines.

#### Delta

- 1 000 entités par graine, 30 graines (graine de l'entité : `seed x 0x9E37 xor famille`).
  Chaque entité est écrite par un seul auteur (chaque mutation a la précédente pour parent), puis
  reçoit une mutation de mesure.
- Registre : valeur de 8 à 64 o, remplacée par une valeur de même taille. Ensemble : 1 à 32
  éléments de 8 o ; ajout d'un élément neuf, ou retrait d'un élément vivant. Carte `map-` : 1 à 32
  clés de 8 o, valeurs de 8 à 32 o ; pose d'une clé neuve, ou retrait d'une clé vivante. Carte
  `mapset-` : 1 à 8 clés de 4 éléments ; ajout d'un élément neuf à une clé, ou retrait d'une clé.
- Les tailles d'état suivent ces tirages : les rapports en dépendent. Le protocole exact du brief
  (D-060) n'est pas documenté plus finement que « 1 000 entités, rapport delta / état complet » ;
  ces choix sont ceux de l'exemple, pas ceux du brief.
- Le delta est mesuré en `payload_bytes` : l'enveloppe de 200 o environ n'y est pas.

#### Courbe

- 3 nœuds sans liens, `Simulation::with_config` avec `EngineConfig::default()`, 1 000 opérations
  par graine, tirées au hasard sur le nœud (3) et sur l'entité (8 : deux registres LWW, deux
  ensembles, deux cartes `map-`, deux cartes `mapset-`). Les nœuds écrivent donc de façon
  concurrente. Toutes les 100 opérations : `run_until_idle`, livraison complète par
  `Simulation::inject`
  (chaque nœud reçoit ce qui lui manque, dans l'ordre des HLC), mesure sur le nœud 0.
- Deux charges. « roulement » : 32 éléments ou clés réutilisés, 40 % de retraits (ou de retraits
  de clé / ôtements) : un univers borné. « croissant » : chaque ajout est un élément neuf, une
  mutation sur trois retire un ancien : l'univers grossit.
- Journal : opérations stockées et octets de leurs enveloppes (`to_envelope().encode()`), toutes
  les opérations de tous les nœuds après livraison. Les `_mx` (enrôlements) sont exclus.
- Éléments vivants : 1 par registre, éléments de la liste publiée pour un ensemble, clés pour une
  carte `map-`, éléments de toutes les clés pour une carte `mapset-`.
- Marqueurs retenus : nombre d'`OpId` que l'état retient (têtes d'un registre, ajouts et retraits
  non couverts), compté au commit `1ee445b` sur le rendu `Debug` de l'état reconstruit. L'exemple
  ne le recalcule plus (il n'analyse plus `Debug`) : les colonnes « marqueurs » ci-dessous sont les
  chiffres de cette première mesure, non rejouables.
- État retenu en octets : l'exemple reconstruit l'état de chaque entité depuis le journal
  (`EntityState::rebuild`, comme le moteur au chargement) et lit `EntityState::retained_bytes`
  (#271) : octets des valeurs, clés, éléments et identifiants retenus, soit `OpId` 32 o, HLC 8 o et
  auteur 32 o par écriture (registre, ajout de carte), `OpId` et HLC seuls par retrait. Le surcoût
  d'allocation des `BTreeMap` n'est pas compté. Somme des 2 entités du type.
- Trames injectées encodées avec un budget de 1 000 o : une opération à 3 parents fait 253 o, au
  delà du budget de 200 o du moteur, qui émet alors la forme compressée. L'injection d'enveloppe
  n'est pas le chemin d'émission du moteur ; le journal mesuré est celui des enveloppes stockées.

### Taille d'un delta, 1 000 entités x 30 graines

| mutation | `payload_bytes` méd | p99 | état publié (o) méd | p99 | rapport méd | p99 | rapport agrégé, 1 000 entités méd | p99 |
|---|---|---|---|---|---|---|---|---|
| lww/pose | 40.0 | 68.0 | 36.0 | 64.0 | 1.111 | 1.375 | 1.103 | 1.107 |
| set/ajout | 11.0 | 11.0 | 154 | 299 | 0.071 | 0.579 | 0.069 | 0.072 |
| set/retrait | 11.0 | 11.0 | 136 | 281 | 0.081 | 11.000 | 0.079 | 0.082 |
| map/pose | 32.0 | 45.0 | 556 | 1071 | 0.058 | 0.544 | 0.058 | 0.060 |
| map/retrait-clé | 11.0 | 11.0 | 485 | 1005 | 0.023 | 11.000 | 0.023 | 0.024 |
| mapset/ajout | 20.0 | 20.0 | 198 | 386 | 0.101 | 0.351 | 0.091 | 0.093 |
| mapset/retrait-clé | 11.0 | 11.0 | 142 | 330 | 0.077 | 11.000 | 0.067 | 0.070 |

« rapport » : `payload_bytes` / état publié après la mutation, par entité. « rapport agrégé » :
somme des `payload_bytes` / somme des états publiés des 1 000 entités d'une graine, médiane et p99
sur les 30 graines. Un rapport agrégé de 0,069 pour l'ajout d'un élément à un ensemble :
retransmettre le delta de chacune des 1 000 entités coûte 6,9 % de leur état complet.

### Courbe de croissance

Médiane (p99) sur 30 graines. Les types sont ceux de 2 entités ; N est le nombre d'opérations
écrites (toutes entités). Les dix points (N = 100 à 1 000) sont dans `mesures.txt` et
`comparatif.md` de l'archive.

#### Charge « roulement » (univers de 32 éléments par entité)

| type | N | vivants | état publié (o) | marqueurs | marqueurs / vivant | journal (ops) | journal (o) | journal o / op | journal o / vivant |
|---|---|---|---|---|---|---|---|---|---|
| lww | 100 | 2.00 (2.00) | 12.0 (12.0) | 6.00 (6.00) | 3.00 (3.00) | 25.0 (32.0) | 4396 (5684) | 176 (178) | 2198 (2842) |
| lww | 500 | 2.00 (2.00) | 12.0 (12.0) | 6.00 (6.00) | 3.00 (3.00) | 121 (142) | 23692 (27556) | 195 (197) | 11846 (13778) |
| lww | 1000 | 2.00 (2.00) | 12.0 (12.0) | 6.00 (6.00) | 3.00 (3.00) | 248 (278) | 49100 (54620) | 198 (200) | 24550 (27310) |
| set | 100 | 13.0 (17.0) | 93.0 (121) | 25.0 (31.0) | 1.80 (2.71) | 26.0 (33.0) | 4684 (6000) | 180 (182) | 348 (520) |
| set | 500 | 34.0 (41.0) | 240 (289) | 71.0 (89.0) | 2.11 (2.61) | 124 (147) | 24740 (29064) | 199 (201) | 724 (830) |
| set | 1000 | 40.0 (49.0) | 282 (347) | 96.0 (106) | 2.42 (2.90) | 251 (274) | 50316 (54980) | 201 (203) | 1248 (1707) |
| map | 100 | 14.0 (19.0) | 212 (287) | 22.0 (32.0) | 1.69 (2.33) | 23.0 (33.0) | 4218 (6154) | 184 (187) | 324 (446) |
| map | 500 | 34.0 (44.0) | 512 (662) | 74.0 (84.0) | 2.09 (2.65) | 125 (143) | 25276 (28984) | 203 (205) | 737 (981) |
| map | 1000 | 38.0 (47.0) | 572 (708) | 95.0 (102) | 2.45 (2.74) | 254 (270) | 52037 (55432) | 206 (207) | 1326 (1537) |
| mapset | 100 | 11.0 (18.0) | 151 (209) | 24.0 (30.0) | 2.07 (4.00) | 24.0 (33.0) | 4544 (6293) | 189 (192) | 411 (787) |
| mapset | 500 | 33.0 (49.0) | 350 (489) | 83.0 (109) | 2.37 (3.26) | 122 (141) | 25552 (29163) | 208 (211) | 753 (1187) |
| mapset | 1000 | 37.0 (53.0) | 369 (508) | 127 (149) | 3.31 (5.18) | 249 (279) | 52629 (58441) | 211 (213) | 1357 (2447) |


#### Charge « croissant » (éléments toujours neufs)

| type | N | vivants | état publié (o) | marqueurs | marqueurs / vivant | journal (ops) | journal (o) | journal o / op | journal o / vivant |
|---|---|---|---|---|---|---|---|---|---|
| lww | 100 | 2.00 (2.00) | 12.0 (12.0) | 6.00 (6.00) | 3.00 (3.00) | 24.0 (34.0) | 4212 (6052) | 176 (178) | 2106 (3026) |
| lww | 500 | 2.00 (2.00) | 12.0 (12.0) | 6.00 (6.00) | 3.00 (3.00) | 122 (144) | 23876 (27924) | 195 (197) | 11938 (13962) |
| lww | 1000 | 2.00 (2.00) | 12.0 (12.0) | 6.00 (6.00) | 3.00 (3.00) | 247 (270) | 48746 (53148) | 198 (199) | 24373 (26574) |
| set | 100 | 16.0 (27.0) | 114 (191) | 23.0 (35.0) | 1.47 (2.08) | 24.0 (35.0) | 4308 (6376) | 180 (182) | 262 (375) |
| set | 500 | 80.0 (94.0) | 564 (662) | 116 (134) | 1.49 (1.62) | 125 (145) | 24928 (28688) | 199 (200) | 318 (350) |
| set | 1000 | 155 (181) | 1089 (1271) | 232 (258) | 1.50 (1.66) | 249 (277) | 50280 (55544) | 201 (203) | 329 (367) |
| map | 100 | 17.0 (26.0) | 257 (392) | 25.0 (33.0) | 1.38 (1.87) | 26.0 (33.0) | 4796 (6182) | 185 (187) | 264 (344) |
| map | 500 | 80.0 (92.0) | 1204 (1384) | 120 (132) | 1.49 (1.79) | 127 (140) | 25866 (28413) | 203 (205) | 322 (398) |
| map | 1000 | 159 (177) | 2389 (2659) | 235 (259) | 1.50 (1.67) | 254 (280) | 52251 (57431) | 206 (208) | 335 (376) |
| mapset | 100 | 11.0 (19.0) | 160 (236) | 24.0 (32.0) | 2.15 (6.00) | 25.0 (37.0) | 4729 (7089) | 189 (192) | 429 (1240) |
| mapset | 500 | 31.0 (53.0) | 332 (517) | 82.0 (106) | 2.66 (3.80) | 124 (155) | 25922 (31960) | 209 (211) | 833 (1364) |
| mapset | 1000 | 39.0 (60.0) | 408 (539) | 127 (159) | 3.15 (5.15) | 247 (279) | 52229 (58541) | 211 (213) | 1345 (2364) |

#### État retenu en octets (#271)

Médiane (p99) sur 30 graines, mêmes graines et mêmes points que ci-dessus ; N = 100, 500 et 1 000
(les dix points sont dans `mesures.txt`). Rejeu : `MX_PART=croissance scripts/mesures-crdt.sh`
(écrit `target/mesures/crdt/mesures.txt`, lignes « état retenu » et « état retenu par vivant »).
L'état publié et les vivants sont inchangés par rapport aux tableaux précédents.

Charge « roulement » :

| type | N | état retenu (o) | état retenu / vivant (o/él) |
|---|---|---|---|
| lww | 100 | 468 (468) | 234 (234) |
| lww | 500 | 468 (468) | 234 (234) |
| lww | 1000 | 468 (468) | 234 (234) |
| set | 100 | 1132 (1396) | 81.2 (122) |
| set | 500 | 3170 (3944) | 94.5 (116) |
| set | 1000 | 4212 (4624) | 106 (129) |
| map | 100 | 1566 (2240) | 117 (148) |
| map | 500 | 4726 (5418) | 133 (158) |
| map | 1000 | 5666 (6358) | 148 (161) |
| mapset | 100 | 1522 (2080) | 136 (233) |
| mapset | 500 | 5544 (6978) | 159 (213) |
| mapset | 1000 | 8292 (9886) | 215 (336) |

Charge « croissant » :

| type | N | état retenu (o) | état retenu / vivant (o/él) |
|---|---|---|---|
| lww | 100 | 468 (468) | 234 (234) |
| lww | 500 | 468 (468) | 234 (234) |
| lww | 1000 | 468 (468) | 234 (234) |
| set | 100 | 1058 (1598) | 67.5 (94.2) |
| set | 500 | 5336 (6152) | 68.4 (74.1) |
| set | 1000 | 10672 (11850) | 69.1 (76.2) |
| map | 100 | 1774 (2500) | 101 (123) |
| map | 500 | 8678 (9504) | 106 (120) |
| map | 1000 | 16920 (18426) | 107 (115) |
| mapset | 100 | 1558 (2138) | 142 (332) |
| mapset | 500 | 5512 (7210) | 178 (244) |
| mapset | 1000 | 8674 (10768) | 220 (352) |

Lecture : l'état retenu grossit comme les éléments vivants (ensemble « croissant » : 1 058 o à
N = 100, 10 672 o à N = 1 000, 69 o par vivant, stable). Sous « roulement », il croît moins vite
que le journal (ensemble : 1 132 o à N = 100, 4 212 o à N = 1 000, 106 o par vivant à N = 1 000).
Il vaut 7 à 39 fois l'état publié (ensemble « roulement », N = 1 000 : 4 212 o contre 282 o) :
l'état publié ne contient ni `OpId`, ni HLC, ni auteur. Un registre LWW retient 468 o pour 2
entités de 12 o publiés, à tout N (3 têtes de 78 o par entité).

### Ce que les chiffres disent

- **Le journal grossit linéairement, pas l'état.** Du point N = 100 à N = 1 000, le nombre
  d'opérations stockées d'un type est multiplié par 10 (ensemble : 26 à 251) ; l'état publié d'un
  ensemble « roulement » par 3 (93 à 282 o) et ses marqueurs par 4 (25 à 96). Chaque point de plus
  coûte 176 à 211 o de journal, 9 à 15 o de contenu : c'est l'enveloppe (D-033), pas le CRDT.
- **Sous charge « croissant », l'état suit les éléments vivants** : 155 éléments vivants,
  232 marqueurs (1,5 par vivant, stable de N = 100 à 1 000) pour l'ensemble. Les retraits laissent
  leur trace (un marqueur par retrait non couvert) : la croissance de l'état est celle de
  l'ensemble des éléments jamais retirés plus celle des retraits, et la livraison complète ne
  compacte rien de plus.
- **Registre LWW** : 6 marqueurs pour 2 entités, soit 3 têtes par entité : une tête par nœud
  qui a écrit sans avoir vu l'autre. Borné par le nombre d'écrivains concurrents, pas par les
  opérations.
- **Carte `mapset-`** : le rapport marqueurs / vivant est le plus haut (3,3 en médiane, 5,2 au
  p99 à N = 1 000, charge « roulement ») : un retrait de clé garde sa trace pour effacer ce qu'un
  réplica en retard ajouterait.
- **Journal par élément vivant** (colonne « journal o / vivant ») : sous « roulement », il grimpe
  de 348 à 1 248 o pour l'ensemble de N = 100 à N = 1 000, car les éléments vivants plafonnent
  alors que le journal continue ; sous « croissant » il se stabilise (262 à 329 o pour l'ensemble),
  car le journal et les vivants croissent ensemble. Le registre, qui n'a qu'une valeur vivante par
  entité, atteint 24 550 o de journal par valeur vivante à N = 1 000.

### Limites

- **Nœud perdu, partition longue : non mesuré.** R-10 parle de marqueurs qu'aucune stabilité
  causale ne compacte quand un nœud est perdu. La courbe livre tout à tous les 100 opérations :
  aucun nœud n'est silencieux. Elle borne donc ce que coûte l'état dans le cas favorable, pas le
  pire. Un scénario à nœud muet (ou à livraison retardée de milliers d'opérations) est à ouvrir
  avant la décision de tranche 7a sur l'horizon de purge (D-140, D-153).
- **Octets de l'état retenu** : mesurés par `retained_bytes` (modèle de comptage dans
  Conditions), pas par l'empreinte mémoire du processus ; le surcoût d'allocation des `BTreeMap`
  n'y est pas.
- 3 nœuds, 8 entités, 1 000 opérations : la courbe n'extrapole pas au-delà. Les deux charges
  sont synthétiques (mêmes taux de retrait pour tous les types) et la taille des éléments est
  fixe (8 o).
- Le coût de CPU du recalcul de l'état n'est pas dans ce ticket (voir la section précédente et
  `docs/RESULTATS.md` tranche 4, révocation).
- Pas de FEC, pas de perte, pas de fil : `bytes_tx` et les pertes sont aux tranches 6 et 10.

## Tranche 5 : recalcul de révocation étalé en classe 0 (D-162, D-160, D-138, #275)

### Verdict

**Le pire événement du recalcul ne dépend plus du nombre d'entités ; le tas passager du recalcul,
non tout à fait.** Avec `EngineConfig::class_0()` (`max_recalc_per_tick` = 8, cache de 8), le pire
événement de la révocation (l'événement `FrameReceived` ou un `Tick` d'étalement, `T_recalc`) dure
**0,81 / 1,39 / 0,86 ms** (médiane, séance 1) pour 64, 256 et 1 000 entités de 20 opérations,
soit **0,81 à 1,20 / 0,83 à 1,39 / 0,84 à 0,99 ms** sur les 3 séances, contre 7,1 / 30,5 / 126 ms
avant l'étalement (#241). Au facteur 100 supposé (non mesuré), 0,81 à 1,39 ms devient 81 à 139 ms,
autour du seuil de gel de 100 ms (D-244) ; **la marge est mince** : le p99 (maximum des
graines) atteint 2,15 ms en séance 2 pour 1 000 entités (215 ms au facteur 100), 2,07 ms en
séance 3 pour 64 entités et 7,33 ms en séance 1 pour 256 entités (points hauts isolés : 0,86 ms de
p99 en séance 2 à 256 entités, 0,84 ms en séance 3 à 1 000). Le budget de 8 est donc à confirmer
par la mesure sur carte (#283). L'attente d'une entité (`N_attente`) vaut `ceil(N / 8)` `Tick` :
8, 32 et 125 pour 64, 256 et 1 000 entités, identique dans les 3 séances.

Le tas passager n'est pas ce que #241 annonçait : son `M_transitoire` est le pic de l'admission,
pas celui du recalcul (#298, D-168). `M_transitoire` (139 Ko à 64 entités, 560 Ko à
256, 2,38 Mo à 1 000) est **identique en ligne de base et en classe 0, à l'octet près** : c'est le
pic de l'admission (croissance du journal `MemStore`), pas celui du recalcul. La grandeur
`M_recalc`, ajoutée ici (pic de la seule révocation et de son recalcul au-dessus du tas retenu
avant elle), vaut 13,3 / 45,1 / 171,6 Ko en ligne de base et **27,2 / 44,0 / 121,1 Ko en classe 0**
pour 64 / 256 / 1 000 entités : environ 120 o par entité de l'auteur, les noms des entités en
attente (le port `Store::entities_by_author` rend toute la liste d'un coup), plus un terme constant
d'environ 25 Ko, la reconstruction d'une entité de 20 opérations hors cache. L'hypothèse de #241
(« le recalcul matérialise les états et les actions de toutes les entités de l'auteur », 2,2 Ko par
entité) est **infirmée** : l'étalement ne réduit pas un pic de 2,2 Ko par entité, il réduit le
temps.
Le terme linéaire restant ne disparaît qu'avec une lecture paginée des entités d'un auteur dans le
port `Store`, hors périmètre de #275.

### Grandeurs nommées

Celles de la section « Tranche 4 : profil de classe 0 » (D-151), plus : `N_attente` (`Tick`
qu'attend
la dernière entité recalculée, 0 sans budget) et `M_recalc` (voir Verdict). `T_recalc` devient le
pire événement du recalcul : la révocation seule sans budget, le plus long de la révocation et des
`Tick` d'étalement avec un budget.

### Ligne de base

`EngineConfig::default()` (aucune limite : recalcul dans l'événement de la révocation), mêmes
opérations, mêmes graines. Méthode : `EngineConfig::class_0()`. Comparaison avec l'état avant #275 :
les chiffres de la section « Tranche 4 : profil de classe 0 ».

### Conditions

- Commit mesuré : `a95f027` (`a95f02764fbba3f1aac51d8269e9fc90003c4643` ; arbre propre ; ce
  fichier et la documentation sont ajoutés après, aucun code ne change).
- Machine : windows x86_64, Intel Core i7-14700HX, 28 threads logiques, `rustc 1.100.0
  (0ef1bc386 2026-11-09)`, profil `release`. Banc de temps épinglé par `scripts/pin-windows.ps1`.
- Graines : 10 (5 pour 1 000 entités de 20 opérations) ; le p99 est le maximum. 3 séances
  (`scripts/mesures-seances.sh`), archivées sous `target/mesures/t275-head/` (non versionné).
  Mémoire : déterministe, les 3 séances et le passage `MX_PART=none` de la seule mémoire
  (`target/mesures/t275-head-mem/`) donnent des sorties identiques (écart 0), `M_recalc` compris.
  Points hauts isolés : séance 1 à 256 entités (médiane 1,39 ms, p99 7,33 ms) et séance 3 à 64
  entités (médiane 1,20 ms, p99 2,07 ms) ; la séance 2 donne 0,81 / 0,83 / 0,99 ms.
- Rejeu :
  `MX_PART=recalc MX_COMMANDE=scripts/mesures-classe0.sh MX_FICHIER=temps.txt MX_SEANCES=3
  scripts/mesures-seances.sh`, et `MX_PART=none scripts/mesures-classe0.sh` pour la seule mémoire.
  Les lignes sont `T_recalc`, `N_attente`, `M_recalc` et `M_transitoire`.

### T_recalc (ms), pire événement de la révocation, médiane S1 / S2 / S3, 20 opérations par entité

| entités | ligne de base | classe 0 (budget 8) | avant #275, classe 0 (#241) |
|---|---|---|---|
| 64 | 0,79 / 0,79 / 0,83 | 0,81 / 0,81 / 1,20 (p99 1,14 / 1,22 / 2,07) | 7,1 |
| 256 | 3,43 / 3,34 / 3,31 | 1,39 / 0,83 / 0,86 (p99 7,33 / 0,86 / 1,50) | 30,5 |
| 1 000 | 9,53 / 9,15 / 9,22 | 0,86 / 0,99 / 0,84 (p99 1,03 / 2,15 / 0,84) | 126 |

À 64 entités, la classe 0 coûte plus que la ligne de base (cache de 8 : les entités évincées sont
reconstruites deux fois, avant et après le filtre) ; l'avantage de l'étalement apparaît dès 256.
En séance 1 à 256 entités, le p99 de la classe 0 (7,33 ms) dépasse celui de la base (3,87 ms) :
point haut isolé, la séance 2 donne 0,83 ms de médiane et 0,86 ms de p99.

Constat de remesure (tête `a95f027`) : la ligne de base (`EngineConfig::default()`) à 64 et
256 entités passe de 0,47 / 2,12 ms (`60ebf7b`) à 0,79 / 3,34 ms, soit ×1,6 à ×1,8 dans les
3 séances ; la classe 0, elle, reste du même ordre (0,83 / 0,81 ms à `60ebf7b`, 0,83 / 0,81 ms en
séance 2 à `a95f027`). Le chemin mesuré par défaut (`Merged::recompute`, `recompute_entity`) est
identique entre les deux commits : cause probable non établie (état de l'hôte : charge,
fréquence), écart traité comme bruit de campagne.

### Attente (`N_attente`, `Tick`) et tas du recalcul (`M_recalc`, o)

| entités | `N_attente` classe 0 | `M_recalc` base | `M_recalc` classe 0 | `M_transitoire` (base = classe 0) |
|---|---|---|---|---|
| 64 | 8 | 13 338 | 27 165 | 139 207 |
| 256 | 32 | 45 076 | 43 981 | 559 503 |
| 1 000 | 125 | 171 604 | 121 084 | 2 378 967 |

### Limites

- Mesure d'hôte : le facteur hôte/microcontrôleur de 100 n'est pas mesuré, la valeur du budget est
  à confirmer par #283.
- Un seul auteur révoqué, entités de 20 opérations, journal `MemStore`.
- `M_recalc` reste linéaire en nombre d'entités de l'auteur (les noms en attente) : le critère de
  #275 « pic de tas indépendant du nombre d'entités » est tenu pour le temps, pas pour le tas.
- Ce que l'hôte voit pendant l'attente (valeur périmée, L-19) n'est pas mesuré en temps de
  parcours : l'attente est comptée en `Tick`, pas en millisecondes.

## Tranche 5 : ordonnanceur, délai Flash sous saturation Routine et coalescence des obs (D-013, D-161, D-163, #288)

### Verdict

**Mesure 35 :** sous saturation `Routine`, une `Flash` mise en file n'attend que la fin de la
trame déjà remise au lien : **66,5 o** en médiane et **109 o** au p99 (30 graines), soit
**532 ms** en médiane et **872 ms** au p99 convertis à 1 kbit/s (1 o = 8 ms). Dans les 30
graines, la `Flash` ouvre la trame suivante, quel que soit le nombre d'éléments `Routine`
encore en file ; le délai ne dépend pas de la longueur de cette file et reste sous une trame
de 200 o (1,6 s à 1 kbit/s).

**Mesure 36 :** la coalescence des `obs` économise **17 295,5 o** par graine en médiane et
**17 465 o** au p99 (30 graines), soit **518 253 o économisés sur 545 319 o** émis sans
coalescence (95,0 %) sur le scénario de 160 écritures réparties sur 8 entités.

### Grandeurs nommées

- **Mesure 35** : `octets_avant_flash` = octets restant à émettre de la trame `Routine` en
  cours d'émission au moment où la `Flash` est mise en file ; la trame suivante contient la
  `Flash` en premier élément. `delai_a_1kbit_s` = `octets_avant_flash × 8 ms` (8 bits par
  octet à 1 000 bits/s).
- **Mesure 36** : `octets_economises` = octets de trames émis quand chaque écriture est
  vidée seule moins octets de trames émis quand les 160 écritures sont mises en file avant
  un seul vidage (il reste alors la dernière `obs` de chaque entité).

### Ligne de base

- Mesure 35 : il n'y a pas de ligne de base instrumentée, `mx-sched` est vide avant #288 ;
  la borne de référence est la trame déjà remise au lien (`budget = 200 o`, soit 1,6 s à
  1 kbit/s au plus), que la priorité stricte ne peut pas préempter.
- Mesure 36 : même flux d'écritures vidé après chaque écriture (aucune coalescence), comparé
  au flux mis en file avant un vidage (coalescence).

### Conditions

- Commit mesuré : `1972e8596b92f9c606604a47f0d41c40f0d14a15` (arbre propre ; seul ce fichier
  est mis à jour ensuite, aucun code ne change).
- Machine : windows x86_64, 28 threads logiques ; CPU `Intel(R) Core(TM) i7-14700HX`,
  `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil `release`.
- Graines : 1 à 30 ; médiane = moyenne des 15e et 16e valeurs ; p99 = rang
  `ceil(0,99 × 30) = 30`, donc le maximum.
- Rejeu : `sh scripts/mesures-sched.sh` (ou
  `cargo run --release -p mx-sim --example mesures_sched`, `MX_SEEDS=30` par défaut ;
  sortie `target/mesures/sched/resultats.txt`). Les mesures comptent des octets, pas une
  horloge : elles sont déterministes par graine, seul le binaire change avec le commit.
- Mesure 35 : 400 `obs` `Routine` réelles (forme 3, nom court, contenu de 1 à 32 o tiré par
  la graine, entités distinctes), en file, budget de trame 200 o, réserve `Routine` 5 % ;
  une `Flash` dont le contenu fait 32 o est injectée pendant une trame `Routine` choisie
  entre la 6e et la
  20e par la graine, à un octet d'émission tiré par la graine ; on vérifie que la trame
  suivante porte la `Flash` en premier élément.
- Mesure 36 : 8 entités, 20 tours, 160 `obs` par graine (contenu de 1 à 32 o, ordre des
  entités tiré par la graine), budget 200 o, réserve 5 % ; le vidage sans coalescence
  appelle `next_frame` jusqu'à vide après chaque écriture, le vidage avec coalescence
  n'appelle `next_frame` qu'après les 160 écritures.

### Tableaux

| Mesure | grandeur | médiane | p99 |
|---|---|---|---|
| 35 | octets avant la `Flash` | 66,5 | 109 |
| 35 | délai à 1 kbit/s (ms) | 532,0 | 872 |
| 36 | octets économisés par graine | 17 295,5 | 17 465 |

| Mesure 36 sur les 30 graines | octets |
|---|---|
| sans coalescence | 545 319 |
| avec coalescence | 27 066 |
| économisés | 518 253 (95,0 %) |

### Limites

- Mesure 35 à la couture `Scheduler` : aucune latence de transport, de propagation ou de
  réception n'est modélisée ; les octets avant la `Flash` sont ceux de la trame en cours,
  pas un temps mesuré. La réserve `Routine` n'est pas sollicitée sous saturation `Routine`
  (la part `Routine` y vaut 100 %) ; sous saturation `Flash`, une réserve échue peut
  retarder une `Flash` d'une trame `Routine`, bornée par la réserve configurable. La
  conversion à 1 kbit/s est conventionnelle (D-152) ; le modèle de débit de `mx-sim` arrive
  en tranche 6.
- Mesure 36 : les 160 écritures sont toutes en file avant le vidage, cas maximal de
  coalescence ; les économies réelles dépendent de la cadence des `Tick` et du nombre
  d'entités touchées entre deux vidages. Seules les `obs` coalescent (pas les `state`), et
  les tailles viennent d'`obs` compressées en forme 3 sur nom court.
- Une campagne de fuzzing longue n'a pas été relancée : la cible `decode_frame` existante
  couvre le décodeur de trame composite et une graine composite a été ajoutée.

## Tranche 5 : octets d'accusé de garde par opération sécurisée, k = 2 (D-164, #292)

### Verdict

**Mesure 38 :** pour `k = 2` au palier 1 (budget de trame 200 o), sécuriser une opération
`state` coûte **67,84 o** d'accusés de garde en médiane et **68,51 o** au p99 (30 graines),
une fois les préfixes groupés par 5 dans un même accusé. Un accusé de 5 préfixes fait
**168 o** (33,6 o par opération et par gardien, soit 67,2 o pour les deux gardiens et
`k = 2`) ; le reste de groupe (0 à 4 opérations selon la graine) ramène le coût par
opération à 67,2–68,51 o. Sans groupement, un accusé d'un préfixe fait 100 o, soit 200 o
par opération sécurisée à `k = 2`.

### Grandeurs nommées

- **Mesure 38** : `octets_par_operation_secured` = octets de toutes les trames `03`
  d'accusé de garde émises par les deux gardiens divisés par le nombre d'opérations
  effectivement sécurisées (`Action::Secured` reçues par l'auteur).
- `taille_accuse_par_prefixes` : taille de la trame `03` (étiquette comprise) pour 1 à 5
  préfixes, avec un HLC de gardien de 9 o : 100, 117, 134, 151 et 168 o.

### Ligne de base

- Il n'y a pas de ligne de base instrumentée : `mx-custody` est vide avant #292. La borne
  haute est l'accusé d'un seul préfixe (100 o par gardien, 200 o par opération à `k = 2`),
  sans groupement ; le groupement de 5 préfixes donne 67,2 o par opération à `k = 2`.

### Conditions

- Commit mesuré : `8d5a2914c138a057daa26e9b04c7dd2250420dae` (arbre propre ; seul ce fichier
  est mis à jour ensuite, aucun code ne change).
- Machine : windows x86_64, 28 threads logiques ; CPU `Intel(R) Core(TM) i7-14700HX`,
  `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil `release`.
- Graines : 1 à 30 ; médiane = moyenne des 15e et 16e valeurs ; p99 = rang
  `ceil(0,99 × 30) = 30`, donc le maximum.
- Rejeu : `sh scripts/mesures-custody.sh` (ou
  `cargo run --release -p mx-sim --example mesures_custody`, `MX_SEEDS=30` par défaut ;
  sortie `target/mesures/custody/resultats.txt`). Les mesures comptent des octets, pas une
  horloge : elles sont déterministes par graine, seul le binaire change avec le commit.
  Depuis #490, l'exemple compte les octets d'accusés par les métriques du moteur, composites
  comprises et sans l'en-tête de trame : son rejeu ne redonne plus ces valeurs (voir « Attente des
  accusés de garde », #490).
- Scénario : trois moteurs (`A` auteur, `G1` et `G2` gardiens) munis de `StaticPolicy`
  (`k = 2`, gardiens déclarés `[G1, G2]` pour l'auteur, `[G1, G2]` pour chaque gardien),
  registre du théâtre `t1` enrôlant les trois clés ; `A` écrit `100 + (graine mod 5)`
  opérations `state` (100 à 104, contenu vide, entités distinctes
  `/t1/c42/state/track/s{graine:02}o{index:04}`) par groupes de 5 au plus ; `A` reçoit un
  `Tick` après chaque groupe, chaque trame d'opération est remise aux deux gardiens, puis
  chaque gardien reçoit un `Tick` et ses trames `03` sont remises à `A` sur le lien du
  gardien ; on vérifie que toutes les opérations écrites sont sécurisées.

### Tableaux

| Mesure | grandeur | médiane | p99 |
|---|---|---|---|
| 38 | octets d'accusé par opération sécurisée (`k = 2`) | 67,84 | 68,51 |

| Mesure 38 | taille de trame `03` (o) |
|---|---|
| 1 préfixe | 100 |
| 2 préfixes | 117 |
| 3 préfixes | 134 |
| 4 préfixes | 151 |
| 5 préfixes | 168 |

### Limites

- Les octets comptés sont ceux des trames `03` seules, sans en-tête de transport ni trame
  composite ; le coût CPU de la signature et de la vérification des accusés n'est pas
  mesuré ici. Le seul `k` mesuré est 2 ; la taille d'un accusé dépend du nombre de préfixes
  et de la longueur de l'HLC du gardien (9 o pour un HLC de 2026).
- Le groupement par 5 suppose que 5 opérations arrivent avant le `Tick` du gardien ; un
  gardien qui `Tick` après chaque opération émet un accusé par opération (200 o par
  opération à `k = 2`). Le coût réel dépend de la cadence des `Tick`.
- Une campagne de fuzzing longue n'a pas été relancée : la cible `decode_custody_ack` est
  ajoutée et sa compilation est vérifiée, avec une graine valide et une graine `decode_frame`
  pour la trame `03`.

## Tranche 5 : parcours paginé des entités d'un auteur et pic de tas du recalcul constant (D-168, D-162, #298)

### Verdict

**Mesure 37 : le pic de tas du recalcul de révocation en classe 0 (`M_recalc`) ne dépend plus du
nombre d'entités de l'auteur révoqué.** Au commit `7c3e4973c4d00bb4db5fbb7e4862dd9bd4bb9f29`,
avec `EngineConfig::class_0()` (budget de 8 entités par `Tick`, cache de 8) et 20 opérations par
entité, `M_recalc` vaut **25 365, 25 669 et 24 989 o** pour 64, 256 et 1 000 entités (p99
25 733 / 25 733 / 25 709 o), au lieu de **27 165, 43 981 et 121 084 o** avant #298 (`a95f027`) :
le terme linéaire d'environ 120 o par entité, dû à la liste complète rendue par
`Store::entities_by_author` et aux noms en attente, a disparu. Le reste (environ 25 Ko) est le
terme constant de la reconstruction d'une entité de 20 opérations hors cache, déjà relevé en
#275, plus les états en attente d'application d'un `Tick` (au plus le budget). `N_attente` est
inchangé (8, 32 et 125 `Tick`) et `T_recalc` reste du même ordre (0,81 / 0,82 / 0,86 ms en
médiane et 0,85 / 0,87 / 0,94 ms au p99). Sans budget
(`EngineConfig::default()`), `M_recalc` reste linéaire (12 820, 45 076 et 171 604 o) : le
recalcul a lieu en entier dans l'événement de révocation, qui rend toutes ses actions d'un
coup ; c'est l'étalement de la classe 0 que #298 borne.

### Grandeurs nommées

Aucune nouvelle : `M_recalc`, `N_attente` et `T_recalc` sont celles de la section « Tranche 5 :
recalcul de révocation étalé en classe 0 » (#275).

### Ligne de base

Avant #298 (`a95f027`) : `M_recalc` en classe 0 vaut 27 165 / 43 981 / 121 084 o pour 64 / 256 /
1 000 entités, soit environ 120 o par entité (`docs/RESULTATS.md`, section #275). La ligne de
base sans budget (`EngineConfig::default()`) à 64 entités passe de 13 338 o (#275) à 12 820 o :
le parcours sans budget lit par pages de 16 au lieu de matérialiser la liste complète de
l'auteur (écart de 518 o) ; à 256 et 1 000 entités, les actions rendues en un seul événement
dominent et restent 45 076 et 171 604 o, inchangées.

### Conditions

- Commit mesuré : `7c3e4973c4d00bb4db5fbb7e4862dd9bd4bb9f29` (arbre propre ; seul ce fichier et
  la documentation sont mis à jour ensuite, aucun code ne change).
- Machine : windows x86_64, Intel Core i7-14700HX, 28 threads logiques, `rustc 1.100.0
  (0ef1bc386 2026-11-09)`, profil `release`. Banc de temps épinglé par `scripts/pin-windows.ps1`.
- Graines : 10 (5 pour 1 000 entités de 20 opérations) ; le p99 est le maximum. La mémoire est
  déterministe par graine.
- Rejeu : `sh scripts/mesures-classe0.sh` (une séance de temps ; sorties `temps.txt` et
  `memoire.txt` sous `target/mesures/classe0/`).

### Tableaux

| entités | `N_attente` classe 0 | `M_recalc` base | `M_recalc` classe 0 | p99 `M_recalc` classe 0 | avant #298 |
|---|---|---|---|---|---|
| 64 | 8 | 12 820 | 25 365 | 25 733 | 27 165 |
| 256 | 32 | 45 076 | 25 669 | 25 733 | 43 981 |
| 1 000 | 125 | 171 604 | 24 989 | 25 709 | 121 084 |

`M_transitoire` (pic de l'admission) est inchangé à la marge près des champs ajoutés par #292 :
139 231, 559 527 et 2 378 991 o. `T_recalc` en classe 0, une séance, médiane / p99 : 0,81 /
0,85 ms (64 entités), 0,82 / 0,87 ms (256), 0,86 / 0,94 ms (1 000) ; en ligne de base : 0,49 /
0,50 ms, 2,06 / 2,21 ms, 9,44 / 9,76 ms.

### Limites

- Le pic de la classe 0 est borné par le budget et par la page lue dans le journal : une page de
  `recompute_due` porte au plus le budget d'entités plus une sentinelle qui prouve qu'il en
  reste ; le parcours sans budget lit par pages de 16. Il reste un terme constant d'environ
  25 Ko (reconstruction d'une entité de 20 opérations hors cache, états en attente d'application
  d'un `Tick` et actions), qui ne dépend pas de N. Ce pic constant vaut avec un store qui
  implémente nativement `entities_by_author_page` (`mx-store-mem`) ; le repli par défaut du
  port, replié sur `entities_by_author`, matérialise la liste complète des entités de l'auteur
  et retrouve un pic linéaire en N (non mesuré ici).
- Le décompte initial des entités en attente relit les pages de l'auteur dans l'événement de
  révocation (temps O(N) en pages, tas constant) : pour 1 000 entités × 1 opération,
  `T_recalc` de la classe 0 passe de 0,08 ms à 0,21 ms ; pour 20 opérations par entité, le pire
  événement reste un `Tick`.
- Les marqueurs `done` des entités recalculées en avance sur le curseur sont bornés par le
  budget ; au-delà, l'entité reste comptée dans `awaiting_recalc` et est recalculée de nouveau
  (idempotent, sans publication si l'état en cache est à jour) au passage du curseur.
- Quand la page est pleine, le parcours lit une page de plus (limite 1) pour savoir s'il reste
  des entités, sans conserver la liste ; son coût en temps n'est pas isolé (compris dans
  `T_recalc`).
- Sans budget, `M_recalc` reste linéaire en N (les actions sont rendues en un seul événement).
- Mesure d'hôte, journal `MemStore`, entités de 20 opérations, un seul auteur révoqué ; pas de
  mesure sur carte ni avec `redb`, dont le crate reste un squelette en tranche 7a (seul le repli
  par défaut du port `Store` est disponible pour lui).

## Tranche 6 : profil classe 0 sur émulateur Cortex-M4F Renode nRF52840 (D-158, D-160, D-162, D-168, #324)

### Verdict

**Le moteur `mx-engine` (`EngineConfig::class_0()`) compile, se lie et s'exécute sans modification
du cœur sur Cortex-M4F émulé (`thumbv7em-none-eabihf`, Renode `nRF52840`, 1 Mo Flash, 256 Ko RAM) ;
avec un journal en RAM (`BTreeStore`), la limite des 256 Ko est atteinte à `12×20` (240 opérations),
bien avant `64×20` et `256×20`.** Trois constats majeurs ressortent avant le passage sur carte
(#283) :

- **Moteur, recalcul et pile tiennent dans 256 Ko de RAM** : le moteur hors journal retient
  **11,0 à 16,2 Ko** (`M_moteur`), le pic du recalcul étalé vaut **20,6 à 26,0 Ko** à `12×20`
  (`M_recalc`, conforme aux ~25 Ko mesurés sur hôte en #298), et le watermark de pile atteint
  **17 376 o (17,0 Ko)** sur tous les cas (`stack_overflow = false` avec 32 712 o réservés).
  L'ensemble moteur + recalcul + pile consomme donc ~55 à 60 Ko de RAM.
- **Un journal en RAM ne tient pas `64×20` dans 256 Ko** : `BTreeStore` consomme ~730 à 750 o par
  opération en 32 bits (~20 % de moins que `MemStore` 64 bits sur hôte). Sur un tas de 229 376 o
  (224 Ko), `12×20` (240 ops) réussit (`M_pic = 217 725 o`), `13×20` (260 ops) sature par OOM
  pendant le recalcul (`live = 227 604 o`), `64×20` (1 280 ops) sature en admission à
  **240 / 1 280 ops**, et `256×1` / `256×2` saturent en admission à **160 ops** (plus d'entités
  distinctes dans les index). Pour tenir `64×20` sur nRF52840 (#283), un journal sur Flash (interne
  ou QSPI) est indispensable.
- **Empreinte Flash et limite `256×20`** : le binaire seul (sans corpus, `opt-level = "s"`, LTO,
  `ed25519-dalek` avec `fast` et `zeroize`) pèse **396 472 o (~387 Ko, 37,8 % de 1 Mo Flash)** ; le
  corpus `64×20` (254 292 o) porte l'image à 650 800 o (62,1 % de 1 Mo). En revanche, le corpus
  pré-signé canonique `256×20` pèse **1 015 764 o** à lui seul et fait déborder la Flash interne de
  1 Mo de **363 704 o** à l'édition de liens.
- **Pile minimale à prévoir** : le watermark de **17 376 o** montre qu'une pile MCU classique de
  8 ou 16 Ko déborderait ; prévoir au moins 24 à 32 Ko de pile sur nRF52840.

### Conditions et rejeu

- Commit mesuré : `97d75183f4087277c381819e3daaccc4bc7d1f94` (basé sur `8faf77d`, harnais
  `tools/mesure-mcu/` hors workspace racine et hors cœur ; aucun fichier sous `crates/` n'est
  modifié ; `Engine::with_access(..., AllowAll)` comme `scenario.rs` ; ce fichier est mis à jour
  après).
- Compilateur et cible : `rustc 1.100.0 (0ef1bc386 2026-11-09)`, cible `thumbv7em-none-eabihf`,
  profil `release` (`opt-level = "s"`, `lto = true`, `codegen-units = 1`).
- Émulateur : image Docker `antmicro/renode:latest` (`Renode v1.16.1.16973`, `.NET 8.0.25`),
  plateforme standard `platforms/cpus/nrf52840.repl` (Cortex-M4F, Flash 1 Mo à `0x0000_0000`, RAM
  256 Ko à `0x2000_0000`, sortie série `UARTE0` EasyDMA à `0x4000_2000`).
- Partition RAM du firmware : `.bss` hors tas = 56 o, `.data` = 0 o, tas statique
  `linked_list_allocator` = **229 376 o** (224 Ko), pile réservée = **32 712 o** (31,9 Ko), peinte
  au démarrage avec la sentinelle `0xA5A5_5A5A` puis balayée en fin de passe (ou dans le
  `panic_handler` en cas d'OOM, sans allocation, avant émission de `END_BENCH` sur UART0).
- Corpus pré-signé : généré sur l'hôte (`mcu-gen gen-corpus`, même scénario `RoundRobin` que
  `scenario.rs` : registre LWW, contenu 16 o, rafales de 16 trames, révocation à horizon qui garde
  la première opération de chaque entité, recalcul étalé à 8 entités/`Tick`) et embarqué en lecture
  seule dans `.rodata`. Le moteur reçoit un `CountingSigner` factice et ne signe aucune opération
  (`sign_calls = 0` vérifié sur toutes les passes réussies). Il continue de vérifier les signatures
  des trames reçues (`verify_strict`), aucun comportement du cœur n'étant altéré.
- Rejeu (Windows PowerShell et POSIX/Git Bash) :
  - `powershell -File scripts/mesures-mcu.ps1`
  - `sh scripts/mesures-mcu.sh`
  - Variables : `MX_CASES` (`"8x20 11x20 12x20 13x20 64x1 64x20 256x1 256x20"`), `MX_SEED` (`1`),
    `MX_HEAP_BYTES` (`229376`), `MX_RENODE_IMAGE` (`antmicro/renode:latest`).
  - Les résultats sont écrits dans `target/mesures/mcu/resultats.txt`.

### Empreinte statique Flash / RAM / pile (ELF32 Cortex-M4F, `nRF52840`)

Tailles extraites du binaire ELF par `mcu-gen elf-size` (`ram_total = 262 144 o`, `.data = 0 o`,
`.bss = 229 432 o` dont 229 376 o de tas et 56 o de compteurs, `stack_reserved = 32 712 o`).

| cas | corpus Flash (o) | `.text` + vecteurs (o) | `.rodata` totale (o) | Flash totale (o) | part de 1 Mo | statut lien |
|---|---|---|---|---|---|---|
| firmware seul (déduit) | 0 | 381 284 | 15 188 | 396 472 | 37,8 % | OK |
| `64×1` | 11 092 | 381 264 | 26 280 | 407 544 | 38,9 % | OK |
| `8×20` | 32 196 | 381 284 | 47 384 | 428 668 | 40,9 % | OK |
| `11×20` | 44 094 | 381 312 | 59 288 | 440 600 | 42,0 % | OK |
| `12×20` | 48 060 | 381 312 | 63 248 | 444 560 | 42,4 % | OK |
| `13×20` | 52 026 | 381 324 | 67 216 | 448 540 | 42,8 % | OK |
| `256×1` | 42 964 | 381 308 | 58 152 | 439 460 | 41,9 % | OK |
| `256×2` | 94 164 | 381 336 | 109 352 | 490 688 | 46,8 % | OK |
| `64×20` | 254 292 | 381 320 | 269 480 | 650 800 | 62,1 % | OK |
| `256×20` | 1 015 764 | — | — | > 1 048 576 | +363 704 o | débordement Flash |

### Tas, watermark de pile et limite mémoire sur Renode `nRF52840` (256 Ko RAM)

Graine `1` (et graines `2` et `3` sur le maximum `12×20`). `sign_calls = 0` et `stack_overflow =
false` sur tous les cas exécutés. En cas d'OOM, la sortie UART0 reste complète (`END_BENCH`) et
indique la phase et le nombre exact d'opérations admises avant saturation du tas de 229 376 o.

| cas (graine) | statut | admises | `N_attente` | `M_pic` (o) | `M_stable` (o) | `M_journal` (o) | `M_moteur` (o) | `M_transitoire` (o) | `M_recalc` (o) | pile utilisée (o) |
|---|---|---|---|---|---|---|---|---|---|---|
| `64×1` (1) | OK | 64 / 64 | 8 | 122 212 | 109 448 | 93 292 | 16 156 | 12 764 | 12 764 | 17 376 |
| `8×20` (1) | OK | 160 / 160 | 1 | 140 964 | 127 600 | 116 588 | 11 012 | 13 364 | 13 364 | 17 376 |
| `11×20` (1) | OK | 220 / 220 | 2 | 194 217 | 170 468 | 159 384 | 11 084 | 23 749 | 23 749 | 17 376 |
| `12×20` (1) | OK (max) | 240 / 240 | 2 | 217 725 | 191 752 | 179 524 | 12 228 | 25 973 | 25 973 | 17 376 |
| `12×20` (2) | OK (max) | 240 / 240 | 2 | 211 173 | 189 824 | 177 596 | 12 228 | 21 349 | 21 349 | 17 376 |
| `12×20` (3) | OK (max) | 240 / 240 | 2 | 213 821 | 193 192 | 180 964 | 12 228 | 20 629 | 20 629 | 17 376 |
| `13×20` (1) | OOM (`revoke`) | 260 / 260 | — | 227 604 | — | — | — | — | — | 17 376 |
| `64×20` (1) | OOM (`admit`) | 240 / 1 280 | — | 226 025 | — | — | — | — | — | 17 376 |
| `256×1` (1) | OOM (`admit`) | 160 / 256 | — | 226 464 | — | — | — | — | — | 17 376 |
| `256×2` (1) | OOM (`admit`) | 160 / 512 | — | 226 464 | — | — | — | — | — | 17 376 |
| `256×20` (1) | Flash overflow | — | — | — | — | — | — | — | — | — |

Lecture : les trois graines de `12×20` confirment un `M_moteur` exactement constant (**12 228 o**),
un watermark de pile identique (**17 376 o**), et un `M_recalc` compris entre **20 629 et 25 973 o**
(variation due au découpage des nœuds `BTreeMap` selon les `OpId`). À `13×20`, les 260 opérations
entrent en RAM mais le pic de recalcul fait échouer une allocation de 408 o (`heap_free = 1 476 o`,
fragmentation + reste insuffisant). À `256×2` (préfixe exact des 512 premières opérations de
`256×20` en ordre `RoundRobin`), l'OOM survient au même rang `160` qu'à `256×1` (`oom_req = 316 o`,
`heap_free = 2 760 o`).

### Instructions ARM exécutées (émulé, pas carte)

Comptées par le hook symbolique `mx_renode_snapshot_insns` sur `sysbus.cpu ExecutedInstructions` de
Renode (**émulé, pas carte** : nombre d'instructions Thumb-2 exécutées par l'émulateur, sans modèle
de pipeline, d'états d'attente Flash ni de cycles réels).

| cas (graine) | admission totale (insns, émulé) | `FrameReceived` révocation (insns, émulé) | pire `Tick` recalcul (insns, émulé) | pire événement révocation (insns, émulé) | révocation totale (insns, émulé) |
|---|---|---|---|---|---|
| `64×1` (1) | 126 012 777 | 2 333 651 | 511 954 | 2 333 651 | 6 143 269 |
| `8×20` (1) | 326 836 502 | 2 204 357 | 1 211 561 | 2 204 357 | 3 416 136 |
| `11×20` (1) | 656 127 101 | 2 258 572 | 11 210 946 | 11 210 946 | 14 173 894 |
| `12×20` (1) | 727 626 102 | 2 287 958 | 14 777 085 | 14 777 085 | 17 891 494 |
| `12×20` (2) | 726 455 027 | 2 281 689 | 15 144 634 | 15 144 634 | 18 317 790 |
| `12×20` (3) | 731 234 592 | 2 292 293 | 15 062 319 | 15 062 319 | 18 325 739 |

Lecture (émulé, pas carte) : à `8×20`, les 8 entités tiennent dans le cache d'états de classe 0
(capacité 8), et le `Tick` de recalcul ne coûte que 1,21 M instructions (moins que le
`FrameReceived` de révocation à 2,20 M, dominé par la vérification Ed25519). Dès `11×20` et `12×20`
(éviction du cache LRU de 8), la reconstruction hors cache fait bondir le pire `Tick` de recalcul à
11,2–15,1 M instructions — on retrouve directement sur Cortex-M4 l'effet du cache borné observé sur
hôte en #241 et #275 (D-160).

### Comparaison aux chiffres hôte (`docs/RESULTATS.md`, #241, #275, #298)

| grandeur / cas | hôte x86_64 (`MemStore`, 64 bits) | Renode `nRF52840` (`BTreeStore`, 32 bits) | écart |
|---|---|---|---|
| `8×20` : `M_moteur` | 13 546 o (#241) | 11 012 o | −18,7 % |
| `8×20` : `M_journal` | 146 572 o (#241) | 116 588 o | −20,5 % |
| `8×20` : `M_pic` | 178 493 o (#241) | 140 964 o | −21,0 % |
| `64×1` : `M_moteur` | 20 026 o (#241) | 16 156 o | −19,3 % |
| `64×1` : `M_journal` | 118 180 o (#241) | 93 292 o | −21,1 % |
| `M_recalc` hors cache (`12×20` MCU vs `64×20` hôte #298) | 25 365 o (p99 25 733 o) | 20 629–25 973 o (3 graines) | même ordre (~25 Ko) |
| `64×20` en 256 Ko RAM | 1 325 789 o (`M_pic`, hôte) | OOM à 240 / 1 280 ops | journal RAM trop gros |
| `N_attente` (`64×1`) | 8 `Tick` | 8 `Tick` | identique |

### Rejeu post-T6a : `main` (`b16baa1`) contre la tête `8bab4d0` (#427)

**La cible de la classe 0 (≤ 350 Ko de Flash hors corpus, < 16 Ko de pile) n'est pas atteinte** :
`8bab4d0` occupe **466 208 o** hors corpus, sans vrai signataire Ed25519 (au moins 116 Ko de trop),
et **20 316 o** de pile. La dérive post-T6a (`.text` + vecteurs : 381 312 o en `97d7518`, 497 664 o
en `10129c6`, rustc et Renode différents de ceux ci-dessous) est réduite, pas résorbée.

`12×20`, `thumbv7em-none-eabihf`, tas 229 376 o, corpus 48 060 o. Base : `main` `b16baa1`
(`opt-level = "s"`), qui diffère de `10129c6` et le remplace comme ligne de base. Méthode : tête
`8bab4d0` (`opt-level = "z"`, `prune` en `O(M)` et le reste du code livré ; l'écart n'est attribué
à aucun changement en particulier). Médiane [min – max] des graines 1, 2 et 3. Avec trois graines,
un p99 n'a pas de sens : le max en tient lieu. Une valeur seule est identique aux trois graines.

| métrique | `main` `b16baa1` | tête `8bab4d0` | écart (médianes) |
|---|---|---|---|
| `.text` + vecteurs (o) | 499 168 | 449 400 | −49 768 (−10,0 %) |
| `.rodata` totale (o, corpus compris) | 63 684 | 64 868 | +1 184 (+1,9 %) |
| Flash totale (o, part de 1 Mo) | 562 852 (53,7 %) | 514 268 (49,0 %) | −48 584 (−8,6 %) |
| Flash hors corpus (o, déduite) | 514 792 | 466 208 | −48 584 (−9,4 %) |
| Watermark de pile `stack_used` (o) | 20 968 | 20 316 | −652 (−3,1 %) |
| `M_moteur` (o) | 12 228 | 12 860 | +632 (+5,2 %) |
| `M_recalc` (o) | 21 929 [21 209 – 26 553] | 10 756 [10 756 – 16 100] | −11 173 (−50,9 %) |
| Pire `Tick` de recalcul (insns, émulé) | 14 430 567 [14 291 418 – 15 346 325] | 2 774 074 [2 710 570 – 2 861 614] | −80,8 % (5,2×) |
| Révocation totale (insns, émulé) | 17 914 009 [17 775 304 – 18 905 372] | 6 888 620 [6 767 933 – 7 023 281] | −61,5 % (2,6×) |

**Conditions.** `rustc 1.101.0 (4fe83d837 2026-12-22)` ; Renode v1.17.1 lancé sur l'hôte, **hors
Docker** (non accessible sur la machine). `main` : deux séances de trois graines, identiques entre
elles. Tête : **une seule séance** (écart à la règle des deux séances, l'émulation étant
déterministe sur les séances de `main` et d'une tête antérieure, `d19fc03`). La charge de la machine
(autres Renode en parallèle) change la durée, pas les comptes d'instructions.

**Les tailles dépendent du chemin de compilation.** Les tailles de `main` sont prises au chemin du
rejeu ci-dessous (à un autre chemin : 499 180 o de `.text`, 562 848 o de Flash). Mêmes sources
`8bab4d0`, trois chemins : `.text` = 449 400, 450 240 et 450 452 o, soit environ 1 Ko d'écart (le
chemin entre dans l'empreinte des crates, ce qui change l'ordre et l'inlining à l'édition de liens).
Pile et `M_recalc` sont identiques, les instructions à moins de 0,01 % (graine 1, contrôle par une
autre session). Ne pas conclure d'un écart de taille de l'ordre de 1 Ko mesuré à des chemins
différents.

**Rejeu** (depuis la racine du dépôt ; `MX_SHA` extrait le commit sous `target/mcu-src/`, d'où des
chemins de même longueur pour les deux commits ; sans `MX_RENODE_BIN`, Renode tourne sous Docker) :

```sh
for sha in b16baa1 8bab4d0; do for graine in 1 2 3; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=$graine \
    sh scripts/mesures-mcu.sh target/mesures/mcu/$sha-g$graine
done; done
```

Le prototype `4c64804`, publié ici auparavant, n'était pas le code livré : ses chiffres sont
retirés.

**Audit `.text` / `.rodata` / pile (`readelf -sW` sur `firmware.elf`, historique : `10129c6`, non
refait sur `8bab4d0`) :**

- **Crypto** : `sha2::sha512::compress512` pèse **26 638 o** (~26,6 Ko), `sha2::sha256::compress256`
  **7 024 o**, et `AFFINE_ODD_MULTIPLES` **7 680 o** (`.rodata`). `ED25519_BASEPOINT_TABLE`
  (**30 720 o**) est aujourd'hui éliminée par LTO car `CountingSigner` ne signe pas : un vrai
  signataire Ed25519 la réintroduit intégralement.
- **Monolithe `Engine` et pile** : les 6 fonctions majeures d'`Engine` totalisent **49,1 Ko** +
  `drop_glue<Engine>` (**4,4 Ko**) ; `Registry::apply` (**12 120 o**), `merge::rebuild_state`
  (**8 708 o**), `WireEnvelope::decode` (**7 780 o**), `BTreeStore::insert` (**6 682 o**),
  `VerifyingKey::verify_strict` (**5 734 o**), `EntityState::snapshot` (**5 272 o**). Le passage et
  la construction d'`Engine` par valeur expliquent le watermark de pile (**20 816 o**
  sur `10129c6`).
- **Code mort en classe 0** : la forme 4 (`~525` LOC) est liée dans le firmware bien que non émise
  en classe 0.
- **Recalcul `O(M²)` corrigé (#427)** : `Register::prune`, `OrSet::prune` et `OrMap::prune`
  utilisent un DFS partagé (`ancestors_of`), en sautant le parcours des `adds` lorsqu'un slot ou une
  cellule n'a qu'un seul ajout (`O(M)` sur un élément/clé unique ou sur M éléments/clés distincts à
  ajout unique sans retrait ; reste `O(R × M)` pour `R` éléments/clés distincts portant au moins un
  retrait ou au moins deux `adds`). Le pire `Tick` médian passe de 14,4 M à 2,8 M instructions.

**Cible d'alors, remplacée par D-194, avant `#283` (carte physique nRF52840) et `#342` (journal NOR
Flash), non atteinte :**

- **Flash firmware seul (hors corpus, avec vrai signataire Ed25519) : ≤ 350 Ko**, pour laisser de la
  place à une pile BLE / SoftDevice et au stockage dans 1 Mo. Mesuré : 466 208 o sans signataire,
  environ 497 Ko en ajoutant les 30 720 o de `ED25519_BASEPOINT_TABLE` (estimation, non mesuré).
- **Watermark de pile (`stack_used`) : < 16 Ko.** Mesuré : 20 316 o. Pistes : `Box<Engine>` ou
  construction sur le tas, découpage des chemins lourds. Suivi dans `docs/LIMITES.md` (`L-28`).

### Limites de l'émulateur et ce qu'il ne prouve pas

- **Limites du harnais** : le store `BTreeStore` est entièrement en RAM (le stockage Flash réel,
  `redb` ou journal NOR/QSPI n'est pas encore évalué), un seul auteur est révoqué, et
  `tools/mesure-mcu` vit hors du workspace principal et de `scripts/ci.sh` (comme
  `tools/mesure-alloc`, pour isoler l'`unsafe` requis par `GlobalAlloc` et le démarrage bare-metal).
- **Ce que l'émulateur ne prouve pas** : Renode ne prouve ni le **temps réel** (latence d'horloge,
  états d'attente Flash, cache d'instructions, interruptions concurrentes, facteur hôte/MCU ×100
  toujours non mesuré), ni la **radio** (portée, débit, *duty-cycle*, pertes RF), ni la
  **consommation énergétique** (courant actif, veille profonde, batterie), ni la cohabitation avec
  une **pile BLE / SoftDevice** (qui occupe une part importante de la Flash et de la RAM sur
  nRF52840), ni la **crypto MCU réelle** (coût matériel d'Ed25519 et SHA-256, accélérateur
  CryptoCell CC310). Cette mesure dérisque l'empreinte mémoire et la pile en `no_std + alloc` mais
  **ne remplace pas #283 et ne permet pas de revendiquer « mesuré sur carte » (D-158, D-160)**.
  Le périmètre d'usage reste inchangé (D-124).

### Réglages de taille du firmware de classe 0 : `sha2` compact et fusion des fonctions (#435)

**Les deux réglages retirent 40 880 o de Flash (467 160 → 426 280 o hors corpus, −8,8 %). La cible
de 350 Ko n'est pas atteinte et la pile ne bouge pas (20 316 o).** Tous les chiffres sont pris sur
émulateur (instructions comptées par Renode, pas de cycles), pas sur carte (D-158).

`12×20`, `thumbv7em-none-eabihf`, tas 229 376 o, corpus 48 060 o, graines 1, 2 et 3. Les quatre
configurations sont construites des sources `e7e1248` au même chemin ; les quatre ELF d'une graine
diffèrent (`md5sum`). Médiane [min – max] ; avec trois graines, le max tient lieu de p99. Une valeur
seule est identique aux trois graines.

| métrique | sans réglage | `sha2` compact seul | `--icf=all` seul | les deux |
|---|---|---|---|---|
| Flash hors corpus (o, déduite) | 467 160 | 434 520 (−32 640) | 458 920 (−8 240) | 426 280 (−40 880) |
| `.text` + vecteurs (o) | 450 456 | 417 816 | 442 216 | 409 576 |
| Watermark de pile `stack_used` (o) | 20 316 | 20 316 | 20 316 | 20 316 |
| Admission (insns, émulé) | 673 443 559 [669 560 377 – 676 538 204] | 675 148 735 [671 265 553 – 678 243 380] | comme sans réglage | comme `sha2` seul |
| Pire `Tick` de recalcul (insns, émulé) | 2 773 933 [2 710 429 – 2 861 473] | comme sans réglage | comme sans réglage | comme sans réglage |
| Révocation totale (insns, émulé) | 6 888 366 [6 767 679 – 7 023 027] | 6 896 607 [6 775 920 – 7 031 268] | comme sans réglage | comme `sha2` seul |

- **Coût.** `sha2` compact ajoute exactement 1 705 176 instructions à l'admission (+0,25 %) et
  8 241 à la trame de révocation (+0,12 % de la révocation totale), aux trois graines. La fusion des
  fonctions identiques (177 symboles) ne change aucun compte. Le débit de `sha2` seul (1 Kio haché)
  n'est pas mesuré ici.
- **Comportement.** Pour une graine donnée, les quatre configurations finissent en `status=ok` avec
  les mêmes `admitted=240`, `published=12`, `recalc_ticks=2`, `sign_calls=0` et les mêmes mesures de
  tas.
- **Fusion des adresses.** Aucun code du firmware (`firmware`, `mcu-core`) ni des crates du cœur
  embarquées ne compare des pointeurs de fonction (recherche textuelle ; les dépendances externes ne
  sont pas relues). Le symbole que Renode accroche n'est pas fusionné, et le script le contrôle.
- **Conditions.** `rustc 1.101.0 (4fe83d837 2026-12-22)`, Renode v1.17.1 sur l'hôte, hors Docker,
  deux rejeux à la fois. Rejouées seules, la graine 1 sans réglage et avec les deux donne le même
  ELF, les mêmes tailles et le même `RESULT`. La référence sans réglage diffère de 952 o de la tête
  `8bab4d0` publiée ci-dessus : autres sources et autre chemin (le chemin fait varier la taille
  d'environ 1 Ko).

**Rejeu** (depuis la racine ; `MX_SANS` retire un réglage pour la ligne de base) :

```sh
for conf in aucun=sha2,icf sha2=icf icf=sha2 deux=; do for graine in 1 2 3; do
  MX_SANS=${conf#*=} MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=$graine \
    sh scripts/mesures-mcu.sh target/mesures/mcu435/${conf%%=*}-g$graine
done; done
```

## Tranche 6a : chiffre clé n° 2, grille sur `Reconciler` pur (D-056, D-181, D-188, #394, #373)

**Chiffres de `Range` périmés depuis #404** : voir la section « Tranche 6b : découpage, listes et
étendue de `mx-sync` ».

Partie « grille » du chiffre clé n° 2 : `Range` contre `NaiveHeads` et `NaiveIds` sur deux journaux
en mémoire, sans réseau ni perte. La mesure sous perte dans le moteur (`mx-sim`, 10k) et les
compteurs d'énergie sont dans la section suivante. **La grille a été rejouée en entier pour #373**
(`Range` a changé depuis #394 : un numéro de session par message, fenêtre d'envoi, D-192) et un
profil a été ajouté : « un seul pair a écrit pendant la coupure ».

### Verdict

**Une hypothèse tombe : `Range` n'est pas le moins cher partout.** Le verdict dépend du profil
d'écarts, et il est défavorable à `Range` sur écarts éparpillés à 10 % et, à 1 200 o, dès 1 %.

- **Écarts récents répartis entre les deux pairs (après une coupure où les deux ont écrit) :
  `Range` gagne dans les 34 cellules** (18 de la grille principale : 3 tailles, 3 écarts,
  2 budgets ; 16 des quatre autres formes de DAG à 100k). **Ce verdict portait sur des écarts des
  deux côtés** : il ne dit rien du cas où un seul pair a écrit (ligne suivante). Rapport d'octets
  `NaiveHeads / Range` de 1,85 (1M, 10 %, 1 200 o) à 113,8 (1M, 0,1 %, 200 o) sur la grille
  principale, 1,53 au plus bas toutes formes confondues ; `NaiveIds / Range` de 1,63 à 175. Plus
  l'écart est petit, plus `Range` gagne : son coût suit l'écart, celui des deux autres suit la
  taille du journal.
- **Un seul pair a écrit (écart récent contigu, profil ajouté) : `Range` gagne dans les 22
  cellules** (3 tailles × 3 écarts × 2 budgets, plus 20 % à 10k et 100k). Rapport `NaiveHeads /
  Range` de 2,29 (10k, 20 %, 1 200 o) à 267 (1M, 0,1 %, 200 o) ; `NaiveIds / Range` de 2,27 à
  413. Le cas le plus serré est le plus gros écart : à 20 %, `Range` coûte 2,3 à 3,1 fois moins que
  `NaiveHeads` et 2,3 à 3,5 fois moins que `NaiveIds`. C'est le cas qui bouclait sans fin dans
  le moteur avant D-192 ; sur `Reconciler` pur il n'avait jamais montré de défaut, parce que
  la grille ne l'exerçait pas.
- **Écarts éparpillés : le sens s'inverse avec l'écart et le budget.** À 200 o, `Range` gagne
  à 0,1 % et 1 % (rapport `NaiveHeads / Range` de 1,08 à 12,8) et **perd à 10 %** (rapport 0,41
  à 0,61 : il coûte 1,6 à 2,4 fois `NaiveHeads`). À 1 200 o, il ne gagne plus qu'à 0,1 % sur
  10k (1,74) ; à 100k et 0,1 % c'est **non tranché** (1 982 ko contre 2 002 ko, 1 % d'écart,
  moins que l'écart médiane - p99 de `Range`, 106 ko) ; il **perd** partout ailleurs (rapport
  0,24 à 0,93) et `NaiveIds` devient le moins cher à 10 %.
- **`Range` coûte plus cher avec une trame de 1 200 o qu'avec 200 o sur écarts éparpillés**
  (100k, 1 % : 8 288 ko contre 4 841 ko ; 1M, 1 % : 106 943 ko contre 56 005 ko). Les deux
  autres méthodes baissent d'environ 2,2 à 2,4 fois avec la trame à 1 %. C'est un résultat de
  mesure. Cause (relecture) : une plage part en liste dès qu'elle tient dans la trame (`id_cap`,
  `crates/mx-sync/src/core.rs`), soit 3 identifiants à 200 o et 35 à 1 200 o. Essai jetable
  d'avant D-192, non rejoué ici, une graine (100k, forme moyenne, éparpillés, 1 200 o), octets
  totaux de `Range` à 0,1 / 1 / 10 % : actuel 1,98 / 8,30 / 12,58 Mo ; liste d'au plus 8 :
  0,71 / 5,04 / 16,13 Mo ; au plus 4 : 0,56 / 4,30 / 16,92 Mo. Réglage décidé pour T6b (#404).
- **Le défaut du 1 octet de trop (#402) est corrigé** : plus aucune cellule n'est « non
  convergée », sur les 90 cellules de la grille.
- RTT total : sur écarts récents, `Range` en a de 6,4 à 656 fois moins que `NaiveHeads` et de 6,7
  à 1 305 fois moins que `NaiveIds` (grille principale) ; un seul pair : de 12 à 2 621 fois moins
  que `NaiveHeads`. Sur écarts éparpillés à 1 200 o, il en a plus que les deux à 100k et 1M dès
  1 % (100k, 1 % : 4 130 contre 2 891 et 3 127).

**Ce qui a bougé depuis la première publication (#394), vérifié sur les 68 cellules déjà publiées.**
Seul `Range` change : de + 0,1 % à + 4,0 % d'octets (par exemple 10k, 10 %, éparpillés, 200 o : 1
805,6 ko avant, 1 863,2 ko maintenant ; 1M, 10 %, éparpillés, 200 o : 267 588 ko avant, 277 988 ko
maintenant), et de 3 % de RTT au plus (10k, 10 %, récents, 200 o : 313 avant, 323 maintenant). Les
colonnes `NaiveHeads` et `NaiveIds` sont identiques au chiffre publié près. **Une seule cellule
change de verdict** : 100k, 1 %, éparpillés, forme `longue`, 200 o, `Range` gagnait (1,06) et c'est
maintenant non tranché (4 878 ko contre 4 979 ko, 2 % d'écart, moins que l'écart médiane - p99 de
`Range`, 105 ko). La cause probable est D-192 ; elle n'a pas été isolée par bissection.

### Lignes de base

`NaiveHeads` (échange des têtes par entité, D-188) est la ligne de base de la tranche 6 (D-056) ;
`NaiveIds` (envoi de tous les identifiants, code de #365 renommé) est la seconde. Les trois sont
des `Reconciler` de `mx-sync` sur la trame `06`, avec la même couche de trames.

### Conditions

- Commit mesuré : `40cd871944b2b4990e1ec085ecfb6e7bfe1083aa` (arbre propre, code de `Range`
  de `chaine/360` après #415 et #416). Machine : windows x86_64, Intel i7-14700HX, 28 threads
  logiques, 14 Go de RAM. `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil `bench` (hérite de
  `release`). Le profil « un seul pair » est défini ci-dessous ; la grille de #394, mesurée à
  `35a7af06ba80d2555479085c1dd7fea187eafde5`, est remplacée par celle-ci.
- Mesure en octets et en RTT : **déterministe par graine** (sorties `resultats.txt` des deux
  séances identiques hors lignes `temps_ms`, vérifié par `diff`). Seuls les temps varient.
- Journaux. Chaque pair détient `N` opérations ; chacun en a `d × N` que l'autre n'a pas
  (`d` = 0,1, 1, 10 %), donc `2 d N` opérations à échanger, `N (1 + d)` au total. Les opérations
  propres à un pair sont **closes par descendance** (aucune bifurcation). Le Store est
  `MemStore` (index AVL natif de `sync_digest`, D-181) : le repli O(N) n'est jamais utilisé.
- Jeu synthétique : entités `state` en chaînes de `c` opérations (chaque opération cite la
  précédente) et entités `obs` d'une seule opération. Forme **moyenne** : `c = 16`, 20 % des
  opérations en `obs`. Priorité par entité : 2 % `Flash`, 18 % `Immediate`, 80 % `Routine`. Chaque
  entité a une fenêtre d'activité d'un cinquantième de la durée. Auteur unique. Générateur et
  identifiants : `SplitMix64` selon la graine.
- Profil **récents** : les `2 d N` opérations les plus récentes en HLC, chaque entité allant
  entièrement à un seul pair (queues de chaînes après une coupure).
- Profil **éparpillés** : queues de 1 à 3 opérations d'entités tirées au hasard, réparties sur
  toute la durée (retards isolés).
- Profil **un seul pair** : les `d × N` opérations les plus récentes en HLC, contiguës, sont
  toutes à A ; B n'a rien de propre (donc `d × N` opérations à échanger, au lieu de `2 d N`).
  Écarts 0,1, 1, 10 % sur toutes les tailles, plus 20 % à 10k et 100k. Les identifiants sont tirés
  par `SplitMix64` : ils sont hachés, jamais linéaires (l'empreinte de `Range` est une somme).
- Formes testées en plus à 100k (écarts 1 et 10 %, budgets 200 et 1 200 o) : `courte`
  (`c = 2`), `longue` (`c = 256`), `obs` (80 % d'`obs`, `c = 16`), `etat` (0 % d'`obs`, `c = 16`).
- Budgets de trame : 200 o et 1 200 o sur toute la grille, y compris 1M. Graines : 11 (10k), 7
  (100k), 3 (1M), 5 (formes). **Avec moins de 100 graines, p99 est le maximum** (rang le plus
  proche) ; à 1M, 3 graines : ordre de grandeur de la dispersion, pas un vrai p99. Aucune cellule
  n'a atteint le plafond de 900 s par session. 3 graines à 1M ont été choisies sur l'estimation
  faite à 10k et 100k (2,2 Go de pic mémoire à 1M), pas à cause d'un dépassement.
- `Range` : `RangeConfig::default()` (empreinte de 16 o, plafond de travail 1 024). `NaiveHeads` et
  `NaiveIds` : `default()`.
- Parité : les trois méthodes rejouent le même journal, le même budget, la même graine, dans la même
  exécution. Chaque session est contrôlée : elle doit se terminer, aucun message ne doit dépasser le
  budget, et les deux ensembles de différences (`to_send` du détenteur, `to_request` de celui qui
  manque) doivent être **exactement** ceux posés par le générateur ; sinon la cellule est « non
  convergé » avec la graine, jamais omise. Reprise sur perte : non exercée (aucune perte, relève de
  la section suivante). Opération trop grande : non exercée (160 o par opération, budget minimal 200
  o). Priorités : mêmes trois niveaux pour les trois méthodes.
- Coût d'une demande et d'une opération, identique pour les trois : une demande d'opérations
  est un message de 16 o + 32 o par référence, **8 références au plus** ; une opération
  transférée coûte **160 o** (enveloppe compressée d'une `obs` de 64 o, 161 o, tranche 2 : valeur
  modélisée, non mesurée sur ce jeu). Une opération connue du détenteur (`to_send`) part sans
  demande ; une opération que seul celui qui manque connaît (`to_request`) coûte une demande.
  `NaiveHeads` ne rend que `to_request` : toutes ses opérations passent par une demande, c'est la
  conséquence du protocole, pas un choix de la mesure. Les octets d'opérations sont les mêmes
  pour les trois méthodes (mêmes opérations transférées, une fois chacune).
- **Octets** (total) = octets de réconciliation (messages `06` des deux sens, demandes de
  parents de `NaiveHeads` comprises) + octets de demandes + octets d'opérations.
- **RTT total** = nombre d'allers-retours de la session de réconciliation (un message de
  l'initiateur et la réponse du répondeur), plus 1 aller-retour de transfert dès qu'au moins une
  opération est transférée (demandes et opérations, les envois du détenteur partent en même
  temps), même définition pour les trois.
- Séances : 2 sur le commit mesuré, l'une après l'autre sur la même machine, 80 et 83 min,
  archivées sous `target/mesures/seances-20261225-grille/seance-{1,2}/` (`resultats.txt`,
  `journal.txt`, `tableaux.md`) avec `comparatif.md`. **Octets et RTT : écart entre séances nul**
  (`diff` des `resultats.txt` hors lignes `temps_ms` : 0 ligne différente sur 2 442), donc tout
  écart d'octets ou de RTT entre méthodes dépasse l'écart entre séances. Les temps varient (jusqu'à
  8,9 s d'écart entre séances sur une ligne `temps_ms`) et ne sont pas interprétés : les deux
  séances ont partagé la machine avec la série du moteur et les essais de CI.

### Tableaux : octets totaux, médiane (p99) en ko ; RTT total médian

Lecture : « non tranché » = l'écart entre la meilleure et `Range` est plus petit que l'écart
médiane - p99 de `Range`. Toutes les cellules ont convergé pour les trois méthodes sur toutes les
graines. Extrait de `seance-1/resultats.txt` ; `tableaux.md` en donne la version brute en octets.

#### Budget 200 o, forme moyenne

| cellule | Range ko | NaiveHeads ko | NaiveIds ko | Heads/Range | Ids/Range | RTT R / H / I | meilleur |
|---|---|---|---|---|---|---|---|
| n=10000 d=0,1% recents b=200 | 6,9 (9,2) | 554,0 (554,1) | 853,3 (853,7) | 80,30 | 123,66 | 12 / 2523 / 5001 | Range |
| n=10000 d=1,0% recents b=200 | 51,2 (53,4) | 612,4 (612,9) | 885,3 (885,4) | 11,97 | 17,30 | 46 / 2656 / 5002 | Range |
| n=10000 d=10,0% recents b=200 | 466,0 (477,9) | 1 193,4 (1 197,2) | 1 203,8 (1 204,1) | 2,56 | 2,58 | 323 / 4211 / 5001 | Range |
| n=100000 d=0,1% recents b=200 | 50,5 (54,0) | 5 541,7 (5 541,8) | 8 535,0 (8 535,2) | 109,64 | 168,86 | 44 / 25143 / 50002 | Range |
| n=100000 d=1,0% recents b=200 | 483,2 (497,8) | 6 127,2 (6 127,9) | 8 853,6 (8 853,8) | 12,68 | 18,32 | 375 / 26329 / 50002 | Range |
| n=100000 d=10,0% recents b=200 | 5 029,4 (5 059,0) | 11 937,9 (11 943,1) | 12 039,5 (12 039,8) | 2,37 | 2,39 | 4248 / 41966 / 50002 | Range |
| n=1000000 d=0,1% recents b=200 | 487,0 (489,7) | 55 418,8 (55 419,1) | 85 350,3 (85 350,3) | 113,81 | 175,27 | 383 / 251325 / 500002 | Range |
| n=1000000 d=1,0% recents b=200 | 4 999,3 (5 040,4) | 61 255,9 (61 260,3) | 88 535,9 (88 536,0) | 12,25 | 17,71 | 4159 / 263007 / 500001 | Range |
| n=1000000 d=10,0% recents b=200 | 59 504,6 (59 553,3) | 119 440,0 (119 446,3) | 120 396,1 (120 396,3) | 2,01 | 2,02 | 65875 / 420245 / 500002 | Range |
| n=10000 d=0,1% eparpilles b=200 | 43,2 (46,7) | 553,0 (553,3) | 853,3 (853,5) | 12,81 | 19,76 | 111 / 2520 / 5001 | Range |
| n=10000 d=1,0% eparpilles b=200 | 388,0 (431,7) | 605,9 (606,5) | 885,3 (885,3) | 1,56 | 2,28 | 954 / 2662 / 5002 | Range |
| n=10000 d=10,0% eparpilles b=200 | 1 863,2 (1 895,6) | 1 136,9 (1 138,8) | 1 203,9 (1 204,0) | 0,61 | 0,65 | 4089 / 3962 / 5002 | NaiveHeads |
| n=100000 d=0,1% eparpilles b=200 | 612,9 (637,4) | 5 533,1 (5 534,6) | 8 534,9 (8 535,0) | 9,03 | 13,93 | 1565 / 25163 / 50002 | Range |
| n=100000 d=1,0% eparpilles b=200 | 4 841,4 (4 903,9) | 6 061,8 (6 063,4) | 8 853,4 (8 853,5) | 1,25 | 1,83 | 12103 / 26581 / 50001 | Range |
| n=100000 d=10,0% eparpilles b=200 | 24 269,1 (24 340,0) | 11 390,8 (11 398,7) | 12 039,5 (12 039,6) | 0,47 | 0,50 | 55898 / 39576 / 50002 | NaiveHeads |
| n=1000000 d=0,1% eparpilles b=200 | 7 088,7 (7 134,1) | 55 335,8 (55 335,9) | 85 349,8 (85 350,0) | 7,81 | 12,04 | 18225 / 251590 / 500001 | Range |
| n=1000000 d=1,0% eparpilles b=200 | 56 005,2 (56 095,4) | 60 636,7 (60 644,4) | 88 536,0 (88 536,1) | 1,08 | 1,58 | 141842 / 265717 / 500002 | Range |
| n=1000000 d=10,0% eparpilles b=200 | 277 987,5 (278 031,4) | 114 093,5 (114 097,9) | 120 396,0 (120 396,1) | 0,41 | 0,43 | 656789 / 395594 / 500001 | NaiveHeads |
| n=10000 d=0,1% uncote b=200 | 5,3 (8,2) | 550,9 (550,9) | 852,7 (852,7) | 104,64 | 161,95 | 13 / 2515 / 5007 | Range |
| n=10000 d=1,0% uncote b=200 | 22,3 (25,1) | 583,0 (583,4) | 877,8 (877,8) | 26,10 | 39,30 | 24 / 2586 / 5052 | Range |
| n=10000 d=10,0% uncote b=200 | 201,3 (205,6) | 898,3 (899,3) | 1 128,9 (1 128,9) | 4,46 | 5,61 | 166 / 3451 / 5502 | Range |
| n=10000 d=20,0% uncote b=200 | 399,7 (404,2) | 1 247,6 (1 250,9) | 1 407,9 (1 407,9) | 3,12 | 3,52 | 323 / 4447 / 6002 | Range |
| n=100000 d=0,1% uncote b=200 | 23,9 (28,5) | 5 510,7 (5 510,8) | 8 527,3 (8 527,5) | 230,64 | 356,90 | 28 / 25086 / 50051 | Range |
| n=100000 d=1,0% uncote b=200 | 201,4 (207,5) | 5 834,1 (5 837,0) | 8 778,5 (8 778,6) | 28,97 | 43,60 | 163 / 25768 / 50502 | Range |
| n=100000 d=10,0% uncote b=200 | 2 003,7 (2 011,3) | 8 981,9 (8 985,9) | 11 289,5 (11 289,5) | 4,48 | 5,63 | 1651 / 34510 / 55002 | Range |
| n=100000 d=20,0% uncote b=200 | 4 015,4 (4 018,3) | 12 485,1 (12 486,9) | 14 079,4 (14 079,5) | 3,11 | 3,51 | 3337 / 44496 / 60001 | Range |
| n=1000000 d=0,1% uncote b=200 | 206,4 (206,7) | 55 110,2 (55 110,3) | 85 275,0 (85 275,1) | 267,05 | 413,21 | 183 / 250792 / 500502 | Range |
| n=1000000 d=1,0% uncote b=200 | 2 010,2 (2 013,2) | 58 339,6 (58 345,6) | 87 785,9 (87 785,9) | 29,02 | 43,67 | 1673 / 257536 / 505002 | Range |
| n=1000000 d=10,0% uncote b=200 | 20 053,4 (20 070,1) | 89 852,5 (89 853,8) | 112 895,5 (112 895,7) | 4,48 | 5,63 | 16609 / 345265 / 550002 | Range |

#### Budget 1 200 o, forme moyenne

| cellule | Range ko | NaiveHeads ko | NaiveIds ko | Heads/Range | Ids/Range | RTT R / H / I | meilleur |
|---|---|---|---|---|---|---|---|
| n=10000 d=0,1% recents b=1200 | 15,5 (25,3) | 199,9 (200,0) | 375,6 (375,8) | 12,86 | 24,17 | 8 / 173 / 315 | Range |
| n=10000 d=1,0% recents b=1200 | 49,2 (56,3) | 255,9 (256,1) | 407,6 (407,7) | 5,20 | 8,28 | 9 / 201 / 315 | Range |
| n=10000 d=10,0% recents b=1200 | 423,8 (430,1) | 819,1 (820,9) | 726,1 (726,3) | 1,93 | 1,71 | 34 / 459 / 314 | Range |
| n=100000 d=0,1% recents b=1200 | 44,7 (49,7) | 1 999,8 (2 000,4) | 3 757,2 (3 757,4) | 44,78 | 84,14 | 7 / 1598 / 3127 | Range |
| n=100000 d=1,0% recents b=1200 | 436,8 (444,5) | 2 578,7 (2 580,1) | 4 075,8 (4 075,9) | 5,90 | 9,33 | 39 / 1771 / 3127 | Range |
| n=100000 d=10,0% recents b=1200 | 4 205,9 (4 222,0) | 8 227,0 (8 228,4) | 7 261,8 (7 262,0) | 1,96 | 1,73 | 347 / 4277 / 3127 | Range |
| n=1000000 d=0,1% recents b=1200 | 432,7 (433,0) | 20 025,2 (20 025,4) | 37 572,6 (37 572,6) | 46,28 | 86,83 | 37 / 15812 / 31252 | Range |
| n=1000000 d=1,0% recents b=1200 | 4 467,4 (4 486,8) | 25 869,6 (25 872,5) | 40 758,4 (40 758,4) | 5,79 | 9,12 | 428 / 17469 / 31252 | Range |
| n=1000000 d=10,0% recents b=1200 | 44 456,3 (44 481,7) | 82 449,6 (82 461,8) | 72 618,6 (72 618,7) | 1,85 | 1,63 | 4686 / 42492 / 31252 | Range |
| n=10000 d=0,1% eparpilles b=1200 | 114,7 (129,6) | 200,0 (200,0) | 375,7 (375,8) | 1,74 | 3,28 | 66 / 180 / 315 | Range |
| n=10000 d=1,0% eparpilles b=1200 | 499,7 (537,2) | 256,8 (257,0) | 407,6 (407,6) | 0,51 | 0,82 | 260 / 297 / 315 | NaiveHeads |
| n=10000 d=10,0% eparpilles b=1200 | 985,2 (1 024,5) | 811,1 (811,9) | 726,2 (726,2) | 0,82 | 0,74 | 345 / 475 / 315 | NaiveIds |
| n=100000 d=0,1% eparpilles b=1200 | 1 982,1 (2 088,6) | 2 001,7 (2 002,0) | 3 757,2 (3 757,3) | 1,01 | 1,90 | 1015 / 1758 / 3127 | non tranché |
| n=100000 d=1,0% eparpilles b=1200 | 8 287,7 (8 435,4) | 2 569,8 (2 570,4) | 4 075,8 (4 075,8) | 0,31 | 0,49 | 4130 / 2891 / 3127 | NaiveHeads |
| n=100000 d=10,0% eparpilles b=1200 | 12 600,6 (12 615,5) | 8 129,1 (8 131,6) | 7 261,8 (7 261,9) | 0,65 | 0,58 | 4710 / 4697 / 3127 | NaiveIds |
| n=1000000 d=0,1% eparpilles b=1200 | 21 502,3 (21 656,6) | 20 020,4 (20 020,7) | 37 572,4 (37 572,4) | 0,93 | 1,75 | 10542 / 17512 / 31252 | NaiveHeads |
| n=1000000 d=1,0% eparpilles b=1200 | 106 943,1 (107 236,9) | 25 718,7 (25 720,6) | 40 758,4 (40 758,5) | 0,24 | 0,38 | 51399 / 28777 / 31252 | NaiveHeads |
| n=1000000 d=10,0% eparpilles b=1200 | 162 195,6 (162 455,9) | 81 573,4 (81 578,2) | 72 618,4 (72 618,4) | 0,50 | 0,45 | 62953 / 46930 / 31252 | NaiveIds |
| n=10000 d=0,1% uncote b=1200 | 15,3 (24,9) | 196,8 (196,8) | 374,5 (374,5) | 12,83 | 24,41 | 9 / 166 / 315 | Range |
| n=10000 d=1,0% uncote b=1200 | 21,6 (37,1) | 225,6 (225,8) | 395,3 (395,3) | 10,46 | 18,33 | 6 / 181 / 318 | Range |
| n=10000 d=10,0% uncote b=1200 | 194,6 (198,6) | 515,5 (517,3) | 603,4 (603,4) | 2,65 | 3,10 | 20 / 304 / 346 | Range |
| n=10000 d=20,0% uncote b=1200 | 366,8 (373,2) | 838,7 (841,1) | 834,5 (834,5) | 2,29 | 2,27 | 37 / 459 / 377 | Range |
| n=100000 d=0,1% uncote b=1200 | 23,5 (26,3) | 1 970,0 (1 970,5) | 3 744,9 (3 744,9) | 83,98 | 159,65 | 7 / 1582 / 3130 | Range |
| n=100000 d=1,0% uncote b=1200 | 189,4 (200,9) | 2 270,7 (2 273,8) | 3 953,0 (3 953,1) | 11,99 | 20,87 | 18 / 1672 / 3158 | Range |
| n=100000 d=10,0% uncote b=1200 | 1 718,6 (1 724,6) | 5 192,9 (5 195,9) | 6 034,0 (6 034,0) | 3,02 | 3,51 | 150 / 2935 / 3440 | Range |
| n=100000 d=20,0% uncote b=1200 | 3 416,4 (3 422,3) | 8 430,8 (8 433,7) | 8 346,1 (8 346,2) | 2,47 | 2,44 | 315 / 4419 / 3752 | Range |
| n=1000000 d=0,1% uncote b=1200 | 164,7 (190,4) | 19 709,6 (19 709,8) | 37 449,6 (37 449,7) | 119,67 | 227,38 | 6 / 15725 / 31283 | Range |
| n=1000000 d=1,0% uncote b=1200 | 1 732,5 (1 734,4) | 22 741,5 (22 741,6) | 39 530,6 (39 530,7) | 13,13 | 22,82 | 161 / 16529 / 31565 | Range |
| n=1000000 d=10,0% uncote b=1200 | 16 944,0 (16 948,6) | 52 014,9 (52 017,4) | 60 340,3 (60 340,3) | 3,07 | 3,56 | 1564 / 29253 / 34377 | Range |

#### Forme du DAG (100k)

`NaiveHeads` dépend de la forme : ses octets suivent le nombre d'entités (une tête par entité) et
son RTT suit la profondeur des chaînes à remonter. Chaînes courtes (`courte`) : ses octets
doublent à 200 o (13,8 Mo contre 6,1 Mo en forme moyenne, 1 %, récents) et il devient **plus cher
que `NaiveIds`**. Chaînes longues ou sans `obs` (`longue`, `etat`) : il tombe à 5,1 et 2,0 Mo
(récents, 1 %). Avec 80 % d'`obs`, il coûte plus que `NaiveIds` (18,5 contre 8,9 Mo). Le verdict
**sur écarts éparpillés change donc avec la forme** : à 10 %, `NaiveHeads` coûte moins que `Range`
sur `moyenne`, `courte`, `longue` et `etat`, et autant sur `obs` (écart de 1 % à 200 o et à
1 200 o, où `NaiveIds` est de toute façon le moins cher) ; sans `obs` (`etat`), `NaiveHeads`
bat `Range` dès 1 % (rapports 0,42 et 0,14). Sur écarts récents, `Range` gagne dans toutes les
formes. Le profil « un seul pair » n'est mesuré que sur la forme moyenne.

| cellule | Range ko | NaiveHeads ko | NaiveIds ko | Heads/Range | Ids/Range | RTT R / H / I | meilleur |
|---|---|---|---|---|---|---|---|
| n=100000 d=1,0% recents forme=courte b=200 | 504,5 (505,4) | 13 773,1 (13 775,3) | 8 853,5 (8 853,6) | 27,30 | 17,55 | 422 / 61239 / 50001 | Range |
| n=100000 d=1,0% recents forme=courte b=1200 | 432,8 (437,7) | 5 273,9 (5 274,7) | 4 075,8 (4 075,8) | 12,19 | 9,42 | 37 / 3917 / 3127 | Range |
| n=100000 d=10,0% recents forme=courte b=200 | 5 227,8 (5 236,2) | 19 244,0 (19 247,3) | 12 039,5 (12 039,6) | 3,68 | 2,30 | 4680 / 72029 / 50002 | Range |
| n=100000 d=10,0% recents forme=courte b=1200 | 4 219,9 (4 239,3) | 10 838,4 (10 839,7) | 7 261,8 (7 261,9) | 2,57 | 1,72 | 348 / 5269 / 3127 | Range |
| n=100000 d=1,0% eparpilles forme=courte b=200 | 4 872,3 (4 936,8) | 13 782,2 (13 784,8) | 8 853,5 (8 853,6) | 2,83 | 1,82 | 12183 / 62060 / 50002 | Range |
| n=100000 d=1,0% eparpilles forme=courte b=1200 | 8 365,9 (8 383,4) | 5 278,1 (5 279,6) | 4 075,8 (4 075,8) | 0,63 | 0,49 | 4169 / 5492 / 3127 | NaiveIds |
| n=100000 d=10,0% eparpilles forme=courte b=200 | 24 278,6 (24 385,5) | 19 555,2 (19 559,6) | 12 039,5 (12 039,5) | 0,81 | 0,50 | 55931 / 79741 / 50001 | NaiveIds |
| n=100000 d=10,0% eparpilles forme=courte b=1200 | 12 567,3 (12 569,8) | 10 727,4 (10 730,6) | 7 261,8 (7 261,8) | 0,85 | 0,58 | 4704 / 10563 / 3127 | NaiveIds |
| n=100000 d=1,0% recents forme=longue b=200 | 486,3 (497,6) | 5 107,6 (5 111,5) | 8 855,3 (8 863,6) | 10,50 | 18,21 | 384 / 21892 / 50009 | Range |
| n=100000 d=1,0% recents forme=longue b=1200 | 431,9 (441,9) | 2 203,0 (2 224,0) | 4 076,9 (4 081,9) | 5,10 | 9,44 | 37 / 1966 / 3128 | Range |
| n=100000 d=10,0% recents forme=longue b=200 | 5 094,4 (5 141,7) | 11 003,6 (11 018,0) | 12 039,5 (12 052,4) | 2,16 | 2,36 | 4389 / 39565 / 50001 | Range |
| n=100000 d=10,0% recents forme=longue b=1200 | 4 178,6 (4 184,9) | 8 047,0 (8 066,7) | 7 261,8 (7 269,6) | 1,93 | 1,74 | 350 / 14296 / 3127 | Range |
| n=100000 d=1,0% eparpilles forme=longue b=200 | 4 878,2 (4 982,9) | 4 978,7 (4 979,3) | 8 853,5 (8 853,5) | 1,02 | 1,81 | 12200 / 21550 / 50001 | non tranché |
| n=100000 d=1,0% eparpilles forme=longue b=1200 | 8 093,7 (8 133,9) | 2 192,2 (2 192,6) | 4 075,8 (4 075,8) | 0,27 | 0,50 | 4043 / 2258 / 3127 | NaiveHeads |
| n=100000 d=10,0% eparpilles forme=longue b=200 | 23 981,3 (24 251,7) | 9 988,7 (9 989,9) | 12 039,5 (12 039,5) | 0,42 | 0,50 | 55085 / 32424 / 50001 | NaiveHeads |
| n=100000 d=10,0% eparpilles forme=longue b=1200 | 12 640,3 (12 878,8) | 8 042,4 (8 043,8) | 7 261,8 (7 261,8) | 0,64 | 0,57 | 4748 / 3132 / 3127 | NaiveIds |
| n=100000 d=1,0% recents forme=obs b=200 | 534,0 (540,2) | 18 507,3 (18 510,4) | 8 853,5 (8 853,5) | 34,65 | 16,58 | 502 / 83130 / 50002 | Range |
| n=100000 d=1,0% recents forme=obs b=1200 | 443,7 (452,7) | 6 998,4 (7 000,0) | 4 075,8 (4 075,8) | 15,77 | 9,19 | 42 / 5380 / 3127 | Range |
| n=100000 d=10,0% recents forme=obs b=200 | 5 365,5 (5 386,3) | 24 914,4 (24 928,0) | 12 039,5 (12 039,6) | 4,64 | 2,24 | 5015 / 100835 / 50002 | Range |
| n=100000 d=10,0% recents forme=obs b=1200 | 4 332,0 (4 343,9) | 13 373,2 (13 377,2) | 7 261,8 (7 261,9) | 3,09 | 1,68 | 362 / 9106 / 3127 | Range |
| n=100000 d=1,0% eparpilles forme=obs b=200 | 4 891,1 (4 924,0) | 18 455,7 (18 457,4) | 8 853,5 (8 853,6) | 3,77 | 1,81 | 12239 / 83093 / 50002 | Range |
| n=100000 d=1,0% eparpilles forme=obs b=1200 | 8 411,5 (8 445,6) | 6 976,0 (6 976,2) | 4 075,8 (4 075,8) | 0,83 | 0,48 | 4167 / 6764 / 3127 | NaiveIds |
| n=100000 d=10,0% eparpilles forme=obs b=200 | 24 323,5 (24 430,3) | 24 466,1 (24 469,5) | 12 039,5 (12 039,5) | 1,01 | 0,49 | 56052 / 99639 / 50001 | NaiveIds |
| n=100000 d=10,0% eparpilles forme=obs b=1200 | 12 673,3 (12 735,9) | 12 857,3 (12 858,4) | 7 261,8 (7 261,8) | 1,01 | 0,57 | 4711 / 10199 / 3127 | NaiveIds |
| n=100000 d=1,0% recents forme=etat b=200 | 473,9 (475,7) | 1 989,9 (1 990,8) | 8 853,4 (8 853,9) | 4,20 | 18,68 | 350 / 7327 / 50001 | Range |
| n=100000 d=1,0% recents forme=etat b=1200 | 431,4 (444,1) | 1 110,6 (1 116,6) | 4 075,8 (4 076,0) | 2,57 | 9,45 | 38 / 571 / 3127 | Range |
| n=100000 d=10,0% recents forme=etat b=200 | 4 899,2 (4 952,6) | 7 495,1 (7 496,6) | 12 015,5 (12 061,3) | 1,53 | 2,45 | 4003 / 16317 / 49901 | Range |
| n=100000 d=10,0% recents forme=etat b=1200 | 4 024,9 (4 056,3) | 6 803,2 (6 808,3) | 7 247,4 (7 274,7) | 1,69 | 1,80 | 273 / 1876 / 3121 | Range |
| n=100000 d=1,0% eparpilles forme=etat b=200 | 4 822,1 (4 955,9) | 2 016,8 (2 017,1) | 8 853,6 (8 853,6) | 0,42 | 1,84 | 12046 / 8253 / 50002 | NaiveHeads |
| n=100000 d=1,0% eparpilles forme=etat b=1200 | 8 088,7 (8 141,9) | 1 103,4 (1 103,5) | 4 075,9 (4 075,9) | 0,14 | 0,50 | 4032 / 1321 / 3127 | NaiveHeads |
| n=100000 d=10,0% eparpilles forme=etat b=200 | 20 484,2 (20 563,3) | 5 811,1 (5 839,6) | 11 193,6 (11 205,0) | 0,28 | 0,55 | 48704 / 17934 / 51574 | NaiveHeads |
| n=100000 d=10,0% eparpilles forme=etat b=1200 | 11 705,6 (11 733,9) | 4 655,6 (4 681,1) | 6 265,7 (6 279,1) | 0,40 | 0,54 | 4829 / 1795 / 3225 | NaiveHeads |

#### Décomposition (100k, 1 %, forme moyenne, 200 o), en octets

| profil | méthode | réconciliation | demandes | opérations | total |
|---|---|---|---|---|---|
| récents | `Range` | 136 464 | 26 704 | 320 000 | 483 168 |
| récents | `NaiveHeads` | 5 739 211 | 68 016 | 320 000 | 6 127 227 |
| récents | `NaiveIds` | 8 499 526 | 34 048 | 320 000 | 8 853 574 |
| éparpillés | `Range` | 4 492 990 | 29 008 | 320 000 | 4 841 358 |
| éparpillés | `NaiveHeads` | 5 673 831 | 68 000 | 320 000 | 6 061 831 |
| éparpillés | `NaiveIds` | 8 499 432 | 34 000 | 320 000 | 8 853 416 |
| un seul pair | `Range` | 40 852 | 544 | 160 000 | 201 364 |
| un seul pair | `NaiveHeads` | 5 640 148 | 34 000 | 160 000 | 5 834 148 |
| un seul pair | `NaiveIds` | 8 584 500 | 34 000 | 160 000 | 8 778 500 |

Chaque colonne est une médiane séparée : leur somme peut différer du total.

### Limites

- Aucune perte, aucune latence, aucun débit : les octets et les RTT sont ceux de la
  réconciliation seule. Le temps réel d'un RTT dépend du lien (non modélisé ici). La mesure sous
  perte est dans la section suivante.
- Les profils « éparpillés », « récents » et « un seul pair » sont des modèles ; `NaiveHeads`
  dépend de la forme du DAG (voir tableau des formes). Aucune bifurcation, un seul auteur, une
  seule `obs` par entité : une `obs` mise à jour de part et d'autre n'est pas mesurée. Le profil
  « un seul pair » n'est mesuré que sur la forme moyenne.
- 160 o par opération est un modèle. Il s'ajoute à l'identique aux trois méthodes ; changer cette
  valeur déplace les totaux, pas l'ordre des réconciliations. Les octets de demandes supposent des
  messages de 8 références, même au-dessus d'un budget de 200 o.
- `Range` rend parfois la même opération en `to_send` et en `to_request` (mesure `chevauchement_n`,
  médiane de 287 opérations sur 200 000 à échanger à 1M, 10 %, éparpillés, 200 o, p99 293 ; 188 et
  274 à 1M, 10 %, un seul pair, 1 200 o) : un moteur la transférerait deux fois. Le total la compte
  une fois, ce qui favorise légèrement `Range`.
- 3 graines à 1M, 5 pour les formes, 7 à 100k, 11 à 10k : p99 est le maximum, pas un centile.
- Les temps (`temps_ms`) ne sont pas interprétés : la grille a tourné pendant que d'autres
  mesures occupaient la machine (par exemple 1M, 10 %, éparpillés, 200 o : `Range` 121 s ici
  contre 33 s sur machine libre en #394). Ils sont archivés, pas publiés.
- Les trois réserves de la section suivante (liens, coût fixe par trame) s'appliquent aussi ici :
  les RTT et les octets sont des comptes de messages, pas des durées de radio.

### Commandes

```sh
sh scripts/mesures-grille.sh [dossier]    # une séance : resultats.txt, journal.txt, tableaux.md
MX_COMMANDE=scripts/mesures-grille.sh MX_FICHIER=resultats.txt sh scripts/mesures-seances.sh
MX_RAPIDE=1 sh scripts/mesures-grille.sh  # essai à blanc (10k, 1 %, 2 graines)
```

Les séances archivées ne sont pas versionnées (`target/` est ignoré) : les refaire avec la
commande `mesures-seances.sh` ci-dessus.
Mémoire : pic de 2,2 Go à 1M.

## Tranche 6a : chiffre clé n° 2 sous perte, dans le moteur (D-056, D-181, D-188, D-190, D-192, #373)

**Chiffres de `Range` périmés depuis #404** : voir la section « Tranche 6b : découpage, listes et
étendue de `mx-sync` ».

Le chiffre clé n° 2 mesuré dans le moteur réel (`mx-sim`, vrais `Engine`, vrais messages, liens
à 9,6 kbit/s avec perte) : `Range` contre `NaiveHeads` sur 10 000 opérations déjà présentes des
deux côtés, plus un écart à rattraper. La grille sur `Reconciler` pur est dans la section
précédente.

### Verdict

**Deux hypothèses tombent, la première avant le verdict lui-même.**

- **L'estimation de L-24 est fausse.** Elle déduisait « environ 16,7 h pour 2 000 opérations » pour
  une chaîne de `state` dépendants. Mesuré avec `Range` (une entité, 2 000 opérations, sans perte,
  9,6 kbit/s, 3 graines) : **11 520 s (3,2 h), maximum 17 010 s (4,7 h)**, et 3 graines sur 3
  convergent. Ce n'est pas un résultat favorable pour autant : 11 520 s font environ **35 fois les
  333 s** de transport d'un saut (2 000 opérations à 9,6 kbit/s), et `NaiveHeads` ne converge pas du
  tout en 24 h (0 sur 3). Le « 11 fois » de D-192 (3 640 s) vient d'un autre montage : deux nœuds,
  une écriture toutes les 6 s. Ici : trois nœuds, une écriture toutes les 100 ms (environ 1,7 ko/s
  écrits, **estimation** à environ 170 o par opération, pour 1,2 ko/s de lien : la file de 4 096 o
  de `a - relais` sature pendant les écritures, de 1 s à 201 s) et `relais - c` déjà coupé (à 0,5 s,
  avant la première écriture) jusqu'à 300 s. Les 333 s sont donc un dénominateur **approché** (deux
  sauts, premier saut saturé) : le temps absolu, 11 520 s, est la mesure.
- **Un rapport d'octets ne suffit pas à comparer les deux méthodes sous perte.** À 10 000
  opérations, `NaiveHeads` **ne converge dans aucune graine sous perte** (0 sur 101 au cas
  principal, 0 sur 13 dans chacune des 20 cellules de la matrice et des 4 cellules à plafond libre)
  alors que, sans perte, il converge toujours (médianes de 47 à 75 min, soit 2 810 à 4 510 s ;
  maximum 82 min, soit 4 940 s ; 8,7 à 16,5 Mo en médiane). Comparer des octets « jusqu'à la
  convergence » n'a pas de sens quand l'une des deux n'y arrive pas : on publie le nombre de graines
  qui convergent d'abord, les octets ensuite.

En cinq lignes :

1. **`Range` rattrape, `NaiveHeads` pas.** Cas principal (10 000 opérations communes, 1 % de
   récents des deux côtés, rafales de 30 % de S2, 101 graines) : `Range` converge 101 fois sur 101
   en **1 365 s (médiane), 2 335 s (p99), 283 ko** ; `NaiveHeads` 0 fois sur 101 en 6 h (3,0 Mo émis
   pour rien).
2. **Pourquoi (mesuré).** Une session complète de `NaiveHeads` à 10 000 opérations coûte environ
   **21 000 messages** émis par chaque nœud sur son lien, contre 182 et 94 pour `Range` aux deux
   extrémités (276 au relais), sans perte. Avec 10 % de perte par trame, une session de cette
   longueur est presque toujours interrompue, et elle repart ; à 10 000 opérations et 2 % de perte,
   le relais a émis 636 045 messages en 24 h (une quinzaine de sessions entières) sans en finir une.
   Le plafond de messages par `Tick` n'y est pour rien (série à plafond libre : mêmes convergences).
3. **Un seul côté a écrit** (le cas qui bouclait avant D-192) : `Range` converge 13 sur 13 dans les
   huit cellules, de 0,1 % à 20 % d'écart (2 000 opérations), de 100 s à 1 210 s en perte uniforme
   de 10 %, de 440 s à 10 300 s sous rafales de S2.
4. **Où `Range` perd, et ce qui reste lent.** Sur `Reconciler` pur, il perd sur écarts éparpillés à
   10 % et, à 1 200 o, dès 1 % (section précédente). Dans le moteur, il converge, mais **lentement
   sous rafales** : 10 560 s (2,9 h) à 1 % éparpillés, 11 495 s à 10 % récents, et **0 sur 13 en 6 h
   à 10 % éparpillés** (publié tel quel). La chaîne de `state` dépendants de 2 000 opérations prend
   3,2 h. Ce sont les limites de D-192 (un seul pair qui provoque toujours des écarts, la cadence
   qui coûte aux rafales, la chaîne d'une entité, onze fois le transport sur le banc de D-192, 35
   fois sur celui-ci).
5. **S1 et S2** (12 graines) : `Range` converge 12 sur 12 dans les deux (253 s et 519 s) ;
   `NaiveHeads` 12 sur 12 dans S1 (958 s, 3,8 fois plus long ; 2,4 fois plus d'octets à l'accord,
   349 763 contre 144 899, et 3,7 fois en fin d'exécution, 654 135 contre 176 206) mais **3 sur 12
   dans S2**.

### Conditions

- Commit mesuré : `d0f243ef4926ed1745f0ce14aefb88fb22090014` (arbre propre ; les commits suivants
  ajoutent le banc de la grille et son script, un test, l'exemple de diagnostic, les corrections de
  relecture de #417 et ce fichier, sans changer un octet publié : deux cellules ont été rejouées à
  l'identique après elles), sur `chaine/360` à `176fc9d` (#415 et #416 fusionnées, D-191 et D-192).
  Machine : windows x86_64, Intel i7-14700HX, 28 threads logiques (8 graines en parallèle), 14 Go de
  RAM. `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil `release`.
- Topologie : trois nœuds, `relais` (ancre du registre, n'écrit pas, comme S2) au milieu, `a` et
  `c` de part et d'autre. Liens `a - relais` et `relais - c` à 9,6 kbit/s dans les deux sens,
  latence de 50 ms, file de 4 096 o. Moteur : réconciliation à la période de 30 s (`Tick` de
  l'hôte), `EngineConfig` par défaut, plafond `sync_messages_per_tick` par défaut (16) sauf mention
  « libre » (100 000).
- Journaux préchargés (`mx_sim::preload`) : 10 000 opérations **indépendantes** (une entité par
  opération : 80 % `state` de 16 o de charge, 20 % `obs` de 24 o ; priorités 2 % `Flash`, 18 %
  `Immediate`, 80 % `Routine`), écrites par de vrais moteurs puis recopiées dans les journaux :
  aucune trame ne les transporte, aucune signature n'est comptée (`signs` = 0 au 10k). Le relais
  détient les 10 000 opérations communes, `a` et `c` en plus leurs écarts. Les opérations sont
  indépendantes (L-24 : une chaîne de `state` dépendants passe à une opération par `Tick`) : c'est
  le pire cas de `NaiveHeads`, dont chaque entité est une tête. La chaîne dépendante est mesurée à
  part.
- Profils d'écart (`d × N` opérations par pair, `d` = 0,1, 1, 10 %) : **récents** (les plus récentes
  en HLC, réparties entre `a` et `c`), **éparpillés** (positions tirées au hasard, réparties entre
  `a` et `c`) et **un seul côté** (les plus récentes, contiguës, toutes à `a` ; `d` = 0,1, 1, 10 et
  20 %, soit 2 000 opérations à 20 %). Identifiants hachés (vrais `OpId`).
- Pertes : **rafales de S2** (Gilbert-Elliott, 6 s à 10 % puis 2 s à 90 %, perte moyenne de 30 %) et
  **uniforme de 10 %** (Bernoulli), dans les deux sens ; témoin **sans perte**.
- Parité : les deux méthodes tournent dans le même moteur, avec le même `EngineConfig`, les mêmes
  liens, le même journal et la même graine. Renvois (D-190), cadence (D-192), plafond de messages
  et priorités sont ceux du moteur, identiques pour les deux. Opérations trop grandes : non
  exercées (au plus 24 o de charge). Trame : 200 o (défaut du moteur).
  `NaiveHeads` ne converge qu'au `Tick` suivant l'échange (constat de #385) : pris tel quel.
- Mesure : `t_converge` = premier instant de sonde (toutes les 5 s) où les journaux des trois nœuds
  sont égaux, compté depuis la mise en relation des liens (résolution 5 s) ; **octets, trames et
  4 compteurs d'énergie** (`bytes_tx`, `frames_tx`, `verify_strict`, `ed25519_signs`, sommés sur
  les trois nœuds) relevés **à cet instant** ; sans convergence, relevés en fin de durée (6 h).
  L'exécution s'arrête 10 min après l'accord. Une exécution non convergée compte pour l'infini
  dans la médiane et le p99 de `t_converge` : jamais écartée.
- Médiane = rang `n / 2` des valeurs triées (exacte pour n impair : 13 et 101 graines). p99 =
  rang le plus proche ; **avec 13 graines c'est le maximum**, avec 101 c'est la 100e valeur.
- Temps simulé : il ne dépend pas de la machine ; aucune durée de calcul n'est publiée sauf le
  budget de la série (ci-dessous).
- Séances : **2**, archivées sous `target/mesures/seances-20261225-cle2-finale/seance-{1,2}/`
  (`resultats.txt`, `brut-*.txt`, `journal.txt`) avec `comparatif.md`. La séance 1 est la matrice
  complète (53 min). La séance 2 est un **sous-ensemble** (13 min : rafales, récents et
  éparpillés à 1 et 10 %, un seul côté à 1 et 20 %, témoin, S1 et S2) pour tenir le budget de
  calcul de 90 min ; elle ne rejoue pas le cas principal à 101 graines, le plafond libre ni
  la perte uniforme. Sur ses 296 lignes communes avec la séance 1, **l'écart entre séances est nul**
  (`comparatif.md`, aucune ligne différente) : tout écart entre méthodes le dépasse. Total : 66 min
  de calcul. La séance 1 a tourné en même temps que la grille du `Reconciler` pur.

### Cas principal : 101 graines, rafales de S2, 1 % d'écart récent des deux côtés

| grandeur (médiane, p99 = 100e valeur de 101) | `Range` | `NaiveHeads` |
|---|---|---|
| graines convergées | **101 / 101** | **0 / 101** (6 h) |
| `t_converge` | 1 365 s (p99 2 335 s) | non convergé (`inf`) |
| octets émis (jusqu'à l'accord ; 6 h pour `NaiveHeads`) | 283 398 o (p99 349 119) | 2 994 214 o (p99 3 262 043) |
| trames émises (`frames_tx`) | 1 881 (p99 2 410) | 29 145 (p99 31 692) |
| trames perdues | 418 (p99 576) | 5 817 (p99 6 250) |
| énergie `bytes_tx` | 283 398 (p99 349 119) | 2 994 214 (p99 3 262 043) |
| énergie `frames_tx` | 1 881 (p99 2 410) | 29 145 (p99 31 692) |
| énergie `verify_strict` | 428 (p99 509) | 8 (p99 8) |
| énergie `ed25519_signs` | 0 | 0 |

`verify_strict` de `Range` : les 200 opérations de l'écart sont vérifiées à l'arrivée sur
chaque nœud qui les reçoit, plus les renvois ; `NaiveHeads` n'en a pas fait entrer. Aucune
signature : les journaux sont préchargés.

### Matrice : 10 000 opérations, plafond par défaut

`R` = `Range`, `H` = `NaiveHeads`. « conv. » = graines convergées sur graines lancées. `t` en
secondes, médiane / p99 (**p99 = maximum** sauf à 101 graines) ; `aucune` : aucune graine n'a
convergé. « ko » = octets émis, médiane (p99 pour
`Range`) : la mention « (accord) » ou « (6 h) » de la cellule dit s'ils sont relevés à l'accord ou
en fin de durée sans accord ; les valeurs « (6 h) » ne sont **pas comparables** aux valeurs «
(accord) ». Les lignes « aucune » (sans perte) ont 3 graines, les autres 13 (101 pour le cas
principal).

| écart | profil | perte | graines | R conv. | R t méd. / p99 (s) | R ko méd. (p99) | R trames | H conv. | H t méd. / p99 (s) | H ko méd. |
|---|---|---|---|---|---|---|---|---|---|---|
| 0,1% | récents (2 côtés) | aucune | 3 | 3/3 | 75 / 75 | 56,8 (57,8) | 351 | 3/3 | 2845 / 2845 | 8 807,2 (accord) |
| 1% | récents (2 côtés) | aucune | 3 | 3/3 | 70 / 75 | 179,1 (186,7) | 1196 | 3/3 | 2960 / 2965 | 9 191,5 (accord) |
| 10% | récents (2 côtés) | aucune | 3 | 3/3 | 410 / 500 | 1 354,6 (1 408,3) | 9258 | 3/3 | 4510 / 4940 | 16 466,2 (accord) |
| 0,1% | éparpillés (2 côtés) | aucune | 3 | 3/3 | 65 / 75 | 214,8 (229,0) | 1218 | 3/3 | 2810 / 2845 | 8 695,9 (accord) |
| 1% | éparpillés (2 côtés) | aucune | 3 | 3/3 | 460 / 465 | 1 531,7 (1 588,6) | 8555 | 3/3 | 2955 / 2970 | 9 195,5 (accord) |
| 10% | éparpillés (2 côtés) | aucune | 3 | 3/3 | 2780 / 3025 | 9 045,2 (9 574,6) | 51760 | 3/3 | 3920 / 3935 | 14 141,8 (accord) |
| 0,1% | récents (2 côtés) | rafales 30 % | 13 | 13/13 | 590 / 1085 | 98,4 (124,6) | 673 | 0/13 | aucune | 2 986,2 (6 h) |
| 1% | récents (2 côtés) | rafales 30 % | 13 | 13/13 | 1540 / 2325 | 304,2 (349,1) | 2012 | 0/13 | aucune | 2 932,5 (6 h) |
| 1% | récents (2 côtés) | rafales 30 % | 101 | 101/101 | 1365 / 2335 | 283,4 (349,1) | 1881 | 0/101 | aucune | 2 994,2 (6 h) |
| 10% | récents (2 côtés) | rafales 30 % | 13 | 13/13 | 11495 / 12580 | 2 702,5 (3 108,1) | 17163 | 0/13 | aucune | 2 995,3 (6 h) |
| 0,1% | éparpillés (2 côtés) | rafales 30 % | 13 | 13/13 | 1435 / 2395 | 227,3 (312,5) | 1520 | 0/13 | aucune | 2 931,1 (6 h) |
| 1% | éparpillés (2 côtés) | rafales 30 % | 13 | 13/13 | 10560 / 13035 | 2 182,4 (2 212,8) | 12605 | 0/13 | aucune | 3 003,5 (6 h) |
| 10% | éparpillés (2 côtés) | rafales 30 % | 13 | **0/13 non convergé** | aucune | 4 717,7 (5 042,2) (6 h) | 26809 | 0/13 | aucune | 3 069,8 (6 h) |
| 0,1% | un seul côté | rafales 30 % | 13 | 13/13 | 440 / 1020 | 62,7 (111,8) | 416 | 0/13 | aucune | 3 125,8 (6 h) |
| 1% | un seul côté | rafales 30 % | 13 | 13/13 | 825 / 1665 | 144,0 (201,0) | 1006 | 0/13 | aucune | 3 095,2 (6 h) |
| 10% | un seul côté | rafales 30 % | 13 | 13/13 | 5050 / 6280 | 1 126,8 (1 330,0) | 7741 | 0/13 | aucune | 3 036,4 (6 h) |
| 20% | un seul côté | rafales 30 % | 13 | 13/13 | 10300 / 11905 | 2 406,9 (2 571,6) | 16366 | 0/13 | aucune | 3 059,9 (6 h) |
| 0,1% | récents (2 côtés) | uniforme 10 % | 13 | 13/13 | 110 / 180 | 60,6 (72,4) | 381 | 0/13 | aucune | 13 672,5 (6 h) |
| 1% | récents (2 côtés) | uniforme 10 % | 13 | 13/13 | 155 / 230 | 183,7 (234,3) | 1190 | 0/13 | aucune | 13 671,7 (6 h) |
| 10% | récents (2 côtés) | uniforme 10 % | 13 | 13/13 | 1155 / 1320 | 1 712,6 (1 844,8) | 10963 | 0/13 | aucune | 14 180,0 (6 h) |
| 0,1% | éparpillés (2 côtés) | uniforme 10 % | 13 | 13/13 | 170 / 245 | 176,5 (204,6) | 1034 | 0/13 | aucune | 13 703,8 (6 h) |
| 1% | éparpillés (2 côtés) | uniforme 10 % | 13 | 13/13 | 1140 / 1330 | 1 539,4 (1 620,2) | 8610 | 0/13 | aucune | 13 677,1 (6 h) |
| 10% | éparpillés (2 côtés) | uniforme 10 % | 13 | 13/13 | 7080 / 8020 | 8 994,0 (9 420,5) | 51123 | 0/13 | aucune | 14 147,4 (6 h) |
| 0,1% | un seul côté | uniforme 10 % | 13 | 13/13 | 100 / 200 | 43,0 (56,1) | 262 | 0/13 | aucune | 13 680,9 (6 h) |
| 1% | un seul côté | uniforme 10 % | 13 | 13/13 | 140 / 195 | 91,1 (106,2) | 625 | 0/13 | aucune | 13 606,4 (6 h) |
| 10% | un seul côté | uniforme 10 % | 13 | 13/13 | 680 / 830 | 790,1 (958,9) | 5225 | 0/13 | aucune | 13 936,7 (6 h) |
| 20% | un seul côté | uniforme 10 % | 13 | 13/13 | 1210 / 1515 | 1 573,0 (1 686,5) | 10619 | 0/13 | aucune | 14 115,5 (6 h) |

Une cellule non convergée est publiée telle quelle : `Range` à 10 % éparpillés sous rafales
(0 sur 13 en 6 h, plafond par défaut et plafond libre), et `NaiveHeads` partout sous perte.

#### Plafond de messages libre (100 000 au lieu de 16)

Décision du 2026-12-24 : publier avec et sans le plafond. Quatre cellules à 10 % d'écart, 13
graines, rafales et perte uniforme : **les convergences sont les mêmes** (`Range` 13 sur 13 sauf
éparpillés sous rafales 0 sur 13 ; `NaiveHeads` 0 sur 13 partout). Les écarts de `t_converge` de
`Range` entre plafond par défaut et libre (récents, 10 %, rafales : 11 495 s contre 10 845 s,
p99 12 580 s dans les deux) sont **non tranchés** : plus petits que l'écart médiane - p99 de la
même ligne (1 085 s).

| écart | profil | perte | graines | R conv. | R t méd. / p99 (s) | R ko méd. (p99) | R trames | H conv. | H t méd. / p99 (s) | H ko méd. |
|---|---|---|---|---|---|---|---|---|---|---|
| 10% | récents (2 côtés) | rafales 30 % | 13 | 13/13 | 10845 / 12580 | 2 702,5 (2 990,5) | 17163 | 0/13 | aucune | 2 999,5 (6 h) |
| 10% | éparpillés (2 côtés) | rafales 30 % | 13 | **0/13 non convergé** | aucune | 4 630,9 (4 929,5) (6 h) | 26324 | 0/13 | aucune | 2 987,5 (6 h) |
| 10% | récents (2 côtés) | uniforme 10 % | 13 | 13/13 | 1120 / 1315 | 1 707,5 (1 844,9) | 10954 | 0/13 | aucune | 14 255,7 (6 h) |
| 10% | éparpillés (2 côtés) | uniforme 10 % | 13 | 13/13 | 7090 / 8020 | 8 993,9 (9 447,2) | 51128 | 0/13 | aucune | 14 057,1 (6 h) |

### S1 et S2 : les 4 compteurs d'énergie bruts (12 graines, médiane / p99 = maximum)

Compteurs de **fin d'exécution** (3 600 s pour S1, 7 200 s pour S2, réconciliation périodique
comprise) ; ceux relevés à l'accord (`conv_`) sont dans `resultats.txt`. Sommés sur les trois nœuds.
`NaiveHeads` S2 : 3 graines sur 12 convergent, les médianes `conv_` ne portent que sur elles.

| scénario | méthode | convergées | `t_converge` (s) | `bytes_tx` | `frames_tx` | `verify_strict` | `ed25519_signs` |
|---|---|---|---|---|---|---|---|
| S1 | `Range` | 12 / 12 | 253 / 307 | 176 206 / 195 921 | 2 677 / 2 874 | 512 / 548 | 482 / 482 |
| S1 | `NaiveHeads` | 12 / 12 | 958 / 1 069 | 654 135 / 678 123 | 9 361 / 9 522 | 432 / 458 | 482 / 482 |
| S2 | `Range` | 12 / 12 | 519 / 1 189 | 494 549 / 675 228 | 6 807 / 8 947 | 692 / 736 | 382 / 382 |
| S2 | `NaiveHeads` | **3 / 12** | `inf` | 2 361 033 / 3 062 370 | 33 793 / 42 913 | 389 / 622 | 382 / 382 |

`ed25519_signs` est le même pour les deux : les écritures sont les mêmes. `verify_strict` est
plus petit pour `NaiveHeads` dans S1 (432 contre 512) comme dans S2 (389 contre 692) ; la cause
n'est pas établie ici (dans S1, `NaiveHeads` converge pourtant 12 sur 12).
Avec le plafond libre : `Range` à l'identique, `NaiveHeads` à moins de 4 % près sur les octets
(non tranché) et mêmes convergences.

### Chaîne de `state` dépendants (L-24), mesure à part

Une seule entité, `a` écrit pendant que `relais - c` est coupé (une écriture toutes les 100 ms),
sans perte, 9,6 kbit/s, `Tick` de l'hôte toutes les 30 s, sonde de 10 s (200 opérations) et de
30 s (2 000 opérations). Médiane / p99 = maximum.

| chaîne | méthode | convergées | `t_converge` | octets émis |
|---|---|---|---|---|
| 200 opérations (5 graines) | `Range` | 5 / 5 | 70 s / 150 s | 433 214 / 564 840 |
| 200 opérations (5 graines) | `NaiveHeads` | 5 / 5 | 1 900 s / 4 810 s | 3 930 983 / 9 751 938 |
| 2 000 opérations (3 graines) | `Range` | 3 / 3 | 11 520 s / 17 010 s | 23 203 408 / 34 211 386 |
| 2 000 opérations (3 graines) | `NaiveHeads` | **0 / 3** (24 h) | `inf` | 164 429 164 / 165 807 893 (24 h) |

Le temps par opération de `Range` n'est pas constant : 0,35 s à 200, 5,8 s à 2 000. Cause non
établie ici ; D-192 la place dans les trames refusées par la file de 4 096 o et les demandes de
parents.

### Mécanisme de `NaiveHeads` sous perte (diagnostic, exemple `diag_session`)

Une graine, relais passif, 1 % d'opérations propres par pair, perte uniforme. `Sync` = messages de
réconciliation émis par un nœud (`items` de la classe `Sync`).

| N | perte | méthode | convergé | messages `Sync` émis (a, c) |
|---|---|---|---|---|
| 10 000 | 0 | `NaiveHeads` | 2 960 s | 21 004, 20 789 |
| 10 000 | 0 | `Range` | 75 s | 182, 94 |
| 1 000 | 0 | `NaiveHeads` | 295 s | 2 096, 2 081 |
| 300 | 10 % | `NaiveHeads` | 4 310 s | 4 993, 4 677 |
| 1 000 | 10 % | `NaiveHeads` | 166 935 s (46 h) | 196 784, 197 021 |
| 3 000 | 10 % | `NaiveHeads` | non (6 h) | 27 407, 27 485 |
| 10 000 | 2 % | `NaiveHeads` | non (24 h) | 318 625, 317 453 |
| 10 000 | 10 % | `NaiveHeads` | non (6 h) | 32 425, 31 602 |

Sans perte, une session complète tient en environ 21 000 messages par nœud. Sous perte, le nombre
de messages dépasse de beaucoup ce total (N=1 000, 10 % : 196 784 contre 2 096 sans perte) : les
sessions sont recommencées, et seules les tailles où une session tient entre deux interruptions
(N = 300) finissent vite. **Hypothèse non vérifiée par une trace de sessions** : le moteur
abandonne une session après 4 renvois (D-190), et la période la rouvre de zéro ; le nombre de
messages est compatible avec cela, pas une preuve.

### Limites

Les trois premières viennent d'une revue externe et sont justes. **Conséquence à retenir : les
temps publiés ici sont optimistes pour une vraie radio ; la comparaison entre méthodes est plus
solide que les temps absolus.**

- **Liens full-duplex.** Les liens de `mx-sim` émettent et reçoivent en même temps. Une radio lente
  fait souvent l'un ou l'autre (semi-duplex) et partage son canal entre voisins : les échanges
  d'une réconciliation, qui alternent requête et réponse, y seraient plus lents, et ceux de
  plusieurs liens voisins se gêneraient.
- **Aucun coût fixe par trame.** Ni préambule, ni en-têtes de couche basse, ni chiffrement ou
  authentification de la trame : seuls les octets du message comptent. Cela avantage les méthodes
  qui envoient beaucoup de petites trames, donc `NaiveHeads` (21 000 messages d'une centaine
  d'octets par session) plus que `Range`. Avec un coût fixe, l'écart entre les deux grandirait.
- **Personne n'écrit pendant la réconciliation** dans S1, S2 et la matrice : les écritures se
  font avant la coupure ou pendant elle, jamais pendant le rattrapage. Une écriture nouvelle ouvre
  une session de plus (`Tick` de l'écrivain) et change les écarts en cours de route : non mesuré.
- **Opérations indépendantes.** Chaque opération a sa propre entité : c'est le cas le plus
  défavorable à `NaiveHeads` (une tête par entité), et il rend la comparaison favorable à `Range`.
  La chaîne dépendante est mesurée à part, sur une seule entité, et c'est le cas le plus
  défavorable aux deux (`Range` : 3,2 h pour 2 000 opérations). Les formes intermédiaires de la
  grille (`Reconciler` pur) ne sont pas rejouées dans le moteur.
- **Deux écrivains, un relais passif.** Trois nœuds seulement ; un seul relais, qui ne détient que
  les opérations communes ; pas de bifurcation ni d'`obs` mise à jour des deux côtés.
- **Cause de la non-convergence de `NaiveHeads`.** Le nombre de messages est mesuré ; le
  recommencement des sessions est une inférence (voir le tableau de mécanisme), pas une trace. Le
  plafond de 4 renvois (D-190) est une constante du moteur : une série où il ne limiterait pas
  n'existe pas ; le moteur n'a pas été modifié ici.
- **Perte.** Deux modèles seulement (rafales de S2 et Bernoulli à 10 %) ; pas de perte
  asymétrique ni de coupure pendant la réconciliation. Les temps sous rafales dépendent des durées
  d'état choisies dans S2 (6 s et 2 s), sans source.
- **Graines.** 13 par cellule : médiane exacte, mais p99 = maximum. Seul le cas principal (101
  graines) a un vrai p99. 3 graines au témoin sans perte et à la chaîne de 2 000 opérations, 5 à
  celle de 200.
- **Séance 2 partielle** (voir Conditions). Le temps de calcul n'est pas une mesure : la séance 1
  a partagé la machine avec la grille.
- **Ce qui reste lent** (D-192, non corrigé ici) : sous rafales, `Range` met de 1,4 à 3,2 h pour 1 %
  d'écarts éparpillés, 10 % récents ou 10 à 20 % d'écart d'un côté, et ne finit pas en 6 h à 10 %
  éparpillés ;
  une chaîne de `state` dépendants de 2 000 opérations prend 3,2 h ; un pair qui provoque toujours
  des écarts garde la période de base.
- Les profils d'écart et la forme des données sont des modèles (comme pour la grille) ; 160 o par
  opération n'est pas utilisé ici : les octets sont ceux du vrai moteur.

### Les quatre chiffres clés

| n° | chiffre | état |
|---|---|---|
| 2 | octets de rattrapage, `Range` contre `NaiveHeads` | grille sur `Reconciler` pur (section précédente, rejouée) ; sous perte dans le moteur (cette section) : `Range` converge, `NaiveHeads` pas à 10 000 opérations ; énergie sur S1 et S2 ci-dessus |

### Commandes

```sh
# la série complète (2 séances complètes, environ 106 min de calcul ; une séance : bash scripts/mesures-cle2-perte.sh [dossier])
MX_LIBRE_PERMILLES=100 MX_COMMANDE=scripts/mesures-cle2-perte.sh MX_FICHIER=resultats.txt     bash scripts/mesures-seances.sh
# séance 2 réduite, telle que lancée ici
MX_LOSSES=burst30 MX_PERMILLES=10,100 MX_CAPS=defaut MX_UNCOTE_PERMILLES=10,200 MX_MAIN_SEEDS=0     bash scripts/mesures-cle2-perte.sh target/mesures/seances-20261225-cle2-finale/seance-2
MX_RAPIDE=1 bash scripts/mesures-cle2-perte.sh   # essai à blanc (500 opérations, 1 graine)
MX_DIAG=1 MX_CLE2=0 MX_SERIES=0 bash scripts/mesures-cle2-perte.sh   # tableau de mécanisme (4 min)
# chaîne de `state` dépendants (L-24)
cargo run --release -p mx-sim --example series -- crates/mx-sim/scenarios/L24-chaine-state-200.toml
cargo run --release -p mx-sim --example series -- crates/mx-sim/scenarios/L24-chaine-state-2000.toml
```

La séance 2 réduite s'obtient en relançant le script avec les variables ci-dessus ; la commande
unique ci-dessus produit une séance 2 complète (environ 53 min de plus). Les séances archivées ne
sont pas versionnées (`target/` est ignoré) ; la chaîne et le diagnostic sont sous
`target/mesures/chaine/` et `target/mesures/diag/`.

## Tranche 5b : accès par préfixe, seuil d'administration et équivoque (D-174, D-175, D-176, D-177)

### Verdict

**Périmètre : hôte uniquement (allocateur de comptage x86_64), mesure sur carte MCU `#283` en
attente (D-158) ; aucune revendication de mesure sur carte ni de mesure sur classe 0 n'en
découle.** Les trois séries ci-dessous portent sur le commit
`ea2766322b0dde56715fec4d9b357a4755645dc1`.

**Série 1 — tailles filaires : 39 des 40 lignes tiennent dans 196 o ; une seule ne tient pas.**
En forme 3, le retrait ACL du préfixe le plus long (`c42/state/track/7f3a`, 20 o) avec un théâtre
de 8 o (`t1234567`) et le nom complet pèse **200 o** (marge **-4 o**) : il faut le `ShortNameId`
(**167 o**, marge +29 o) ou le palier 2. L'octroi du même préfixe en nom complet 8 o pèse 190 o
(marge +6 o). En nom complet, les retraits ACL pèsent exactement `180 + len(préfixe)` o au pire
cas (théâtre 8 o : 180, 183, 189 et 200 o), ce qui vérifie la formule de D-174 ; en `t1`, 6 o de
moins (174, 177, 183 et 194 o). En `ShortNameId`, la taille ne dépend plus du théâtre : les
octrois vont de 137 à 157 o et les retraits de 147 à 167 o. Les enrôlements sans `expires_at`
pèsent 162 à 168 o en nom complet et 135 o en `ShortNameId` ; avec `expires_at`, +10 o, soit
**172 à 178 o** en nom complet (marge +18 à +24 o) et 145 o en `ShortNameId`, conformément à
D-176. La preuve d'équivoque pèse **355 o** (deux racines, 0 parent) et **423 o** (1 parent
commun) en CBOR canonique, hors fil 200 o ; l'écart de 68 o est la paire d'`OpId` parents
complets de 32 o (+ 2 o d'en-tête CBOR chacun = 2 × 34 o), car un préfixe de parent
(`ParentPrefix`, D-084) vaut 16 o en forme compressée.

**Série 2 — évaluation du registre.** `is_authorized` sur une clé autorisée croît avec le nombre
de clés : 62,4–62,7 / 71,3–71,5 / 82,2–83,0 ns en médiane pour 10 / 100 / 1 000 clés. Les écarts
10→100 (8,8 à 9,1 ns) et 100→1 000 (10,7 à 11,5 ns) dépassent les écarts inter-séances des
mêmes lignes (0,24 à 0,74 ns) dans les 3 séances ; le p99 suit (68,6–69,5 / 80,6–81,4 /
88,0–88,6 ns). Au commit mesuré, le cas d'une clé révoquée restait à 118,3–121,5 ns : son
évolution avec N est **non tranchée** (écart 10→1 000 de 1,10 à 1,24 ns, inférieur aux écarts
inter-séances de 2,16 ns sur la ligne 10 clés et de 2,04 ns sur la ligne 1 000 clés), mais il
coûtait 37 à 58 ns
de plus que le cas autorisé, au-delà de l'écart inter-séances (≤2,50 ns). `can_write` croît
avec le nombre de règles ACL portées par l'auteur : 1 083,9–1 092,2 / 8 059,0–8 097,0 /
75 810–76 105 ns en médiane pour 10 / 100 / 1 000 règles (×7,4 puis ×9,4). Les écarts
10→100 (6 972 à 7 013 ns) et 100→1 000 (67 745 à 68 046 ns) dépassent les écarts
inter-séances (8,3 à 38 ns puis 295 ns) dans les 3 séances ; l'appel autorisé coûte 187 à
518 ns de plus que le refus à 10 et 100 règles et 1 695 à 1 930 ns de plus à 1 000 (écarts
inter-séances ≤295 ns), et entre ×30 et ×37 la ligne de base `AllowAll` à 10 règles
(29,6–29,9 ns, p99 32,6–34,3 ns), ×253 à ×273 à 100 règles et ×2 478 à ×2 570 à 1 000 règles.
Au commit mesuré, `can_write` balayait donc toutes les règles de l'auteur, refus compris.

> Note du 2026-12-29 (#664) : ce balayage a été retiré par la PR #363 (fusion `6ebaea9b`). Les
> valeurs `can_write` et celles de `is_authorized` sur une clé révoquée ci-dessus sont périmées.
> Une clé révoquée coûte désormais 55,1 à 56,7 ns en médiane pour 10 / 100 / 1 000 clés, donc moins
> que le cas autorisé (64,1 à 83,9 ns dans la même séance, commit `63e6ea5d`). Les valeurs
> courantes et leurs sources sont sous le tableau « Série 2 : latence de `is_authorized` et
> `can_write` ».

**Série 2 — recalcul de classe 0.** En `EngineConfig::class_0()`, `M_recalc` **reste borné
indépendamment du nombre d'entités**, comme après #298 (D-168) : pour 64, 256 et 1 000
entités × 20 opérations, il vaut en médiane 26 374 / 26 638 / 26 022 o après retrait ACL et
26 301 / 27 013 / 25 861 o après révocation d'administrateur au seuil `k_admin = 2`
(p99 de 26 205 à 27 389 o). La variation entre tailles est de 616 o (retrait ACL) et
1 152 o (révocation d'admin), sans tendance monotone, contre 27 165 → 121 084 o (+93 919 o)
avant #298 (section #275) ; c'est 0,9 à 1,3 Ko (+3,5 à +5,2 %) au-dessus des 24 989–25 669 o de
#298 (p99 25 709–25 733 o), terme constant de même ordre sans terme linéaire. `M_pic`
(1 327 963 / 5 246 787 / 20 874 515 o), `M_stable` (1 188 711 / 4 686 135 / 18 495 599 o),
`M_journal` (1 166 460 / 4 663 164 / 18 472 628 o), `M_moteur` (22 251 / 22 971 / 22 971 o)
et `M_transitoire` (139 156 / 559 452 / 2 378 916 o) sont identiques entre les deux
déclencheurs à l'octet près (médianes) : ils ne mesurent que l'admission et le journal.
`N_attente` vaut 8, 32 et 125 `Tick` dans les 3 séances, identique à #298. Le pire événement
`T_recalc` vaut en médiane 0,92–0,93 / 0,93–0,95 / 0,98–1,36 ms (retrait ACL) et 0,83–0,84 /
0,84–0,86 / 0,87–1,08 ms (révocation admin) pour 64 / 256 / 1 000 entités : l'écart 64→256
(0,004 à 0,022 ms, écart inter-séances 0,01 à 0,02 ms) n'est pas au-dessus de l'écart dans
les 3 séances, donc **non tranché** ; de même 256→1 000 (0,028 à 0,43 ms contre 0,21 à
0,38 ms à 1 000 entités), **non tranché**. Les p99 (0,86–1,10 ms à 64/256, 1,02–1,91 ms à
1 000) sont **non tranchés** de même (écart inter-séances 0,59–0,78 ms à 1 000 entités). En
revanche, à 64 et 256 entités, le retrait ACL coûte 0,072 à 0,099 ms de plus que la
révocation d'admin, au-delà des 0,01 à 0,02 ms d'écart inter-séances ; à 1 000 entités,
l'écart entre déclencheurs est **non tranché** (−0,03 à +0,29 ms contre 0,38 ms d'écart
inter-séances sur la ligne ACL).

**Série 3 — scénario de gouvernance sur 30 graines.** Sans perte, les 30 graines convergent
avec 2 051 trames émises en médiane (p99 2 067), 24 trames d'anti-entropie (p99 24), 74,5 trames
injectées (p99 87), 4 `Tick` de reconnexion (p99 4), 25 `Tick` au total (p99 25), 1 preuve
d'équivoque par graine et 19,5 refus `TooManyHeads` en médiane (p99 32). Avec les pertes de
`loss_for_seed(graine)` (10 à 30 %), la convergence tient sur les 30 graines : 2 034,5 trames
émises en médiane (p99 2 248), 346,5 trames perdues (p99 662), 105 trames d'anti-entropie
(p99 160), 154,5 trames injectées (p99 222), 11 `Tick` de reconnexion (p99 20), 114 `Tick` au
total (p99 213), toujours 1 preuve d'équivoque par graine et 19,5 refus `TooManyHeads`
(p99 32). Le nombre de refus `TooManyHeads` ne dépend pas des pertes : la bombe de branches est
locale au nœud feuille, dont le plafond de classe 0 est 8 têtes par auteur et par entité.

### Grandeurs nommées

Celles de « Tranche 5 : recalcul de révocation étalé en classe 0 » (#275) et « Tranche 5 :
parcours paginé des entités d'un auteur » (#298) : `T_recalc` (pire événement du déclencheur ou
d'un `Tick` de recalcul, ms), `N_attente` (`Tick` d'étalement), `M_pic`, `M_stable`,
`M_journal`, `M_moteur`, `M_transitoire` et `M_recalc` (octets). S'y ajoutent :

- `E_forme3` : taille en octets de l'enveloppe compressée en forme 3 (`CompressedUnit::encode`),
  jugée contre le plafond de 196 o (D-047) ; `marge = 196 - E_forme3`.
- `C_equivocation` : taille CBOR canonique de `EquivocationProof::encode`, opérations `state`
  de contenu 32 o, prise hors fil 200 o.
- `T_registre` : temps par appel en ns, moyenne d'un lot chronométré d'appels consécutifs
  (lot de 5 000 pour `is_authorized`, 1 000 / 200 / 20 pour `can_write` à 10 / 100 / 1 000
  règles, 100 000 pour `AllowAll`), 20 échantillons par graine et 10 graines.
- Série 3 : les neuf champs de `mx_sim::governance::GovernanceSummary` (`frames_sent`,
  `frames_delivered`, `frames_lost`, `anti_entropy_frames`, `injected_frames`,
  `reconnection_ticks`, `total_ticks`, `equivocation_proofs`, `too_many_heads_refusals`).

### Ligne de base

- Série 1 : plafond de 196 o de D-047 (trame de 200 o moins 4 o d'étiquette) et formule de
  D-174 (`180 + len(préfixe)` o au pire cas). Il n'y a pas de ligne de base instrumentée.
- Série 2, registre : `AllowAll` pour `can_write` ; registre à 10 clés et 10 règles ACL comme
  ligne de base des tailles 100 et 1 000. `is_authorized` n'a pas d'équivalent `AllowAll`.
- Série 2, recalcul : mêmes grandeurs et même protocole que #241 / #298 ; avant #298, `M_recalc`
  en classe 0 valait 27 165 / 43 981 / 121 084 o pour 64 / 256 / 1 000 entités (section #275),
  contre 24 989 à 25 733 o après #298. Aucune nouvelle ligne de base n'est instrumentée :
  `M_recalc` est comparé aux chiffres de #298 et à `EngineConfig::class_0()` seul.
- Série 3 : il n'y a pas de ligne de base naive ; les invariants du scénario de #332 sont
  vérifiés par `run_seed`. Les 30 graines sans perte et les 30 graines avec pertes sont
  comparées entre elles.

### Conditions

- Commit mesuré : `ea2766322b0dde56715fec4d9b357a4755645dc1` pour les 3 séances (temps,
  tailles, gouvernance et lignes mémoire autres que `M_recalc`) ; `M_recalc` est remesuré
  après déplacement de `trigger_frames` avant la ligne de base dans `measure_5b` (parité avec
  `measure()`, 239 o pour une trame ACL et 440 o pour deux trames de révocation retirés du
  pic) ; seuls ce fichier et ce déplacement sont modifiés après les séances, aucun protocole de
  temps ne change.
- Machine : windows x86_64, CPU `Intel(R) Core(TM) i7-14700HX`, 20 cœurs physiques et 28 threads
  logiques, 14,7 Go de RAM ; `rustc 1.100.0 (0ef1bc386 2026-11-09)`, profil `release`. Banc de
  temps épinglé par `scripts/pin-windows.ps1` (priorité haute, masque `MX_AFFINITY=21845`).
- Séances : 3 séances complètes, archivées sous `target/mesures/seances-5b/` (non versionné ;
  chaque séance contient `temps.txt`, `tailles.txt`, `gouvernance.txt` et `memoire.txt`).
  Les tailles, la synthèse de gouvernance et la mémoire sont déterministes : elles donnent des
  sorties identiques sur les 3 séances (écart 0).
- Graines : `MX_SEEDS=10` pour la latence du registre et le recalcul (5 pour 1 000 entités ×
  20 opérations, comme #241 / #298) ; 30 graines (1 à 30) pour le scénario de gouvernance.
  Médiane et p99 de la série 2 : rang le plus proche (`ceil(0,5 n)` et `ceil(0,99 n)`), le p99
  de 10 graines est le maximum ; série 3 : médiane par moyenne des 15e et 16e valeurs, p99 au
  rang `ceil(0,99 × 30) = 30`, donc le maximum.
- Série 1 : opérations construites avec `seal` / `seal_verified` puis `compress` (nom complet)
  ou `compress_short` (`ShortNameId`) ; HLC de référence `0x019b_76da_a800_0000` (2026),
  expiration à +24 h et horizon à l'HLC de référence, tous codés sur 8 octets CBOR ; graine et
  horloge sans effet.
- Série 2, registre : un administrateur dans l'ancre, N clés enrôlées (N = 10, 100, 1 000) et
  N règles ACL portées par la première clé (`c0000/state` à `c0999/state`), une clé révoquée à
  l'horizon 0 ; cas autorisé et cas refusé pour chaque méthode ; appels variés dans chaque lot
  (clé et HLC pour `is_authorized`, entité et HLC pour `can_write`).
- Série 2, recalcul : `Engine::new` avec le registre comme politique d'accès (*fail-closed*),
  `EngineConfig::class_0()` (budget de 8 entités par `Tick`, cache de 8) et `MemStore`.
  Entités `/t1/c42/state/track/{index}` de 20 opérations `state` en chaîne, contenu `Set` de
  16 o. Retrait ACL : ancre d'un administrateur, auteur enrôlé et autorisé sur `c42/state`,
  retrait du préfixe à l'horizon qui garde la première opération de chaque entité (N actions
  `Publish`). Révocation d'administrateur : ancre de 3 clés à `k_admin = 2`, administrateur
  compromis auteur de l'enrôlement et de l'octroi ACL de l'auteur, deux votes de révocation à
  l'horizon 0 (administrateurs 0 et 1), soit N actions `Retract`. `T_recalc` est le plus long
  des événements de déclencheur (votes compris) et des `Tick` de recalcul.
  Mémoire : outil `tools/mesure-alloc` en `MX_MODE=5b`, même protocole, trames de déclencheur
  allouées avant la ligne de base comme dans `measure()`, `M_recalc` mesuré au-dessus de
  `M_stable` sur la réception des trames de déclencheur et les `Tick` de recalcul.
- Rejeu :
  `MX_COMMANDE=scripts/mesures-5b.sh MX_FICHIER=temps.txt MX_SEANCES=3
  scripts/mesures-seances.sh target/mesures/seances-5b` (3 séances complètes) ;
  une séance seule : `scripts/mesures-5b.sh target/mesures/5b` ; mémoire seule :
  `MX_MODE=5b cargo run --release --manifest-path tools/mesure-alloc/Cargo.toml`.
  Sorties `temps.txt` (comparé par `xtask compare-sessions`), `tailles.txt`, `gouvernance.txt`
  et `memoire.txt`.

### Séances

Note du 2026-12-29 (#664) : les lignes `can_write` à registre et `is_authorized` « révoquée » de
ce tableau datent d'avant la PR #363 ; voir les valeurs courantes sous le tableau « Série 2 » plus
bas.

| mesure | méd S1 | méd S2 | méd S3 | écart méd | p99 S1 | p99 S2 | p99 S3 | écart p99 |
|---|---|---|---|---|---|---|---|---|
| can_write AllowAll (base) | 29.91 | 29.77 | 29.61 | 0.30 | 32.57 | 32.89 | 34.33 | 1.76 |
| is_authorized 10 clés autorisée | 62.50 | 62.68 | 62.42 | 0.26 | 68.62 | 69.48 | 69.02 | 0.86 |
| is_authorized 10 clés révoquée | 118.30 | 120.44 | 118.28 | 2.16 | 121.22 | 123.56 | 121.06 | 2.50 |
| can_write 10 clés autorisée | 1092.20 | 1084.80 | 1083.90 | 8.30 | 1119.30 | 1121.50 | 1124.40 | 5.10 |
| can_write 10 clés refusée | 899.50 | 898.20 | 896.50 | 3.00 | 939.40 | 935.20 | 949.00 | 13.80 |
| is_authorized 100 clés autorisée | 71.30 | 71.54 | 71.48 | 0.24 | 80.62 | 80.78 | 81.38 | 0.76 |
| is_authorized 100 clés révoquée | 118.48 | 119.84 | 118.68 | 1.36 | 121.54 | 123.10 | 122.06 | 1.56 |
| can_write 100 clés autorisée | 8064.50 | 8059.00 | 8097.00 | 38.00 | 8335.00 | 8263.50 | 8754.50 | 491.00 |
| can_write 100 clés refusée | 7590.00 | 7566.00 | 7579.00 | 24.00 | 8143.00 | 7934.50 | 7869.00 | 274.00 |
| is_authorized 1000 clés autorisée | 82.30 | 82.22 | 82.96 | 0.74 | 88.64 | 88.64 | 88.02 | 0.62 |
| is_authorized 1000 clés révoquée | 119.54 | 121.54 | 119.50 | 2.04 | 122.42 | 129.78 | 124.18 | 7.36 |
| can_write 1000 clés autorisée | 75810.00 | 76105.00 | 75945.00 | 295.00 | 78005.00 | 78030.00 | 78135.00 | 130.00 |
| can_write 1000 clés refusée | 74115.00 | 74175.00 | 74170.00 | 60.00 | 76810.00 | 77450.00 | 76275.00 | 1175.00 |
| T_recalc retrait ACL 64 entités x 20 ops (n=10, 64 actions) | 0.92 | 0.93 | 0.93 | 0.01 | 0.97 | 0.96 | 0.97 | 0.01 |
| N_attente retrait ACL 64 entités x 20 ops | 8.00 | 8.00 | 8.00 | 0.00 | 8.00 | 8.00 | 8.00 | 0.00 |
| T_recalc révocation admin k_admin=2 64 entités x 20 ops (n=10, 64 actions) | 0.83 | 0.84 | 0.84 | 0.01 | 0.87 | 0.88 | 1.09 | 0.22 |
| N_attente révocation admin k_admin=2 64 entités x 20 ops | 8.00 | 8.00 | 8.00 | 0.00 | 8.00 | 8.00 | 8.00 | 0.00 |
| T_recalc retrait ACL 256 entités x 20 ops (n=10, 256 actions) | 0.94 | 0.95 | 0.93 | 0.01 | 0.97 | 1.10 | 1.00 | 0.13 |
| N_attente retrait ACL 256 entités x 20 ops | 32.00 | 32.00 | 32.00 | 0.00 | 32.00 | 32.00 | 32.00 | 0.00 |
| T_recalc révocation admin k_admin=2 256 entités x 20 ops (n=10, 256 actions) | 0.84 | 0.85 | 0.86 | 0.02 | 0.87 | 0.86 | 1.06 | 0.20 |
| N_attente révocation admin k_admin=2 256 entités x 20 ops | 32.00 | 32.00 | 32.00 | 0.00 | 32.00 | 32.00 | 32.00 | 0.00 |
| T_recalc retrait ACL 1000 entités x 20 ops (n=5, 1000 actions) | 0.98 | 0.99 | 1.36 | 0.38 | 1.02 | 1.80 | 1.47 | 0.78 |
| N_attente retrait ACL 1000 entités x 20 ops | 125.00 | 125.00 | 125.00 | 0.00 | 125.00 | 125.00 | 125.00 | 0.00 |
| T_recalc révocation admin k_admin=2 1000 entités x 20 ops (n=5, 1000 actions) | 0.87 | 1.02 | 1.08 | 0.21 | 1.32 | 1.91 | 1.32 | 0.59 |
| N_attente révocation admin k_admin=2 1000 entités x 20 ops | 125.00 | 125.00 | 125.00 | 0.00 | 125.00 | 125.00 | 125.00 | 0.00 |

Les trois séances complètes donnent, pour chaque ligne temporelle, les écarts médiane et p99
ci-dessus. Les lignes déterministes (`N_attente`, tailles, gouvernance) et la mémoire ont un
écart nul. Pour les temps, l'écart médian vaut 0,24 à 38 ns hors `can_write` à 1 000 clés
(295 ns) et l'écart p99 jusqu'à 1 175 ns (`can_write` 1 000 clés refusée) ; `T_recalc` donne
0,01 à 0,02 ms d'écart médian à 64 et 256 entités, 0,21 à 0,38 ms à 1 000 entités, et
0,59 à 0,78 ms d'écart p99 à 1 000 entités. Les conclusions ci-dessus appliquent la règle de
jugement : un écart inférieur à cet écart inter-séances est écrit « non tranché » avec sa
valeur. Aucune séance n'est écartée : la séance 2 porte les p99 hauts à 1 000 entités
(1,796 et 1,909 ms) et la séance 3 un point haut de médiane (1,363 ms pour le retrait ACL à
1 000 entités) et de p99 (1,092 ms à 64 entités pour la révocation admin) ; ces points
restent dans les sorties archivées.

La mémoire est déterministe : `xtask compare-sessions` sur les trois `memoire.txt` donne un
écart médiane et p99 de 0 sur les 36 lignes (`M_pic`, `M_stable`, `M_journal`, `M_moteur`,
`M_transitoire`, `M_recalc` pour 2 déclencheurs × 3 tailles), mesurées avant le déplacement de
`trigger_frames` ; après ce déplacement, seules les six lignes `M_recalc` changent, de −239 o
(retrait ACL) ou −440 o (révocation admin), coût constant des trames de déclencheur désormais
hors ligne de base ; les cinq autres métriques restent identiques à l'octet.

### Série 1 : tailles filaires exactes en forme 3

Mesure `E_forme3` en octets ; `marge = 196 - E_forme3` ; « tient » si `E_forme3 <= 196 o`.

Enrôlements `_mx` :

| opération | théâtre | nom | taille forme 3 (o) | marge (o) | verdict |
|---|---|---|---|---|---|
| enrôlement | `t1` | complet | 162 | +34 | tient |
| enrôlement + `expires_at` | `t1` | complet | 172 | +24 | tient |
| enrôlement | `t1` | `ShortNameId` | 135 | +61 | tient |
| enrôlement + `expires_at` | `t1` | `ShortNameId` | 145 | +51 | tient |
| enrôlement | `t1234567` | complet | 168 | +28 | tient |
| enrôlement + `expires_at` | `t1234567` | complet | 178 | +18 | tient |
| enrôlement | `t1234567` | `ShortNameId` | 135 | +61 | tient |
| enrôlement + `expires_at` | `t1234567` | `ShortNameId` | 145 | +51 | tient |

Octrois ACL (`acl_grant`) :

| théâtre | nom | préfixe | taille forme 3 (o) | marge (o) | verdict |
|---|---|---|---|---|---|
| `t1` | complet | `""` | 164 | +32 | tient |
| `t1` | complet | `c42` | 167 | +29 | tient |
| `t1` | complet | `c42/state` | 173 | +23 | tient |
| `t1` | complet | `c42/state/track/7f3a` | 184 | +12 | tient |
| `t1` | `ShortNameId` | `""` | 137 | +59 | tient |
| `t1` | `ShortNameId` | `c42` | 140 | +56 | tient |
| `t1` | `ShortNameId` | `c42/state` | 146 | +50 | tient |
| `t1` | `ShortNameId` | `c42/state/track/7f3a` | 157 | +39 | tient |
| `t1234567` | complet | `""` | 170 | +26 | tient |
| `t1234567` | complet | `c42` | 173 | +23 | tient |
| `t1234567` | complet | `c42/state` | 179 | +17 | tient |
| `t1234567` | complet | `c42/state/track/7f3a` | 190 | +6 | tient |
| `t1234567` | `ShortNameId` | `""` | 137 | +59 | tient |
| `t1234567` | `ShortNameId` | `c42` | 140 | +56 | tient |
| `t1234567` | `ShortNameId` | `c42/state` | 146 | +50 | tient |
| `t1234567` | `ShortNameId` | `c42/state/track/7f3a` | 157 | +39 | tient |

Retraits ACL (`acl_retraction`, à l'horizon de référence) :

| théâtre | nom | préfixe | taille forme 3 (o) | marge (o) | verdict |
|---|---|---|---|---|---|
| `t1` | complet | `""` | 174 | +22 | tient |
| `t1` | complet | `c42` | 177 | +19 | tient |
| `t1` | complet | `c42/state` | 183 | +13 | tient |
| `t1` | complet | `c42/state/track/7f3a` | 194 | +2 | tient |
| `t1` | `ShortNameId` | `""` | 147 | +49 | tient |
| `t1` | `ShortNameId` | `c42` | 150 | +46 | tient |
| `t1` | `ShortNameId` | `c42/state` | 156 | +40 | tient |
| `t1` | `ShortNameId` | `c42/state/track/7f3a` | 167 | +29 | tient |
| `t1234567` | complet | `""` | 180 | +16 | tient |
| `t1234567` | complet | `c42` | 183 | +13 | tient |
| `t1234567` | complet | `c42/state` | 189 | +7 | tient |
| `t1234567` | complet | `c42/state/track/7f3a` | 200 | -4 | ne tient pas |
| `t1234567` | `ShortNameId` | `""` | 147 | +49 | tient |
| `t1234567` | `ShortNameId` | `c42` | 150 | +46 | tient |
| `t1234567` | `ShortNameId` | `c42/state` | 156 | +40 | tient |
| `t1234567` | `ShortNameId` | `c42/state/track/7f3a` | 167 | +29 | tient |

Preuve d'équivoque (`EquivocationProof::encode`, CBOR canonique, hors fil 200 o), opérations
`state` de référence `/t1/c42/state/track/7f3a`, contenu 32 o :

| opération `state` | parents | contenu (o) | `C_equivocation` (o) | hors fil 200 o |
|---|---|---|---|---|
| deux racines | 0 | 32 | 355 | oui |
| un parent commun | 1 | 32 | 423 | oui |

### Série 2 : latence de `is_authorized` et `can_write`

| mesure | médiane S1 / S2 / S3 (ns) | p99 S1 / S2 / S3 (ns) | écart méd / p99 (ns) |
|---|---|---|---|
| `can_write` `AllowAll` (base) | 29.91 / 29.77 / 29.61 | 32.57 / 32.89 / 34.33 | 0.30 / 1.76 |
| `is_authorized` 10 clés, autorisée | 62.50 / 62.68 / 62.42 | 68.62 / 69.48 / 69.02 | 0.26 / 0.86 |
| `is_authorized` 10 clés, révoquée | 118.30 / 120.44 / 118.28 | 121.22 / 123.56 / 121.06 | 2.16 / 2.50 |
| `can_write` 10 clés, autorisée | 1092.20 / 1084.80 / 1083.90 | 1119.30 / 1121.50 / 1124.40 | 8.30 / 5.10 |
| `can_write` 10 clés, refusée | 899.50 / 898.20 / 896.50 | 939.40 / 935.20 / 949.00 | 3.00 / 13.80 |
| `is_authorized` 100 clés, autorisée | 71.30 / 71.54 / 71.48 | 80.62 / 80.78 / 81.38 | 0.24 / 0.76 |
| `is_authorized` 100 clés, révoquée | 118.48 / 119.84 / 118.68 | 121.54 / 123.10 / 122.06 | 1.36 / 1.56 |
| `can_write` 100 clés, autorisée | 8064.50 / 8059.00 / 8097.00 | 8335.00 / 8263.50 / 8754.50 | 38.00 / 491.00 |
| `can_write` 100 clés, refusée | 7590.00 / 7566.00 / 7579.00 | 8143.00 / 7934.50 / 7869.00 | 24.00 / 274.00 |
| `is_authorized` 1 000 clés, autorisée | 82.30 / 82.22 / 82.96 | 88.64 / 88.64 / 88.02 | 0.74 / 0.62 |
| `is_authorized` 1 000 clés, révoquée | 119.54 / 121.54 / 119.50 | 122.42 / 129.78 / 124.18 | 2.04 / 7.36 |
| `can_write` 1 000 clés, autorisée | 75810.00 / 76105.00 / 75945.00 | 78005.00 / 78030.00 / 78135.00 | 295.00 / 130.00 |
| `can_write` 1 000 clés, refusée | 74115.00 / 74175.00 / 74170.00 | 76810.00 / 77450.00 / 76275.00 | 60.00 / 1175.00 |

**Valeurs courantes de `can_write` (note du 2026-12-29, #664).** Le tableau ci-dessus reste la
mesure de `ea27663`, antérieure à la PR #363 (fusion `6ebaea9b`), qui remplace le balayage des
règles par des recherches par préfixe. Valeurs en ns, médiane / p99 :

| mesure | PR #363, « après » | contrôle du 2026-12-29 |
|---|---|---|
| `can_write` 10 clés, autorisée | non donnée | 350.20 / 362.10 |
| `can_write` 10 clés, refusée | non donnée | 338.30 / 408.30 |
| `can_write` 100 clés, autorisée | 419.50 / 586.50 | 425.00 / 453.00 |
| `can_write` 100 clés, refusée | 435.00 / 537.00 | 437.50 / 472.00 |
| `can_write` 1 000 clés, autorisée | 470.00 / 585.00 | 475.00 / 520.00 |
| `can_write` 1 000 clés, refusée | 525.00 / 570.00 | 525.00 / 545.00 |

Sources : description de la PR #363 (`mesures_5b`, 10 graines × 20 échantillons) ; contrôle par
`MX_PART=temps MX_SEEDS=10 cargo run --release -p mx-sim --example mesures_5b`, commit `a3232945`
(`main` `930f2bb8` plus le banc d'insertion et `scripts/ci.sh`), Intel Core i7-14700HX, windows
x86_64, `rustc 1.101.0`, graines 1 à 10. Le contrôle est une seule séance, sans épinglage, sur une
machine partagée : il confirme l'ordre de grandeur, pas l'écart entre les deux colonnes.

**Valeurs courantes de `is_authorized` sur une clé révoquée (note du 2026-12-29, #664).** La PR
#363 les a aussi changées. Valeurs en ns, médiane / p99 :

| mesure | PR #363, « après » | contrôle du 2026-12-29 |
|---|---|---|
| `is_authorized` 10 clés, révoquée | non donnée | 55.18 / 67.96 |
| `is_authorized` 100 clés, révoquée | 58.58 / 86.86 | 55.12 / 99.44 |
| `is_authorized` 1 000 clés, révoquée | 56.38 / 72.26 | 56.68 / 67.02 |

Sources : description de la PR #363 ; contrôle par la même commande que ci-dessus, commit
`63e6ea5d` (branche de #664 après fusion de `main` `8c782971`), même machine, même `rustc`, mêmes
graines, une seule séance sans épinglage.

### Série 2 : recalcul de classe 0, retrait ACL et révocation d'administrateur

| déclencheur | entités | `N_attente` | `T_recalc` médiane S1 / S2 / S3 (ms) | p99 S1 / S2 / S3 (ms) | écart méd / p99 (ms) |
|---|---|---|---|---|---|
| retrait ACL | 64 | 8 | 0.921 / 0.931 / 0.929 | 0.966 / 0.957 / 0.969 | 0.01 / 0.01 |
| révocation admin `k_admin = 2` | 64 | 8 | 0.835 / 0.842 / 0.841 | 0.874 / 0.883 / 1.092 | 0.01 / 0.22 |
| retrait ACL | 256 | 32 | 0.943 / 0.947 / 0.933 | 0.968 / 1.097 / 1.000 | 0.01 / 0.13 |
| révocation admin `k_admin = 2` | 256 | 32 | 0.844 / 0.854 / 0.861 | 0.869 / 0.863 / 1.065 | 0.02 / 0.20 |
| retrait ACL | 1 000 | 125 | 0.980 / 0.989 / 1.363 | 1.017 / 1.796 / 1.471 | 0.38 / 0.78 |
| révocation admin `k_admin = 2` | 1 000 | 125 | 0.872 / 1.019 / 1.078 | 1.316 / 1.909 / 1.319 | 0.21 / 0.59 |

Graines : n = 10 pour 64 et 256 entités × 20 opérations, n = 5 pour 1 000 entités × 20
opérations, comme #241 / #298 ; chaque entité produit une action (`Publish` pour le retrait
ACL, `Retract` pour la révocation d'administrateur). Le détail mémoire par métrique est dans
le tableau suivant (`MX_MODE=5b`, 10 graines, 5 pour 1 000 entités).

| déclencheur | entités | `M_pic` méd. / p99 (o) | `M_stable` méd. / p99 (o) | `M_journal` méd. / p99 (o) | `M_moteur` méd. / p99 (o) | `M_transitoire` méd. / p99 (o) | `M_recalc` méd. / p99 (o) |
|---|---|---|---|---|---|---|---|
| retrait ACL | 64 | 1 327 963 / 1 332 123 | 1 188 711 / 1 191 015 | 1 166 460 / 1 168 764 | 22 251 / 22 251 | 139 156 / 143 316 | 26 374 / 27 142 |
| retrait ACL | 256 | 5 246 787 / 5 250 851 | 4 686 135 / 4 689 831 | 4 663 164 / 4 666 860 | 22 971 / 22 971 | 559 452 / 565 260 | 26 638 / 26 702 |
| retrait ACL | 1 000 | 20 874 515 / 20 884 179 | 18 495 599 / 18 510 975 | 18 472 628 / 18 488 004 | 22 971 / 22 971 | 2 378 916 / 2 392 996 | 26 022 / 26 678 |
| révocation admin `k_admin = 2` | 64 | 1 327 963 / 1 332 123 | 1 188 711 / 1 191 015 | 1 166 460 / 1 168 764 | 22 251 / 22 251 | 139 156 / 143 316 | 26 301 / 26 949 |
| révocation admin `k_admin = 2` | 256 | 5 246 787 / 5 250 851 | 4 686 135 / 4 689 831 | 4 663 164 / 4 666 860 | 22 971 / 22 971 | 559 452 / 565 260 | 27 013 / 27 389 |
| révocation admin `k_admin = 2` | 1 000 | 20 874 515 / 20 884 179 | 18 495 599 / 18 510 975 | 18 472 628 / 18 488 004 | 22 971 / 22 971 | 2 378 916 / 2 392 996 | 25 861 / 26 205 |

### Série 3 : synthèse du scénario de gouvernance `mx-sim`, 30 graines

`mx_sim::governance::{SEEDS, loss_for_seed, run_seed}`, graines 1 à 30, sans perte et avec les
pertes `loss_for_seed(graine)` (100 à 300 pour mille, soit 10 à 30 %). Médiane = moyenne des 15e
et 16e valeurs ; p99 = rang 30 (maximum).

| grandeur | sans perte, médiane | sans perte, p99 | pertes 10–30 %, médiane | pertes 10–30 %, p99 |
|---|---|---|---|---|
| `frames_sent` | 2 051,0 | 2 067,0 | 2 034,5 | 2 248,0 |
| `frames_delivered` | 2 039,0 | 2 054,0 | 1 647,5 | 1 828,0 |
| `frames_lost` | 0,0 | 0,0 | 346,5 | 662,0 |
| `anti_entropy_frames` | 24,0 | 24,0 | 105,0 | 160,0 |
| `injected_frames` | 74,5 | 87,0 | 154,5 | 222,0 |
| `reconnection_ticks` | 4,0 | 4,0 | 11,0 | 20,0 |
| `total_ticks` | 25,0 | 25,0 | 114,0 | 213,0 |
| `equivocation_proofs` | 1,0 | 1,0 | 1,0 | 1,0 |
| `too_many_heads_refusals` | 19,5 | 32,0 | 19,5 | 32,0 |

### Limites

- **Hôte uniquement (allocateur de comptage x86_64), mesure sur carte MCU `#283` en attente
  (D-158)** : le facteur hôte/microcontrôleur n'est pas mesuré et aucune revendication de
  mesure sur carte ne découle de cette section.
- Série 1 : tailles d'enveloppes forme 3 sans en-tête de transport ; l'étiquette de trame
  (1 o) porte la trame à **136 à 201 o** toutes formes confondues (135 à 200 o + 1 o), et
  **163 à 201 o** en nom complet (162 à 200 o + 1 o) ; le seuil de jugement reste 196 o
  (D-047). Seuls les théâtres de 2 et 8 o et les quatre préfixes demandés sont mesurés ; tout
  autre préfixe ajoute `len(préfixe) - len(préfixe_mesuré)` o. Le contenu CBOR suppose des HLC
  de 2026 (entiers sur 8 o) et une clé cible de 32 o.
- Série 1, preuve d'équivoque : `C_equivocation` ne comprend ni le transport ni une éventuelle
  enveloppe de trame (hors fil 200 o, D-177) ; seules les attestations unitaires (forme 0) et
  des contenus de 32 o sont mesurées.
- Série 2, registre : mesure mono-thread, registre en mémoire, 10 graines d'un administrateur ;
  au commit mesuré, la latence de `can_write` dépendait du nombre de règles portées par l'auteur
  (balayage linéaire de ses préfixes, retiré depuis par la PR #363), pas seulement du nombre de
  clés. Les lots chronométrés lissent le p99 par
  appel ; aucun coût de concurrence ni de persistance n'est mesuré.
- Série 2, recalcul : un seul auteur révoqué, entités de 20 opérations, contenu `Set` de 16 o,
  journal `MemStore` (parcours paginé natif). Le pic constant vaut pour un store qui implémente
  `entities_by_author_page` ; le repli par défaut du port reste linéaire (limite de #298). Le
  cas « révocation d'administrateur » mesure un administrateur compromis auteur de l'enrôlement
  et de l'octroi ACL de l'auteur ; les autres combinaisons de droits terrain invalidés
  (révocations de nœuds, retraits ACL, plusieurs cibles) ne sont pas mesurées séparément.
  `redb` n'est pas mesuré (squelette en 7a).
- Série 3 : scénario `mx-sim` déterministe (11 nœuds, temps virtuel, topologie complète), sans
  radio ni transport réel ; les métriques sont des comptes, pas des temps. `run_seed` vérifie
  les invariants de convergence, de seuil `k_admin`, d'ACL, de recouvrement et d'équivoque à
  chaque graine ; un échec arrête le banc. Les pertes suivent `loss_for_seed` (10 à 30 %), pas
  une distribution arbitraire.

## Organisation agentique : ligne de base (2026-12-23, avant D-186)

Mesure de l'organisation, pas du code : de quoi comparer la fin de T6 à aujourd'hui. Rejeu :
`python scripts/bench/tokens.py --branches` et
`python scripts/bench/prs.py <prs.json> <issues.json>`
(JSON de `gh pr list --state merged --json ...` et `gh issue list --state all --json ...`).

| Mesure (25 nov. au 23 déc. 2026) | Valeur |
|---|---|
| Commits sur `main` / PR fusionnées | 780 / 207 |
| Code / tests / crates | 83 592 lignes Rust / 1 578 `#[test]` / 18 |
| Médiane de taille d'une PR | 380 lignes (ajouts + suppressions) |
| Délai création → fusion d'une PR | médiane 0,5 h, p90 17 h |
| Issues / label `bug` / commits `fix` | 168 / 9 / 38 sur 780 |

Tokens, par modèle (sessions de cette machine seulement) :

| Modèle | Appels | Sortie | Cache lu |
|---|---|---|---|
| Sonnet 5.5, sous-agents | 5 884 | 4,80 M | 485 M |
| Opus 5.5, session principale | 4 219 | 3,23 M | 936 M |
| Opus 5.5, sous-agents | 651 | 0,68 M | 37 M |
| Haiku 5.5, sous-agents | 280 | 0,50 M | 15 M |
| Sonnet 5.5, session principale | 361 | 0,36 M | 43 M |
| Opus 5.6, session principale | 76 | 0,10 M | 22 M |

Limites : pas de workers d'autres fournisseurs ni d'autres machines ; 185 PR sur 207 sans jalon,
donc pas de découpage fiable par tranche ; coût par issue non mesuré (voir `--branches`).

### Fin de T6a (2026-12-25), comparée à la ligne de base

Mêmes scripts. Les totaux sont cumulés depuis le début du projet.

| Mesure | 23 déc. | 25 déc. |
|---|---|---|
| Commits sur `main` / PR fusionnées | 780 / 207 | 928 / 237 |
| Lignes Rust / `#[test]` | 83 592 / 1 578 | 101 509 / 1 946 |
| Issues / label `bug` / commits `fix` | 168 / 9 / 38 | 179 / 14 / 60 |
| Médiane de taille d'une PR | 380 lignes | 407 lignes ; 914 pour les 15 PR de la chaîne #360 |
| Délai création → fusion, médiane (p90) | 0,5 h (17 h) | 0,6 h (12,1 h) ; 0,9 h (2,3 h) pour la chaîne #360 |

Tokens de sortie, cumulés (le 25 déc. vers 21 h) :

| Modèle | 23 déc. | 25 déc. |
|---|---|---|
| Sonnet 5.5, sous-agents | 4,80 M | 7,10 M |
| Opus 5.5, session principale | 3,23 M | 3,27 M |
| Opus 5.5, sous-agents | 0,68 M | 0,75 M |
| Sonnet 5.5, session principale | 0,36 M | 0,66 M |
| Opus 5.6, session principale | 0,10 M | 0,63 M |
| Haiku 5.5, sous-agents | 0,50 M | 0,50 M |
| Sonnet 5.6 et Opus 5.6, sous-agents | 0 | 0,13 M |
| Total | 9,67 M | 13,04 M |

Mutation complète de fin de T6a (`main` à `10129c6`, 12 crates, deux machines, Windows et Linux) :
2 400 mutants, 0 survivant, 1 819 détectés, 565 non compilables, 16 dépassements de temps justifiés
(2 boucles sans fin créées par le mutant ; 14 où un test avait déjà échoué).

Limites : celles de la ligne de base ; le compte ne sépare pas la T6a des autres travaux faits les
mêmes jours. Les tailles de PR incluent tests et documentation.

## Pré-T6b : sortie moteur, contre-pression par crédit et scénarios revue externe (D-193, 2026-12-26)

Rejeu (profil `--release`, commit `2d12385`) :

```sh
cargo run --release -p mx-sim --example mesures_backpressure
```

### 1. Délai `Flash` sous saturation (`9,6 kbit/s`, file `4 096 o`, `Routine` + `obs` 10 Hz)

Deux nœuds reliés à `9,6 kbit/s` (latence `20 ms`, perte `0 %`, file de service `4 096 o`),
400 écritures `state` `Routine` préchargées + `obs` `Routine` à 10 Hz pendant 30 s (300 par
graine) + 15 alertes `Flash` (toutes les 2 s), suivis de la vidange complète (`run_until_idle`).

| Configuration | Graines | `Flash` manquées | Délai `Flash` p50 | Délai `Flash` p99 | Max | Drops file | `obs` coalescées |
|---|---:|---:|---:|---:|---:|---:|---:|
| Ligne de base (`link_credit_frames = None`) | 6 | 84 / 90 | 134 ms (6/90 reçues) | 134 ms | 134 ms | 2 640 | 16,6 % (1 500 / 1 800 livrées) |
| Crédit par défaut (`Some(4)` = 800 o en vol) | 12 | 0 / 180 | 600 ms | 650 ms | 650 ms | 0 | 99,6 % (12 / 3 600 livrées) |

### 2. Rejeu S1, S2 et les 5 scénarios `revue-externe`

| Scénario | Graines convergées | `t_converge` médiane | `t_converge` p99 | `bytes_tx` médiane | Drops |
|---|---:|---:|---:|---:|---:|
| `S1-partition-10m-1kbps` | 12 / 12 | 212 000 ms | 222 000 ms | 157 245 o | 0 |
| `S2-perte-30pct-burst` | 12 / 12 | 517 000 ms | 879 000 ms | 484 828 o | 0 |
| `revue-externe/1-concurrent-writes` | 3 / 3 | 623 000 ms | 623 000 ms | 284 678 o | 0 |
| `revue-externe/2-flapping-asymmetric` | 3 / 3 | 57 000 ms | 57 000 ms | 109 210 o | 0 |
| `revue-externe/3-loop-star-5nodes` | 3 / 3 | 0 ms | 0 ms | 178 358 o | 0 |
| `revue-externe/4-clock-jump-and-sleep` | 3 / 3 | 211 000 ms | 211 000 ms | 62 536 o | 0 |
| `revue-externe/5-fast-tick-host` (`break-5`) | 3 / 3 | 374 000 ms | 374 000 ms | 270 633 o | 0 |

Limites : simulation déterministe (`mx-sim`) sans pile réseau réelle ; la contre-pression par
crédit suppose que le transport signale la fin de sérialisation par `Event::LinkReady`.

## Tranche 6 : scénario de référence garde active (`k = 2`) sur lien dégradé type S2 (#429)

### Protocole

- Scénario : `crates/mx-sim/scenarios/S2-garde-k2-9k6-burst.toml` (4 nœuds : `admin` ancre du
  registre, `relais`, `a` et `c` gardiens déclarés, `k = 2`, `retransmit_after_ms = 5 000`,
  `retransmit_max_ms = 60 000`).
- Liens : `admin-relais`, `a-relais`, `relais-c`, `a-c` à **9,6 kbit/s**, file **4 096 o**,
  latence **50 ms**, pertes en rafales **30 %** (Gilbert-Elliott : 6 s à 10 %, 2 s à 90 %),
  réconciliation périodique `sync_period_ms = 30 000`.
- Trafic : 40 écritures `state` initiales (0 à 120 s), coupure de `c` (`relais-c` et `a-c`) de
  120 s à 300 s avec 22 écritures `state` et 20 écritures `obs` des deux côtés, puis rétablissement
  à 300 s ; arrêt `tail = 10 s` après le premier accord (`with_tail(Millis(10_000))`).
- Ligne de base : même scénario sans la section `[custody]` (`k = 0`).
- Graines mesurées : **1 à 5** (5 graines, temps virtuel et compteurs déterministes ; mesure
  rejouée sur la tête de `chaine/426`, avec `#425` et sans `#428`).
- Rejeu :
  `cargo test --release -p mx-sim --test custody measure_degraded_link -- --ignored --nocapture`.

### Résultats (graines 1 à 5)

| mode | graine | `t_converge` (ms) | doublons (`AlreadyPresent`) | octets émis (`bytes_tx`) | octets `CustodyAck` | part `CustodyAck` (%) | réémissions garde | `Secured` |
|---|---|---|---|---|---|---|---|---|
| `k = 0` | 1 | 65 000 | 64 | 85 920 | 0 | 0,00 | 0 | 0 |
| `k = 0` | 2 | 131 000 | 60 | 128 192 | 0 | 0,00 | 0 | 0 |
| `k = 0` | 3 | 125 000 | 56 | 114 905 | 0 | 0,00 | 0 | 0 |
| `k = 0` | 4 | 140 000 | 33 | 97 371 | 0 | 0,00 | 0 | 0 |
| `k = 0` | 5 | 129 000 | 62 | 102 630 | 0 | 0,00 | 0 | 0 |
| `k = 2` | 1 | 34 000 | 139 | 105 350 | 16 155 | 15,33 | 96 | 59 |
| `k = 2` | 2 | 35 000 | 185 | 158 814 | 16 568 | 10,43 | 92 | 62 |
| `k = 2` | 3 | 110 000 | 86 | 121 261 | 15 974 | 13,17 | 110 | 61 |
| `k = 2` | 4 | 47 000 | 104 | 109 696 | 17 227 | 15,70 | 99 | 57 |
| `k = 2` | 5 | 63 000 | 156 | 149 218 | 17 544 | 11,76 | 148 | 57 |

### Synthèse (médiane / max sur 5 graines)

| grandeur | `k = 0` (base) | `k = 2` (garde active) |
|---|---|---|
| `t_converge` (ms) | 129 000 / 140 000 | 47 000 / 110 000 |
| doublons (`AlreadyPresent`) | 60 / 64 | 139 / 185 |
| octets émis totaux (`bytes_tx`) | 102 630 / 128 192 | 121 261 / 158 814 |
| octets `CustodyAck` | 0 / 0 | 16 568 / 17 544 |
| part `CustodyAck` sur `bytes_tx` | 0,00 % / 0,00 % | 13,17 % / 15,70 % |
| réémissions de garde | 0 / 0 | 99 / 148 |

### Limites

- 5 graines seulement (graines 1 à 5) et 62 écritures `state` (+ 20 `obs`) pour un temps d'exécution
  rapide en CI ; pas de mesure p99 sur 30 graines.
- La part de garde ne compte que les octets `CustodyAck`, pas ceux des réémissions : elle
  sous-estime le coût en octets de la garde.
- Les 62 écritures `state` visent une seule entité (`/t1/c42/state/track/r1`) : rien n'est mesuré
  avec plusieurs entités.
- Les `Secured` sont relevés à `t_converge + 10 s` (les dernières écritures de partition peuvent
  encore recevoir leur second accusé quelques secondes après la convergence des journaux).
- Simulation déterministe en temps virtuel (`mx-sim`), sans transport radio réel.

## Tranche 6 : accusés de garde en tranche triée à capacité exacte (#443)

Une opération `Active` gardait ses accusés dans un `BTreeMap<PublicKey, Hlc>`, dont le premier
élément alloue un nœud entier. Elle les garde dans une tranche triée sans place réservée, comme
une opération `Secured`.

### Octets vivants ajoutés (hôte 64 bits, allocateur de comptage)

`k = 2`, un accusé de 40 o. Les tailles de la puce 32 bits diffèrent. La révocation est mesurée
sur des opérations sécurisées, liste rendue non comptée, table des révocations déjà allouée.

| événement | N | avant | après |
|---|---|---|---|
| premier accusé | 1 / 20 / 200 | 456 / 9 120 / 91 200 | 40 / 800 / 8 000 |
| révocation, auteur distant | 1 / 20 / 200 | 376 / 7 520 / 75 200 | −40 / −800 / −8 000 |
| révocation, auteur local (index d'échéances réarmé) | 1 / 20 / 200 | 376 / 8 984 / 90 272 | −40 / 664 / 7 072 |

Rejeu : `cargo test --manifest-path tools/mesure-alloc/Cargo.toml -- --nocapture --test-threads=1
guard` (premier accusé) et `revoking` (révocation).

### Émulateur, garde active (`386d6b0` contre `8a5f4c4`, une graine)

Renode nRF52840 (Cortex-M4F), tas 229 376 o ; chiffres d'émulateur, pas de mesure sur carte.
Scénario `MX_FEATURES=garde` : le nœud écrit N `state` avec `k = 2`, deux gardiens accusent par
lots de cinq (un dernier lot incomplet ne l'est pas), puis un gardien est révoqué à horizon 0.
Tas après révocation / pic, en octets :

| N (entités) | avant | après |
|---|---|---|
| 108 (12) | 187 320 / 202 315 | 143 336 / 158 331 |
| 120 (12) | manque de mémoire à la révocation | 157 772 / 169 994 |
| 126 (1) | manque de mémoire à la révocation | 148 214 / 165 365 |
| 180 (12) | manque de mémoire à la révocation | manque de mémoire à la révocation |

| métrique à N = 108 | avant | après |
|---|---|---|
| Tas avant révocation (o) | 135 704 | 134 560 |
| Trame de révocation (instructions) | 3 666 102 | 3 468 649 (−5,4 %) |
| `Tick` suivant (instructions) | 1 708 847 | 1 776 182 (+3,9 %) |
| Traitement des accusés, total / pire (instructions) | 103 176 453 / 2 659 571 | 102 858 643 / 2 634 803 |
| Flash totale, corpus compris (o) | 488 316 | 482 376 |
| Watermark de pile (o) | 19 428 | 19 404 |

**Limite qui reste.** Vers 180 opérations, la révocation manque encore de mémoire : le suivi de
garde grandit sans borne (L-30, #437).

### Rejeu `12x20` sans garde (`e0c34b0` contre `8a5f4c4`, graines 1 à 3)

`m_pic`, `m_stable`, `m_moteur`, `m_recalc` et `m_transitoire` sont identiques à graine égale
(médiane de `m_pic` : 207 815 o). Instructions, médianes : admission +0,02 %, révocation totale
+0,06 %. Pile : 20 316 → 20 292 o. Flash : 474 424 → 469 032 o.

La Flash dépend du chemin de compilation. Les trois commits compilés l'un après l'autre au même
chemin donnent 474 536 o pour `e0c34b0` et pour `386d6b0` (le banc seul : `.text` et `.rodata`
identiques) et 469 700 o pour `8a5f4c4`, soit −4 836 o.

Rejeu (`rustc 1.101.0`, Renode v1.17.1 sur l'hôte, hors Docker) :

```sh
for sha in 386d6b0 8a5f4c4; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=garde MX_CASES="12x9 12x10 1x126 12x15" \
    sh scripts/mesures-mcu.sh target/mesures/mcu/garde-$sha
done
for sha in e0c34b0 8a5f4c4; do for graine in 1 2 3; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=$graine \
    sh scripts/mesures-mcu.sh target/mesures/mcu/$sha-g$graine
done; done
```

## Tranche 6 : reconstruction d'une entité sans bloc contigu à la taille de l'historique (#436)

`rebuild_state` gardait les opérations autorisées d'une entité dans un tableau qui double en
grandissant. Il les garde dans une liste chaînée : un bloc par opération, aucun index contigu.

### Plus grand bloc demandé (hôte 64 bits, allocateur de comptage)

Plus grand bloc demandé par les `Tick` qui recalculent une entité de N opérations, toutes gardées
par l'horizon de la révocation. `VerifiedOp` : 256 o sur l'hôte.

| N | avant (`db86322`) | après |
|---|---|---|
| 1 | 1 072 | 1 072 |
| 20 | 8 192 | 1 168 |
| 200 | 65 536 | 8 192 |

Il reste des blocs qui suivent N, faits d'identifiants de 32 o et non d'opérations : la liste
rendue par `Store::entity_ops` (32 o par opération, fixée par le port) et la pile des ancêtres de
la fusion dans `mx-crdt` (au plus 64 o par opération d'une chaîne, capacité doublée comprise ;
8 192 o à N = 200 ; jusqu'à trois fois plus si chaque opération cite trois parents).

Rejeu : `cargo test --manifest-path tools/mesure-alloc/Cargo.toml -- --nocapture rebuilding`.

### Rejeu Renode `12×20`, `db86322` contre `9548794`

**Ce rejeu vérifie l'absence de régression, pas le gain sur un long historique** : l'horizon de
révocation du corpus ne garde qu'une opération par entité, la reconstruction n'en tient donc qu'une.

`thumbv7em-none-eabihf`, tas 229 376 o, sans vrai signataire Ed25519, chiffres d'émulateur (pas
de mesure sur carte). Renode lancé sur l'hôte, hors Docker, une séance de trois graines par
commit. Les deux commits sont compilés par `MX_SHA`, donc à des chemins de même longueur.
Médiane [min – max] des graines 1, 2 et 3.

| métrique | avant `db86322` | après `9548794` | écart (médianes) |
|---|---|---|---|
| Pic de tas `m_pic` (o) | 209 287 [206 999 – 210 367] | 207 815 [204 447 – 207 868] | −1 472 (−0,7 %) |
| `M_recalc` (o) | 10 756 [10 756 – 16 100] | 10 140 [10 140 – 15 484] | −616 (−5,7 %) |
| `M_transitoire` (o) | 16 543 [16 543 – 16 903] | 13 991 [13 991 – 15 484] | −2 552 (−15,4 %) |
| Pire `Tick` de recalcul (insns) | 2 774 234 [2 710 730 – 2 861 774] | 2 702 805 [2 617 410 – 2 758 053] | −2,6 % |
| Révocation totale (insns) | 6 888 926 [6 768 239 – 7 023 587] | 6 769 889 [6 643 439 – 6 846 306] | −1,7 % |
| Flash totale (o) | 514 728 | 515 312 | +584 (+0,1 %) |
| Watermark de pile (o) | 20 316 | 20 316 | 0 |

À la graine 2, le pire `Tick` monte de 1,7 % et la révocation totale de 1,2 % ; les autres valeurs
de ce tableau baissent ou restent égales à graine égale, sauf la Flash.

```sh
for sha in db86322 9548794; do for graine in 1 2 3; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=$graine \
    sh scripts/mesures-mcu.sh target/mesures/mcu/$sha-g$graine
done; done
```

## Pré-T6b : liste non vide bornée à deux fenêtres et tri par le DAG (#428, 2026-12-26)

### Verdict

**Aucun gain de vitesse.** La livraison est une correction d'ordre (parents avant enfants) et une
protection contre un pair hostile (un message rend à envoyer au plus deux fenêtres). La médiane de
`t_converge` augmente de 2,1 % sur S2 à 9,6 kbit/s et de 4,1 % à 1 Mbit/s en rafales ; elle est
identique sur les trois autres cas. **Les intervalles à 95 % n'excluent pas une régression de plus
de 10 %** : jusqu'à +11,6 % sur S2 et +13,9 % à 1 Mbit/s. Le maximum à 1 Mbit/s passe de 790 à
1 402 s.

### Protocole

- Référence : `main` `db86322`. Méthode : `023e14d`. `Range`, plafond par défaut, `--release`,
  temps virtuel, graines appariées.
- Un dossier de compilation par version ; le script compare les binaires par `md5sum` et s'arrête
  s'ils sont identiques.
- Médiane = rang `n / 2` des valeurs triées ; p90 = rang le plus proche.
- Intervalle : rééchantillonnage apparié des graines (10 000 tirages, percentiles 2,5 et 97,5 de
  l'écart relatif des médianes).
- Rejeu (moins de 10 minutes, 3 exécutions simultanées sur 8 cœurs) :
  `bash scripts/mesures-428.sh db86322 023e14d`.
- Sorties non versionnées : `target/mesures/428/`.

### `t_converge` (s)

Toutes les graines convergent et aucune trame n'est refusée, sur les deux versions.

| cas | graines | `db86322`, méd. / p90 / max | `023e14d` | écart de médiane [IC 95 %] | graines au `t_converge` différent |
|---|---:|---:|---:|---:|---:|
| S2 9,6 kbit/s | 300 | 527 / 972 / 1 975 | 538 / 1 053 / 1 537 | +2,1 % [−8,1 ; +11,6] | 209 |
| S2 à 1 Mbit/s, rafales | 200 | 170 / 404 / 790 | 177 / 396 / 1 402 | +4,1 % [−11,2 ; +13,9] | 79 |
| S1 | 120 | 211 / 224 / 228 | 211 / 224 / 228 | 0 % | 0 |
| `4-clock-jump-and-sleep` | 60 | 212 / 213 / 213 | 212 / 213 / 213 | 0 % | 0 |
| éparpillé 10 %, rafales, 1 000 opérations | 12 | 3 965 / 4 900 / 5 025 | 3 965 / 4 900 / 5 025 | 0 % | 0 |

### Limites

- Simulation `mx-sim` seule, sans transport radio réel.
- La protection contre un pair hostile est prouvée par les tests de `mx-sync`, pas mesurée ici.
- Un essai séparé des deux moitiés (non versionné, décrit dans l'issue #428) attribue tout l'écart
  au repli : le tri topologique seul donnait les mêmes durées que `main`.

### Coût du tri en classe 0 (Flash, pile, admission)

Le premier tri topologique, sur `BTreeMap` et `BTreeSet`, ajoutait 8 868 o de Flash. Il est
remplacé par un tri sur place. Renode sur l'hôte, `12×20`, graine 1, `thumbv7em-none-eabihf`,
corpus compris (48 060 o) ; un dossier de construction par commit, ELF distincts par `md5sum`.

| métrique | `main` `e0c34b0` | arbres `2ced394` | sur place `f9ef96b` | écart à `main` |
|---|---:|---:|---:|---:|
| Flash totale (o) | 474 568 | 483 436 | 475 000 | **+432** (+0,09 %) |
| Watermark de pile (o) | 20 316 | 20 316 | 20 316 | 0 |
| Pic de tas `m_pic` (o) | 207 868 | 207 868 | 207 868 | 0 |
| Admission (insns) | 671 659 128 | 673 074 843 | 671 659 489 | +361 |
| Révocation totale (insns) | 6 651 676 | 6 693 022 | 6 652 058 | +382 |

Ce corpus admet et révoque sans réconciliation : la pile et le tas du tri lui-même ne sont pas
exercés. Rejeu, par commit :

```sh
MX_SHA=f9ef96b MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=1 \
  CARGO_TARGET_DIR=$PWD/target/mcu-build sh scripts/mesures-mcu.sh target/mesures/mcu/f9ef96b
```

S2, graines 1 à 60, `Range` et `NaiveIds`, aux deux plafonds : les 240 lignes de `series` de
`f9ef96b` sont identiques à celles de `2ced394`. Les durées du tableau `t_converge` valent donc
pour la version livrée sur ces graines.

### Durée du tri (hôte, `--release`, essai non versionné)

`VerifiedOp` de 256 o, trois parents par opération, médiane de 5 passes.

| `n` | ordre `(hlc, id)` causal | `HLC` inversés (pire cas mesuré) |
|---:|---:|---:|
| 128 | 41 µs | 0,38 ms |
| 1 024 | 0,34 ms | 45 ms |
| 10 000 (`NaiveIds` seul) | 6,2 ms | 5,5 s |


## Pré-T6b : un seul tri compact pour les crates embarquées (#446, 2026-12-26)

### Verdict

**−19 464 o de Flash (426 692 → 407 228 o hors corpus, −4,6 %), même tri sur toutes les cibles.**
Pile et tas inchangés. La réconciliation sur PC varie de −0,2 à +0,9 %, sous le seuil de 5 %. **Le
tri seul est 1,5 à 3,3 fois plus lent que ceux de `core` sur une liste mêlée, et 7 à 60 fois sur une
liste déjà triée** : ce surcoût ne se voit pas dans la réconciliation mesurée. La cible de 350 Ko
de Flash n'est pas atteinte.

### Firmware de classe 0

Chiffres d'émulateur (Renode v1.17.1, instructions comptées), pas de carte (D-158). `12×20`,
`thumbv7em-none-eabihf`, tas 229 376 o, corpus 48 060 o, graines 1 à 3, `CountingSigner` (sans
signature). Sources de `3e15ee8` et `13ea98d` à des chemins de même longueur, un dossier de
construction par version, les six ELF distincts par `md5sum`. Médiane [min – max] ; avec trois
graines, le max tient lieu de p99. Une valeur seule est identique aux trois graines.

| métrique | `3e15ee8` (avant) | tri par tas (après) | écart |
|---|---:|---:|---:|
| Flash hors corpus (o, déduite) | 426 692 | 407 228 | −19 464 |
| Watermark de pile (o) | 20 316 | 20 316 | 0 |
| Pic de tas `m_pic` (o) | 207 815 [204 447 – 207 868] | idem | 0 |
| Admission (insns) | 674 188 279 [671 709 020 – 678 604 540] | 673 731 773 [671 249 895 – 678 146 968] | −0,07 % |
| Pire `Tick` de recalcul (insns) | 2 703 026 [2 617 631 – 2 758 274] | 2 698 526 [2 613 131 – 2 753 774] | −0,17 % |
| Révocation totale (insns) | 6 778 508 [6 652 058 – 6 854 925] | 6 771 553 [6 645 098 – 6 847 972] | −0,10 % |

```sh
for graine in 1 2 3; do
  MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=$graine \
    sh scripts/mesures-mcu.sh target/mesures/mcu446/g$graine
done
```

### PC : réconciliation de 10 000 opérations

`temps_10k`, `--release`, 8 cœurs partagés, 4 tours de chaque binaire en alternance, 5 graines par
charge (20 valeurs par case). « Meilleur » = médiane sur les graines du plus petit temps des 4
tours ; entre crochets, l'intervalle interquartile des 20 valeurs. Même nombre de trames échangées
avant et après.

| charge | avant, meilleur (ms) | après, meilleur (ms) | écart | écart de médiane |
|---|---:|---:|---:|---:|
| 1000×10 | 142,5 [142,9 – 147,7] | 143,0 [143,4 – 149,7] | +0,4 % | +0,4 % |
| 10000×1 | 144,2 [144,7 – 149,5] | 144,1 [144,6 – 148,3] | −0,1 % | −0,2 % |
| 100×100 | 163,7 [164,0 – 168,6] | 165,1 [165,6 – 168,7] | +0,9 % | −0,2 % |
| 10×1000 | 351,1 [352,3 – 361,8] | 353,9 [357,1 – 364,0] | +0,8 % | +0,9 % |

Admission : −0,1 à +0,6 % sur le meilleur temps, −0,1 à +4,7 % sur la médiane (dispersion de la
machine partagée). Révocation : −1,5 à −0,5 % sur le meilleur temps.

### PC : le tri seul

`temps_tri`, `--release`, listes d'`OpId` (32 o), ns par élément, médiane [min – max] de 3
exécutions de 9 passes.

| longueur, entrée | `sort` de `core` | `sort_unstable` de `core` | `mx_core::sort` |
|---|---:|---:|---:|
| 10, mêlée | 12,9 [12,9 – 13,0] | 12,9 [12,8 – 12,9] | 19,4 [19,4 – 19,6] |
| 10, triée | 3,0 [3,0 – 3,1] | 3,0 [3,0 – 3,1] | 22,3 [22,2 – 22,4] |
| 1 000, mêlée | 46,3 [46,2 – 47,0] | 40,5 [40,3 – 40,8] | 114,6 [114,1 – 115,4] |
| 1 000, triée | 2,7 [2,7 – 2,8] | 2,7 [2,7 – 2,7] | 104,3 [103,1 – 118,3] |
| 100 000, mêlée | 81,4 [81,4 – 81,6] | 66,9 [66,8 – 67,5] | 221,0 [220,7 – 222,9] |
| 100 000, triée | 2,6 [2,6 – 2,6] | 2,6 [2,6 – 2,7] | 160,3 [159,8 – 160,9] |

`cargo run --release -p mx-sim --example temps_tri` (et `temps_10k` pour la réconciliation).

### Comportement

- **Traces.** `empreinte_traces` sur S1, S2 avec garde `k = 2`, S2 à 30 % de perte, la référence et
  les cinq scénarios de la revue externe : 54 174 596 octets identiques avant et après.
- **Éléments égaux.** Le tri n'est pas stable. Aucun appel n'a d'ordre observable entre éléments
  égaux : leurs égaux sont des valeurs identiques (identifiants, préfixes, noms courts, clés,
  écarts d'horloge), et `topo_sort_ops` ne voit sous une même clé `(hlc, id)` que des copies de la
  même entrée du magasin.

## Pré-T6b : purge CRDT, parcours évités et cases vides retirées (#459, 2026-12-26)

OR-map à valeurs ensemblistes reconstruite depuis 2 000 opérations en chaîne : 1 950 ajouts
d'éléments distincts sur 50 clés et 50 retraits de clé, placés comme le dit la première colonne.
Hôte 64 bits, allocateur de comptage, `--release`, 8 cœurs partagés. « Avant » : `fd3d1be`. Tas
au-dessus des entrées et du journal de test, identique d'une exécution à l'autre ; temps : médiane
de 31 reconstructions, puis [min – max] des médianes de 3 exécutions, avant et après en
alternance.

| retraits | mesure | avant | après |
|---|---|---:|---:|
| en fin | pic de tas (o) | 7 343 914 | 2 653 348 |
| en fin | tas retenu par l'état (o) | 2 456 596 | 31 772 |
| en fin | temps de reconstruction (ms) | [35,8 – 35,9] | [36,3 – 36,8] |
| répartis (un par clé, après ses ajouts) | pic de tas (o) | 5 150 762 | 2 683 412 |
| répartis | tas retenu par l'état (o) | 2 487 476 | 31 772 |
| répartis | temps de reconstruction (ms) | [18,3 – 18,5] | [18,9 – 19,1] |

`retained_bytes` passe de 25 700 à 2 300 : les 1 950 cases vidées par les retraits de clé ne
sont plus comptées.

Le temps ne baisse pas. Chaque clé retirée a des ajouts à effacer, ses ancêtres sont donc encore
parcourus. Il monte de 1 à 3 % dans cette série ; une série précédente donnait des intervalles
qui se recouvraient. La cause, probablement le retrait des 1 950 entrées de la carte, n'est pas
vérifiée. Le parcours évité est celui d'un retrait seul sans ajout, que ce banc ne contient pas et
dont le gain de temps n'est pas mesuré. Le pic restant vient surtout des cases construites avant
la purge.

`cargo run --release --manifest-path tools/mesure-alloc/Cargo.toml -- purge`.

## Pré-T6b : forme canonique d'une clé sans recompression (#460, 2026-12-26)

### Verdict

**Le contrôle d'une clé publique coûte 45 % de moins** (275 686 → 152 321 instructions émulées).
Une ouverture complète (identifiant, clé, signature) gagne **5,7 % sur émulateur**, sous les 7 à
8 % estimés, et l'admission de classe 0 **4,4 %**. Sur PC, le contrôle passe de 8,0 à 4,3 µs ; le
gain par ouverture, de l'ordre de 8 %, est dans la dispersion de la machine. La pile monte de 32 o.

### Émulateur

Chiffres d'émulateur (Renode v1.17.1, instructions comptées), pas de carte (D-158).
`rustc 1.101.0`, `thumbv7em-none-eabihf`, hors Docker. Avant : `13ed0c8` ; après : `63d5d1d`. Un
dossier de construction par version, ELF distincts par `md5sum`.

Banc isolé (`MX_FEATURES=cle`, 16 clés, instructions par clé ; comptes exacts, une exécution) :

| métrique | avant | après | écart |
|---|---:|---:|---:|
| contrôle de la clé | 275 686 | 152 321 | −123 365 (−44,7 %) |
| ouverture complète | 2 163 620 | 2 040 255 | −123 365 (−5,7 %) |

Moteur en classe 0, `12×20`, graines 1 à 3, `CountingSigner` (sans signature). Médiane
[min – max] ; avec trois graines, le max tient lieu de p99.

| métrique | avant | après | écart |
|---|---:|---:|---:|
| Admission (insns) | 674 298 664 [671 819 020 – 678 714 941] | 644 693 219 [642 213 085 – 649 109 311] | −4,4 % |
| Trame de révocation (insns) | 2 734 804 [2 732 883 – 2 737 653] | 2 488 054 [2 486 173 – 2 490 927] | −9,0 % |
| Révocation totale (insns) | 6 772 803 [6 646 348 – 6 849 222] | 6 526 077 [6 399 598 – 6 602 512] | −3,6 % |
| Watermark de pile (o) | 20 292 | 20 324 | +32 |
| Flash totale (o) | 450 312 | 450 292 | −20 |
| Pic de tas `m_pic` (o) | 207 815 [204 447 – 207 868] | idem | 0 |

```sh
for sha in 13ed0c8 63d5d1d; do
  export CARGO_TARGET_DIR=$PWD/target/mcu-build
  MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=cle MX_CASES=8x1 \
    sh scripts/mesures-mcu.sh target/mesures/mcu460/cle-$sha
  for graine in 1 2 3; do
    MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=$graine \
      sh scripts/mesures-mcu.sh target/mesures/mcu460/$sha-g$graine
  done
done
```

### PC

x86_64, 8 cœurs partagés (charge 2 à 4), un cœur fixé par `taskset`, 8 tours de chaque binaire en
alternance ; chaque tour rend la médiane de 15 passes sur 64 clés. Médiane des 8 tours
[min – max].

| métrique | avant (µs) | après (µs) | écart de médiane | écarts par tour, médiane [min – max] |
|---|---:|---:|---:|---:|
| contrôle de la clé | 8,03 [7,50 – 9,32] | 4,35 [4,20 – 4,82] | −46 % | −44 % [−53 ; −40] |
| ouverture complète | 47,8 [44,5 – 52,5] | 44,0 [41,1 – 51,6] | −8 % | −10 % [−15 ; +10] |

Rejeu, sur chacun des deux commits :
`taskset -c 2 cargo bench -p mx-crypto --bench cle`.

## Propagation de `_mx` sur liens stables : relais et empreinte `05` périodique (#453, D-195, D-200, 2026-12-26)

Avant : `d3eb567`. D-195 : première version (`9a218ca`). D-200 : version livrée. Temps simulé
(`mx-sim`), donc reproductible par graine. Délai d'une révocation écrite au bout d'une chaîne de
4 nœuds (3 sauts), liens à 50 ms, `sync_period` 30 s, 200 graines ; octets au repos sur un lien,
40 périodes, registres égaux.

| métrique | avant | D-195 | D-200 |
|---|---:|---:|---:|
| repos sans réconciliation (o par sens et par période) | 0 | 70 | 35 |
| repos avec réconciliation (o par sens et par période) | 29 | 99 | 64 |
| 3 sauts sans perte : graines atteintes en 1 h | 0/200 | 200/200 | 200/200 |
| 3 sauts sans perte : délai p50 / p99 (ms) | jamais | 150 / 150 | 150 / 150 |
| 3 sauts à 30 % de perte : graines atteintes en 1 h | 0/200 | 200/200 | 200/200 |
| 3 sauts à 30 % de perte : délai p50 (ms) | jamais | 20 720 | 19 403 |
| 3 sauts à 30 % de perte : délai p99 (ms) | jamais | 462 564 | 223 331 |
| 3 sauts à 30 % de perte : délai max (ms) | jamais | 660 550 | 333 321 |
| S1 (12 graines) : convergés, `t_converge` p50 / p99 (s) | 12/12, 212 / 222 | 12/12, 221 / 225 | 12/12, 214 / 228 |
| S1 : octets émis p50 | 157 245 | 188 954 | 176 801 |
| S2 (60 graines) : convergés, `t_converge` p50 / p99 (s) | 60/60, 475 / 1 187 | 60/60, 407 / 852 | 60/60, 475 / 1 157 |
| S2 : octets émis p50 | 464 749 | 568 656 | 544 262 |

Les octets de S1 et S2 couvrent toute la durée du scénario : l'empreinte au repos s'y ajoute à
chaque période (35 o par sens et par lien). La queue à 30 % de perte vient de l'espacement des
envois (`docs/LIMITES.md` L-31).

```sh
cargo run --release -p mx-sim --example mesures_propagation_mx
```

Flash en classe 0 (Renode v1.17.1, `12×20`, graine 1, `CountingSigner`, hors Docker), base
`3f65b61` contre la version livrée ; la signature se compte comme dans D-194 (+36 000 o,
calculé). **Chiffres d'émulateur, pas de carte** (D-158), sur une seule graine :

| métrique (o) | base | livrée | écart |
|---|---:|---:|---:|
| Flash totale, corpus compris | 453 548 | 459 132 | +5 584 |
| hors corpus (48 060 o) | 405 488 | 411 072 | +5 584 |
| hors corpus, avec signature (calculé) | 441 488 | 447 072 | +5 584 |
| marge sous le plafond de 450 000 o (calculé) | 8 512 | 2 928 | −5 584 |
| pic de pile (plafond 24 Ko) | 20 324 | 20 044 | −280 |

```sh
for sha in 3f65b61 ed6bc15; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=1 \
    sh scripts/mesures-mcu.sh target/mesures/mcu453/$sha-g1
done
```

## Relais `Flash` à la réception, réglage éteint puis actif (#454, D-195, 2026-12-26)

Temps simulé (`mx-sim`), donc reproductible par graine. Une opération `state` `Flash` de 32 octets
utiles écrite à un bout ; liens à 50 ms ; réconciliation périodique de 30 s active dans les deux
cas ; 200 graines. Chaîne de 5 nœuds (4 sauts) et maillage cyclique en grille 3×3 (4 sauts depuis un
coin). Les trames et octets sont ceux de tout le réseau pendant les 150 s qui suivent l'écriture,
réconciliation et empreintes comprises : ils ne comptent pas le relais seul.

| topologie, perte | relais | saut 1 : p50 / p99 (ms) | saut 2 | saut 3 | saut 4 | trames p50 / p99 | octets p50 / p99 |
|---|---|---:|---:|---:|---:|---:|---:|
| chaîne, 0 % | éteint | 50 / 50 | 15 555 / 29 513 | 45 555 / 59 513 | 75 555 / 89 513 | 201 / 201 | 4 767 / 4 767 |
| chaîne, 0 % | actif | 50 / 50 | 100 / 100 | 150 / 150 | 200 / 200 | 204 / 204 | 4 524 / 4 524 |
| chaîne, 10 % | éteint | 50 / 27 249 | 18 366 / 85 525 | 46 592 / 117 609 | 73 151 / 147 559 | 145 / 170 | 4 055 / 4 611 |
| chaîne, 10 % | actif | 50 / 27 249 | 100 / 56 112 | 150 / 87 109 | 200 / 88 796 | 144 / 172 | 4 083 / 4 528 |
| grille, 0 % | éteint | 50 / 50 | 15 555 / 29 513 | 45 555 / 59 513 | 75 555 / 89 513 | 602 / 602 | 14 590 / 14 590 |
| grille, 0 % | actif | 50 / 50 | 100 / 100 | 150 / 150 | 200 / 200 | 616 / 616 | 14 232 / 14 232 |
| grille, 10 % | éteint | 50 / 56 252 | 18 366 / 80 630 | 35 405 / 75 505 | 49 633 / 87 559 | 434 / 490 | 11 976 / 13 156 |
| grille, 10 % | actif | 50 / 26 202 | 100 / 27 389 | 150 / 24 448 | 200 / 27 489 | 436 / 490 | 12 774 / 13 689 |

Toutes les graines atteignent tous les nœuds. Sous pertes, une copie relayée perdue n'est rattrapée
que par la réconciliation : la chaîne, sans second chemin, garde une queue longue. Sur la grille à
10 % de perte, le relais coûte 798 o de plus au p50.

```sh
cargo run --release -p mx-sim --example mesures_relais_flash
```

**Réglage coupé** : `empreinte_traces` sur les scénarios de `crates/mx-sim/scenarios/` et
`revue-externe/` rend la même sortie, octet pour octet, à `3a1b02b` et à `43d01e3`. La sortie et son
empreinte dépendent de l'ordre des fichiers ; la commande ci-dessous (11 fichiers, `LC_ALL=C`) rend
111 431 041 o à `43d01e3`, de SHA-256
`fbac8cc9e00f0bf1854d1791e4afb79ce5fc6fd02ff79fccc7705c555a458238` :

```sh
files=$(ls crates/mx-sim/scenarios/*.toml | LC_ALL=C sort
        ls crates/mx-sim/scenarios/revue-externe/*.toml | LC_ALL=C sort)
cargo run -q --release -p mx-sim --example empreinte_traces -- $files | sha256sum
```

Flash en classe 0 (Renode v1.17.1, `12×20`, graine 1, `CountingSigner`, hors Docker). **Chiffres
d'émulateur, pas de carte.** La signature se compte comme dans D-194 (+36 000 o, calculé) :

| métrique (o) | `3a1b02b` | `9394e3f` | écart |
|---|---:|---:|---:|
| Flash totale, corpus compris | 458 240 | 459 276 | +1 036 |
| hors corpus (48 060 o) | 410 180 | 411 216 | +1 036 |
| hors corpus, avec signature (calculé) | 446 180 | 447 216 | +1 036 |
| marge sous le plafond de 450 000 o (calculé) | 3 820 | 2 784 | −1 036 |
| pic de pile (plafond 24 Ko) | 20 044 | 20 060 | +16 |

```sh
for sha in 3a1b02b 9394e3f; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 MX_SEED=1 \
    sh scripts/mesures-mcu.sh target/mesures/mcu454/$sha-g1
done
```

## Relais `Flash` réglé par la façade, trois nœuds en boucle (#565, 2026-12-28)

Petit montage de test, pas une mesure de terrain : trois nœuds `matrix` en mémoire, reliés deux à
deux, sans perte, sans délai ni chiffrement de lien, à heure fournie par le test. Le nœud 0 écrit
une alerte `state` `Flash` de 6 octets utiles, une fois les liens ouverts. « Extinction » : plus
aucune trame à heure fixe. « Sur 60 s » : un pas par seconde ensuite, réconciliation périodique
comprise. Chaque case est en trames / octets de trame.

| lien (émetteur → destinataire) | sans relais, extinction | avec relais, extinction | sans relais, 60 s | avec relais, 60 s |
|---|---:|---:|---:|---:|
| 0 → 1 | 1 / 120 | 1 / 120 | 11 / 310 | 11 / 310 |
| 0 → 2 | 1 / 120 | 1 / 120 | 11 / 310 | 11 / 310 |
| 1 → 0 | 0 / 0 | 0 / 0 | 10 / 190 | 10 / 190 |
| 1 → 2 | 0 / 0 | 1 / 120 | 10 / 190 | 11 / 310 |
| 2 → 0 | 0 / 0 | 0 / 0 | 10 / 190 | 10 / 190 |
| 2 → 1 | 0 / 0 | 1 / 120 | 10 / 190 | 11 / 310 |
| total | 2 / 240 | 4 / 480 | 62 / 1 380 | 64 / 1 620 |

Dans ce montage, le relais ajoute une copie de 1 vers 2 et une de 2 vers 1 : 240 octets, soit le
double des octets de l'écriture à l'extinction et 17 % sur 60 s. Chacun des trois hôtes reçoit
l'alerte une fois, l'auteur compris.

```sh
cargo test -p matrix --test facade an_ip_loop -- --nocapture
```

## Profondeur CBOR bornée par décodeur (#455, 2026-12-26)

Renode v1.17.1, `thumbv7em-none-eabihf`, `rustc 1.101.0`, hors Docker, graine 1. **Chiffres
d'émulateur, pas de carte.** Avant : `f01ca93` (le harnais sur les crates de `0aec3ec`) ; après :
`6f6cbfa`.

Pic de pile trame par trame (`MX_FEATURES=profondeur`, signature Ed25519 réelle) : la pile est
repeinte avant chaque trame, remise à un moteur de classe 0 presque vide, puis quatre `Tick`. 160
cas par tête : chaque type de trame, seul et en composite, tableaux et maps à 2, 4, 7 et 32 niveaux
; trame hostile de 32 o ; réponse de parents valide ; opérations `state` et registre signées.

| pic de pile (o) | avant | après |
|---|---:|---:|
| trame vide | 9 680 | 9 680 |
| trame hostile de 32 o (pire type) | 26 036 | 14 096 |
| 32 niveaux, sans signature (pire type) | 26 784 | 14 632 |
| réponse de parents valide, 7 niveaux | 15 632 | 15 640 |
| opération signée, contenu à 1 niveau | 19 740 | 19 740 |
| opération signée, contenu à 32 niveaux (admin, registre) | 29 664 | 19 740 |
| maximum des 160 cas | 29 664 | 19 740 |

La passe de classe 0 (`12×20`, `CountingSigner`, sans trame hostile) reste à 20 060 o avant et
après. Le pic est sous les 24 Ko de D-194, trame hostile comprise ; avant correction, il les
dépassait de plus de 5 Ko.

| Flash en classe 0 (`12×20`, o) | `0aec3ec` | `6f6cbfa` | écart |
|---|---:|---:|---:|
| Flash totale, corpus compris | 458 544 | 458 772 | +228 |
| hors corpus (48 060 o) | 410 484 | 410 712 | +228 |
| hors corpus, avec signature (calculé, +36 000 o) | 446 484 | 446 712 | +228 |
| marge sous le plafond de 450 000 o (calculé) | 3 516 | 3 288 | −228 |

Les tailles dépendent du chemin de construction, à quelques centaines d'octets près : `580889b`, qui
ne diffère de `6f6cbfa` que par des commentaires et la mise en forme, a donné 459 052 o (+508), et
`9394e3f`, de même code que `0aec3ec`, 459 276 o (#454).

```sh
for sha in 0aec3ec 6f6cbfa; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 \
    sh scripts/mesures-mcu.sh target/mesures/mcu455/$sha
done
for sha in f01ca93 6f6cbfa; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 \
    sh scripts/mesures-mcu.sh target/mesures/mcu455/prof-$sha
done
```

## Plafond de vérifications à chaque élément reçu (#456, 2026-12-26)

Renode v1.17.1, `thumbv7em-none-eabihf`, `rustc 1.101.0`, hors Docker, graine 1. **Chiffres
d'émulateur, pas de carte.** Avant : `59ed8db` (`chaine/454` avec #503) ; après : `239ab37`.

| classe 0 (o) | `59ed8db` | `239ab37` | écart |
|---|---:|---:|---:|
| Flash avec la vraie signature (`mesure-taille-classe0.sh`, D-207) | 410 792 | 414 348 | +3 556 |
| marge sous le plafond de 450 000 o | 39 208 | 35 652 | −3 556 |
| Flash `12×20`, corpus compris, `CountingSigner` | 422 292 | 426 284 | +3 992 |
| pic de pile, passe `12×20` | 20 044 | 20 532 | +488 |
| pic de pile, maximum des 160 cas `profondeur` | 19 388 | 19 716 | +328 |
| pic de tas, passe `12×20` | 207 868 | 208 508 | +640 |
| admission (M instr.) | 642,1 | 647,7 | +5,6 |
| pire `Tick` (M instr.) | 2,61 | 2,67 | +0,05 |

Les deux plafonds de D-194 (450 000 o de Flash, 24 Ko de pile) sont tenus, sans débordement.

Vérifications de signature **comptées** entre deux `Tick` (avant : `09cd691`, après : `3b2254f`),
plafond de 3 (hôte, moteur en mémoire ; le
premier nombre couvre la réception, les suivants un `Tick` chacun) :

| flot reçu avant le premier `Tick` | avant | après |
|---|---|---|
| composite de 8 signatures fausses d'un auteur connu | 8, puis 0 | 3, 3, 2 |
| composite de 8 opérations d'un auteur inconnu | 8, puis 0 | 0 |
| 30 trames d'un auteur inconnu | 3 par `Tick` sur 6 `Tick`, puis 1 | 0 |
| 8 composites de 8, auteur inconnu | 8 par `Tick` sur 7 `Tick` | 0 |

Une forme compressée compte pour une vérification même quand plusieurs candidats en font essayer
davantage. Écart accepté pour le MVP : en classe 0, au pire 12 vérifications réelles par `Tick` au
lieu de 3 (calculé : 3 × 4 essais).

**Traces** : `empreinte_traces` (commande de la section `#454` ci-dessus, 14 scénarios,
`LC_ALL=C`) rend à `59ed8db` et à `239ab37` 818 085 831 o identiques, SHA-256 `60041b14…c415`.

```sh
for sha in 59ed8db 239ab37; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 \
    sh scripts/mesures-mcu.sh target/mesures/m456c/$sha
  MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 \
    sh scripts/mesures-mcu.sh target/mesures/m456c/$sha-prof
done
# Dans un arbre extrait à chacun des deux commits :
sh scripts/mesure-taille-classe0.sh
```

## Tables triées pour les données par lien (#503, D-208, 2026-12-26)

Renode v1.17.1, `thumbv7em-none-eabihf`, `rustc 1.101.0`, hors Docker, tas 229 376 o. **Chiffres
d'émulateur, pas de carte.** Avant : `09cd691` ; après : `5fc360b` (16 tables triées, `peers` en
`BTreeMap`).

Passe de référence : `scripts/mesures-mcu.sh` avec `MX_SHA`, lancé depuis le worktree de mesure
`union-flash` (la taille varie de quelques centaines d'octets avec le dossier de construction),
`12×20`, `CountingSigner`, graines 1 / 2 / 3.

| | avant | après |
|---|---:|---:|
| Flash totale, corpus compris (o) | 458 340 | 420 004 |
| hors corpus, avec signature (calculé : − 48 060 + 36 000) | 446 280 | 407 944 |
| marge sous 450 000 o (calculé) | 3 720 | 42 056 |
| pic de pile (o) | 20 060 ×3 | 20 020 ×3 |
| pic de tas (o) | 207 868 / 204 447 / 207 815 | 207 868 / 204 447 / 207 815 |
| admission (M instr.) | 642,1 / 649,0 / 644,6 | 642,1 / 649,0 / 644,5 |
| pire `Tick` (M instr.) | 2,62 / 2,76 / 2,70 | 2,61 / 2,76 / 2,70 |

Signature Ed25519 réelle et sonde du plus grand bloc demandé, posées dans une copie jetable
(`git archive`). **La sonde n'est pas livrée : ces chiffres ne sont pas rejouables depuis le
dépôt.**

| | avant | après |
|---|---:|---:|
| Flash hors corpus, signature liée (o) | 447 236 | 409 040 |
| pic de pile, graines 1 / 2 / 3 (o) | 20 584 ×3 | 20 504 ×3 |
| plus grand bloc demandé, `12×20` (o) | 2 696 ×3 | 2 696 ×3 |
| trame CBOR hostile sur moteur chargé : pic de pile (o) | 20 592 | 20 512 |

La trame hostile est refusée et le nœud termine, avant comme après.

| Garde active (`MX_FEATURES=garde`, `12×9`, graine 1) | avant | après |
|---|---:|---:|
| Flash totale (o) | 471 468 | 433 500 |
| pic de pile (o) | 19 124 | 19 156 |
| pic de tas (o) | 159 003 | 156 939 |
| plus grand bloc demandé (o, signature réelle, sonde) | 8 400 | 8 400 |
| `Tick` après révocation (instr.) | 1 775 641 | 1 788 784 |

Profondeur (`MX_FEATURES=profondeur`, `8×1`, 160 cas) : pic maximal 19 740 → **19 380 o**, aucun
débordement. Le plafond de 24 Ko (D-194) est tenu dans toutes les passes.

**Beaucoup de liens** (PC 64 bits, `EngineConfig::default`, plus grand bloc demandé en octets). **Le
banc n'est pas livré : non rejouable.**

| liens ouverts | 1 | 16 | 256 | 4 096 |
|---|---:|---:|---:|---:|
| avant | 1 904 | 2 000 | 2 000 | 2 000 |
| après | 1 904 | 2 176 | 34 816 | 557 056 |

| `LinkId` neufs, ouverts puis fermés | 1 000 | 20 000 |
|---|---:|---:|
| tas retenu avant → après (o) | 77 432 → 74 624 | 1 412 048 → 1 409 240 |
| plus grand bloc avant → après (o) | 1 904 → 1 904 | 1 904 → 1 904 |

**Traces** : `empreinte_traces` (commande de la section `#454` ci-dessus sur les 11 scénarios,
`LC_ALL=C`) rend à `5fc360b` 111 431 041 o identiques octet pour octet, SHA-256 `fbac8cc9…8238`.
Sur les 14 scénarios, la sortie est aussi identique à `d6f4e4b` et à `59ed8db`.

**Sources des autres chiffres de D-208** (émulateur) :

- Marge d'environ 1,1 Ko avant ce travail : réunion locale de `chaine/404` (`c8dad43`) et
  `chaine/454` (`09cd691`), 448 892 o avec signature calculée, marge 1 108 o ; même script,
  `12×20`, graine 1, `rustc 1.101.0`.
- +2 744 o de pile sans `#[inline(never)]` : essai préalable sur prototype jetable, base `3a1b02b`,
  `12×20`, graine 1, vraie signature : 20 552 → 23 296 o sans l'attribut, 20 488 o avec.
- Coût de `peers` laissée en `BTreeMap` : 1 340 o (412 272 → 413 612 o), mesuré par
  `scripts/mesure-taille-classe0.sh` (sur `main`) dans une réunion locale de `main`, `chaine/454`,
  `#515` et `#512`.

```sh
for sha in 09cd691 5fc360b; do
  for seed in 1 2 3; do
    MX_SHA=$sha MX_SEED=$seed MX_RENODE_BIN=renode MX_CASES=12x20 \
      sh scripts/mesures-mcu.sh target/mesures/m503/$sha-g$seed
  done
  MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=garde MX_CASES=12x9 \
    sh scripts/mesures-mcu.sh target/mesures/m503/$sha-garde
  MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 \
    sh scripts/mesures-mcu.sh target/mesures/m503/$sha-profondeur
done
```

## Tranche 6b : découpage, listes et étendue de `mx-sync` (#404, D-203, 2026-12-26)

Base `637a3b6` contre `4652c03`, mêmes graines. **Octets, allers-retours et temps simulé
seulement**, déterministes par graine. La machine (8 cœurs) compilait pour d'autres tâches pendant
les campagnes (charge de 1 à 8) : aucune durée de calcul n'est publiée.

### Ce qui change

Une plage à éclaircir est coupée en autant de parts (2 à 16) que leurs empreintes en tiennent dans
la trame, en laissant 68 o pour des listes ; la coupe part de la première clé de la plage. Une liste
écrite porte au plus 32 identifiants. La fin d'une plage sans borne se cherche en 11 empreintes au
plus par priorité, au lieu de 64. Aucun octet du format ne change.

### Gains et dégradations à 200, 233 et 1 200 o

Cibles prioritaires : drones et passerelles sous Linux, puis microcontrôleurs, avec le même format.
Chaque case : octets totaux / allers-retours de `Range`, réglage retenu contre `637a3b6`, médiane de
5 graines (négatif : gain).

| n | profil | écart | 200 o | 233 o | 1 200 o |
|---|---|---|---|---|---|
| 10k | récents | 0,1 % | -29 % / -42 % | -28 % / -40 % | -66 % / -50 % |
| 10k | récents | 1 % | -11 % / -13 % | -10 % / -13 % | -13 % / -22 % |
| 10k | récents | 10 % | +7 % / +72 % | +4 % / +54 % | -4 % / -17 % |
| 10k | éparpillés | 0,1 % | -48 % / -34 % | -53 % / -44 % | -65 % / -68 % |
| 10k | éparpillés | 1 % | -44 % / -29 % | -49 % / -40 % | -46 % / -53 % |
| 10k | éparpillés | 10 % | -15 % / +11 % | -23 % / -7 % | +1 % / -4 % |
| 100k | récents | 0,1 % | -8 % / -5 % | -11 % / -18 % | -9 % / -22 % |
| 100k | récents | 1 % | +3 % / +48 % | +4 % / +45 % | -6 % / -21 % |
| 100k | récents | 10 % | +8 % / +72 % | +3 % / +44 % | +1 % / -0 % |
| 100k | éparpillés | 0,1 % | -52 % / -40 % | -54 % / -46 % | -73 % / -75 % |
| 100k | éparpillés | 1 % | -44 % / -28 % | -48 % / -37 % | -60 % / -64 % |
| 100k | éparpillés | 10 % | -22 % / +3 % | -27 % / -11 % | -11 % / -18 % |

Dans ce tableau, à 1 200 o, la pire dégradation est de 1 % en octets (10k, éparpillés, 10 % ; 100k,
récents, 10 %) et aucune cellule n'a plus d'allers-retours.

Plafond de liste à 1 200 o, 32 contre 16 : octets en ko et allers-retours.

| n | profil | écart | ko 32 / 16 | allers-retours 32 / 16 |
|---|---|---|---|---|
| 10k | récents | 0,1 % | 5,2 / 5,2 (+0 %) | 4 / 4 |
| 10k | récents | 1 % | 42,7 / 43,8 (+3 %) | 7 / 6 |
| 10k | récents | 10 % | 411,2 / 412,4 (+0 %) | 29 / 30 |
| 10k | éparpillés | 0,1 % | 39,2 / 40,3 (+3 %) | 21 / 22 |
| 10k | éparpillés | 1 % | 270,9 / 298,2 (+10 %) | 122 / 137 |
| 10k | éparpillés | 10 % | 988,3 / 1 002,4 (+1 %) | 329 / 328 |
| 100k | récents | 0,1 % | 43,4 / 43,4 (+0 %) | 7 / 7 |
| 100k | récents | 1 % | 415,4 / 417,5 (+1 %) | 31 / 32 |
| 100k | récents | 10 % | 4 242,6 / 4 277,2 (+1 %) | 346 / 367 |
| 100k | éparpillés | 0,1 % | 524,7 / 502,2 (-4 %) | 244 / 233 |
| 100k | éparpillés | 1 % | 3 296,9 / 3 351,1 (+2 %) | 1 473 / 1 497 |
| 100k | éparpillés | 10 % | 11 189,3 / 11 538,5 (+3 %) | 3 853 / 3 959 |

### Ce qui se dégrade

- **Écarts récents à 200 et 233 o** : jusqu'à 8 % d'octets de plus (100k, 10 %, 200 o : 5 047 à
  5 462 ko) et jusqu'à 72 % d'allers-retours de plus (4 290 à 7 376). Les différences forment un
  bloc contigu, que l'ancien découpage (5 seizièmes puis un reste) atteignait en moins de tours.
- **Écarts éparpillés à 10 %, 200 o** : 3 à 11 % d'allers-retours de plus, avec 15 à 22 % d'octets
  de moins.
- **S1** converge plus tôt, **S2 à 12 graines** aussi ; leurs maxima ne montent pas sauf S2 à 300
  graines (1 537 à 1 590 s).
- **Une trame perdue peut emporter des demandes d'opérations.** La réponse, plus courte, laisse
  dans la trame composite la place d'une demande de parents : les opérations demandées attendent
  alors la période suivante.

### Deux garanties de test changées (`mx-engine`, `tests/engine/reconcile.rs`)

- **Sans perte**, sur 21 opérations en deux chaînes : 56 à 64 trames livrées, dont 14 de
  réconciliation dans les deux cas. Les éléments « opération » passent de 40 à 43 et les demandes
  de parents de 8 à 15 : un chaînon demandé arrive après ses descendants, qui attendent et font
  redemander leurs parents. Sur 21 entités distinctes, sans chaîne : 55 à 57 trames.
  `mx-sync` ne connaît pas les parents ; aucun réglage simple n'y évite ces envois.
- **Une trame perdue** : la session finit toujours sans période supplémentaire, mais les
  opérations que cette trame portait ou demandait peuvent manquer jusqu'à la suivante. Avant,
  tout était là à la fin de la session. Avec le renvoi de requête neutralisé, le test échoue
  (77 à 105 opérations manquantes hors de la trame perdue).

### Chiffres de `Range` périmés ailleurs dans ce fichier

Les colonnes `Range` et les rapports contre `NaiveHeads` des deux sections « Tranche 6a : chiffre
clé n° 2 » (grille et sous perte) décrivent `Range` avant ce changement. Ils ne sont pas rejoués.
`NaiveHeads` et `NaiveIds` ne changent pas ; la colonne `base` ci-dessous reprend la grille de
6a à 200 et 1 200 o.

### Plafond de liste

Aucune valeur ne gagne partout. À 200 et 233 o le plafond est sans effet (la trame porte 3 et 4
identifiants). À 1 200 o un plafond bas gagne sur les écarts éparpillés à 0,1 % (100k : 525 à 370 ko
pour 2) et perd à 10 % (11 189 à 14 285 ko pour 4). La valeur retenue est **32**, ce que porte une
trame de 1 200 o : elle ne coûte rien sur cette grille et ne borne que les trames plus grandes, non
mesurées ici. La colonne `sans` (aucun plafond en nombre) est donc aussi celle de 32. `16` est
l'autre choix défendable : à 1 200 o et 100k, -4 % à 0,1 % éparpillés, +2 % à 1 % et +3 % à 10 %.

### Grille : octets totaux de `Range`, en ko, médiane de 5 graines

Forme moyenne. `base` est `637a3b6` ; les autres colonnes sont le code final avec ce plafond.

10 000 opérations :

| n | profil | écart | budget | base | sans | 16 | 12 | 8 | 6 | 4 | 3 | 2 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 10000 | eparpilles | 0.1 | 200 | 44.4 | 23.2 | 23.2 | 23.2 | 23.2 | 23.2 | 23.2 | 23.2 | 22.9 |
| 10000 | eparpilles | 0.1 | 233 | 48.6 | 22.7 | 22.7 | 22.7 | 22.7 | 22.7 | 22.7 | 22.4 | 22.5 |
| 10000 | eparpilles | 0.1 | 400 | 60.0 | 25.3 | 25.3 | 25.3 | 25.3 | 26.2 | 27.5 | 27.7 | 27.1 |
| 10000 | eparpilles | 0.1 | 1200 | 112.1 | 39.2 | 40.3 | 40.1 | 39.4 | 38.3 | 35.1 | 32.4 | 28.1 |
| 10000 | eparpilles | 1.0 | 200 | 395.7 | 223.1 | 223.1 | 223.1 | 223.1 | 223.1 | 223.1 | 223.1 | 223.8 |
| 10000 | eparpilles | 1.0 | 233 | 421.3 | 215.3 | 215.3 | 215.3 | 215.3 | 215.3 | 215.3 | 215.4 | 214.1 |
| 10000 | eparpilles | 1.0 | 400 | 460.0 | 227.3 | 227.3 | 227.3 | 228.7 | 229.9 | 233.2 | 236.0 | 239.4 |
| 10000 | eparpilles | 1.0 | 1200 | 499.7 | 270.9 | 298.2 | 296.4 | 308.2 | 309.5 | 295.6 | 259.0 | 237.6 |
| 10000 | eparpilles | 10.0 | 200 | 1855.5 | 1573.1 | 1573.1 | 1573.1 | 1573.1 | 1573.1 | 1573.1 | 1573.1 | 1565.8 |
| 10000 | eparpilles | 10.0 | 233 | 1878.0 | 1449.2 | 1449.2 | 1449.2 | 1449.2 | 1449.2 | 1449.2 | 1461.2 | 1456.6 |
| 10000 | eparpilles | 10.0 | 400 | 1660.8 | 1263.3 | 1263.3 | 1263.3 | 1261.9 | 1243.9 | 1294.8 | 1312.8 | 1326.8 |
| 10000 | eparpilles | 10.0 | 1200 | 980.9 | 988.3 | 1002.4 | 1035.8 | 1082.6 | 1115.7 | 1127.8 | 1112.1 | 1076.0 |
| 10000 | recents | 0.1 | 200 | 6.9 | 4.9 | 4.9 | 4.9 | 4.9 | 4.9 | 4.9 | 4.9 | 4.8 |
| 10000 | recents | 0.1 | 233 | 6.8 | 4.9 | 4.9 | 4.9 | 4.9 | 4.9 | 4.9 | 5.0 | 5.0 |
| 10000 | recents | 0.1 | 400 | 7.7 | 4.9 | 4.9 | 4.9 | 4.9 | 4.9 | 5.0 | 5.0 | 5.0 |
| 10000 | recents | 0.1 | 1200 | 15.5 | 5.2 | 5.2 | 5.1 | 5.4 | 5.4 | 5.4 | 5.5 | 5.4 |
| 10000 | recents | 1.0 | 200 | 51.2 | 45.7 | 45.7 | 45.7 | 45.7 | 45.7 | 45.7 | 45.7 | 46.0 |
| 10000 | recents | 1.0 | 233 | 50.5 | 45.5 | 45.5 | 45.5 | 45.5 | 45.5 | 45.5 | 45.2 | 44.8 |
| 10000 | recents | 1.0 | 400 | 44.5 | 45.1 | 45.1 | 45.1 | 44.6 | 44.8 | 44.7 | 44.5 | 44.1 |
| 10000 | recents | 1.0 | 1200 | 49.2 | 42.7 | 43.8 | 42.9 | 43.3 | 43.5 | 43.3 | 43.9 | 43.5 |
| 10000 | recents | 10.0 | 200 | 466.0 | 499.3 | 499.3 | 499.3 | 499.3 | 499.3 | 499.3 | 499.3 | 495.4 |
| 10000 | recents | 10.0 | 233 | 461.6 | 482.3 | 482.3 | 482.3 | 482.3 | 482.3 | 482.3 | 481.1 | 476.0 |
| 10000 | recents | 10.0 | 400 | 454.8 | 455.0 | 455.0 | 455.0 | 456.1 | 450.7 | 454.6 | 456.6 | 457.9 |
| 10000 | recents | 10.0 | 1200 | 426.4 | 411.2 | 412.4 | 412.2 | 412.5 | 413.0 | 412.8 | 418.8 | 428.1 |
| 10000 | uncote | 0.1 | 200 | 5.3 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.5 |
| 10000 | uncote | 0.1 | 233 | 5.2 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 |
| 10000 | uncote | 0.1 | 400 | 5.5 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 | 2.6 |
| 10000 | uncote | 0.1 | 1200 | 15.3 | 3.5 | 3.4 | 3.4 | 3.0 | 3.0 | 3.0 | 3.0 | 2.8 |
| 10000 | uncote | 1.0 | 200 | 22.8 | 19.9 | 19.9 | 19.9 | 19.9 | 19.9 | 19.9 | 19.9 | 19.9 |
| 10000 | uncote | 1.0 | 233 | 22.2 | 19.7 | 19.7 | 19.7 | 19.7 | 19.7 | 19.7 | 19.7 | 19.7 |
| 10000 | uncote | 1.0 | 400 | 20.5 | 19.3 | 19.3 | 19.3 | 19.3 | 19.3 | 19.4 | 19.4 | 19.4 |
| 10000 | uncote | 1.0 | 1200 | 20.0 | 19.5 | 20.1 | 20.1 | 20.1 | 19.8 | 19.6 | 19.1 | 18.8 |
| 10000 | uncote | 10.0 | 200 | 205.3 | 192.0 | 192.0 | 192.0 | 192.0 | 192.0 | 192.0 | 192.0 | 192.3 |
| 10000 | uncote | 10.0 | 233 | 199.3 | 188.0 | 188.0 | 188.0 | 188.0 | 188.0 | 188.0 | 188.0 | 187.9 |
| 10000 | uncote | 10.0 | 400 | 191.4 | 183.1 | 183.1 | 183.1 | 183.1 | 183.2 | 183.2 | 183.2 | 183.2 |
| 10000 | uncote | 10.0 | 1200 | 196.0 | 181.4 | 179.2 | 179.0 | 177.0 | 175.4 | 172.4 | 172.9 | 172.0 |

100 000 opérations :

| n | profil | écart | budget | base | sans | 16 | 12 | 8 | 6 | 4 | 3 | 2 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 100000 | eparpilles | 0.1 | 200 | 603.1 | 286.8 | 286.8 | 286.8 | 286.8 | 286.8 | 286.8 | 286.8 | 288.4 |
| 100000 | eparpilles | 0.1 | 233 | 612.5 | 279.5 | 279.5 | 279.5 | 279.5 | 279.5 | 279.5 | 283.0 | 283.4 |
| 100000 | eparpilles | 0.1 | 400 | 804.3 | 331.5 | 331.5 | 331.5 | 330.5 | 332.8 | 337.2 | 338.6 | 339.3 |
| 100000 | eparpilles | 0.1 | 1200 | 1913.8 | 524.7 | 502.2 | 519.2 | 497.4 | 474.3 | 439.5 | 394.4 | 369.6 |
| 100000 | eparpilles | 1.0 | 200 | 4853.8 | 2714.1 | 2714.1 | 2714.1 | 2714.1 | 2714.1 | 2714.1 | 2714.1 | 2724.7 |
| 100000 | eparpilles | 1.0 | 233 | 5050.3 | 2635.2 | 2635.2 | 2635.2 | 2635.2 | 2635.2 | 2635.2 | 2656.7 | 2663.9 |
| 100000 | eparpilles | 1.0 | 400 | 6292.8 | 2824.5 | 2824.5 | 2824.5 | 2813.7 | 2811.1 | 2943.4 | 2943.5 | 2950.3 |
| 100000 | eparpilles | 1.0 | 1200 | 8287.7 | 3296.9 | 3351.1 | 3488.9 | 3625.9 | 3618.2 | 3513.2 | 3295.5 | 3119.8 |
| 100000 | eparpilles | 10.0 | 200 | 24269.1 | 18928.2 | 18928.2 | 18928.2 | 18928.2 | 18928.2 | 18928.2 | 18928.2 | 18801.4 |
| 100000 | eparpilles | 10.0 | 233 | 23972.7 | 17445.6 | 17445.6 | 17445.6 | 17445.6 | 17445.6 | 17445.6 | 17626.3 | 17582.3 |
| 100000 | eparpilles | 10.0 | 400 | 20541.4 | 14716.6 | 14716.6 | 14716.6 | 14653.4 | 14510.4 | 15360.1 | 15635.0 | 15825.6 |
| 100000 | eparpilles | 10.0 | 1200 | 12600.6 | 11189.3 | 11538.5 | 12173.0 | 13229.9 | 13832.0 | 14284.7 | 14222.3 | 13951.9 |
| 100000 | recents | 0.1 | 200 | 50.2 | 46.0 | 46.0 | 46.0 | 46.0 | 46.0 | 46.0 | 46.0 | 45.2 |
| 100000 | recents | 0.1 | 233 | 50.7 | 45.0 | 45.0 | 45.0 | 45.0 | 45.0 | 45.0 | 45.4 | 45.4 |
| 100000 | recents | 0.1 | 400 | 44.9 | 44.1 | 44.1 | 44.1 | 44.6 | 43.8 | 43.4 | 44.4 | 44.6 |
| 100000 | recents | 0.1 | 1200 | 47.5 | 43.4 | 43.4 | 43.4 | 43.1 | 42.1 | 42.4 | 42.0 | 42.3 |
| 100000 | recents | 1.0 | 200 | 486.0 | 501.3 | 501.3 | 501.3 | 501.3 | 501.3 | 501.3 | 501.3 | 500.8 |
| 100000 | recents | 1.0 | 233 | 468.8 | 486.3 | 486.3 | 486.3 | 486.3 | 486.3 | 486.3 | 481.2 | 483.9 |
| 100000 | recents | 1.0 | 400 | 451.0 | 449.5 | 449.5 | 449.5 | 447.7 | 446.1 | 449.4 | 451.7 | 454.8 |
| 100000 | recents | 1.0 | 1200 | 439.6 | 415.4 | 417.5 | 414.3 | 412.8 | 411.9 | 423.2 | 431.6 | 442.5 |
| 100000 | recents | 10.0 | 200 | 5046.5 | 5461.6 | 5461.6 | 5461.6 | 5461.6 | 5461.6 | 5461.6 | 5461.6 | 5426.2 |
| 100000 | recents | 10.0 | 233 | 5026.0 | 5200.4 | 5200.4 | 5200.4 | 5200.4 | 5200.4 | 5200.4 | 5193.8 | 5163.5 |
| 100000 | recents | 10.0 | 400 | 4859.8 | 4770.2 | 4770.2 | 4770.2 | 4763.1 | 4753.0 | 4809.4 | 4842.7 | 4857.7 |
| 100000 | recents | 10.0 | 1200 | 4205.9 | 4242.6 | 4277.2 | 4306.5 | 4353.1 | 4371.3 | 4390.9 | 4382.5 | 4409.3 |
| 100000 | uncote | 0.1 | 200 | 25.1 | 20.4 | 20.4 | 20.4 | 20.4 | 20.4 | 20.4 | 20.4 | 20.4 |
| 100000 | uncote | 0.1 | 233 | 24.3 | 19.8 | 19.8 | 19.8 | 19.8 | 19.8 | 19.8 | 19.8 | 19.8 |
| 100000 | uncote | 0.1 | 400 | 22.9 | 20.2 | 20.2 | 20.2 | 20.2 | 20.2 | 20.2 | 20.1 | 20.1 |
| 100000 | uncote | 0.1 | 1200 | 24.1 | 20.5 | 19.7 | 21.3 | 21.3 | 21.1 | 20.4 | 20.0 | 19.7 |
| 100000 | uncote | 1.0 | 200 | 206.9 | 192.4 | 192.4 | 192.4 | 192.4 | 192.4 | 192.4 | 192.4 | 192.4 |
| 100000 | uncote | 1.0 | 233 | 200.3 | 188.7 | 188.7 | 188.7 | 188.7 | 188.7 | 188.7 | 188.7 | 188.7 |
| 100000 | uncote | 1.0 | 400 | 196.7 | 184.2 | 184.2 | 184.2 | 183.9 | 183.9 | 183.9 | 184.1 | 184.1 |
| 100000 | uncote | 1.0 | 1200 | 194.0 | 184.8 | 181.6 | 179.6 | 178.3 | 176.6 | 174.5 | 173.5 | 172.8 |
| 100000 | uncote | 10.0 | 200 | 2011.0 | 1911.4 | 1911.4 | 1911.4 | 1911.4 | 1911.4 | 1911.4 | 1911.4 | 1911.6 |
| 100000 | uncote | 10.0 | 233 | 1946.8 | 1870.4 | 1870.4 | 1870.4 | 1870.4 | 1870.4 | 1870.4 | 1870.4 | 1870.0 |
| 100000 | uncote | 10.0 | 400 | 1856.2 | 1810.3 | 1810.3 | 1810.3 | 1810.3 | 1810.2 | 1810.2 | 1810.2 | 1809.9 |
| 100000 | uncote | 10.0 | 1200 | 1730.0 | 1708.2 | 1705.8 | 1702.2 | 1699.8 | 1697.8 | 1696.2 | 1694.2 | 1692.0 |

### Grille : allers-retours, base et réglage retenu, 200 et 1 200 o

| n | profil | écart | budget | base | retenu |
|---|---|---|---|---|---|
| 10000 | eparpilles | 0.1 | 200 | 114 | 75 |
| 10000 | eparpilles | 0.1 | 1200 | 66 | 21 |
| 10000 | eparpilles | 1.0 | 200 | 975 | 690 |
| 10000 | eparpilles | 1.0 | 1200 | 260 | 122 |
| 10000 | eparpilles | 10.0 | 200 | 4068 | 4520 |
| 10000 | eparpilles | 10.0 | 1200 | 343 | 329 |
| 10000 | recents | 0.1 | 200 | 12 | 7 |
| 10000 | recents | 0.1 | 1200 | 8 | 4 |
| 10000 | recents | 1.0 | 200 | 46 | 40 |
| 10000 | recents | 1.0 | 1200 | 9 | 7 |
| 10000 | recents | 10.0 | 200 | 323 | 556 |
| 10000 | recents | 10.0 | 1200 | 35 | 29 |
| 10000 | uncote | 0.1 | 200 | 13 | 6 |
| 10000 | uncote | 0.1 | 1200 | 9 | 4 |
| 10000 | uncote | 1.0 | 200 | 25 | 21 |
| 10000 | uncote | 1.0 | 1200 | 5 | 5 |
| 10000 | uncote | 10.0 | 200 | 180 | 171 |
| 10000 | uncote | 10.0 | 1200 | 20 | 18 |
| 100000 | eparpilles | 0.1 | 200 | 1537 | 923 |
| 100000 | eparpilles | 0.1 | 1200 | 979 | 244 |
| 100000 | eparpilles | 1.0 | 200 | 12138 | 8766 |
| 100000 | eparpilles | 1.0 | 1200 | 4130 | 1473 |
| 100000 | eparpilles | 10.0 | 200 | 55898 | 57740 |
| 100000 | eparpilles | 10.0 | 1200 | 4709 | 3853 |
| 100000 | recents | 0.1 | 200 | 44 | 42 |
| 100000 | recents | 0.1 | 1200 | 9 | 7 |
| 100000 | recents | 1.0 | 200 | 385 | 571 |
| 100000 | recents | 1.0 | 1200 | 39 | 31 |
| 100000 | recents | 10.0 | 200 | 4290 | 7376 |
| 100000 | recents | 10.0 | 1200 | 347 | 346 |
| 100000 | uncote | 0.1 | 200 | 31 | 23 |
| 100000 | uncote | 0.1 | 1200 | 7 | 5 |
| 100000 | uncote | 1.0 | 200 | 185 | 174 |
| 100000 | uncote | 1.0 | 1200 | 20 | 18 |
| 100000 | uncote | 10.0 | 200 | 1679 | 1674 |
| 100000 | uncote | 10.0 | 1200 | 160 | 159 |

### S1 et S2 (`mx-sim` inchangé), médiane ; convergence sur toutes les graines

| scénario | graines | `t_converge` base / retenu (s) | maximum (s) | octets émis base / retenu |
|---|---|---|---|---|
| S1 | 1 à 12 | 217 / 184 | 226 / 206 | 157 319 / 140 032 |
| S2 | 1 à 12 | 647 / 511 | 1 213 / 998 | 543 084 / 449 462 |
| S2 | 13 à 60 | 371 / 395 | 1 187 / 1 168 | 447 439 / 402 042 |
| S2 | 1 à 300 | 538 / 399 | 1 537 / 1 590 | 501 868 / 414 322 |
| S1, fin de coupure décalée de -14 à +14 s | 45 exécutions | 218 / 197 | 313 / 231 | 157 835 / 143 800 |

La médiane de S2 sur 12 graines (647 s) et sur les graines 13 à 60 (371 s) diffèrent de moitié à
code égal : lire la ligne à 300 graines.

Après la fusion de `main` (#453 change le moteur), 12 graines, `origin/main` (`3a1b02b`) contre
cette branche, `Range` au plafond de travail du fichier :

| scénario | `t_converge` médian (s) | maximum (s) | octets émis médians |
|---|---|---|---|
| S1 | 215 / 200 | 240 / 218 | 177 591 / 162 599 |
| S2 | 575 / 483 | 938 / 795 | 544 262 / 461 592 |

Les 12 graines convergent des deux côtés. Les autres lignes du tableau précédent datent d'avant la
fusion.

### Variantes essayées puis écartées (S1 sur 12 graines, `t_converge` médian)

Mesurées sur des états intermédiaires, avant la coupe à partir de la première clé sauf mention.
S2 porte sur 300 graines sauf mention.

| variante | S1 (s) | S2 (s) |
|---|---|---|
| parts égales, sans place laissée aux listes | 299 | 487 (300 graines) |
| place de 34 o | 365 | 472 |
| place de 68 o | 231 | 534 |
| place de 102 o, sans repli | **3 graines sur 12** | 2 918, 299 sur 300 |
| au plus 2, 3, 4 parts | 339, 251, 248 | 1 079, 575, 506 (12 graines) |
| parts resserrées vers la fin, toutes les plages | 401 | 998 (12 graines) |
| parts resserrées vers la fin, plages sans borne | 333 | 623 (12 graines) |
| code final avec une place de 0 o au lieu de 68 | 188 | 531 (300 graines, 460 212 o) |

La dernière ligne a la coupe à partir de la première clé. Sans place laissée, les écarts éparpillés
ont environ un tiers d'allers-retours de moins qu'avec (10k, 1 %, 200 o : 502 contre 695, une
graine) pour des octets voisins ; les écarts récents et S2 coûtent plus.

### Rejeu

```sh
MX_METHODS=Range MX_SIZES=100000 MX_PCTS=1,10,100 MX_BUDGETS=200,233,400,1200 \
  MX_PROFILES=recents,eparpilles,uncote MX_SEEDS=5 MX_LIST_CAP=16 \
  cargo bench -p mx-sync --bench grille
MX_METHODS=Range cargo run --release -p mx-sim --example series -- \
  crates/mx-sim/scenarios/S1-partition-10m-1kbps.toml
MX_METHODS=Range cargo run --release -p mx-sim --example series -- \
  crates/mx-sim/scenarios/S2-perte-30pct-burst.toml
```

Les variantes de graines et de coupure se font en modifiant `seeds` et l'instant `610_000` d'une
copie du scénario. `rustc 1.101.0`, Linux x86_64.

## Canal radio partagé : S2 avec garde `k = 2` à 9,6 kbit/s (#484, D-206, 2026-12-26)

Même scénario, mêmes graines 1 à 30 (`mx-sim`, temps simulé). Liens séparés : les 4 liens ont
chacun 2 sens indépendants à 9,6 kbit/s (`S2-garde-k2-9k6-burst`). Canal partagé : ils se
partagent un canal à 9,6 kbit/s au tourniquet par nœud (`S2-garde-k2-9k6-burst-canal`). p99 sur
30 graines = maximum. `t_converge` se compte depuis le rétablissement à 300 s. Mesure
d'acceptation, pas une campagne (D-201).

| métrique, médiane / p99 | liens séparés | canal partagé |
|---|---:|---:|
| graines convergées | 30/30 | 30/30 |
| `t_converge` (s) | 78 / 803 | 155 / 506 |
| octets émis en 1 800 s | 170 793 / 199 310 | 187 168 / 229 549 |
| trames émises | 2 715 / 2 986 | 2 827 / 3 331 |
| trames refusées par une file | 0 / 0 | 0 / 0 |
| passages à « sécurisé », tous nœuds | 62 / 62 | 62 / 62 |

```sh
cargo run --release -p mx-sim --example mesures_canal
```

Limites :

- **Les chiffres du canal partagé sont pessimistes** : sans diffusion radio, une même information
  envoyée sur 3 liens occupe 3 fois le canal.
- Ni collisions, ni préambule, ni en-têtes de la couche radio.
- Le partage change l'instant des émissions, donc les trames que les rafales de perte touchent :
  les deux colonnes ne se comparent pas graine à graine.
- **30 graines ne suffisent pas à comparer les `t_converge`** : la baisse du p99 ci-dessus est un
  effet d'échantillon, et le doublement de la médiane est surestimé (tableau suivant).
- Occupation moyenne du canal : environ 9 % sur la durée (calculé : médiane des octets × 8 /
  9 600 / 1 800 s).

Mêmes scénarios sur les graines 1 à 1 000 (#485), toutes convergées :

| `t_converge` (s) | liens séparés | canal partagé |
|---|---:|---:|
| médiane / p99 | 97 / 527 | 126 / 531 |

La médiane monte de 29 s (×1,3) sur le canal partagé, intervalle à 95 % de +24 à +35 s. Au p99,
aucune différence n'est détectable : écart de +4 s, intervalle à 95 % de −72 à +75 s (intervalles
par rééchantillonnage, 10 000 tirages avec remise dans chaque série).

```sh
MX_SEEDS=1000 cargo run --release -p mx-sim --example mesures_canal
```

**Rejeu après #404.** Les tableaux ci-dessus ont été mesurés avant le nouveau découpage de `mx-sync`
(`e686244`). Mêmes commandes, avec lui, toutes les graines convergées :

| médiane / p99 | liens séparés | canal partagé |
|---|---:|---:|
| `t_converge` (s), 30 graines | 91 / 400 | 94 / 394 |
| `t_converge` (s), 1 000 graines | 91 / 362 | 99 / 410 |
| octets émis, 1 000 graines | 151 882 / 198 373 | 162 799 / 207 900 |

Les intervalles à 95 % n'ont pas été recalculés.

## Profils Meshtastic ShortFast et LongFast (#485, 2026-12-26)

Graines 1 à 30 (`mx-sim`, temps simulé), p99 = maximum. Radio LoRa partagée : temps d'antenne de la
formule de Semtech (250 kHz, préambule de 16 symboles, codage 4/5, 22 o ajoutés par paquet), quota
de 10 % par heure glissante, une rediffusion par saut et 3 sauts au plus, budget de 233 o, sans
chiffrement. Paramètres lus le 2026-12-26 sur `meshtastic.org/docs` : « Radio Settings »
(préréglages), « LoRa Config » (quota, sauts), « Mesh Broadcast Algorithm » (en-tête de 16 o,
préambule, rediffusion). Mesure d'acceptation, pas une campagne (D-201).

**Les deux colonnes ne portent pas la même charge** : `meshtastic-longfast` est allégé (10 écritures
au lieu de 82, réconciliation toutes les 5 min au lieu de 30 s).

| métrique, médiane / p99 | ShortFast | LongFast allégé |
|---|---:|---:|
| durée simulée | 30 min | 3 h |
| graines convergées | 30/30 | 30/30 |
| `t_converge` depuis la réunion (s) | 257 / 891 | 1 248 / 4 471 |
| occupation du canal sur la durée (%) | 25,4 / 33,7 | 15,2 / 16,4 |
| heure de pointe, % du quota : `admin` | 19 / 25 | 32 / 38 |
| `relais` | 41 / 60 | 68 / 76 |
| `a` | 38 / 52 | 63 / 71 |
| `c` | 29 / 36 | 49 / 58 |
| paquets émis, tous nœuds | 5 374 / 6 429 | 2 326 / 2 497 |
| dont répétitions | 2 394 / 2 683 | 1 007 / 1 088 |
| trames refusées par une file | 0 / 0 | 0 / 0 |

```sh
cargo run --release -p mx-sim --example mesures_meshtastic
```

**Référence à 1 200 o, sur un autre lien.** Un paquet Meshtastic ne porte que 233 o : aucune trame
de 1 200 o n'est simulée sur un profil radio. La référence rejoue la même charge, les mêmes pertes
et les mêmes réglages que chaque scénario sur des **liens ordinaires à 9 600 bit/s par sens**,
indépendants (ni canal partagé, ni quota, ni rediffusion), avec un budget de trame de 1 200 o ;
c'est la cible des drones et des passerelles sous Linux. Elle diffère donc par le lien autant que
par le budget : l'écart ne mesure pas le seul effet de la taille des trames. Même commande, qui
l'affiche après chaque profil.

| médiane / p99 | ShortFast, 233 o | référence, 1 200 o | LongFast allégé, 233 o | référence, 1 200 o |
|---|---:|---:|---:|---:|
| graines convergées | 30/30 | 30/30 | 30/30 | 30/30 |
| `t_converge` (s) | 257 / 891 | 77 / 215 | 1 248 / 4 471 | 601 / 1 507 |
| trames émises | 2 991 / 3 810 | 2 379 / 2 630 | 1 343 / 1 423 | 1 175 / 1 242 |
| octets émis | 214 675 / 307 279 | 200 642 / 244 256 | 53 644 / 58 874 | 98 601 / 110 733 |
| plus longue trame (o) | 233 / 233 | 1 200 / 1 200 | 226 / 231 | 608 / 1 042 |
| trames refusées par une file | 0 / 0 | 2 / 16 | 0 / 0 | 0 / 0 |

Les trames et les octets sont ceux que les moteurs remettent aux liens, sans les répétitions des
voisins. En LongFast allégé la référence émet plus d'octets que la radio : la cause n'a pas été
cherchée.

**Rejeu après #404.** Les deux tableaux ci-dessus ont été mesurés avant le nouveau découpage de
`mx-sync` (`e686244`). Même commande, avec lui, 30 graines sur 30 convergées partout :

| médiane / p99 | ShortFast, 233 o | référence, 1 200 o | LongFast allégé, 233 o | référence, 1 200 o |
|---|---:|---:|---:|---:|
| `t_converge` (s) | 273 / 606 | 77 / 255 | 996 / 3 332 | 601 / 1 507 |
| octets émis | 192 572 / 245 411 | 183 186 / 224 920 | 52 077 / 56 976 | 98 601 / 110 733 |
| occupation du canal (%) | 23,6 / 29,1 | sans objet | 15,0 / 16,2 | sans objet |
| heure de pointe du nœud le plus chargé, % du quota | 38 / 50 | sans objet | 65 / 74 | sans objet |

- En ShortFast, la simulation de 30 min est plus courte que l'heure glissante : l'« heure de
  pointe » est le temps d'antenne de toute l'exécution.
- La charge de `meshtastic-shortfast` sur le préréglage LongFast n'atteint aucun accord sur les
  graines 1 à 10, et trois nœuds sont au quota (essai non versionné : ce scénario avec
  `preset = "long_fast"`).
- En LongFast allégé, la réconciliation périodique continue à elle seule d'occuper de l'ordre de
  15 % du canal après l'accord.

Limites : pertes en rafales reprises de S2, non calibrées sur LoRa ; ni collisions, ni CSMA, ni
capture ; pas de diffusion (D-206) ; ni accusé ni réémission de Meshtastic, ni routage par prochain
saut des messages directs, qui réduirait les répétitions ; aucun trafic propre à Meshtastic ; le
micrologiciel recalcule son quota chaque minute, le simulateur à chaque paquet ; topologie à quatre
nœuds où presque tous s'entendent.

## Tranche 6 : pire `Tick` de recalcul selon le budget et les entités hors cache (D-162, #409)

### Verdict

**La prémisse de #409 est infirmée sur le moteur actuel : une entité hors cache ne coûte pas plus
qu'une entité en cache.** Le recalcul reconstruit depuis le journal **toute** entité de l'auteur,
en cache ou non (mesuré : `8x20`, toutes en cache, fait 8 reconstructions dans son `Tick`). À cas et
budget égaux, un `Tick` entièrement hors cache coûte de −1,1 % à +2,8 % d'un `Tick` entièrement en
cache. Le coût d'un `Tick` suit le **nombre d'entités recalculées** et la **longueur de leur
historique** : environ **50 000 + 14 100 x M instructions par entité** (M : opérations de l'entité,
7 à 20, journal de 224 à 240 opérations ; écart aux points 6,3 % au plus), et non les ~3,5 M
déduits de deux points dans #409. Le pire `Tick` mesuré est de **2,70 M d'instructions** en médiane
des graines, 2,75 M au maximum (`12x20`, budget 8).

**L'événement le plus long de la révocation n'est presque jamais un `Tick`** : la trame de
révocation (`FrameReceived`, 2,35 à 2,68 M) dépasse le pire `Tick` à tous les budgets et sur tous
les cas, sauf `12x20` à budget 8 (2,70 M contre 2,50 M). Un budget inférieur à 8 ne réduit donc
presque pas le pire événement.

Ce que les chiffres disent des budgets, sans décider (instructions émulées, médianes des graines,
six cas) :

| budget | pire `Tick`, du cas le moins cher au plus cher | pire événement | `N_attente` pour 32 entités |
|---|---|---|---|
| 1 | 0,18 à 0,37 M | 2,42 à 2,68 M (la trame) | 32 `Tick` |
| 2 | 0,33 à 0,70 M | 2,41 à 2,60 M (la trame) | 16 `Tick` |
| 4 | 0,63 à 1,36 M | 2,40 à 2,57 M (la trame) | 8 `Tick` |
| 8 | 1,22 à 2,70 M | 2,40 à 2,70 M | 4 `Tick` |

La révocation totale croît quand le budget baisse : à `32x7`, 8,40 M à budget 1 contre 7,40 M à
budget 8 (+13,6 %).

### Grandeurs et ligne de base

Pire `Tick` de recalcul, pire événement de la révocation (trame ou `Tick`), révocation totale,
`N_attente`, `M_recalc`, `M_pic`, pile (noms de D-151 et de la section Renode ci-dessus). Ligne de
base : budget 8, la valeur de `EngineConfig::class_0()` ; méthode : budgets 1, 2 et 4, mêmes cas,
mêmes graines. Budget 8 passé explicitement ou par défaut : comptes identiques (contrôlé sur
`12x20` et `32x7`). La révocation totale est ici la somme des événements : le compteur du firmware
inclurait l'écriture des lignes `EVENT` de la feature `detail`.

### Conditions

- Commit mesuré : `f9ca699` (firmware, bancs et rejeu ; les commits suivants ne changent que
  l'agrégateur et ce fichier). Aucun fichier sous `crates/` n'est modifié.
- `rustc 1.101.0 (4fe83d837 2026-12-22)`, cible `thumbv7em-none-eabihf`, `opt-level = "z"`, LTO ;
  Renode 1.17.1 sur l'hôte (hors Docker), plateforme `nrf52840` (1 Mo Flash, 256 Ko RAM), tas de
  229 376 o ; hôte Linux x86_64, chargé par d'autres travaux (la charge change la durée, pas les
  comptes).
- Corpus : celui de la section Renode (`RoundRobin`, contenu 16 o, révocation à horizon qui ne
  garde que la première opération de chaque entité, un seul auteur). Il **ne dépend pas du budget**
  (`mcu-gen gen-corpus` ne lit que le cas et la graine) ; le budget est compilé dans le firmware
  (`MX_RECALC_BUDGET`). Sans cette variable ni la feature `detail`, les segments chargés des deux
  firmwares (banc et taille) sont identiques à l'octet à ceux d'avant #409 (taille du moteur :
  449 124 o avant et après).
- 6 cas x 4 budgets x graines 1, 2 et 3 = 72 points, **2 séances complètes**. Les 72 sorties UART
  sont identiques à l'octet d'une séance à l'autre ; les 168 lignes du comparatif ont un écart nul.
  Avec trois graines, un p99 n'a pas de sens : le max en tient lieu (colonnes `[min - max]`).
  72 points réussis, aucun OOM ni débordement de pile.
- « Reconstructions » est **mesuré** (appels à `Store::entity_ops` par événement).
  « Hors cache » est **calculé** : le parcours suit l'ordre des noms et le cache de 8 garde les 8
  dernières entités admises.

### Tableaux (générés par `scripts/tableaux-mcu-409.sh`)

#### Instructions émulées : médiane [min - max] des graines

| cas | budget | pire `Tick` de recalcul | reconstructions dans ce `Tick` (mesuré) | dont hors cache (calculé) | `FrameReceived` de révocation | pire événement | révocation totale | `N_attente` (`Tick`) |
|---|---|---|---|---|---|---|---|---|
| `8x20` | 1 | 275915 [271608 - 278218] | 1 | 0 | 2419264 [2369491 - 2427056] | 2419264 [2369491 - 2427056] | 4117330 [4065387 - 4130595] | 8 |
| `8x20` | 2 | 536564 [527969 - 543159] | 2 | 0 | 2406329 [2356545 - 2413784] | 2406329 [2356545 - 2413784] | 4123606 [4065651 - 4138184] | 4 |
| `8x20` | 4 | 1047578 [1043481 - 1049225] | 4 | 0 | 2400007 [2350079 - 2407354] | 2400007 [2350079 - 2407354] | 4225118 [4172255 - 4237181] | 2 |
| `8x20` | 8 | 2083805 [2074252 - 2109568] | 8 | 0 | 2398595 [2348656 - 2405884] | 2398595 [2348656 - 2405884] | 4482400 [4422908 - 4515452] | 1 |
| `12x20` | 1 | 370458 [360747 - 375272] | 1 | 1 [0 - 1] | 2534546 [2534521 - 2538098] | 2534546 [2534521 - 2538098] | 6931025 [6810723 - 7008629] | 12 |
| `12x20` | 2 | 703294 [686567 - 719272] | 2 | 2 | 2509292 [2508490 - 2512620] | 2509292 [2508490 - 2512620] | 6630880 [6516456 - 6702881] | 6 |
| `12x20` | 4 | 1358859 [1318300 - 1395762] | 4 | 4 [0 - 4] | 2496327 [2495094 - 2499624] | 2496327 [2495094 - 2499624] | 6551389 [6429145 - 6638037] | 3 |
| `12x20` | 8 | 2698871 [2613476 - 2754119] | 8 | 4 | 2495091 [2493576 - 2498317] | 2698871 [2613476 - 2754119] | 6532683 [6405851 - 6609131] | 2 |
| `16x14` | 1 | 278762 [277811 - 292693] | 1 | 0 | 2556520 [2551442 - 2573408] | 2556520 [2551442 - 2573408] | 6963798 [6942976 - 7169621] | 16 |
| `16x14` | 2 | 523955 [520655 - 541508] | 2 | 2 | 2521460 [2515842 - 2536589] | 2521460 [2515842 - 2536589] | 6608007 [6593492 - 6758783] | 8 |
| `16x14` | 4 | 1023552 [1012402 - 1051308] | 4 | 4 | 2503734 [2497908 - 2518179] | 2503734 [2497908 - 2518179] | 6512055 [6492847 - 6638295] | 4 |
| `16x14` | 8 | 1992436 [1983950 - 2063807] | 8 | 8 | 2500685 [2495006 - 2515503] | 2500685 [2495006 - 2515503] | 6445933 [6437631 - 6605218] | 2 |
| `20x12` | 1 | 259322 [254305 - 263173] | 1 | 1 [0 - 1] | 2582384 [2576210 - 2587795] | 2582384 [2576210 - 2587795] | 7697337 [7590818 - 7792186] | 20 |
| `20x12` | 2 | 485422 [475951 - 492973] | 2 | 2 | 2536771 [2530972 - 2539690] | 2536771 [2530972 - 2539690] | 7226691 [7163084 - 7327487] | 10 |
| `20x12` | 4 | 936710 [913832 - 940836] | 4 | 4 | 2514588 [2508950 - 2516502] | 2514588 [2508950 - 2516502] | 7121894 [7040642 - 7184044] | 5 |
| `20x12` | 8 | 1827007 [1797627 - 1857902] | 8 | 8 [4 - 8] | 2511407 [2505743 - 2513550] | 2511407 [2505743 - 2513550] | 7068900 [6985593 - 7150904] | 3 |
| `24x10` | 1 | 230106 [226885 - 230975] | 1 | 0 | 2630779 [2623287 - 2639753] | 2630779 [2623287 - 2639753] | 8048690 [7959132 - 8067940] | 24 |
| `24x10` | 2 | 419866 [418264 - 421498] | 2 | 2 | 2573532 [2566271 - 2583064] | 2573532 [2566271 - 2583064] | 7514041 [7443493 - 7517556] | 12 |
| `24x10` | 4 | 805772 [801769 - 812718] | 4 | 4 | 2546004 [2539074 - 2555854] | 2546004 [2539074 - 2555854] | 7324953 [7269021 - 7361728] | 6 |
| `24x10` | 8 | 1587689 [1580325 - 1593215] | 8 | 8 | 2540701 [2534326 - 2550725] | 2540701 [2534326 - 2550725] | 7262587 [7205723 - 7302174] | 3 |
| `32x7` | 1 | 183909 [183132 - 183956] | 1 | 0 | 2681367 [2677441 - 2681870] | 2681367 [2677441 - 2681870] | 8403816 [8374683 - 8419664] | 32 |
| `32x7` | 2 | 327999 [325941 - 328881] | 2 | 2 [0 - 2] | 2603349 [2601052 - 2603845] | 2603349 [2601052 - 2603845] | 7731483 [7702541 - 7733665] | 16 |
| `32x7` | 4 | 630120 [623994 - 632516] | 4 | 4 | 2568244 [2567240 - 2568901] | 2568244 [2567240 - 2568901] | 7494242 [7481357 - 7497682] | 8 |
| `32x7` | 8 | 1222051 [1221761 - 1224531] | 8 | 8 | 2560934 [2560570 - 2562727] | 2560934 [2560570 - 2562727] | 7396507 [7394348 - 7406842] | 4 |

#### Mémoire (o) : médiane [min - max] des graines

| cas | budget | graines réussies | `M_recalc` | `M_pic` | pile utilisée |
|---|---|---|---|---|---|
| `8x20` | 1 | 3 | 5550 | 133510 [133150 - 136518] | 20068 |
| `8x20` | 2 | 3 | 6996 | 134956 [134596 - 137964] | 20068 |
| `8x20` | 4 | 3 | 9148 | 137108 [136748 - 140116] | 20068 |
| `8x20` | 8 | 3 | 13956 | 141916 [141556 - 144924] | 20068 |
| `12x20` | 1 | 3 | 5550 [5550 - 10894] | 206735 [204447 - 207815] | 20068 |
| `12x20` | 2 | 3 | 6996 [6996 - 12340] | 206735 [204447 - 207815] | 20068 |
| `12x20` | 4 | 3 | 9172 [9172 - 14516] | 206900 [204447 - 207815] | 20068 |
| `12x20` | 8 | 3 | 10140 [10140 - 15484] | 207815 [204447 - 207868] | 20068 |
| `16x14` | 1 | 3 | 5550 | 195053 [191685 - 202637] | 20068 |
| `16x14` | 2 | 3 | 6996 | 195053 [191685 - 202637] | 20068 |
| `16x14` | 4 | 3 | 9172 | 195053 [191685 - 202637] | 20068 |
| `16x14` | 8 | 3 | 13980 | 198412 [195044 - 205996] | 20068 |
| `20x12` | 1 | 3 | 5550 [5550 - 6086] | 213927 [210919 - 214270] | 20068 |
| `20x12` | 2 | 3 | 6996 [6996 - 7532] | 215180 [212172 - 215716] | 20068 |
| `20x12` | 4 | 3 | 9172 [9172 - 9708] | 217356 [214348 - 217892] | 20068 |
| `20x12` | 8 | 3 | 10164 [10164 - 10700] | 218348 [215340 - 218884] | 20068 |
| `24x10` | 1 | 3 | 5550 | 195818 [189802 - 198385] | 20068 |
| `24x10` | 2 | 3 | 6996 | 197092 [191076 - 199740] | 20068 |
| `24x10` | 4 | 3 | 9172 | 199268 [193252 - 201916] | 20068 |
| `24x10` | 8 | 3 | 13980 | 204076 [198060 - 206724] | 20068 |
| `32x7` | 1 | 3 | 5550 [5550 - 8198] | 192726 [191958 - 196534] | 20068 |
| `32x7` | 2 | 3 | 6996 [6996 - 9644] | 194172 [193404 - 197980] | 20068 |
| `32x7` | 4 | 3 | 9172 [9172 - 11820] | 196348 [195580 - 200156] | 20068 |
| `32x7` | 8 | 3 | 13980 [13980 - 16628] | 201156 [200388 - 204964] | 20068 |

#### Modèle C : une droite par cas, `Tick` = fixe + r x coût par entité reconstruite

| cas | M (opérations par entité) | J (journal) | fixe | coût par entité reconstruite | écart relatif maximum aux points | `Tick` |
|---|---|---|---|---|---|---|
| `8x20` | 20 | 160 | -68381 | 261147 | 30.7 % | 45 |
| `12x20` | 20 | 240 | 30956 | 329967 | 5.8 % | 69 |
| `16x14` | 14 | 224 | 31456 | 245059 | 5.5 % | 90 |
| `20x12` | 12 | 240 | 29680 | 223090 | 7.1 % | 114 |
| `24x10` | 10 | 240 | 30346 | 192004 | 4.6 % | 135 |
| `32x7` | 7 | 224 | 29854 | 146941 | 4.4 % | 180 |

#### `Tick` en cache contre hors cache, même cas, même budget (classement calculé)

| cas | budget | en cache : moyenne (`Tick`) | hors cache : moyenne (`Tick`) | hors cache contre en cache |
|---|---|---|---|---|
| `12x20` | 1 | 364871 (24) | 365526 (12) | +0.2 % |
| `12x20` | 2 | 678038 (12) | 697227 (6) | +2.8 % |
| `12x20` | 4 | 1342750 (6) | 1357010 (3) | +1.1 % |
| `16x14` | 1 | 279375 (24) | 278751 (24) | -0.2 % |
| `16x14` | 2 | 510420 (12) | 521779 (12) | +2.2 % |
| `16x14` | 4 | 1001396 (6) | 1019167 (6) | +1.8 % |
| `16x14` | 8 | 1979132 (3) | 2013398 (3) | +1.7 % |
| `20x12` | 1 | 255793 (24) | 255414 (36) | -0.1 % |
| `20x12` | 2 | 467060 (12) | 472506 (18) | +1.2 % |
| `20x12` | 4 | 915384 (6) | 923804 (9) | +0.9 % |
| `24x10` | 1 | 225630 (24) | 224309 (48) | -0.6 % |
| `24x10` | 2 | 406318 (12) | 411517 (24) | +1.3 % |
| `24x10` | 4 | 787785 (6) | 799005 (12) | +1.4 % |
| `24x10` | 8 | 1555677 (3) | 1579617 (6) | +1.5 % |
| `32x7` | 1 | 180210 (24) | 178228 (72) | -1.1 % |
| `32x7` | 2 | 319251 (12) | 320234 (36) | +0.3 % |
| `32x7` | 4 | 610182 (6) | 617100 (18) | +1.1 % |
| `32x7` | 8 | 1196341 (3) | 1213827 (9) | +1.5 % |

#### Modèle commun aux journaux de 224 à 240 opérations : fixe + r x (entité + M x opération)

Coefficients (insns, ajustés sur 588 `Tick`) : fixe 30419 ; par entité reconstruite 49723 ;
par entité et par opération d'historique 14106.
Écart aux points : maximum 75515 insns ; relatif maximum 6.3 %, quadratique moyen 2.2 %.

| cas | budget | pire `Tick` mesuré (moyenne des graines) | ajusté au même rang | écart |
|---|---|---|---|---|
| `12x20` | 1 | 368826 | 362264 | +1.8 % |
| `12x20` | 2 | 703044 | 694108 | +1.3 % |
| `12x20` | 4 | 1357640 | 1357797 | -0.0 % |
| `12x20` | 8 | 2688822 | 2685175 | +0.1 % |
| `16x14` | 1 | 283089 | 277627 | +1.9 % |
| `16x14` | 2 | 528706 | 524835 | +0.7 % |
| `16x14` | 4 | 1029087 | 1019252 | +1.0 % |
| `16x14` | 8 | 2013398 | 2008084 | +0.3 % |
| `20x12` | 1 | 258933 | 249415 | +3.7 % |
| `20x12` | 2 | 484782 | 468411 | +3.4 % |
| `20x12` | 4 | 930459 | 906403 | +2.6 % |
| `20x12` | 8 | 1827512 | 1782387 | +2.5 % |
| `24x10` | 1 | 229322 | 221203 | +3.5 % |
| `24x10` | 2 | 419876 | 411987 | +1.9 % |
| `24x10` | 4 | 806753 | 793555 | +1.6 % |
| `24x10` | 8 | 1587076 | 1556690 | +1.9 % |
| `32x7` | 1 | 183666 | 178885 | +2.6 % |
| `32x7` | 2 | 327607 | 327350 | +0.1 % |
| `32x7` | 4 | 628877 | 624282 | +0.7 % |
| `32x7` | 8 | 1222781 | 1218145 | +0.4 % |

Lecture des tableaux :

- **8 reconstructions dans un même `Tick`** sont exercées sur les six cas à budget 8 ; **8 hors
  cache** (calculé) sur `16x14`, `24x10`, `32x7` et `20x12`.
- **Le coût d'une entité dépend aussi de la taille du journal** : à M = 20, 329 967 instructions
  avec 240 opérations (`12x20`) contre environ 202 000 avec 160 (`8x20`, d'après ses `Tick`
  suivants). La cause n'est **pas établie** (hypothèses non testées : parcours de la liste libre de
  l'allocateur quand le tas se remplit, profondeur des `BTreeMap`). `8x20` est donc exclu du modèle
  commun, et sa droite s'ajuste mal (30,7 %) : son premier `Tick` coûte environ 70 000
  instructions de plus que les suivants, sans explication.
- La trame de révocation varie avec le budget (jusqu'à 0,12 M entre 1 et 8 à `32x7`). Lu dans le
  code, non mesuré séparément : elle compte les entités de l'auteur par pages de `budget` au plus.
- `M_pic` atteint 218 884 o sur 229 376 (`20x12`, budget 8) : il reste environ 10 Ko de tas.
- Calcul, hors mesure : le modèle commun donnerait environ 5,3 M pour 16 entités de 20 opérations
  dans un `Tick`, contre les ~28 M extrapolés dans #409.

### Conversion en temps : hypothèse, rien n'est mesuré

Renode compte des instructions, pas des cycles. **Supposé** : cœur à 64 MHz (fréquence du Cortex-M4
de la spécification produit Nordic nRF52840) ; IPC de 1 ou de 0,5. Ces deux IPC ne viennent d'aucune
mesure : la table des temps d'instruction du *Cortex-M4 Technical Reference Manual* d'Arm donne un
cycle à la plupart des instructions et davantage aux chargements et aux branchements, si bien que 1
est optimiste ; les états d'attente Flash sont ignorés. **Calculé** à partir de ces suppositions :

| événement (maximum des graines et des cas) | instructions (mesuré) | IPC 1 | IPC 0,5 |
|---|---|---|---|
| pire `Tick`, budget 1 | 0,38 M | 6 ms | 12 ms |
| pire `Tick`, budget 2 | 0,72 M | 11 ms | 22 ms |
| pire `Tick`, budget 4 | 1,40 M | 22 ms | 44 ms |
| pire `Tick`, budget 8 | 2,75 M | 43 ms | 86 ms |
| trame de révocation | 2,68 M | 42 ms | 84 ms |

Le seuil de gel de 100 ms (D-244) vaudrait 6,4 M d'instructions à IPC 1 et 3,2 M à IPC 0,5.

### `N_attente` et L-19

`N_attente` mesuré vaut `ceil(N / budget)` sur tous les points (N = 8 à 32). Pour les N de L-19,
**calcul** et non mesure, en `Tick` :

| budget | N = 16 | N = 24 | N = 64 | N = 256 | N = 1 000 |
|---|---|---|---|---|---|
| 1 | 16 | 24 | 64 | 256 | 1 000 |
| 2 | 8 | 12 | 32 | 128 | 500 |
| 4 | 4 | 6 | 16 | 64 | 250 |
| 8 | 2 | 3 | 8 | 32 | 125 |

La durée en temps dépend en plus de la période de `Tick` de l'hôte, non mesurée ici.

### Limites

- Émulateur : ni cycles, ni états d'attente, ni temps réel, ni carte (#283 ; voir « Limites de
  l'émulateur » plus haut).
- **Une seule opération par entité survit à la révocation** : le coût mesuré est surtout la lecture
  et le filtre des M opérations. Un historique dont beaucoup d'écritures restent autorisées (fusion
  et purge CRDT) n'est pas exercé, ni un `OrSet` ou un `OrMap`.
- Journal en RAM (`BTreeStore`), au plus 240 opérations : ni journal Flash (#342), ni historique de
  plus de 20 opérations, ni plus de 32 entités. Un seul auteur révoqué.
- Le modèle commun ne vaut que dans ses bornes (M de 7 à 20, journal de 224 à 240 opérations).
- Le rejeu PowerShell porte les mêmes variables mais n'a pas été exécuté (pas de PowerShell sur
  l'hôte de mesure), et la grille en deux séances n'a de script que sous bash.
- Les cas à une écriture par entité (`64x1`, `128x1`) restent refusés par le banc (attente de 0
  publication, commentaire du 2026-12-26 sur #409) : hors de cette grille, non corrigé.

### Commandes de rejeu

```sh
MX_RENODE_BIN=renode MX_COMMANDE=scripts/mesures-mcu-grille.sh MX_FICHIER=resume.txt \
  bash scripts/mesures-seances.sh target/mesures/409-seances
bash scripts/tableaux-mcu-409.sh target/mesures/409-seances/seance-1
```

Sans `MX_RENODE_BIN`, Renode tourne sous Docker. Une grille seule, sans séances :
`MX_CASES="8x20 12x20 16x14 20x12 24x10 32x7" MX_BUDGETS="1 2 4 8" MX_SEED="1 2 3" sh
scripts/mesures-mcu.sh`. Une séance prend environ 40 minutes (33 s par point, construction
comprise). Sorties archivées sous `target/mesures/409-seances/` (non versionné).

## Tranche 9 : file des trames en attente d'un nom, 16 puis 64 places (#519)

La façade `matrix` passe `unverified_wait_capacity` de 16 (défaut du moteur) à 64. Ce tableau donne
le tas retenu par le récepteur quand la file est pleine de trames à la longueur du budget.

| trames | 16 places (avant) | 64 places (après) | écart |
|---|---:|---:|---:|
| 200 o | 5 440 o | 21 760 o | +16 320 o |
| 1 200 o | 21 440 o | 85 760 o | +64 320 o |

Soit, par trame gardée, sa longueur plus 140 o.

Méthode : mesure réelle d'allocation (allocateur de comptage de `tools/mesure-alloc`, hôte 64 bits).
Un moteur écrit 100 objets `obs` aux noms de 20 caractères, au plus grand contenu qui part encore.
Un second, qui n'en connaît aucun nom, reçoit les 100 trames ; ses demandes de noms restent sans
réponse. On compte les octets vivants ajoutés entre la première et la dernière trame.

Rejeu :
`cargo test --locked --manifest-path tools/mesure-alloc/Cargo.toml -- --nocapture name_wait`.

Limites :
- Une puce 32 bits a un surcoût par trame différent ; non mesuré.
- Le chiffre suppose des trames d'au plus `transport.frame_bytes` octets : la file garde la trame
  reçue en entier.
- Ici chaque trame attend un seul nom. Une trame qui en attend plusieurs garde une demande un peu
  plus lourde.
- Les fragments et l'en-tête propres à l'allocateur ne sont pas comptés.
- La même capacité borne la file des trames en attente de vérification. La façade ne la remplit
  pas : elle garde le seau par défaut (`admission.verif_budget`, sans clé TOML) et ne donne plus
  au moteur les trames d'un voisin dont il en diffère une (`Node::step`, section `#572`).

## S3 et S4 : compromission puis révocation, perte définitive d'un nœud (#486, D-151, D-054)

Conditions : graines 1 à 30, cinq nœuds, liens à 2,4 kbit/s, file 4 096 o, latence 50 ms, perte
indépendante 10 %, réconciliation par plages toutes les 30 s, 30 min simulées, rustc 1.101.0. Ces
mesures sont des sorties du simulateur, les mêmes sur toute machine. Rejeu :
`cargo run --release -p mx-sim --example mesures_s3_s4`.

S3 (`S3-compromission-revocation`) : `c` écrit avant et après l'horizon de sa révocation, écrite
à 200 s pour un horizon à 60 s. `b` est coupé de 70 à 300 s. Convergence jugée entre les quatre
nœuds honnêtes, sans les opérations retirées. `p99` est ici le maximum.

Les chiffres et le défaut décrits ici datent d'avant `#521` : voir « Redonner une écriture retirée
(#521, R2) ».

| médiane / p99 | S3 | sans l'écriture honnête posée sur une écriture retirée |
|---|---:|---:|
| graines convergées | **13/30** | 30/30 |
| `t_converge` (s) | inf / inf | 1 / 61 |
| octets émis | 80 677 / 86 265 | 76 759 / 86 142 |
| écritures honnêtes absentes d'un nœud honnête, total des 30 graines | **17 sur 330** | 0 sur 300 |
| dernier retrait après la révocation (s) | 1,3 / 71 | 1,3 / 161 |

- Aucune graine ne publie, en fin de simulation, une écriture de `c` d'après l'horizon sur un nœud
  honnête.
- **Une écriture honnête peut être perdue.** À 130 s, `a` écrit par-dessus ce qu'il a reçu. Si
  c'est une écriture retirée ensuite, `b`, qui ne la détenait pas, n'obtient jamais celle de `a` :
  le parent n'est plus redonné ni admis (D-028, D-138). `b` publie la dernière valeur d'avant
  l'horizon, sans accord jusqu'à la fin. Il apprend seulement qu'une trame attend des références.
  Défaut connu : L-32 (`docs/LIMITES.md`), suivi par `#521`.
- **Depuis `#488`** (le tableau ci-dessus date d'avant) : les réveils du moteur ne tombent plus aux
  mêmes instants, ce qui change ce que `a` a reçu à 130 s. 11 graines sur 30 convergent. Sur les
  graines 1 à 300 : 103 contre 109 avant `#488` ; 65 réussissent avant seulement, 59 après
  seulement (test des signes, p = 0,65 : écart compatible avec le hasard). Des deux côtés, les
  600 exécutions échouent si et seulement si `a` a écrit sur une écriture retirée. Les autres
  lignes du tableau n'ont pas été remesurées.
- Avec en plus une observation de `c` d'avant l'horizon (troisième sortie de la commande), les 30
  graines finissent d'accord depuis que le journal enlève l'`obs` retirée (D-235, `#592` ; 24 sans
  accord avant). À 22 graines un nœud honnête l'a encore et tous la publient ; aux graines 6, 8, 10,
  13, 17, 21, 25 et 30 plus aucun ne l'a et aucun n'en publie. `t_converge` 34 / 95 s, octets émis
  78 378 / 83 740 (médiane / p99).
- Un nœud honnête publie les écritures d'après l'horizon tant que la révocation ne lui est pas
  parvenue.

S4 (`S4-perte-noeud-garde`) : `t` écrit, est coupé à 150 s, écrit encore, puis disparaît à 200 s.
Gardiens `g1`, `g2`, `g3`. Les survivants sont déjà d'accord à la première sonde après la perte
(`t_converge` 0 s aux 30 graines, avec et sans garde) : cette grandeur ne dit rien ici.

| total des 30 graines, 26 écritures chacune | `k = 2` | sans garde |
|---|---:|---:|
| sécurisées à la perte | 600 | 0 |
| sécurisées puis perdues | **0** | 0 |
| non sécurisées et perdues | 150 | 150 |
| non sécurisées mais détenues par un survivant | 30 | 630 |
| octets émis, médiane / p99 par graine | 86 121 / 93 688 | 78 623 / 83 972 |

- **Ce que l'hôte apprend d'une perte avant l'état « sécurisée »** : seulement, sur le nœud qui
  écrit et tant qu'il vit, que `Action::Secured` n'est pas venu et que `is_secured` répond faux. Les
  survivants n'apprennent rien d'une écriture qu'ils n'ont jamais reçue. L'absence de `Secured` ne
  prouve pas la perte : l'écriture faite à 149 s est détenue par les survivants aux 30 graines.
- La garde n'a sauvé ici aucune écriture que la réconciliation n'aurait pas répliquée ; elle donne
  le signal `Secured`.

Limites : perte indépendante et non en rafales ; une seule topologie et une seule chronologie par
scénario ; les nœuds gardent leur état en mémoire, aucun redémarrage ; la disparition coupe les
liens et jette les trames en vol, et les voisins en sont avertis (`LinkDown`), ce que mx ne sait pas
détecter seul (L-20) ; l'équivoque n'est pas jouée.

## Chaîne moteur complète contre `main` (#454, #455, #456, #503, 2026-12-27)

Renode v1.17.1, `thumbv7em-none-eabihf`, `rustc 1.101.0`, hors Docker, graine 1. **Chiffres
d'émulateur, pas de carte.** Avant : `main` à `7a05d0c` ; après : `1bf405d`, la chaîne avec ce
`main`.

| classe 0 (o) | `7a05d0c` | `1bf405d` | écart |
|---|---:|---:|---:|
| Flash avec la vraie signature (`mesure-taille-classe0.sh`, D-207) | 449 320 | 413 984 | −35 336 |
| marge sous le plafond de 450 000 o | 680 | 36 016 | +35 336 |
| Flash `12×20`, corpus compris, `CountingSigner` | 461 496 | 425 936 | −35 560 |
| pic de pile, passe `12×20` | 20 068 | 20 532 | +464 |
| pic de pile, maximum des 160 cas `profondeur` | non mesuré | 19 716 | |
| pic de tas, passe `12×20` | 207 868 | 208 508 | +640 |
| admission (M instr.) | 642,2 | 647,9 | +5,6 |
| pire `Tick` (M instr.) | 2,61 | 2,67 | +0,05 |

Les deux plafonds de D-194 sont tenus. Les deux premières lignes viennent de deux dossiers de
construction : la taille varie de quelques centaines d'octets d'un dossier à l'autre (#455). Le banc
`profondeur` n'existe pas dans `main` ; avant #455, son maximum était de 29 664 o.

**Traces** : `empreinte_traces`, un scénario à la fois (16 scénarios de `crates/mx-sim/scenarios/`
et `revue-externe/`), rend la même empreinte SHA-256 aux deux commits pour chacun.

```sh
for sha in 7a05d0c 1bf405d; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 \
    bash scripts/mesures-mcu.sh target/mesures/chaine454/$sha
done
MX_SHA=1bf405d MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 \
  bash scripts/mesures-mcu.sh target/mesures/chaine454/1bf405d-prof
# Dans un arbre extrait à chacun des deux commits :
sh scripts/mesure-taille-classe0.sh
for f in crates/mx-sim/scenarios/*.toml crates/mx-sim/scenarios/revue-externe/*.toml; do
  cargo run -q --release -p mx-sim --example empreinte_traces -- "$f" | sha256sum
done
```

## Trois coûts retirés du chemin chaud (#457, 2026-12-27)

Avant : `1bf405d` ; après : `e2b636e` pour la Flash, la passe `12×20` et les traces, `a9fe42f` pour
les temps d'insertion et la pile trame par trame. Entre les deux, `mx-engine` ne change que la
borne de la boucle qui découpe la trame émise.

**Insertion au bout d'une chaîne.** Une chaîne `state` d'un seul auteur sur une entité ; médiane
des 101 `handle` qui suivent la longueur donnée, signature vérifiée comprise. PC 64 bits,
`--release`, `EngineConfig::default`, 8 cœurs ; trois exécutions, avant et après en alternance :
médiane des trois [min – max]. Lectures du magasin : celles de la dernière insertion, identiques
d'une exécution à l'autre.

| opérations tenues | avant (µs) | après (µs) | `get` avant → après | `entity_ops` avant → après |
|---:|---:|---:|---:|---:|
| 10 | 61,4 [61,4 – 64,6] | 53,9 [51,1 – 54,0] | 116 → 4 | 1 → 0 |
| 100 | 70,8 [70,3 – 71,1] | 48,2 [48,2 – 48,6] | 206 → 4 | 1 → 0 |
| 1 000 | 237 [235 – 252] | 49,0 [48,9 – 49,0] | 1 106 → 4 | 1 → 0 |
| 2 000 | 393 [350 – 414] | 48,6 [48,6 – 48,9] | 2 106 → 4 | 1 → 0 |

La colonne de gauche compte les opérations tenues avant les 101 insertions mesurées ; les lectures
sont celles de la 101e. Une racine, ou une opération dont un parent n'est plus une
tête, parcourt toujours tout le journal de l'entité.

```sh
cargo test --release -p mx-engine --test engine measure_the_insertion -- --ignored --nocapture
```

Pour « avant » : mêmes tests sur `git checkout 1bf405d -- crates/mx-engine/src`.

Les deux autres coûts (curseur de recalcul vide, trame redécodée à l'envoi) ne sont pas
chronométrés : les tests de `mx-engine` montrent que le travail n'a plus lieu.

**Classe 0** (`thumbv7em-none-eabihf`, `rustc 1.101.0`, Renode hors Docker, graine 1). **Chiffres
d'émulateur, pas de carte.** Flash : `scripts/mesure-taille-classe0.sh`, signature liée, corpus
déduit, avant et après dans le même dossier.

| | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000) | 414 100 | 414 784 | +684 |
| pic de pile, `12×20` (o, plafond 24 Ko) | 20 532 | 20 700 | +168 |
| pic de pile trame par trame, `8×1` (o) | 19 716 | 19 900 | +184 |
| pic de tas, `12×20` (o) | 208 508 | 208 508 | 0 |
| admission du corpus (M instr.) | 648,1 | 626,0 | −22,1 |

```sh
for sha in 1bf405d e2b636e; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 sh scripts/mesures-mcu.sh target/mesures/pr457/$sha
done
for sha in 1bf405d a9fe42f; do
  MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 \
    sh scripts/mesures-mcu.sh target/mesures/pr457/$sha-prof
done
```

La Flash d'un même commit change avec le dossier de construction : `1bf405d` donne ici 414 100 o
contre 413 984 o dans la section précédente. Seuls des chiffres pris dans le même dossier se
comparent.

**Traces** : `empreinte_traces`, un SHA-256 par scénario, sur les 16 scénarios de
`crates/mx-sim/scenarios/` (`revue-externe/` compris) : identiques à `1bf405d` et à `e2b636e`.

```sh
for f in crates/mx-sim/scenarios/*.toml crates/mx-sim/scenarios/revue-externe/*.toml; do
  echo "$(cargo run -q --release -p mx-sim --example empreinte_traces -- $f | sha256sum) $f"
done
```

## Seau de vérifications (#487, 2026-12-27)

Avant : `1e6d146` ; après : `6158b32`, dans le même dossier de construction. Renode 1.17 hors
Docker,
`thumbv7em-none-eabihf`, `rustc 1.101.0`, graine 1. **Chiffres d'émulateur, pas de carte.** Le
harnais de mesure avance désormais son horloge d'une seconde à chaque `Tick` de vidage, sans quoi
le seau ne se remplirait pas : les nombres d'instructions comparent deux déroulés différents.

| classe 0 | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000, `mesure-taille-classe0.sh`) | 415 100 | 418 176 | +3 076 |
| pic de pile, `12×20` (o, plafond 24 Ko) | 20 700 | 21 028 | +328 |
| pic de pile trame par trame, `8×1` (o) | 19 900 | 20 188 | +288 |
| pic de tas, `12×20` (o) | 208 508 | 208 444 | −64 |
| admission du corpus (M instr.) | 625,9 | 634,1 | +8,2 |
| pire `Tick` (M instr.) | 2,67 | 2,80 | +0,14 |

```sh
# Dans un arbre extrait à chacun des deux commits, au même chemin :
sh scripts/mesure-taille-classe0.sh
MX_RENODE_BIN=renode MX_CASES=12x20 bash scripts/mesures-mcu.sh <sortie>/passe
MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 bash scripts/mesures-mcu.sh <sortie>/prof
```

**Traces** : `empreinte_traces` sur les 16 scénarios de `crates/mx-sim/scenarios/`
(`revue-externe/` compris) : identiques avant et après. Aucun n'épuise le seau par défaut au point
de changer ses traces (déduit de l'égalité, non instrumenté).

**Débits non mesurés** : 1 000 vérifications par seconde (classe 1) et 500 (classe 3) sont des
hypothèses, **à mesurer**. Les 33 de la classe 0 sont une hypothèse à recalibrer sur carte (#283).

## File d'attente par voisin dans la façade (#572, 2026-12-27)

Conditions : profil `release`, hôte 64 bits, deux nœuds en mémoire, seau par défaut (256
d'avance, 10 000 vérifications par seconde), temps simulé sauf la durée d'un `step`. Essais non
versionnés, sauf la mémoire et les rafales. Ces chiffres dépendent de la machine pour les seules
durées.

**Mémoire d'une file pleine** (1 000 trames d'un voisin, 1 024 places) :

| trames | mesuré | calcul (1 000 × longueur + 1 024 × 24 o) |
|---|---:|---:|
| 200 o | 224 576 o | 224 576 o |
| 1 200 o | 1 224 576 o | 1 224 576 o |

Soit 12,2 Mo pour 10 voisins pleins à 1 200 o. L'en-tête de l'allocateur n'est pas compté. Rejeu :
`cargo run --release --locked --manifest-path tools/mesure-alloc/Cargo.toml -- files` (la file
seule, reproduite ; pas un nœud).

**Débit**, un voisin à 20 000 trames par seconde pendant 500 ms, file du transport de 1 000, aucune
perte au transport. Trames publiées en 500 ms, avance de 256 comprise :

| voisins déclarés | à l'échéance | pas de 1 ms | pas de 10 ms |
|---:|---:|---:|---:|
| 1 | 5 246 | 5 246 | 5 156 |
| 10 (un seul parle) | 5 015 | 5 015 | 1 250 |

À 10 ms et 10 voisins, la borne est la part d'avance du voisin (25 trames par pas), non la façade.
Lecture : au plus 1 024 trames par `step`, soit 102 400 par seconde à 10 ms. Traitement : au plus
128 trames à tour de rôle et 128 de plus pour les files pleines, soit 256 par `step`.

**Durée du `step` le plus long** : rafale de 5 000 trames, 7 à 9 ms (`main` : 3,8 ms, 64 trames) ;
rafale en trames composites, 13 ms (`main` : 12,5 ms).

**Voisin discret pendant que d'autres inondent**, sous sa part et dans son tour, aucune trame
perdue dans les cas ci-dessous (`famine.rs` et `inondation.rs`), pire retard :

| hôte | cas | pire retard |
|---|---|---:|
| à l'échéance | 2 à 70 voisins, trames simples ou composites de 8 ; le pire : 70 voisins, discret émettant par 8 | 31 ms |
| pas de 1 ms | 1 ou 9 inondeurs, 5 000 à 20 000 trames par seconde | moins de 1 ms |
| pas de 1 ms | 69 inondeurs tirés au hasard, 20 000 par seconde, discret à 120 par seconde par 8 | 43 ms |
| pas de 10 ms | 1 ou 9 inondeurs, 5 000 à 20 000 ; 69 inondeurs à 100 000, discret à 120 par seconde | 10 ms |
| pas de 10 ms | 69 inondeurs tirés au hasard, 9 000 par seconde, discret à 120 par seconde par 8 | 219 ms au départ, 75 ms en seconde moitié |
| pas de 50 ms | 1 ou 9 inondeurs, 5 000 à 20 000 trames par seconde | 49 ms |
| pas de 50 ms | 69 inondeurs tirés au hasard, 9 000 par seconde, discret à 30 par seconde | 65 ms |

Par 8 parmi 70 voisins, le discret épuise sa part d'avance (3 trames) et attend la reprise commune.

**Pas fixe long**, essais non versionnés. Le discret au-delà du tour (`128 / (n × P)` par
seconde) : 70 voisins à 50 ms, 40 par seconde, 349 ms et le retard grandit ; 25 voisins à 50 ms,
120 par seconde, 257 ms et le retard grandit quand les inondeurs se suivent, 240 ms au départ sans
grandir quand ils sont tirés au hasard. Au-delà de la part d'avance (`256 / d` par pas) : 25
déclarés dont un seul parle, à 50 ms, le retard grandit dès 210 trames par seconde (essai de la
relecture).

## Zenoh en UDP, TCP et QUIC : octets ajoutés par trame (#477)

### Verdict

Par trame de 200 o, en-têtes IPv4 et de transport compris : **38 o en UDP, 64 o en TCP, 72 à 81 o en
QUIC**, sans les accusés envoyés seuls. Le budget du lien réserve 43, 69 et 86 o (clé `mx/1`),
au-dessus de chaque mesure sans perte, et hors accusés joints pour QUIC, qui sous pertes dépasse
cette réserve (voir « Perte »). TCP et QUIC réémettent et livrent dans l'ordre : une perte retient
les trames qui suivent.

### Ligne de base

UDP, seul protocole avant `#477`. L'essai jetable de la tranche 2 (ci-dessus) donnait déjà 10 o
ajoutés par Zenoh avec la clé déclarée.

### Conditions

Zenoh 1.10.2 par `mx-transport-zenoh`, deux sessions sur la boucle locale IPv4 à travers un relais,
clé `mx/1`, trames de 200 o, 100 messages espacés d'au moins 30 ms (méthode de D-048). 12
exécutions, sans graine : les tailles d'UDP et de TCP sont les mêmes à chacune, celles de QUIC
varient de quelques octets. Commit `c8d4218`, profil de test, `rustc` 1.101.0, Linux 7.0, Intel
Xeon E3-1505M v6 (8 fils). Le p99 d'une exécution est le 99e des 100 messages triés ; pour QUIC, le
tableau donne les valeurs extrêmes relevées sur les 12.

- **UDP et QUIC** : charge du datagramme comptée par le relais, moins 200 o, plus 28 o d'IPv4 et
  d'UDP calculés.
- **TCP** : le relais voit un flux, pas des segments. Total des octets passés par trame, moins
  200 o, plus 52 o **calculés** (IPv4 20, TCP avec horodatages 32).

### Octets ajoutés par trame

| Protocole | Minimum | Médiane | p99 | Maximum | Réserve du budget | Mesuré | Calculé |
|---|---:|---:|---:|---:|---:|---|---|
| UDP | 38 | 38 | 38 | 38 | 43 | Zenoh 10 | IP et UDP 28 |
| TCP | 64 | 64 | 64 | 64 | 69 | Zenoh 10, longueur du lot 2 | IP et TCP 52 |
| QUIC | 72 à 78 | 78 à 79 | 81 | 81 | 86 | Zenoh et QUIC 44 à 53 | IP et UDP 28 |

En QUIC, le minimum a été de 72 o dans 9 exécutions et de 78 o dans 3.

En IPv6, les en-têtes IP coûtent 20 o de plus (calculé) ; non mesuré.

### Hors des trames

- **Accusés QUIC** : le destinataire a renvoyé 100 à 102 datagrammes pour 100 trames, de 59 à 69 o
  (médiane 60 ou 61), IP et UDP compris. Une trame de 200 o coûte donc environ 140 o en plus sur le
  lien. 12 autres exécutions, faites en relecture sur `9515d05`, en ont donné de 100 à 106 ; leur
  taille et le coût par trame ne changent pas.
- **Accusés TCP** : non mesurés ; un segment d'accusé seul fait 52 o (calculé).
- **Sondes de MTU de QUIC** : à l'ouverture, des datagrammes de 1 452 o de charge, plus que le MTU
  retenu sans réglage (1 260 o en IPv4). Sur un chemin plus étroit ils se perdent (déduit, non
  essayé).

### Perte

- **QUIC** (`tests/quic.rs`) : tant que le relais retient un datagramme de 900 o et ses réémissions,
  une trame de 100 o émise ensuite, pourtant passée par le relais, n'est pas remise. La perte levée,
  les deux arrivent, dans l'ordre. Un seul flux porte les trames : une seule priorité Zenoh.
- **TCP** : même effet par construction du protocole ; non essayé, un relais en espace utilisateur
  ne perd pas de segment.
- **Réserve de QUIC sous pertes au hasard** (essai jetable, non commité) : les deux bouts émettent,
  une trame en vol par sens, 1 000 tours par série ; après l'ouverture, le relais jette au hasard 10
  ou 30 % des datagrammes des deux sens. « Ajoutés » : plus gros datagramme du tour dans un sens,
  moins la trame, plus 28 o d'IPv4 et UDP. Même machine que ci-dessus. La graine fixe le tirage, pas
  les instants : les chiffres varient d'un rejeu à l'autre, et le script de l'essai n'est pas dans
  le dépôt.

  | Trame | Perte | Graines | p99 | Maximum observé | Au-dessus des 86 o réservés |
  |---:|---:|---|---:|---:|---|
  | 200 o | 10 % | 1 à 3 | 83 | 85 | aucun sur 6 000 mesures |
  | 200 o | 30 % | 1 à 3 | 85 à 87 | **90** | 53 sur 6 000 mesures |
  | 1 174 o (budget) | 10 % | 1 à 5 | 83 | **87** | 1 sur 7 572 mesures (trames parties en un datagramme) |

  Au budget et à 10 %, les 10 000 trames de 5 séries ont toutes été livrées, mais une partie en deux
  datagrammes : de 3 à 946 mesures sur 2 000 selon la série. À 30 % avec une trame au budget (graine
  1), pas de résultat : la série n'a pas fini dans les 100 s données.
- **Déclaration perdue** (L-34) : en QUIC, perdre l'un des six premiers datagrammes chiffrés d'un
  sens ou de l'autre n'a rendu aucun sens sourd. Non essayé en TCP.

### Commandes de rejeu

```sh
cargo test --locked -p mx-transport-zenoh --test overhead -- --test-threads=1 --nocapture
cargo test --locked -p mx-transport-zenoh --test quic
```

## Réconciliation bornée par unité de temps (#488, 2026-12-28)

Avant : `6057b46` (`main`) ; après : `7d44726`. Même machine.

**Rattrapage d'un écart de 2 000 opérations** (`mx-sim`, **temps simulé**, médiane des graines en
secondes, formes `obs` / `state-10`) :

| profil (graines) | avant | après |
|---|---:|---:|
| S1, 1 kbit/s, 200 o (5) | 4 507 / 5 527 | 4 510 / 5 038 |
| S2, 9,6 kbit/s, pertes en rafales, 200 o (12) | 7 209 / 7 567 | 7 453 / 7 011 |
| IP 10 Mbit/s, 200 o (5) | 10 / 10 | 10 / 10 |
| IP 10 Mbit/s, 1 200 o (5) | 66 / 66 | 36 / 36 |

Critère (au plus 10 % plus lent sur S1 et S2, en médiane) : tenu, au pire +3,4 % (S2, `obs`).
Graine par graine, S2 (deux formes) va de −24 % à +22 %.

| classe 0 (émulateur, pas de carte) | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000, `mesure-taille-classe0.sh`) | 418 056 | 421 648 | +3 592 |
| pic de pile, `12×20` (o, plafond 24 Ko) | 21 028 | 21 428 | +400 |
| pic de pile trame par trame, `8×1`, 160 cas (o) | 20 188 | 20 308 | +120 |
| pic de tas, `12×20` (o) | 208 444 | 208 444 | 0 |

Les chiffres **simulés** de D-241 et de L-27 sur la file d'envoi d'un lien sans crédit et sur
l'attente d'une demande de parents viennent de sondes non publiées : aucune commande du dépôt ne
les rejoue.

**Corrections de relecture** (avant `251b7d5`, après `8db2d76`, mêmes commandes, arbres extraits à
des chemins de même longueur) : Flash du moteur 422 072 → 422 308 o (+236 ; la base diffère de
424 o de la ligne ci-dessus, mesurée à un autre chemin), pic de pile `12×20` 21 428 → 21 420 o,
trame par trame 20 308 o et pic de tas 208 444 o inchangés. Le rattrapage n'a pas été remesuré.

```sh
# Rattrapage : à la base, l'exemple est copié dans un arbre extrait du commit.
cargo run --release -p mx-sim --example mesures_ecart
# Flash : dans deux arbres extraits aux deux commits, à des chemins de même longueur.
sh scripts/mesure-taille-classe0.sh
# Pile, pour chacun des deux commits :
MX_SHA=$sha MX_RENODE_BIN=renode MX_CASES=12x20 bash scripts/mesures-mcu.sh <sortie>/passe
MX_SHA=$sha MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 bash scripts/mesures-mcu.sh <sortie>/prof
```

## Attente des accusés de garde : S2 avec garde `k = 2` (#490, D-204, 2026-12-28)

**Tout est simulé** (`mx-sim`, `S2-garde-k2-9k6-burst`). Code mesuré : `d5f0c1c`. À refaire après
#489, qui change les demandes de parents.

**Verdict.** Le défaut est **0** (choix de l'utilisateur, 2026-12-28) et le réglage
`custody_ack_delay` reste. Contre une attente nulle, sur 30 graines et jusqu'à l'horizon du
scénario, 1 s retire 25 % des signatures d'accusés et 19 % de leurs octets (30 graines sur 30), mais
le délai médian avant `Secured` monte : écart apparié médian de +2,2 s (les médianes du tableau
passent de 21,2 à 30,5 s), 22 graines sur 30, test des signes p = 0,016. D-204 attendait au plus
1 s. Les octets totaux (−1,8 %, p = 0,10) et le pire délai (p = 0,59) ne sont pas tranchés. 100 ms
ne regroupe rien ; 500 ms regroupe moins et retarde autant ou plus (écart apparié +4,1 s).

**Retour après coupure sous 15 % de pertes** (**simulé**, banc non publié : aucune commande du
dépôt ne le rejoue ; 20 graines de pertes, une durée de coupure, base `d5947f5`). Avec 1 s,
`Routine` reçues sur 1 680 : médiane 431 → 419,5, moins bonne sur 15 graines (p = 0,041). Avec le
défaut 0 : 431 → 429,5, écart apparié médian nul, 5 graines moins bonnes, 7 meilleures, 8 égales
(p = 0,77). Les 16 `Flash` arrivent dans les trois cas. Une baisse plus petite n'est pas exclue.

Chaque case : médiane / pire des graines. Délais : médiane et pire par opération, chez l'auteur,
de l'écriture au premier `Secured`. Un accusé émis porte une signature.

30 graines (1 à 30), jusqu'à l'horizon (30 min) :

| attente | octets émis | octets d'accusés | signatures d'accusés | délai médian (s) | pire délai (s) | réémissions |
|---:|---:|---:|---:|---:|---:|---:|
| 0 ms | 149 310 / 162 148 | 17 048 / 20 819 | 166 / 206 | 21,2 / 61,7 | 340 / 814 | 126 / 210 |
| 100 ms | 151 493 / 187 721 | 17 227 / 21 153 | 168 / 208 | 21,3 / 104,7 | 358 / 658 | 130 / 215 |
| 500 ms | 149 453 / 182 704 | 15 073 / 17 279 | 143 / 162 | 35,8 / 78,3 | 409 / 621 | 143 / 193 |
| 1 000 ms | 147 242 / 165 609 | 13 744 / 16 142 | 125 / 150 | 30,5 / 80,6 | 329 / 579 | 139 / 198 |

Les 62 écritures `state` finissent toutes `Secured`, à chaque graine et à chaque attente.

5 graines du scénario (1 à 5), jusqu'à l'horizon :

| attente | octets émis | octets d'accusés | signatures d'accusés | délai médian (s) | pire délai (s) | réémissions |
|---:|---:|---:|---:|---:|---:|---:|
| 0 ms | 149 371 / 154 290 | 16 930 / 19 122 | 165 / 188 | 20,0 / 33,5 | 319 / 658 | 127 / 137 |
| 100 ms | 147 987 / 187 721 | 16 718 / 17 609 | 162 / 171 | 19,6 / 47,7 | 366 / 399 | 116 / 146 |
| 500 ms | 143 223 / 148 517 | 15 177 / 17 279 | 143 / 162 | 40,1 / 43,5 | 447 / 621 | 134 / 146 |
| 1 000 ms | 146 027 / 148 567 | 15 064 / 15 350 | 139 / 142 | 42,4 / 72,9 | 303 / 562 | 136 / 163 |

Arrêtée 10 s après la convergence, la même simulation censure les délais (60 opérations sur 62
sécurisées en médiane à 1 000 ms contre 61 à 0 ms, non tranché) ; sur 30 graines, les signatures
d'accusés y baissent de 24 % et le délai médian apparié monte de 1,4 s (p = 0,043).

La mesure 38 (`mesures_custody`) avance désormais son horloge de 100 ms par tour, sans perte ni
délai de lien (30 graines, défaut 0) : 75,84 o d'accusés par opération sécurisée en groupes de 5,
72,75 o en rafale ; tout est sécurisé en 2,1 s et en 1,0 s en médiane. Elle compte les octets
d'accusés des métriques du moteur, qu'ils partent seuls ou dans une composite, sans l'en-tête de
trame : ces valeurs ne se comparent pas octet pour octet aux 67,84 o de la tranche 5, qui viennent
de trames entières et d'un harnais à horloge arrêtée.

```sh
cargo test --release -p mx-sim --test custody measure_degraded_link -- --ignored --nocapture
MX_SEEDS=30 cargo test --release -p mx-sim --test custody measure_degraded_link -- --ignored \
  --nocapture
sh scripts/mesures-custody.sh
```

### Flash et pile de classe 0 (#490, avant `d5947f5`, après `e70c15d`)

| classe 0 (émulateur, pas de carte) | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000, `mesure-taille-classe0.sh`) | 422 456 | 423 716 | +1 260 |
| pic de pile, `12×20` (o, plafond 24 576) | 21 420 | 21 556 | +136 |
| pic de pile trame par trame, `8×1`, 160 cas (o) | 20 308 | 20 372 | +64 |
| pic de tas, `12×20` (o) | 208 444 | 208 444 | 0 |

```sh
# Flash : dans deux arbres extraits aux deux commits, à des chemins de même longueur.
sh scripts/mesure-taille-classe0.sh
# Pile, dans chacun des deux arbres :
MX_RENODE_BIN=renode MX_CASES=12x20 bash scripts/mesures-mcu.sh <sortie>/passe
MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 bash scripts/mesures-mcu.sh <sortie>/prof
```

### Flash et pile de classe 0 de la chaîne (#488 et #490, avant `0ffe545`, après `63d6a63`)

Avant : `main` ; après : la chaîne avec `main` reprise, code de D-251 compris. Mêmes commandes.

| classe 0 (émulateur, pas de carte) | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000, `mesure-taille-classe0.sh`) | 418 440 | 423 692 | +5 252 |
| pic de pile, `12×20` (o, plafond 24 576) | 21 028 | 21 572 | +544 |
| pic de pile trame par trame, `8×1`, 160 cas (o) | 20 188 | 20 372 | +184 |
| pic de tas, `12×20` (o) | 208 444 | 208 444 | 0 |

## Fusion `state` après une coupure : parcours arrêté aux opérations tenues (#636, 2026-12-28)

Avant : `46b0373` ; après : `e6460bb`. N : historique commun ; m : écritures de chaque côté pendant
la coupure, en une chaîne par côté. Les écritures du pair sont intégrées après celles du nœud.

**Lectures de parents** demandées par la fusion seule (`mx-crdt`, journal en mémoire) pour
intégrer les écritures du pair. Comptes déterministes, hors lectures du reste du moteur.

| Type, N, m nœud, m pair | Lectures avant | après |
|---|---:|---:|
| registre, 1 000, 60, 60 | 61 770 | 1 000 |
| registre, 10 000, 60, 60 | 601 770 | 10 000 |
| registre, 10 000, 1 000, 1 000 | 10 499 500 | 10 000 |
| ensemble, 10 000, 60, 60 | 300 930 | 10 030 |
| dictionnaire, 10 000, 60, 60 | 601 770 | 10 000 |
| un seul côté : registre, 10 000, 0, 2 000 | 2 000 | 0 |
| un seul côté : ensemble, 10 000, 0, 2 000 | 3 000 | 1 000 |
| un seul côté : dictionnaire, 10 000, 0, 2 000 | 2 000 | 0 |

Quand les deux côtés ont écrit, la première écriture du pair redescend l'historique commun
(environ N lectures), avec ou sans la borne. Quand un seul côté écrit, le pair émet 2 001
écritures (ce que l'outil affiche) et le tableau en compte 2 000 : la première charge l'état, hors
mesure.

**Flash de classe 0** (`scripts/mesure-taille-classe0.sh`, D-207, Windows, `rustc 1.101.0`) :
418 040 o avant et après, écart nul.

La CI (Linux) donne 418 368 o sur `46b0373`, sur `main` `0ffe545` et sur `777253f` : écart nul
aussi.

**Temps** entre la remise de la première écriture mesurée du pair et la publication d'une alerte
`Flash` placée derrière elles, moteur complet, **journaux `redb` en mémoire (`/dev/shm`)** : le coût
des écritures disque est exclu. 2026-12-28, Dell (Linux, 8 cœurs), 5 passages, avant et après
alternés, `nice 19`, charge de la machine (1 min) de 4,4 à 5,9, et de 6,5 à 8,2 sur 5 et 15 min.
Machine partagée, pas au calme. Médiane (min à max), en ms. Pas de p99 sur 5 passages.

| Type, N, m nœud, m pair | avant | après |
|---|---:|---:|
| registre, 1 000, 60, 60 | 28,3 (25,1 à 30,5) | 10,5 (8,6 à 12,1) |
| registre, 10 000, 60, 60 | 289 (254 à 342) | 17,1 (14,9 à 28,3) |
| registre, 10 000, 1 000, 1 000 | 5 171 (4 320 à 5 348) | 177 (151 à 187) |
| ensemble, 10 000, 60, 60 | 166 (153 à 175) | 18,1 (16,7 à 18,3) |
| dictionnaire, 10 000, 60, 60 | 302 (297 à 344) | 17,0 (14,9 à 17,9) |

Deux côtés : les plages avant et après ne se recouvrent pas.

**Un seul côté qui écrit, machine au calme.** Même jour, même Dell, 21:30 à 21:32, 5 passages
alternés, `nice 19`, charge (1 min) de 0,85 à 0,96, binaires construits sur `178a9ca` avec la
vérification d'insertion, journaux en mémoire. Médiane (min à max), en ms.

| Type, N, m nœud, m pair | avant | après |
|---|---:|---:|
| registre, 10 000, 0, 2 000 | 280 (276 à 288) | 275 (274 à 277) |
| ensemble, 10 000, 0, 2 000 | 286 (282 à 299) | 278 (275 à 281) |
| dictionnaire, 10 000, 0, 2 000 | 289 (278 à 297) | 281 (278 à 283) |

Le rapport après sur avant, passage par passage, a une médiane de 0,97 à 0,98 et va de 0,94 à 1,02 :
ce cas n'est pas ralenti. Un passage précédent sous charge donnait des plages trop dispersées pour
le dire ; ses chiffres à un seul côté ne sont pas retenus.

Les binaires des temps à deux côtés ne vérifiaient pas que chaque écriture du pair était
insérée ; l'outil le vérifie désormais, et le passage sur PC ci-dessous, avec la vérification,
est allé au bout.

**Part du disque.** Un seul passage sur un PC Windows, journaux sur disque, après le changement
seulement : ordre de grandeur, pas une mesure. « Insertions seules » : les mêmes écritures dans un
journal identique, sans moteur.

| Type, N, m nœud, m pair | Remise à alerte, ms | Insertions seules, ms |
|---|---:|---:|
| registre, 10 000, 1 000, 1 000 | 2 686 | 2 416 |
| registre, 10 000, 60, 60 | 193 | 136 |
| un seul côté : registre, 10 000, 0, 2 000 | 5 595 | 5 144 |

Sur disque, les insertions font l'essentiel du temps : environ 2,4 ms par écriture ici. Les 57 à
99 ms que #636 donne après remède pour (10 000, 1 000) viennent d'un essai non publié : son
montage n'est pas connu et l'écart avec lui n'est pas expliqué.

**Pile et Flash sur Renode** (`scripts/mesures-mcu.sh`, `12x20`, graine 1, `CountingSigner`,
nRF52840 émulé, Dell) :

| classe 0 (o) | `46b0373` | `178a9ca` | écart |
|---|---:|---:|---:|
| pic de pile, plafond 24 576 | 21 028 | 21 028 | 0 |
| Flash, corpus compris | 430 072 | 429 960 | −112 |

Le banc `MX_FEATURES=profondeur` (pic trame par trame) n'a pas été rejoué.

```sh
# Lectures seules ; sans la variable, la même commande mesure aussi les temps, sur des journaux
# `redb` dans `MX_DIR`. « Avant » : l'outil n'existe pas sur la base ; garder cet arbre et y
# remettre le parcours d'origine, puis le rétablir.
#   git show 46b0373:crates/mx-crdt/src/causal.rs > crates/mx-crdt/src/causal.rs
#   git checkout crates/mx-crdt/src/causal.rs
MX_LECTURES_SEULES=1 cargo run --release --locked --manifest-path tools/mesure-alloc/Cargo.toml \
  --bin mesure_coupure
sh scripts/mesure-taille-classe0.sh
MX_SHA=<sha> MX_RENODE_BIN=renode MX_CASES=12x20 sh scripts/mesures-mcu.sh target/mesures/mcu636/<sha>
```

## Sortie vers TAK : attente du fil avant d'écrire (#638, 2026-12-28)

Un client qui publie attendait jusqu'à 250 ms sur la lecture avant de prendre un objet à écrire. Sur
une session ouverte sans rien à écrire, il attend désormais 20 ms. **Il consomme plus au repos.**

### Conditions

- Ligne de base `0ffe545`, méthode `7050000`. Linux 7.0, Intel Xeon E3-1505M v6 (8 fils), rustc
  1.101.0, profil `release`, `nice 19`. Portable de développement, charge non isolée : moyenne sur
  1 min de 0,2 à 3,9 selon le passage (détail dans la synthèse du script).
- Vrai client, serveur TLS sur la boucle locale. Le chronomètre va de `Adapter::publish` au
  déchiffrement par le serveur : ni le moteur avant `publish`, ni le réseau.
- Passages de 60 s, base et méthode en alternance : 3 et 3 pour `latence` (un événement isolé,
  20 à 270 ms après le précédent), 2 et 2 pour `charge` (200 événements par seconde sur
  64 entités) et `repos` (connecté, sans trafic). La graine des instants de `latence` est le numéro
  du passage ; `charge` et `repos` ne tirent rien au hasard.
- Processeur et réveils : ceux du seul fil `mx-cot-client` (`/proc`).
- Un contrôle préalable, base contre elle-même (5 et 5 passages isolés), donne moins de 2 ms
  d'écart sur la médiane et 0,5 ms sur le p99.

### Résultats

| série | version | n | médiane (ms) | p99 (ms) | max (ms) | processeur du fil (ms/s) | réveils/s |
|---|---|---:|---:|---:|---:|---:|---:|
| isolé | base | 659 | 121,11 | 256,51 | 257,77 | 0,61 à 1,02 | 7,5 |
| isolé | méthode | 1 135 | 12,54 | 22,98 | 24,17 | 2,60 à 4,25 | 53 |
| charge | base | 24 000 | 129,65 | 254,45 | 260,56 | 33,0 à 36,3 | 202 |
| charge | méthode | 24 000 | 12,48 | 23,13 | 25,10 | 37,7 | 228 |
| repos, publication | base | | | | | 0,21 à 0,24 | 3,9 |
| repos, publication | méthode | | | | | 1,41 à 2,32 | 47 |
| repos, sans publication | base | | | | | 0,13 à 0,19 | 3,9 |
| repos, sans publication | méthode | | | | | 0,13 à 0,20 | 3,9 |

Médiane divisée par environ 10. Au repos, un client qui publie passe d'environ 0,23 à 1,4 à 2,3 ms
de processeur par seconde (0,14 à 0,23 % d'un cœur) et de 4 à 47 réveils. En charge, le surcoût de
processeur est de l'ordre de la dispersion entre passages. Arrêt d'un client qui publie, au repos :
177 ms dans les 2 passages de la base, 6 et 10 ms avec la méthode ; l'arrêt tombe toujours au même
moment du cycle, ce n'est donc pas une valeur typique.

**Non mesuré** : Raspberry Pi et appareils sur batterie (à revoir), Windows, un vrai serveur TAK,
la mémoire, un noyau à moins de 1 000 Hz (l'attente de 20 ms y est arrondie au pas supérieur).

```sh
PASSES=3 PASSES_REPOS=2 bash scripts/mesures-638.sh 0ffe545 7050000 target/mesures/638
```

## Retrait de l'`obs` révoquée : Flash, pile et démarrage (#592, avant `b742a18`)

Après : le code de la chaîne de #592 (port, moteur, démarrage). Les deux arbres sont extraits à des
chemins de même longueur.

| classe 0 (émulateur, pas de carte) | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000, `mesure-taille-classe0.sh`) | 424 656 | 427 692 | +3 036 |
| pic de pile, `12×20` (o, plafond 24 576) | 21 572 | 21 668 | +96 |
| pic de pile trame par trame, `8×1`, 160 cas (o) | 20 372 | 20 420 | +48 |
| pic de tas, `12×20` (o) | 208 444 | 208 488 | +44 |

La passe jetable et les durées ci-dessous ont été mesurées avant les deux corrections de relecture
(`obs` non stockée, attente du recalcul) et n'ont pas été refaites.

Les chiffres de Flash, de pile et de tas ci-dessus précèdent aussi la ligne ajoutée ensuite à
`mark_recalculated` (une entité de la liste non stockée, regarnie, n'est plus décomptée deux fois).
Aucune passe MCU ni mesure ne l'a suivie.

**La passe `12×20` n'enlève aucune `obs`** : son corpus n'a que des `state`. Une passe jetable, non
versée, remplace ses entités par des `obs` sans parent (12 entités, une graine). Un arrêt forcé dans
`remove_obs` y confirme que la révocation passe par le retrait.

| passe jetable en `obs` | avant | après |
|---|---:|---:|
| pic de pile (o) | 21 572 | 21 668 |
| pic de tas (o) | 25 178 | 25 178 |
| instructions émulées, trame de révocation | 2 351 052 | 2 351 207 |
| instructions émulées, pire `Tick` du recalcul | 144 290 | 347 568 |
| instructions émulées, révocation entière | 2 577 580 | 2 863 416 |

Sur la carte, aucune des deux passes ne redémarre le nœud : le retrait au démarrage n'y est pas
mesuré.

**Durée du premier événement après une coupure**, sur l'hôte (profil `release`, journal `redb` sur
disque, `ext4`), test jetable non versé, médiane de 6 exécutions sur une seule machine chargée.
D'autres calculs tournaient en même temps sur 3 processeurs : ces durées sont un ordre de grandeur,
pas une référence.

| `obs` à enlever | premier événement | démarrage suivant, plus rien à enlever |
|---:|---:|---:|
| 100 | 0,54 s | moins de 0,2 ms |
| 1 000 | 5,5 s | moins de 0,2 ms |

Les 6 exécutions, triées : 480, 515, 515, 560, 561 et 569 ms pour 100 `obs` ; 5,29, 5,42, 5,45,
5,47, 5,53 et 5,53 s pour 1 000.

Chaque retrait fait ses deux validations `redb`, soit environ 5,5 ms ici. Ce travail n'est pas
borné, et un recalcul immédiat après une révocation reçue en marche fait les mêmes écritures
(déduit, non mesuré). Une carte SD n'a pas été essayée.

Ces durées précèdent les écritures groupées : un retrait n'écrit plus seul, voir « Écritures
groupées » (#544) en fin de document.

```sh
# Dans deux arbres extraits aux deux commits, à des chemins de même longueur.
sh scripts/mesure-taille-classe0.sh
MX_RENODE_BIN=renode MX_CASES=12x20 bash scripts/mesures-mcu.sh <sortie>/passe
MX_RENODE_BIN=renode MX_FEATURES=profondeur MX_CASES=8x1 bash scripts/mesures-mcu.sh <sortie>/prof
```

## Écritures groupées : retard des alertes, lots, octets (#544, 2026-12-29)

### Verdict

À 300 et 1 000 `obs` par seconde, avec la base (une validation par événement), les alertes reçues
attendent des secondes et certaines se perdent. Avec les écritures groupées, le trafic offert est
tenu, aucune alerte n'est perdue (réserve en « Conditions »), et le retard médian va de 1 à 14 ms.
Le pire relevé est de 2,1 s, au rattrapage d'une coupure à 1 000 `obs` par seconde.
Dans les quatre cas à 10 voisins sans coupure, le p99, sur 300 alertes de chaque sorte, est d'au
plus 21,5 ms.

### Conditions

- Tête mesurée : `dcb72661` ; base : `023b75d3`. Même banc (`tools/mesure-alloc`, façade publique).
  Le p99, la passe courte et la mémoire d'un pas, plus bas, sont sur `10d6f77`.
- PC (Xeon E3-1505M v6), Linux 7.0, journal `redb` sur SSD SATA, `ext4`, profil `release`, priorité
  basse (`nice 19`). **Machine partagée** : charge à une minute de 1,0 à 13,3 au départ des essais.
  **Carte SD et Raspberry Pi non mesurés.**
- Temps réel, transport en mémoire. 10 voisins déclarés, qui ont ouvert leur lien puis se taisent
  (aucun accusé). `obs` sur 200 objets et `state` sur 20, contenus de 100 o et 8 o.
- Chaque seconde, trois alertes `Flash` sous un nom neuf : une `obs` reçue, un `state` reçu, une
  `obs` écrite ici. Elles ajoutent elles-mêmes jusqu'à trois validations par seconde.
- Retard d'une alerte reçue : de son arrivée au transport à sa publication à l'hôte. D'une alerte
  écrite ici : de sa mise à disposition au premier envoi qui suit sa lecture. Après une coupure : à
  partir de la livraison en bloc, à la fin des 10 s.
- Pour une alerte écrite ici, le banc compte le premier envoi de n'importe quelle trame.
  `perdues=0`, ou « aucune alerte perdue », ne prouve donc pas son envoi.
- L'hôte appelle `step` à chaque arrivée, et au moins toutes les 10 ms.
- 35 s par essai, les 2 premières exclues ; 3 passes, base et tête alternées (trafic identique d'une
  passe à l'autre, pas de graine). 33 alertes de chaque sorte par essai : le p99 d'un essai serait
  son maximum. Cette série donne donc la médiane des p50, la médiane des maximums et le plus grand
  maximum ; le p99 est mesuré à part, sur des essais de 302 s.

### Retard des alertes (ms : p50 / maximum médian / plus grand maximum ; 33 alertes par essai)

| `obs`/s, `state`/s, voisins qui émettent, coupure | version | `obs` reçue | `state` reçue | `obs` écrite ici | perdues |
|---|---|---:|---:|---:|---:|
| 300, 1, 10 | base | 17 358 / 25 910 / 33 546 | 17 048 / 26 140 / 34 186 | 461 / 2 273 / 3 074 | 0 |
| | méthode | 1,3 / 2,3 / 50 | 10,3 / 111 / 160 | 1,1 / 2,2 / 2,5 | 0 |
| 300, 10, 10 | base | 12 158 / 22 632 / 24 279 | 11 775 / 22 939 / 24 916 | 342 / 1 178 / 2 855 | 0 |
| | méthode | 1,0 / 7,0 / 18 | 6,1 / 29 / 87 | 0,9 / 10 / 19 | 0 |
| 1 000, 1, 10 | base | 21 712 / 56 468 / 120 967 | 20 404 / 58 483 / 122 110 | 431 / 1 223 / 3 575 | 111 |
| | méthode | 1,0 / 2,5 / 54 | 10,7 / 64 / 77 | 1,0 / 3,6 / 8,5 | 0 |
| 1 000, 10, 10 | base | 20 001 / 47 322 / 63 426 | 28 475 / 49 012 / 65 134 | 528 / 1 558 / 3 287 | 117 |
| | méthode | 1,1 / 7,5 / 8,3 | 7,4 / 16 / 68 | 0,9 / 9,5 / 63 | 0 |
| 300, 100, 1 seul | base | 2 514 / 3 596 / 3 688 | 2 507 / 3 775 / 4 401 | 62 / 192 / 243 | 71 |
| | méthode | 11 / 174 / 285 | 12 / 300 / 450 | 12 / 190 / 254 | 0 |
| 1 000, 100, 1 seul | base | voir note | 975 / 2 618 / 2 988 | 73 / 340 / 543 | 173 |
| | méthode | 8,5 / 536 / 617 | 13 / 341 / 458 | 11 / 276 / 281 | 0 |
| 300, 1, 10, coupure 10 s | base | 14 418 / 22 440 / 35 215 | 13 205 / 22 663 / 35 463 | 229 / 807 / 2 765 | 0 |
| | méthode | 1,1 / 321 / 743 | 11 / 330 / 775 | 1,2 / 37 / 50 | 0 |
| 1 000, 1, 10, coupure 10 s | base | 21 678 / 48 691 / 75 881 | 22 931 / 49 922 / 77 883 | 587 / 1 081 / 2 069 | 105 |
| | méthode | 1,4 / 1 932 / 1 981 | 14 / 2 033 / 2 081 | 1,5 / 49 / 54 | 0 |

« perdues » : total des trois sortes sur les 3 passes (297 alertes attendues). Note : à 1 000 `obs`
et 100 `state` par seconde d'un seul voisin, la base a, dans une passe au moins, perdu toutes les
alertes `obs` reçues. La coupure livre d'un coup les trames de 10 s, sans le rythme de la
réconciliation.

### p99 des alertes (méthode ; ms : p50 / p99 / maximum ; 300 alertes de chaque sorte)

Tête mesurée : `10d6f77`. 302 s par essai, les 2 premières exclues, 10 voisins, sans coupure, **un
passage** par cas. Charge : à une minute, au départ.

| `obs`/s, `state`/s | charge | `obs` reçue | `state` reçue | `obs` écrite ici | perdues | validation |
|---|---:|---:|---:|---:|---:|---:|
| 300, 1 | 0,48 | 1,5 / 5,2 / 14,2 | 13,0 / 18,7 / 41,6 | 1,6 / 6,3 / 14,3 | 0 | 11,3 / 19,3 / 49,5 |
| 300, 10 | 0,36 | 1,6 / 8,9 / 10,7 | 7,6 / 16,0 / 33,6 | 1,6 / 10,3 / 73,0 | 0 | 5,6 / 11,6 / 75,5 |
| 1 000, 1 | 0,67 | 1,4 / 12,0 / 19,4 | 14,0 / 21,5 / 33,1 | 1,5 / 12,7 / 35,7 | 0 | 11,9 / 21,7 / 80,2 |
| 1 000, 10 | 1,73 | 1,6 / 13,4 / 27,9 | 7,9 / 21,5 / 58,3 | 1,5 / 11,9 / 23,5 | 0 | 6,0 / 13,0 / 69,6 |

« validation » : durée d'une validation, mêmes trois valeurs. Sur 300 valeurs, le p99 est la 4e plus
grande : c'est une estimation. Le plus grand maximum d'une alerte est de 73 ms (`obs` écrite ici,
300 `obs` et 10 `state` par seconde). La base n'est pas refaite ici : elle ne tient pas ce trafic.

### Lots et octets (méthode ; base : une ligne et 40 Ko par validation)

| `obs`/s, `state`/s, voisins, coupure | validations/s | lignes par lot p50 / max | Ko par validation | Mo/s écrits | durée d'une validation p50 / p99 / max (ms) | pas le plus long (ms) |
|---|---:|---:|---:|---:|---:|---:|
| 300, 1, 10 | 4,0 | 99 / 103 | 63 | 0,26 | 8,0 / 105 / 159 | 160 |
| 300, 10, 10 | 13 | 31 / 36 | 49 | 0,65 | 5,0 / 56 / 112 | 114 |
| 1 000, 1, 10 | 4,0 | 201 / 201 | 84 | 0,34 | 9,7 / 62 / 106 | 106 |
| 1 000, 10, 10 | 13 | 100 / 111 | 64 | 0,84 | 6,1 / 13 / 93 | 93 |
| 300, 100, 1 | 83 | 4 / 26 | 44 | 3,8 | 5,5 / 51 / 229 | 237 |
| 1 000, 100, 1 | 92 | 11 / 26 | 48 | 4,6 | 5,5 / 35 / 181 | 189 |
| 300, 1, 10, coupure | 3,3 | 100 / 204 | 67 | 0,23 | 9,4 / 29 / 126 | 126 |
| 1 000, 1, 10, coupure | 3,5 | 201 / 212 | 85 | 0,31 | 9,6 / 96 / 212 | 213 |

- Le lot suit les objets changés, pas les `obs` reçues : à 1 000 `obs` par seconde, 201 lignes au
  plus hors coupure.
- Une validation d'une ligne écrit 40 960 o (`write_bytes` de `/proc/self/io` : pages salies,
  journal `ext4` non compté). C'est la mesure qui remplace les « environ 41 Ko » d'essai de
  D-259 : une alerte par minute et rien d'autre ferait environ 59 Mo par jour (calculé).
- 1 000 `obs` et 1 `state` par seconde, alertes du banc comprises : 0,34 Mo/s, soit environ 29 Go
  par jour (calculé).
- La base écrit 7 à 8 Mo/s sans tenir le trafic.

### Retrait au démarrage après une révocation

Journal dont les `obs` d'une clé révoquée n'ont pas encore été enlevées ; médiane de 6, charge
d'environ 6, sur la tête et la base ci-dessus.

| `obs` à enlever | base : premier pas, validation comprise | méthode : premier pas | méthode : validation à l'arrêt |
|---:|---:|---:|---:|
| 100 | 4,8 ms | 0,2 ms | 4,8 ms |
| 1 000 | 6,7 ms | 1,8 ms | 6,5 ms |

Les 5,5 s de la section « Retrait de l'`obs` révoquée » précèdent les écritures groupées.

### Passe courte après fusion

`matrix` a changé depuis la série (écritures jetées nommées à l'hôte, fusionné en `401e581`). Un cas
est refait : 1 000 `obs` et 10 `state` par seconde, 10 voisins, sans coupure, binaire de `10d6f77`
(même code livré que `401e581`) et binaire gardé de `dcb72661`, alternés. p50 / maximum
(33 alertes), en ms. Le cas est passé deux fois : sous charge, puis rejoué au calme.

Sous charge (`10d6f77` contre `dcb72661`) :

| binaire, passage | charge au départ | `obs` reçue | `state` reçue | `obs` écrite ici | pire validation | pas le plus long |
|---|---:|---:|---:|---:|---:|---:|
| `10d6f77`, 1 | 6,5 | 1,1 / 16 | 6,4 / 182 | 1,2 / 263 | 213 | 227 |
| `dcb72661`, 1 | 4,3 | 1,1 / 123 | 7,2 / 158 | 1,5 / 120 | 143 | 148 |
| `10d6f77`, 2 | 4,0 | 1,4 / 77 | 7,3 / 101 | 1,2 / 19 | 93 | 94 |
| `dcb72661`, 2 | 8,2 | 1,3 / 396 | 7,7 / 515 | 1,2 / 30 | 336 | 350 |

Aucune alerte perdue (réserve en « Conditions »), 421 à 425 validations et 27,6 à 27,8 Mo écrits.

Au calme (mêmes binaires, `10d6f77` contre `dcb72661`) :

| binaire, passage | charge au départ | `obs` reçue | `state` reçue | `obs` écrite ici | pire validation | pas le plus long |
|---|---:|---:|---:|---:|---:|---:|
| `10d6f77`, 1 | 0,37 | 1,3 / 10,6 | 7,7 / 13,2 | 1,5 / 11,3 | 70 | 71 |
| `dcb72661`, 1 | 0,32 | 1,4 / 7,8 | 7,9 / 17,0 | 1,5 / 11,0 | 15 | 16 |
| `10d6f77`, 2 | 0,65 | 1,6 / 8,0 | 7,5 / 19,2 | 2,1 / 9,2 | 49 | 50 |
| `dcb72661`, 2 | 0,75 | 1,4 / 8,3 | 8,7 / 16,6 | 1,6 / 9,8 | 61 | 62 |

Aucune alerte perdue (réserve en « Conditions »), 427 à 428 validations et 27,8 à 27,9 Mo écrits.

Dans la série, ce cas donnait des p50 de 0,8 à 1,1 / 4,9 à 7,5 / 0,8 à 1,1 et des maximums de
6 à 8 / 7,5 à 68 / 4,6 à 63. Sous charge, les maximums montent pour **les deux binaires ensemble**
(les quatre passages sur les alertes reçues, un passage de chaque sur l'alerte écrite ici), jusqu'à
396 ms (`obs` reçue) et 515 ms (`state` reçu). Au calme, le plus grand maximum **des alertes** est
de 19,2 ms ; une validation y monte à 70 ms. La charge de la machine est la cause très probable,
non prouvée ; ce n'est pas la fusion.

Sous charge, à passage égal, les p50 des deux binaires diffèrent d'au plus 0,8 ms, sous le plus
grand écart entre deux passages d'un même binaire (0,9 ms). Au calme, un écart le dépasse : `state`
reçu, second passage, 7,5 ms pour `10d6f77` contre 8,7 ms pour `dcb72661` (1,2 ms, contre 0,8 ms au
plus entre deux passages d'un même binaire), en faveur de `10d6f77`.

Au calme, les p50 des deux binaires vont de 1,3 à 1,6 ms (`obs` reçue), de 7,5 à 8,7 ms (`state`
reçu) et de 1,5 à 2,1 ms (`obs` écrite ici), contre 0,8 à 1,1 / 4,9 à 7,5 / 0,8 à 1,1 ms dans la
série ; la cause n'est pas cherchée. La série n'est pas refaite.

### Mémoire d'un pas

Pic du tas pendant un `step` de la façade, au-dessus de l'état d'avant : sur l'hôte, `MemStore`,
10 voisins, **deux passages**, base `023b75d3` puis tête `10d6f77`, en octets. « calme » : 10 `obs`
reçues et 2 écrites ; « plein » : 256 reçues en file (un pas en traite 128) et 64 à écrire.
« + state » : un `state` écrit en premier, qui retient aussi les publications et les écritures.
Le tableau donne le premier passage ; au second, chaque valeur en diffère de moins de 0,3 %.

| cas | Routine | Flash | Routine + state | Flash + state |
|---|---:|---:|---:|---:|
| calme, 100 o | 33 346 -> 40 245 | 30 615 -> 60 947 | 36 893 -> 49 725 | 39 068 -> 76 411 |
| plein, 100 o | 351 027 -> 595 428 | 250 525 -> 772 081 | 354 279 -> 623 914 | 260 094 -> 864 217 |
| plein, 1 000 o | 987 993 -> 1 420 991 | 447 548 -> 2 686 399 | 981 169 -> 1 545 361 | 453 841 -> 2 867 201 |

Le pic compte aussi ce que `MemStore` garde, des deux côtés. Le plus grand passe de 988 Ko (base,
`Routine`) à 2,87 Mo ; dans son propre cas (plein, 1 000 o, `Flash` + `state`), de 453 à 454 Ko
selon le passage à 2,87 Mo. L'arrêt (`shutdown`) n'a pas de
plafond et n'est pas mesuré.

```sh
cargo build --release --manifest-path tools/mesure-alloc/Cargo.toml
# MX_DIR : dossier sur le support à mesurer (un `/tmp` en mémoire fausserait tout).
MX_DIR=<dossier> tools/mesure-alloc/target/release/mesure-alloc retard <obs/s> <state/s> <voisins> 35 [coupure]
# p99 : 302 s, soit 300 alertes de chaque sorte.
MX_DIR=<dossier> tools/mesure-alloc/target/release/mesure-alloc retard <obs/s> <state/s> 10 302
MX_DIR=<dossier> tools/mesure-alloc/target/release/mesure-alloc retrait
MX_DIR=<dossier> tools/mesure-alloc/target/release/mesure-alloc gardes
```

## Attente de renvoi d'une requête de réconciliation (#629, 2026-12-30)

L'attente avant renvoi doublait jusqu'à 120 s, sur tous les liens, et ne descendait pas sous 2 s.
Elle est désormais plafonnée à 4 fois le délai tiré de l'aller-retour mesuré, et peut descendre à
500 ms (2 s en classe 0) : D-266.

### Montage

`mx-sim`, simulation déterministe, graines 1 à 30. « Avant » : `02fe1407`. « Après » : réglages par
défaut (500 ms, facteur 4). Temps de convergence compté depuis le rétablissement du dernier lien, en
secondes, médiane / p99 (le maximum à 30 graines). Octets : médiane des octets émis jusqu'au premier
accord. La médiane est le rang n/2 des valeurs triées, donc la plus haute des deux centrales à 30
graines (`crates/mx-sim/examples/util/quantiles.rs`) ; leur moyenne donnerait par exemple 112 s au
lieu de 115 pour IP `obs` à 10 %.

- `S1`, `S2`, `canal` (`S2-garde-k2-9k6-burst-canal`), Meshtastic et `revue 1` à `revue 5` : les
  fichiers de `crates/mx-sim/scenarios/`, rejouables avec les clés `sync_resend_min_ms` et
  `sync_resend_max_backoff` de leur section `[engine]`.
- Rattrapages à 9,6 kbit/s : trois nœuds comme S2 (`a`, `relais` porteur de l'ancre, `c`), 50 ms,
  file de 4 096 o, lien `relais`-`c` coupé de 1 s à 60 s, 2 000 écritures de `a` à partir de 2 s,
  une toutes les 10 ms. `obs` : 2 000 entités, 24 o ; `state` : 16 o sur 10 entités ou une seule.
  30 % : rafales de S2 ; 10 % : pertes indépendantes.
- Rattrapages IP : deux nœuds, 20 ms par sens, ni débit ni file limités, mêmes écritures et mêmes
  instants.
- Gigue : IP à 1 Mbit/s, file de 1 Mo, 150 ko de charge concurrente toutes les 4 s, sans perte :
  l'aller-retour passe de 40 ms à environ 1,2 s. `mx-sim` n'a pas de latence variable.

Le programme qui écrit les scénarios de rattrapage, IP et gigue n'est pas dans le dépôt.

### Résultats

| Cas | Temps avant | Temps après | ko avant | ko après |
|---|---:|---:|---:|---:|
| `obs`, 30 %, 9,6 kbit/s | 6702 / 9928 | 2734 / 3448 | 1524 | 1546 |
| 10 entités, 30 % | 7362 / 9738 | 4242 / 4926 | 3547 | 3800 |
| 1 entité, 30 % | 32048 / 43172 | 21328 / 26520 | 13479 | 15200 |
| `obs`, 10 % | 900 / 1412 | 778 / 854 | 1170 | 1195 |
| 10 entités, 10 % | 4238 / 7280 | 3272 / 6154 | 7288 | 5776 |
| S1 | 182 / 209 | 182 / 209 | 107 | 107 |
| S2 | 414 / 1044 | 212 / 961 | 381 | 305 |
| canal radio partagé | 101 / 212 | 72 / **242** | 119 | 116 |
| Meshtastic court | 199 / 920 | 127 / 294 | 139 | 134 |
| Meshtastic long | 1242 / 3767 | 1068 / 3767 | 29 | 29 |
| revue 1 | 629 / 630 | 630 / 630 | 188 | 197 |
| revue 2 | 0 / 0 | 0 / 0 | 74 | 88 |
| revue 3 | 0 / 204 | 0 / 127 | 119 | 119 |
| revue 4 | 221 / 225 | **225 / 235** | 40 | 47 |
| revue 5 | 155 / 162 | **210 / 213** | 122 | 145 |
| IP `obs`, 10 % | 386 / 564 | 115 / 186 | 583 | 578 |
| IP `obs`, 2 % | 37,5 / 91 | 30,5 / 60,5 | 457 | 510 |
| IP `obs`, 0 % | 13,5 / 13,5 | 13,5 / 13,5 | 669 | 669 |
| IP 10 entités, 10 % | 307 / 556 | 97 / 217 | 878 | 1078 |
| IP gigue, `obs` | 24 / 24 | 24 / 24 | 669 | 673 |
| IP gigue, 10 entités | 24 / 24 | 24 / 24 | 711 | 715 |

Toutes les exécutions convergent.

**Ce qui se dégrade.** La revue 5 (1 kbit/s, `sync_period` de 1 s) est plus lente de 55 s en médiane
et refuse 7 trames sur 30 graines, contre aucune avant ; aucun autre cas n'en refuse. La revue 4
perd 4 s en médiane, la revue 1 une seconde, le canal partagé 30 s au p99. Les octets montent de
19 % sur les revues 2 et 5, 18 % sur la revue 4, 23 % sur les 10 entités en IP, 13 % sur la chaîne
d'une entité, 12 % sur IP `obs` à 2 % (457 → 510 ko). Dans la gigue, où rien ne se perd, les 5 à 7
renvois (médiane) sont tous inutiles.

**Temps d'antenne** (Meshtastic, somme des nœuds, médiane) : 396 puis 397 s en court, 1 629 s des
deux côtés en long.

### Choix du minimum, facteur 4

| Minimum | IP `obs` 10 % | IP `obs` 2 % | IP 10 entités 10 % | `obs` 30 %, 9,6 kbit/s | revue 5 |
|---|---:|---:|---:|---:|---:|
| 2 000 ms (classe 0) | 331 s, 577 ko | 37,5 s, 457 ko | 286 s, 879 ko | 2852 s, 1522 ko | 172 s, 130 ko |
| 1 000 ms | 181 s, 575 ko | 30,5 s, 479 ko | 157 s, 1017 ko | 2798 s, 1535 ko | 200 s, 143 ko |
| 500 ms (défaut) | 115 s, 578 ko | 30,5 s, 510 ko | 97 s, 1078 ko | 2734 s, 1546 ko | 210 s, 145 ko |
| 200 ms | 76 s, 586 ko | 30,5 s, 559 ko | 88 s, 1412 ko | 2720 s, 1546 ko | 210 s, 145 ko |

La ligne à 2 000 ms est celle de la classe 0 pour l'attente de renvoi ; elle est mesurée avec le
reste de la configuration par défaut, pas avec le profil entier.

**Facteur.** À 30 % de pertes, les facteurs 2 et 3 rattrapent plus vite que 4 : de 6 à 18 % avec un
minimum de 2 s, de 7 à 19 % avec 200 ms. Mais un facteur 2 à 200 ms fait passer la revue 2 de 0 à
139 s, et un facteur 3 refuse 57 trames (2 s) ou 393 (200 ms) sur la revue 5, contre 7 pour 4. Un
facteur 3 à 200 ms ralentit aussi la revue 2, à 95 s, et un facteur 2 à 2 s refuse 13 trames sur la
revue 5.

Temps de convergence, médiane en secondes (trames refusées sur 30 graines pour la revue 5) :

| Facteur, minimum | `obs` 30 % | 10 entités 30 % | 1 entité 30 % | revue 2 | revue 5 |
|---|---:|---:|---:|---:|---:|
| 2, 2 000 ms | 2346 | 3708 | 18674 | 15 | 189 (13) |
| 3, 2 000 ms | 2674 | 3904 | 20300 | 0 | 194 (57) |
| 4, 2 000 ms | 2852 | 4284 | 22382 | 0 | 172 (7) |
| 2, 200 ms | 2216 | 3674 | 17880 | 139 | 248 (0) |
| 3, 200 ms | 2442 | 3958 | 19672 | 95 | 215 (393) |
| 4, 200 ms | 2720 | 4250 | 21850 | 0 | 210 (7) |

**Plafond fixe.** Un plafond fixe de 10 s n'est pas remesuré ici : l'essai du ticket #629 donne S1
en 231 s au lieu de 197 s.

### S3 sur 1 200 graines

| Mesure | Avant | Après |
|---|---:|---:|
| Ancienne observation valide perdue par tous les nœuds | 323 (26,9 %) | 255 (21,2 %) |
| Sans convergence (#521) | 791 (65,9 %) | 753 (62,8 %) |

Sur les 30 graines des essais, les pertes passent de 8 à 12 : c'est un décalage des instants. Sur
les mêmes graines, 211 pertes disparaissent et 143 apparaissent. La perte suit la coupure de `b` à
70 s : `b` a reçu l'observation avant elle sur 944 graines (875 avant), et aucune de celles-là ne la
perd.

### Limites

Liens en duplex intégral hors canal partagé, aucun coût fixe par trame.

### Classe 0 : Flash, pile et tas

Mesurés sur `25992b26` avec `mesure-taille-classe0.sh` et `mesures-mcu.sh` (émulateur, pas de
carte). « Avant » : `02fe1407`.

| classe 0 | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000) | 444 584 | 444 808 | +224 |
| pic de pile, essai `20x12` (o, plafond 24 576) | 22 340 | 22 404 | +64 |
| pic de pile, essai de profondeur (o) | 19 348 | 19 380 | +32 |
| pic de tas, `m_pic` (o) | 220 408 | 220 408 | 0 |

## Taille du journal et cache de `redb` à 16 Mio (#546, 2026-12-30)

### Verdict

Le cache de `redb` passe de 1 Gio, sa valeur par défaut, à 16 Mio. À 100 000 opérations, la mémoire
du tas après réouverture passe de 127 à 114 Mo, la réouverture de 806 à 843 ms en médiane (+4,6 %)
et le débit de remplissage de 12 200 à 11 000 op/s (-10 %) ; dans une première série, ce débit était
au contraire en hausse de 12 %. À 10 000 opérations, le fichier (4,5 Mo) tient dans 16 Mio : la
mémoire est la même à l'octet près, et les écarts de temps sont du bruit. Octets écrits et taille
du fichier sont identiques.

### Conditions

- « Avant » : `ac32df63` ; « après » : le même code avec `set_cache_size` à 16 Mio. Même banc
  (`tools/mesure-alloc journal`), binaires alternés.
- PC (Xeon E3-1505M v6, 16 Gio), Linux 7.0, `ext4` sur SSD SATA, `rustc` 1.101.0, profil `release`,
  `nice 19`.
  **Machine partagée** : charge à une minute de 2,9 au départ et 3,8 à la fin.
  **Raspberry Pi et carte SD : non mesurés**, effet du cache réduit compris.
- `state` de 100 o, chaînés, à tour de rôle sur 1 000 entités. Remplissage de N opérations par
  validations de 100 lignes, puis 1 000 validations d'une ligne. La réouverture porte donc
  N + 1 000 opérations.
- 10 passes d'écriture, chacune son processus ; 30 réouvertures, chacune son processus, cache du
  système chaud. p99 d'une réouverture ou d'un débit sur si peu de passes : c'est le pire.
- Mémoire : pic et reste du tas comptés par l'allocateur du banc ; « RSS » : ce que l'ouverture
  ajoute à `VmRSS`. Le journal en mémoire (`MemStore`) n'a ni fichier ni réouverture.

### Écriture

Médiane des 10 passes, puis la pire entre parenthèses. « Validation » : p50 et p99 de chaque passe.

| N | journal | débit (op/s) | octets écrits/op, lots de 100 | validation d'un lot, p50 / p99 (ms) | validation d'une ligne, p50 / p99 (ms) | octets écrits par ligne seule |
|---:|---|---:|---:|---:|---:|---:|
| 10 000 | avant, 1 Gio | 11 978 (8 180) | 693 | 7,1 / 15,7 (53) | 4,14 / 8,2 (57) | 40 964 |
| 10 000 | après, 16 Mio | 12 658 (9 440) | 693 | 6,5 / 20,0 (91) | 4,11 / 8,4 (50) | 40 964 |
| 10 000 | en mémoire | 357 000 (346 000) | 0 | - | - | 0 |
| 100 000 | avant, 1 Gio | 12 212 (7 070) | 705 | 6,6 / 15,1 (61) | 4,13 / 27,8 (155) | 40 964 |
| 100 000 | après, 16 Mio | 11 014 (8 228) | 705 | 6,6 / 29,1 (107) | 4,11 / 12,9 (69) | 40 964 |
| 100 000 | en mémoire | 319 000 à 344 000 (212 000) | 0 | - | - | 0 |

Les p99 changent de sens d'un cas à l'autre et d'une série à l'autre : ils ne départagent pas les
deux réglages.

### Réouverture et mémoire

| N | journal | réouverture p50 / p99 (ms) | tas après réouverture (Mo) | pic à la réouverture (Mo) | RSS ajoutée (Mo) | tas après remplissage (Mo) |
|---:|---|---:|---:|---:|---:|---:|
| 10 000 | avant | 140 / 166 | 14,9 | 14,9 | 17,1 | 13,3 |
| 10 000 | après | 145 / 165 | 14,9 | 14,9 | 17,0 | 13,3 |
| 10 000 | en mémoire | - | - | - | - | 10,2 |
| 100 000 | avant | 806 / 1 276 | 127,4 | 127,4 | 134,6 | 117,2 |
| 100 000 | après | 843 / 1 326 | 114,1 | 114,1 | 121,3 | 104,0 |
| 100 000 | en mémoire | - | - | - | - | 86,7 |

- Le fichier fermé fait 4,46 Mo à 11 000 opérations et 35,66 Mo à 101 000 (353 o par opération) ;
  ouvert, voir « Taille du fichier par paliers ».
- Tas par opération à 101 000, journal `redb` rouvert avec 16 Mio : 1 129 o. Journal en mémoire à
  100 000 : 867 o.

### Taille du fichier par paliers

Le fichier ne grandit pas à proportion du journal : `redb` l'agrandit par paliers, et peut le
réduire en se fermant. L'hôte d'un nœud en marche lit la taille du **fichier ouvert** (`file_size`).
« Occupé » : blocs alloués sur `ext4` ; le reste du fichier est fait de trous, non réservés.

Aux tailles d'une passe par point (`mesure-alloc journal ecrire`, même PC, 2026-12-31, code livré de
`8ffcb348` ; N + 1 000 opérations) :

| opérations | fichier fermé (Mo) | o par opération | fichier ouvert (Mo) | o par opération | ouvert, occupé (Mo) |
|---:|---:|---:|---:|---:|---:|
| 11 000 | 4,46 | 405 | 4,46 | 405 | 3,28 |
| 51 000 | 17,83 | 350 | 17,83 | 350 | 15,17 |
| 101 000 | 35,66 | 353 | 35,66 | 353 | 30,02 |
| 151 000 | 70,03 | 464 | 71,31 | 472 | 44,89 |
| 201 000 | 71,31 | 355 | 71,31 | 355 | 59,75 |
| 251 000 | 74,60 | 297 | 142,61 | 568 | 74,60 |
| 301 000 | 139,77 | 464 | 142,61 | 474 | 89,46 |
| 401 000 | 142,61 | 356 | 142,61 | 356 | 119,17 |

Paliers du fichier ouvert, taille lue après chaque validation jusqu'à 420 000 opérations, par
validations de 100 lignes (`mesure-alloc journal paliers`) :

| opérations | fichier ouvert (Mo) | o par opération | occupé (Mo) | o par opération, occupé |
|---:|---:|---:|---:|---:|
| 7 500 | 4,46 | 595 | 2,25 | 300 |
| 15 000 | 8,92 | 594 | 4,48 | 298 |
| 30 000 | 17,83 | 594 | 8,93 | 298 |
| 60 000 | 35,66 | 594 | 17,84 | 297 |
| 120 000 | 71,31 | 594 | 35,68 | 297 |
| 240 000 | 142,61 | 594 | 71,34 | 297 |
| 420 000 (fin, sans nouveau palier) | 142,61 | 340 | 124,83 | 297 |

- Par validations d'une ligne, jusqu'à 62 000 opérations, le fichier atteint aussi 595 o par
  opération à un palier (28,21 Mo à 47 433), puis la validation suivante le ramène à 446 o
  (21,16 Mo).
- Redémarrage à 251 000 opérations (remplies par lots de 100) : 142,61 Mo ouvert, 74,62 Mo fermé et
  rouvert, puis **149,23 Mo à la première validation** (595 o par opération) ; la place occupée
  reste à 74,6 Mo. À 151 000, le fichier rouvert reste à 70,05 Mo après une validation.
- Au-delà de 420 000 opérations : non mesuré.

### Mémoire par opération

Tas des passes du premier tableau ci-dessus, divisé par le nombre d'opérations ; journal `redb`,
cache de 16 Mio.

| opérations | rouvert (o) | pic à l'ouverture (o) |
|---:|---:|---:|
| 11 000 | 1 356 | 1 356 |
| 51 000 | 1 266 | 1 266 |
| 101 000 | 1 129 | 1 129 |
| 151 000 | 1 214 | 1 309 |
| 201 000 | 1 045 | 1 045 |
| 251 000 | 1 280 | 1 501 |
| 301 000 | 1 155 | 1 252 |
| 401 000 | 1 000 | 1 000 |

### Première série

Cinq passes d'écriture, faite alors que des essais du dépôt tournaient à côté pendant une partie de
la mesure (charge de 3,4 à 4,5) : réouverture à 100 000 opérations 769 ms avant et 812 ms après,
débit 9 706 et 10 907 op/s ; à 10 000, 297 et 254 ms, 13 210 et 12 416 op/s. Mêmes mémoires.

```sh
cargo build --release --manifest-path tools/mesure-alloc/Cargo.toml
# « avant » : le même binaire compilé sans l'appel à `set_cache_size` dans `mx-store-redb`.
MX_DIR=<dossier sur le support à mesurer> MX_ECRITURES=10 \
  sh -c 'bash scripts/mesures-546.sh avant=<binaire> apres=<binaire>'
```

## Relance automatique sur un lien IP (#670, D-269, 2026-12-30)

`main` : `ac32df63`. Méthode : la tête de la PR. Essais **simulés ou en boucle locale, jetables**
(non gardés dans le dépôt) ; rien n'est mesuré sur un lien réel. Sauf celles datées du 2026-12-31,
les séries précèdent l'exception faite à la relance reportée (`engins`, plus bas).

### Deux `mx-node` en boucle locale : reprise après 5 s de coupure

UDP chiffré, temps simulé au pas de 100 ms, chaque côté écrit à rythme régulier et une fois pendant
la coupure. Délai de la fin de la coupure à l'arrivée de cette écriture des deux côtés ; 30 graines.

| écrit toutes les | perte | `main` médiane / max (s) | méthode (s) |
|---:|---:|---:|---:|
| 1 s | 0 % | 20,6 / 25,0 | 0,4 / 0,4 |
| 4 s | 0 % | 20,8 / 25,2 | 1,4 / 3,4 |
| 10 s | 0 % | 20,7 / 25,1 | 5,3 / 10,9 |
| 1 s | 10 % | 21,3 / 82,7 | 0,8 / 1,7 |
| 4 s | 10 % | 21,3 / 54,3 | 3,0 / 34,6 |
| 10 s | 10 % | 21,9 / 81,9 | 7,2 / 23,2 |

### Deux moteurs, latence réglée : délai de reprise

Médiane / maximum en s, rythmes d'écriture de 1, 4, 10 et 30 s réunis (dont irréguliers), 30 graines
par cas ; « jamais » : pas arrivé 400 s après la coupure.

| aller (ms) | perte | coupure (s) | `main` | méthode |
|---:|---:|---:|---:|---:|
| 50 | 0 % | 5 | 20,6 / 29,9 | 4,1 / 29,6 |
| 50 | 0 % | 10 | 15,7 / 30,1 | 2,9 / 28,5 |
| 50 | 10 % | 5 | 25,3 / 85,7 | 12,6 / 64,5 |
| 50 | 10 % | 10 | 19,1 / 80,8 | 10,3 / 89,4 |
| 1 200 | 0 % | 5 | 28,6 / 37,8 | 11,9 / 37,1 |
| 1 200 | 10 % | 5 | 39,5 / 136,5 | 25,9 / 120,4 |
| 5 000 | 0 % | 5 | 74,2 / 80,1 | 42,2 / 79,1 |
| 5 000 | 10 % | 5 | 113,5 / jamais | 69,8 / 220,7 |
| 8 000 | 0 % | 5 | 69,9 / 127,7 | 40,4 / 123,9 |
| 8 000 | 10 % | 5 | 158,5 / jamais | 88,7 / jamais |

Sur 144 cas : médiane meilleure dans 125, **plus lente que `main` dans 4** ; maximum seul plus long
dans 9. Essais sans reprise sur 4 320 : 16 sur `main`, 1 avec la méthode.

### Où c'est moins bon que sans relance

| cas | `main` médiane (s) | méthode (s) |
|---|---:|---:|
| 50 ms, 10 % de pertes, coupure 5 s, écrit toutes les 30 s | 21,3 | 24,7 |
| 50 ms, 10 %, coupure 10 s, 30 s | 20,0 | 25,4 |
| 50 ms, 10 %, coupure 20 s, 10 s irrégulier | 11,0 | 18,6 |
| 1 200 ms, 10 %, coupure 10 s, 30 s | 29,4 | 38,5 |
| **deux coupures rapprochées**, 50 ms, sans perte, 10 s, écrit toutes les 4 s | 6,0 | 18,1 |

Deux coupures rapprochées : la médiane est plus lente que `main` dans 10 cas sur 48 ; dans
l'exemple ci-dessus, le maximum reste plus bas (20,5 contre 30,6 s). Explication probable, non
vérifiée : la première relance décale l'échange périodique et la seconde coupure n'est pas vue, son
écart n'atteignant pas le double du précédent. Sous pertes, le gain fond : l'échange relancé peut se
perdre. Un voisin qui écrit toutes les 30 s échappe souvent à la détection.

### L'hôte qui appelle dès le retour (`engins`, 2026-12-31)

La relance seule, reportée d'une seconde derrière l'appel de l'hôte, renvoyait la requête que la
session ouverte par cet appel venait de faire partir : les doublons retardaient la position
courante. Depuis, elle ne renvoie pas une requête partie après la réception qui l'a demandée, dans
une session à laquelle le voisin a déjà répondu.

Banc de l'exemple, temps simulé, fil à 384 kbit/s, latence de 20 ms, sans perte, coupure de
10 min, 8 instants de coupure, médiane / pire. « avant » : la relance qui renvoie toujours la
requête ; « sans relance » : variante jetable. Les octets « vers le poste » sont ceux que les deux
engins mettent sur le fil, en-têtes comptés, pendant les 300 s qui suivent la reprise ; ils varient
d'environ 0,5 % d'un lancement à l'autre.

| alertes | mesure | avant | sans relance | avec la règle |
|---|---|---:|---:|---:|
| non | âge de la position (s) | 5,2 / 5,6 | 4,0 / 4,2 | 4,0 / 4,2 |
| non | rattrapage (s) | 7,3 / 9,0 | 5,8 / 7,6 | 5,8 / 7,6 |
| non | vers le poste (ko, médiane) | 2 209 | 2 085 | 2 085 |
| oui | âge de la position (s) | 5,2 / 5,6 | 4,0 / 4,3 | 4,0 / 4,3 |
| oui | alerte la plus lente (s) | 5,1 / 5,2 | 3,8 / 3,9 | 3,8 / 4,0 |
| oui | rattrapage (s) | 7,3 / 9,0 | 5,8 / 7,6 | 5,8 / 7,6 |
| oui | vers le poste (ko, médiane) | 2 271 | 2 144 | 2 149 |

Deux moteurs, aller de 0,5 s, les deux côtés écrivent chaque seconde, coupure de 5 s sans appel,
30 phases, délai de reprise, médiane / pire : avant 3,0 / 3,4 s, avec la règle 3,0 / 3,4 s, sans
relance 19,0 / 31,5 s. La requête perdue est partie avant la réception : elle est renvoyée.

Pertes, coupure de 10 min, sans appel, 112 graines, rattrapage de la trace (essai jetable de la
règle, avant son écriture définitive) : à 5 %, médiane 6,5 → 7,2 s, pire 60,6 → 60,5 s ; à 10 %,
médiane 31,6 → 31,9 s, pire 123,4 → 90,6 s.

### Alerte `Flash` écrite après la requête perdue

Deux moteurs, aller de 50 ms, sans perte, `sync_period` de 30 s. B écrit chaque seconde ; A n'écrit
qu'une alerte `Flash`, 0,5 s avant la fin de la coupure. 60 phases (début de la coupure de 60 à
89,5 s, pas de 0,5 s). Délai de la fin de la coupure à l'arrivée de l'alerte chez B. Essai jetable,
`main` : `ac32df63`.

| coupure | `main` médiane / max (s) | méthode (s) |
|---:|---:|---:|
| 5 s | 14,9 / 29,7 | 0,7 / 29,2 |
| 20 s | 14,9 / 29,7 | 14,4 / 29,2 |

Aucune phase n'est plus lente qu'avec `main`. La relance renvoie telle quelle la requête restée sans
réponse, avec l'empreinte `Flash` d'alors : quand cette requête précède l'alerte, l'alerte attend
l'échange périodique.

### Octets émis

Deux moteurs, une heure, `obs` de 40 o, sans perte, aller de 50 ms puis 1,2 s, voisin qui écrit
toutes les 1, 4, 10 ou 30 s (régulier, irrégulier, alterné), un ou deux côtés : le plus gros ajout
sur 48 cas est de **+3,4 %** (1,2 s d'aller, deux côtés, 10 s irrégulier). Sous 10 % de pertes :
+2,0 % au plus. À rythme régulier et 50 ms : +0,0 % au plus.

| simulation | `main` (o) | méthode (o) | écart |
|---|---:|---:|---:|
| S1, 12 graines (médiane) | 151 220 | 154 150 | +1,9 % |
| S2, 30 graines (médiane) | 395 767 | 395 297 | -0,1 % |
| chaîne de 5, écrit toutes les 1 s, 1 h | 5 090 520 | 5 090 520 | 0 |
| chaîne de 5, 4 s | 2 107 282 | 2 102 288 | -0,2 % |
| chaîne de 5, 10 s | 1 528 402 | 1 041 263 | -32 % |
| chaîne de 5, 30 s | 1 271 122 | 726 668 | -43 % |

S1, S2 et la chaîne : relance allumée sur **tous** les liens, alors que S1 et S2 ont des débits de
radio, où elle est éteinte. Convergence : S1 182 / 209 → 201 / 211 s (médiane / max), S2
212 / 961 → 168 / 473 s. Les baisses de la chaîne à 10 et 30 s ne sont pas expliquées et sa
convergence n'est pas vérifiée : ne pas s'en prévaloir.

**Voisin hostile** (une obs valide rejouée selon tous les cycles de 1 à 3 écarts pris parmi 0,1, 1,
3, 6, 12 et 24 s, 1 h) : 720 relances au plus, soit une toutes les 5 s en régime établi (à
l'ouverture du lien, à 3, 6 puis 11 s), et 28 672 o émis contre 5 213 sur `main`.

### Classe 0 : Flash, pile et tas

`mesure-taille-classe0.sh` et `mesures-mcu.sh` (Renode, pas de carte), même machine.

| classe 0 | `main` | méthode | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000) | 446 136 | 447 684 | +1 548 |
| pic de pile, essai `20x12` (o, plafond 24 576) | 22 412 | 22 444 | +32 |
| pic de pile, essai de profondeur (o) | 19 388 | 19 420 | +32 |
| pic de tas, `m_pic` (o) | 220 408 | 220 408 | 0 |

La marge de Flash tombe à 2 316 o. Refait le 2026-12-31, `main` à `8a40167b`. Le firmware de mesure
n'appelle pas `set_link_auto_restore` : le code de la relance est compté, pas le réglage d'un lien.

## Alerte `Flash` et relance automatique (#564, D-271, 2026-12-31)

`main` : `158845ca` ; « méthode » : la tête de la PR ; même machine. Tout est **simulé** : rien
n'est mesuré sur un lien réel.

### Alerte écrite 0,5 s avant la fin d'une coupure

Deux moteurs, aller de 50 ms, sans perte, coupure sans `LinkDown`, voisin qui écrit chaque seconde,
hôte qui tourne toutes les 100 ms, 60 phases. Délai de la fin de la coupure à l'arrivée
(`cargo test -p mx-sim --test cut_alert`).

| coupure | `main` pire (s) | méthode (s) |
|---:|---:|---:|
| 5 s | 29,2 | 0,8 |
| 20 s | 29,2 | 0,8 |

### Les autres données pendant que des alertes circulent

Deux moteurs, relance allumée, essais jetables. Pire délai en s entre la fin de la coupure et la
dernière arrivée ; « sans borne » : la même règle sans la protection de la session neuve. Salves :
3 alertes par 5 s ou par 6,7 s de chaque côté, 20 `obs` par côté écrites pendant la première
coupure, coupures de 10 s répétées, 12 phases.

Chaque case : médiane / pire des 24 arrivées (12 phases, deux sens).

| aller, salves, coupures toutes les | `main` | sans borne | méthode |
|---|---:|---:|---:|
| 1,5 s, 5 s, 43,7 s | 27 / 32 | 12 jamais sur 24 | 34 / 116 |
| 2 s, 5 s, 43,7 s | 54 / 121 | jamais | 62 / 864 |
| 2 s, 6,7 s, 43,7 s | 34 / 73 | jamais | 62 / 186 |
| 3 s, 6,7 s, 43,7 s | 68 / 234 | jamais | 147 / 234 |
| 3 s, 6,7 s, 61,3 s | 49 / 85 | jamais | 92 / 109 |
| 1 s, 5 s, 45 s, 100 `obs` par côté | 115 / 207 | 527 / 891 | 117 / 207 |

La médiane monte aussi, pas seulement le pire : à 3 s d'aller, salves de 6,7 s, elle passe de 68 à
147 s et de 49 à 92 s.

À 3 s d'aller, salves de 5 s et coupures toutes les 45 s, des arrivées manquent encore après
50 min : 2 sur 24 sur `main`, 24 sur 24 sans borne, 4 sur 24 avec la méthode. « jamais » : aucune
des 24 arrivées en 50 min.

Une seule coupure de 20 s, aller de 8 s, une alerte toutes les 2 s après le retour, 12 phases ; pire
délai du dernier `state` :

| `state` écrits | `main` | sans borne | méthode |
|---:|---:|---:|---:|
| 20 | 106 | 106 | 106 |
| 100 | 394 | 472 | 320 |
| 200 | 906 | 1 018 | 882 |

Les essais gardés (`cargo test -p mx-engine --test engine alert`) fixent les salves à 2 et 3 s
d'aller sous 300 s, et une coupure à 8 s d'aller sans allongement (89,8 → 89,9 s). L'essai « sous
300 s » joue **une phase**, le tableau en joue douze : il ne voit pas les pires ci-dessus. Le gain
de 394 à 320 s vaut pour 100 `state`.

Seconde alerte écrite juste après le remplacement : envoyée aussitôt, elle arrive dans l'aller du
lien. Si sa trame est perdue, à 8 s d'aller, elle attend 49 s en médiane et 65 s au pire (65 et 65 s
sur `main`) ; à 50 ms, les deux attendent l'échange périodique, 30 s au plus.

### Octets émis

Deux moteurs, aller de 50 ms, relance allumée, essai jetable.

| cas | `main` (o) | méthode (o) |
|---|---:|---:|
| 24 h sans rien écrire | 396 762 | 396 762 |
| 24 h, une `obs` toutes les 10 s, sans alerte | 1 920 228 | 1 920 228 |
| 1 h, `obs` toutes les 1 s, alerte toutes les 10 s | 630 640 | 630 640 |
| idem, coupure de 20 s toutes les 2 min | 666 318 | 665 104 (-0,2 %) |
| 1 h, `obs` et alerte toutes les 10 s, mêmes coupures | 174 367 | 172 783 (-0,9 %) |

### Classe 0 : Flash, pile et tas

`mesure-taille-classe0.sh` et `mesures-mcu.sh` (Renode, pas de carte).

| classe 0 | `main` | méthode | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000) | 447 784 | 447 908 | +124 |
| pic de pile, essai `20x12` (o, plafond 24 576) | 22 444 | 22 444 | 0 |
| pic de pile, essai de profondeur (o) | 19 420 | 19 420 | 0 |
| pic de tas, `m_pic` (o) | 220 408 | 220 408 | 0 |

## Renvoi d'une alerte `Flash` : Flash, pile et tas de la classe 0 (#564, D-272, 2026-12-31, repris le 2027-01-01)

`mesure-taille-classe0.sh` et `mesures-mcu.sh` (Renode, **simulé**, pas de carte). « Avant » :
`main` à `0a184814`, sans le renvoi ; « après » : le même avec le moteur du renvoi, que le
firmware de mesure n'allume pas : le coût du renvoi allumé n'est pas mesuré.

| classe 0 | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000) | 434 144 | 436 272 | +2 128 |
| pic de pile, essai `20x12` (o, plafond 24 576) | 22 508 | 22 628 | +120 |
| pic de pile, essai de profondeur (o) | 19 460 | 19 500 | +40 |
| pic de tas, `m_pic`, essai `20x12` (o) | 220 408 | 220 408 | 0 |

Il reste 13 728 o sous le plafond de Flash.

## Renvoi borné d'une alerte `Flash` (#564, D-272, 2026-12-31)

Tout est **simulé** (`mx-sim` et moteurs), essais jetables : rien n'est mesuré sur un lien réel.
« Avant » : même code, renvoi coupé ; « après » : renvoi allumé. Deux moteurs, 50 ms d'aller.

### Alertes sous pertes

Une heure par graine, 30 graines, relance allumée, lien sans débit borné ; une `obs` par seconde
d'un côté, une alerte `state` toutes les 8 à 12 s de l'autre (9 491 alertes, toutes arrivées).
Coupures : 20 s toutes les 2 min, sans `LinkDown`. Délai de l'écriture à l'arrivée, en s.

| pertes | coupures | avant p50 / p99 / max | après p50 / p99 / max | octets |
|---:|:--|---:|---:|---:|
| 10 % | non | 0,10 / 25,41 / 70,2 | 0,10 / 3,15 / 24,3 | +9,1 % |
| 10 % | oui | 0,11 / 32,70 / 80,2 | 0,11 / 20,44 / 87,0 | +10,0 % |
| 30 % | non | 0,12 / 82,11 / 165,3 | 0,12 / 23,96 / 155,4 | -0,3 % |
| 30 % | oui | 0,13 / 88,28 / 203,1 | 0,13 / 77,31 / 172,7 | +4,3 % |

Le p99 des `obs` reste à 0,2 s. Le pire cas d'une seule graine peut monter (80,2 → 87,0 s).

### Rafale de 50 alertes à 9 600 bit/s

Trames de 200 o, sans crédit de lien ni relance, 240 rafales (une par graine), avec des `obs` des
deux côtés et des `state` toutes les 5 s. Délai en s.

| pertes | alertes p50 / p99 avant | après | `obs` max avant → après | `state` max avant → après | octets |
|---:|---:|---:|---:|---:|---:|
| 0 % | 2,97 / 5,69 | 2,97 / 5,69 | 6,64 → 7,56 | 4,96 → 5,96 | +11,3 % |
| 10 % | 3,27 / 30,27 | 3,27 / 23,87 | 5,84 → 7,56 | 104,1 → 91,5 | +8,0 % |
| 30 % | 4,12 / 154,45 | 4,14 / 112,46 | 5,84 → 7,56 | 199,2 → 203,4 | +3,5 % |

Alertes non arrivées à la fin de l'essai à 30 % : 83 avant, 24 après.

**Condition de D-272, deux lectures, sans perte.**

- Pire retard de toutes les graines, avant et après : **+0,9 s** (`obs`) et **+1,0 s** (`state`),
  sous les 2 s. D-272 cite +1,8 s, valeur de la simulation faite avant la décision.
- À graine égale, écart du pire retard des `obs` : **111 rafales sur 240 au-delà de 2 s**, médiane
  **+1,4 s**, maximum **+4,3 s**. Pour les `state` : aucune au-delà de 2 s, maximum +1,0 s.

Cause : sans crédit de lien, le moteur remet chaque renvoi dès qu'il est dû ; les 32 renvois d'une
rafale sont dus presque ensemble et occupent le lien d'un bloc, environ 4 s.

**Avec un crédit de 2 trames** (avant et après, sans perte, mêmes graines) : **1 rafale sur 240**
au-delà de 2 s à graine égale (`obs`, maximum +2,3 s), médiane 0 ; pire retard global inchangé.

### Relance chez le voisin (D-271)

Lien IP, 20 alertes `state`, une graine, 1 300 s simulées. Trames émises par le voisin qui les
reçoit, toutes catégories.

| cas | renvoi coupé | renvoi allumé |
|---|---:|---:|
| réglages par défaut (période de 30 s), alertes à 60 s | 220 trames, 17 108 o | 223, 17 195 o |
| réglages par défaut, alertes à 40 s | 223 trames, 21 513 o | 262, 26 724 o |
| défavorable : sans réconciliation périodique, à 60 s | 11 trames, 265 o | 68, 8 334 o |

Un renvoi reçu après un silence relance l'échange. Par défaut, la réconciliation périodique domine
et le surcoût reste faible à 60 s ; la dernière ligne l'écarte pour isoler la relance.

### Repos de 24 h

| 24 h, lien IP | avant (o) | après (o) |
|---|---:|---:|
| sans rien écrire | 396 762 | 396 762 |
| une `obs` toutes les 30 s | 1 024 602 | 1 024 602 |
| idem, 10 % de pertes | 1 128 570 | 1 128 570 |

Mêmes égalités à 9 600 bit/s : sans alerte `Flash`, le renvoi n'émet rien.

## Crédit et budget par voisin dans la façade (`#637`, D-254)

Temps simulé, `cargo test --release`. Les bancs ont tourné sur un arbre de travail non committé :
`6f26020f` plus le code de `#637`, committé ensuite en `fd2b9d26` ; rien n'a été remesuré après les
fusions de `#670` et `#474`. Les deux bancs sont des essais jetables, non versionnés : ces chiffres
ne se rejouent pas depuis le dépôt.
« Avec crédit » : `link_credit` à 4 trames sur chaque voisin ; « sans » : le défaut.

### Radio saturée

Deux nœuds `matrix`, un `SimLink` par sens : 9,6 kbit/s, file de 4 096 o (au-delà, la trame est
jetée), 20 ms, sans perte, trames de 200 o, un pas toutes les 10 ms. A écrit d'un coup 400 `state`
`Routine` de 30 à 49 o, puis pendant 30 s une `obs` à 10 Hz et 15 alertes `Flash` à des instants
tirés. 12 graines (instants et tailles), observées 10 min. Délai : écriture chez A → publication
chez B.

| crédit | alertes livrées | médiane | p99 | max |
|---|---:|---:|---:|---:|
| sans | 180/180 | 8 040 ms | 54 900 ms | 56 210 ms |
| 4 trames | 180/180 | 610 ms | 760 ms | 810 ms |

Le gain porte sur le délai, pas sur la livraison : aucune alerte n'est perdue ici, même sans crédit.
La simulation `mx-sim` qui perdait 84 alertes sur 90 (D-193) coupait la réconciliation, active dans
la façade ; les deux chiffres ne se comparent pas.

### Engins qui rendent leur trace après une coupure

L'exemple `engins` (PR #702) : deux engins et un poste, liens `XChaCha` sur un fil simulé à débit
fixé, 50 ms, **file sans borne**, trames de 1 100 o, un pas toutes les 20 ms. Coupure de 10 min,
position à 10 Hz et trace ; au retour, chaque engin lève une alerte par seconde pendant 140 s. 10
graines (durées avant et pendant la coupure), 2 800 alertes par ligne. Âge : celui de la position
courante la plus vieille des deux engins au poste, relevé toutes les 100 ms pendant ces 140 s.
Toutes les alertes et toute la trace arrivent dans les seize cas.

| kbit/s | position | crédit | alerte méd. | alerte p99 | âge méd. | âge p99 | trace rattrapée (méd.) |
|---:|---|---|---:|---:|---:|---:|---:|
| 64 | `Routine` | sans | 34 360 ms | 60 740 ms | 34 300 ms | 60 820 ms | 61,3 s |
| 64 | `Routine` | 4 | 100 ms | 720 ms | 140 ms | 7 940 ms | 22,4 s |
| 64 | `Immediate` | sans | 34 460 ms | 60 920 ms | 34 480 ms | 60 900 ms | 61,4 s |
| 64 | `Immediate` | 4 | 100 ms | 660 ms | 140 ms | 780 ms | 24,6 s |
| 128 | `Routine` | sans | 100 ms | 21 960 ms | 140 ms | 22 020 ms | 25,7 s |
| 128 | `Routine` | 4 | 100 ms | 400 ms | 120 ms | 3 940 ms | 12,7 s |
| 128 | `Immediate` | sans | 100 ms | 22 020 ms | 140 ms | 22 060 ms | 25,8 s |
| 128 | `Immediate` | 4 | 100 ms | 400 ms | 120 ms | 440 ms | 13,4 s |
| 256 | `Routine` | sans | 80 ms | 9 740 ms | 100 ms | 9 620 ms | 12,9 s |
| 256 | `Routine` | 4 | 80 ms | 220 ms | 100 ms | 1 680 ms | 6,2 s |
| 256 | `Immediate` | sans | 80 ms | 9 760 ms | 100 ms | 9 600 ms | 12,9 s |
| 256 | `Immediate` | 4 | 80 ms | 240 ms | 100 ms | 280 ms | 6,4 s |
| 384 | `Routine` | sans | 80 ms | 4 720 ms | 100 ms | 4 920 ms | 7,3 s |
| 384 | `Routine` | 4 | 80 ms | 180 ms | 100 ms | 820 ms | 3,8 s |
| 384 | `Immediate` | sans | 80 ms | 4 740 ms | 100 ms | 4 920 ms | 7,3 s |
| 384 | `Immediate` | 4 | 80 ms | 160 ms | 100 ms | 200 ms | 3,9 s |

- Le crédit aide la position, en `Routine` comme en `Immediate`. Avec lui, `Immediate` abaisse
  encore le p99 de l'âge (7 940 → 780 ms à 64 kbit/s) ; sans lui, la priorité ne change rien, tout
  faisant la queue sur le fil.
- La première position de moins de 5 s arrive en 0,3 s au plus dans les seize cas, crédit ou non.
  Jusque-là l'âge vaut la durée de la coupure : le maximum n'est pas publié.
- La trace est rattrapée 1,9 à 2,7 fois plus tôt avec crédit (médianes). La cause n'a pas été
  cherchée.
- Le fil simulé ne jette rien : une radio à file bornée n'est pas couverte par ce banc.

### Classe 0 : Flash, pile et tas

`mesure-taille-classe0.sh` et `mesures-mcu.sh` (Renode, pas de carte), même machine, même arbre.

| classe 0 | `6f26020f` | avec `#637` | écart |
|---|---:|---:|---:|
| Flash du moteur (o, plafond 450 000) | 446 928 | 446 928 | 0 |
| pic de pile, essai `20x12` (o, plafond 24 576) | 22 444 | 22 444 | 0 |
| pic de pile, essai de profondeur (o) | 19 420 | 19 420 | 0 |
| pic de tas, `m_pic` (o) | 220 408 | 220 408 | 0 |

Le moteur ne change pas, et le firmware de mesure n'embarque pas la façade.

Refait après fusion des branches de `#670` et de `#474` : 446 928 o, à la base `5efffbb8` comme à la
tête, dans le même arbre ; la pile est inchangée. Un relevé antérieur de `#670` annonçait 447 264 o
pour le même code : la Flash dépend du dossier des sources, dont le chemin entre dans le binaire. La
même base construite dans deux autres dossiers donne 446 632 et 446 404 o. Les 447 264 o, mesurés
dans un autre arbre, n'ont pas été reproduits ici à l'octet près. Ne comparer que des mesures faites
au même endroit.

Refait après la fusion de `#703` dans `main` : 447 196 o à la base `f68497a9` comme à la tête
(`48e25ad5`), dans le même arbre, soit 2 804 o de marge. Pile (22 444 et 19 420 o) et tas
(220 408 o) inchangés. Le tableau de `#670` dit aujourd'hui 447 684 o ; son écart à ces 447 196 o
n'est pas expliqué.

## Recevoir une écriture retirée : classe 0 (#521, R1)

`mesure-taille-classe0.sh` et `mesures-mcu.sh` (Renode, pas de carte), même machine. Le pic avec
12 écritures retirées reçues vient d'un firmware de mesure qui n'est pas dans le dépôt.
Colonne R1 mesurée sur `d8347112`.

| classe 0 | base `2b9a1b2c` | R1 | écart |
|---|---:|---:|---:|
| Flash du moteur (o, seuil d'alerte 450 000) | 447 612 | 452 584 | +4 972 |
| pic de pile, `20x12`, sans écriture retirée (o, plafond 24 576) | 22 444 | 22 484 | +40 |
| pic de pile, `20x12`, 12 écritures retirées reçues (o) | 22 524 | 22 572 | +48 |

La Flash dépasse de 2 584 o le seuil d'alerte de 450 000 o (D-250), non bloquant.

## Redonner une écriture retirée (#521, R2)

S3 (`S3-compromission-revocation.toml`, 30 graines, 10 % de pertes) : les 30 graines convergent,
contre 11 avant ; avec cinq écritures de plus après la révocation, les 30 aussi, sans écriture
manquante sur un nœud honnête. Les séries sans perte sont plus bas, dans R3.

Classe 0 : `mesure-taille-classe0.sh` et `mesures-mcu.sh` (Renode, pas de carte), même machine.
Base `c086963a`, R2 à `cd024174`. Ces passes ne font répondre à aucune demande : la pile du
chemin qui redonne n'est pas mesurée.

| classe 0 | base | R2 | écart |
|---|---:|---:|---:|
| Flash du moteur (o, seuil d'alerte 450 000) | 452 852 | 454 688 | +1 836 |
| pic de pile, essai `20x12` (o, plafond 24 576) | 22 484 | 22 500 | +16 |
| pic de pile, essai de profondeur (o) | 19 428 | 19 436 | +8 |

La Flash dépasse de 4 688 o le seuil d'alerte de 450 000 o (D-250), non bloquant.

## Redonner une écriture retirée : séries et mesures (#521, R3)

Tout est **simulé** (`mx-sim`, ou moteurs reliés à la main), sauf la taille et la pile de classe 0,
**mesurées** sur émulateur. Code mesuré : `be9ea9a1` (moteur inchangé depuis) ; « avant » :
`origin/main` `d081b90d`, qui a déjà le blocage au-delà de 12 retirées (`#694`) mais ne reçoit ni ne
redonne une retirée. Tampon d'attente des trames non vérifiées : 16 (défaut du moteur et de
`mx-sim`), sauf mention. Bancs jetables, hors dépôt : des essais ignorés de `mx-sim`, lancés par
`cargo test -p mx-sim --release --test <banc> -- --ignored --nocapture`.

### S3 sans perte et à 10 % de pertes

`S3-compromission-revocation.toml`, graines 1 à 30, liens à 0 % puis 10 % de pertes ; « plus » :
cinq écritures de `a` sur `shared` de 400 à 640 s. Délai : de la dernière reprise (300 s) au premier
accord des journaux et des états des nœuds non révoqués, sur les seules graines qui convergent.
« Plus » inclut donc l'attente des écritures encore à venir.

| pertes | écritures | | graines qui convergent | écritures honnêtes manquantes | délai médian / max (s) |
|---:|---|---|---:|---:|---:|
| 0 % | S3 | avant | 0/30 | 30/1 320 | aucun accord |
| 0 % | S3 | après | 30/30 | 0/1 320 | 34,5 / 35 |
| 0 % | plus | avant | 0/30 | 180/1 920 | aucun accord |
| 0 % | plus | après | 30/30 | 0/1 920 | 364 / 364 |
| 10 % | S3 | avant | 11/30 | 19/1 320 | 7 / 65 |
| 10 % | S3 | après | 30/30 | 0/1 320 | 34 / 87 |
| 10 % | plus | avant | 11/30 | 114/1 920 | 363 / 398 |
| 10 % | plus | après | 30/30 | 0/1 920 | 363 / 398 |

Aucune graine n'échoue après. Avant, les graines en échec sont celles où le nœud coupé n'a jamais
reçu l'écriture honnête. Les délais « avant » ne portent que sur les graines où `a` n'avait pas
reçu la retirée au moment d'écrire.

### Piles d'une clé capturée, limite à 12

Topologie de S3. `a` écrit une valeur sur chaque entité ; `b` est coupé de 40 à 800 s ; `c` empile
*n* écritures d'après l'horizon sur chaque entité, une toutes les 5 s dès 80 s ; `a` écrit trois
fois par-dessus à 600 s ; révocation à 700 s ; `a` écrit cinq fois à 900 s. 30 graines par case.
Témoin : *n* = 0. Octets : tout ce que les nœuds émettent pendant les 20 dernières minutes.

Sur 1, 3 et 8 entités, à 0 et 10 % de pertes, durée 16 800 s :

- **12 retirées au plus** : les 30 graines convergent, aucune écriture ne manque, avec des nœuds
  hors mode feuille comme ici (en mode feuille, voir L-44).
- **13, 20 et 60** : aucune graine ne converge, et c'est voulu : les trois écritures posées sur la
  pile sont bloquées, et un nœud qui ne les avait pas ne les reçoit pas, qu'il ait été coupé ou non.
  Chaque nœud honnête qui en détient une a été averti (0 blocage non signalé, 0 avis de trop, 0
  écart entre journaux qui ne soit une retirée ou une bloquée). La dernière valeur honnête est la
  même partout et aucune retirée n'est visible.

**Qui les perd.** Sur 8 entités, 30 graines, 24 écritures posées sur les piles par graine. Sans
perte, elles ne manquent qu'à `b`, le nœud coupé (720 manques). À 10 % de pertes, piles de 60 (1 191
manques), des nœuds restés connectés les perdent aussi : `admin` en manque dans 28 graines (les 24
dans 15 graines ; 464 manques), `relais` dans 10 (16 manques), et `b` en reçoit dans les graines 13
et 22, où la pile est arrivée incomplète : sous la première écriture de `a`, deux entités restent
sous la limite en graine 13 (8 et 11 retirées), une en graine 22 (6). Piles de 20 à 10 % : `b` les
perd toutes, et `admin` en manque 3 dans une graine.

**Lenteur.** Sous la limite, l'accord peut être très long sur un lien à 2,4 kbit/s (délai depuis la
reprise de `b`, médiane / maximum, secondes) :

| pile, entités | 0 % de pertes | 10 % de pertes |
|---|---:|---:|
| 12 sur 1 | 253 / 253 | 253 / 283 |
| 12 sur 3 | 703 / 935 | 991 / 1 486 |
| 10 sur 8 | 1 772 / 2 340 | 3 581 / 4 748 |
| 12 sur 8 | 2 395 / 4 039 | 5 371 / 7 564 |

À 4 200 s de durée seulement, des cases à 8 entités paraissent donc ne pas converger. Le témoin à
*n* = 0 s'accorde en 251 à 320 s.

La lenteur vient en bonne part du tampon d'attente. Avec 64 au lieu de 16 (copie jetable, mêmes
graines, 8 entités), toutes les graines convergent et les délais tombent à :

| pile | 0 % de pertes | 10 % de pertes |
|---:|---:|---:|
| 10 | 940 / 1 252 | 441 / 989 |
| 12 | 1 919 / 2 783 | 991 / 1 555 |

Quadrupler les places de l'antichambre, tampon à 16, ne change aucun de ces chiffres.

**Le trafic ne retombe pas toujours au niveau du témoin** (octets des 20 dernières minutes,
médiane / maximum ; témoin : environ 27 000 à 28 000) :

| piles de 13 à 60 | 0 % de pertes | 10 % de pertes |
|---|---:|---:|
| 1 entité | 24 600 à 28 500 | 23 800 à 26 500 / 29 800 |
| 3 entités | 28 800 à 37 000 | 26 300 à 31 000 / 39 800 |
| 8 entités | 35 300 à 67 800 | 30 700 à 93 100 / 311 400 |

Sur 8 entités et des piles de 60, le trafic vient par bouffées qui ne s'éteignent pas : la fenêtre
donne 23 500 à 67 800 octets sans perte selon la durée (4 200 à 67 200 s), et à 10 % de pertes une
médiane de 45 000 à 93 000 et un maximum de 310 000 à 330 000 encore à 67 200 s. Sans perte, ce sont
des trames de réconciliation (étiquette 6) entre journaux qui resteront différents ; à 10 % de
pertes s'y ajoutent des trames composites (étiquette 2), environ 1 % des octets. Un tampon d'attente
à 64 n'y change rien (16 800 s, 8 entités, piles de 60 : 67 800 octets sans perte, médiane 83 700 et
maximum 248 500 à 10 % de pertes).

Essais versionnés :
`captured_key::a_captured_key_pile_of_twenty_is_reported_and_costs_no_lasting_traffic` et son
pendant à 60 (une entité, trois graines, trafic au plus un quart au-dessus du témoin), et
`cut_parents::a_restarted_node_reports_the_write_above_twenty_and_sixty_cut_writes` pour l'avis
redonné au démarrage.

#### Avant et après, sur 8 entités

Même banc, mêmes 30 graines, 16 800 s, tampon à 16 ; octets des 20 dernières minutes, médiane /
maximum. `59d7b219` précède `#694` : rien de `#521`.

| pile | pertes | avant `#694` (`59d7b219`) | avant (`d081b90d`) | après (`be9ea9a1`) |
|---:|---:|---:|---:|---:|
| 20 | 0 % | 541 973 / 545 697 | 40 925 / 40 925 | 40 925 / 40 925 |
| 60 | 0 % | 524 983 / 530 015 | 67 752 / 67 752 | 67 752 / 67 752 |
| 20 | 10 % | 397 432 / 470 387 | 33 605 / 44 455 | 33 605 / 44 455 |
| 60 | 10 % | 565 815 / 925 241 | 92 665 / 357 488 | 93 064 / 311 380 |

Aucune graine ne converge, dans les trois états. Le trafic persistant n'est donc pas apporté par la
réception ni par le redonner, et le blocage de `#694` l'a réduit.

Sur 67 200 s (graines 1 à 3, piles de 20 et 60, 0 et 10 % de pertes), `d081b90d` et `be9ea9a1`
donnent les mêmes octets dans chacune des 56 fenêtres de 20 minutes des douze passes : les bouffées
durent jusqu'au bout dans les deux. La cause est la même, la réconciliation (étiquette 6) entre
journaux qui restent différents, les écritures de `a` posées sur la pile manquant à `b`, et parfois
à des nœuds restés connectés. Sur `59d7b219`, ce n'est pas la même chose : le trafic est continu (de
200 000 à 800 000 octets par fenêtre dans la seconde moitié) et fait surtout d'écritures (étiquette
0) et de demandes de parents (étiquette 1) redites.

**Ce que la réception et le redonner apportent à 12.** 8 entités, piles de 12, 10 % de pertes,
16 800 s, graines 1 à 3, octets des 20 dernières minutes. Sur `d081b90d`, aucune graine ne converge.
`b` n'a aucune des 24 écritures posées sur les piles, sa dernière valeur est fausse sur les 8
entités, et le trafic reste entre 454 000 et 506 000 o. Sur `59d7b219`, de même, entre 399 000 et
504 000 o. Sur `be9ea9a1`, les trois graines convergent, entre 26 900 et 27 800 o.

### Piles de 13 et 20 écrites pendant que `a` écrit (relecture de R2)

S3 à 10 % de pertes, graines 1 à 60 ; `c` écrit *n* fois sur `shared` dès 100 s, toutes les 1,5 s,
et `a` écrit dessus à 146 s. Les pertes retardent parfois la pile.

| pile | pertes | graines avec plus de 12 retirées sous l'écriture de `a` | graines sans convergence |
|---:|---:|---:|---:|
| 13 | 0 % | 60 | 60 |
| 13 | 10 % | 32 | 32 |
| 20 | 0 % | 60 | 60 |
| 20 | 10 % | 27 | 27 |

Ce sont les mêmes graines : la limite seule explique les échecs, et chaque blocage est signalé.

### Autres valeurs de la limite

Mêmes piles et mêmes entités, limite changée dans une copie jetable (les places de l'antichambre la
suivent : 8 fois la limite hors mode feuille), 16 800 s. La limite reste 12.

| limite | piles sans perte d'écriture | piles où les trois écritures posées dessus sont perdues pour des nœuds |
|---:|---|---|
| 8 | 0, 5 | 10, 12, 13, 20, 60 |
| 12 | 0, 5, 10, 12 | 13, 20, 60 |
| 15 | 0, 5, 10, 12, 13 | 20, 60 |

Ce que 12 fait perdre : quand plus de 12 retirées s'empilent avant que la révocation soit connue,
toute écriture honnête posée dessus dans l'intervalle, pour les nœuds qui ne l'avaient pas reçue,
coupés ou non. Hors mode feuille, comme dans ces bancs, les écritures faites après la révocation ne
sont pas perdues ; en mode feuille, un seul voisin peut suffire à les tenir hors du journal (L-44).
La limite change peu le trafic.

### Un nœud d'avant `#521` et un nœud à jour

Deux moteurs sur un lien de 50 ms sans perte, réglages par défaut, quatre heures, l'un compilé
depuis `d081b90d` (vrai ancien code, pas une imitation). Le donneur tient `V`, *n* retirées et `X` ;
le receveur n'a que `V` ; les deux connaissent la révocation. Par heure (120 périodes de 30 s),
octets émis par le donneur et refus du receveur :

| *n* | donneur neuf, receveur ancien | ancien, ancien | refus par heure |
|---:|---:|---:|---:|
| 1 | 59 600 à 61 400 | 36 000 à 36 800 | 166 à 173 |
| 5 | 75 400 à 80 600 | 44 500 à 44 900 | 44 à 45 |
| 12 | 56 300 puis 20 400 | 10 300 puis 5 100 | 27 puis 9 |

Le coût est borné et ne croît pas : au plus 1,5 refus et moins de 400 octets de plus par période. Le
receveur ancien n'obtient jamais `X`, comme avant. Un donneur ancien ne change rien à un receveur
neuf (mêmes octets qu'entre anciens, aucun refus). Entre deux nœuds à jour, le journal est complet
en moins de 2 s. Essai versionné (imitation : la même demande répétée) :
`give_back::a_neighbor_that_refuses_a_cut_write_gets_it_once_per_request_and_never_unasked`.

### Forme compressée

`give_back::a_cut_off_node_gets_cut_writes_and_their_child_in_compressed_frames` : l'écriture posée
dessus arrive compressée, les retirées sont redonnées compressées, la première est gardée à part
puis rangée avec l'autre. Une demande n'a qu'une forme : elle cite déjà des préfixes.

### Classe 0 : Flash et pile, chemin qui redonne compris

**Mesuré** sur émulateur Renode (pas de carte), même machine, même chemin de compilation.
`mesure-taille-classe0.sh`, `mesures-mcu.sh`, et une passe jetable, hors dépôt : le nœud reçoit
12 écritures retirées et l'écriture posée dessus, puis, non feuille, répond à un voisin de même
registre qui les demande par préfixe. Tampon d'attente : réglages de la classe 0.

| classe 0 | corpus | `d081b90d` | `be9ea9a1` | écart |
|---|---|---:|---:|---:|
| Flash du moteur (o, seuil d'alerte 450 000) | sans corpus | 446 456 | 453 180 | +6 724 |
| pic de pile, essai sans passe (o, plafond 24 576) | `20x12` | 22 444 | 22 500 | +56 |
| pic de pile de la passe qui reçoit les retirées (o) | `8x20` | 20 028 | 20 092 | +64 |
| pic de pile de la réception seule (o) | `12x20` et `20x12` | 20 028 | 21 584 | +1 556 |
| pic de pile de l'essai entier avec cette passe (o) | `8x20` | 22 076 | 22 140 | +64 |
| pic de pile en redonnant 12 retirées (o) | `8x20` | sans objet | 15 736 | |

La Flash dépasse le seuil d'alerte (D-250), non bloquant. Sa valeur dépend du dossier des sources :
le même code `be9ea9a1`, construit dans trois dossiers, donne 453 180, 453 848 et 454 544 o. L'écart
avec R2 (454 688 o, même code du moteur, 4 688 o au-dessus du seuil contre 3 180 ici) est de cet
ordre. Sur `d081b90d`, les mêmes demandes ne font rien redonner ; les écarts de ce tableau sont ceux
de la réception et du redonner, `#694` étant déjà dans la base. L'essai entier avec cette passe
n'est donné que pour `8x20`. Toutes les valeurs de pile du tableau restent sous 24 576 o.

## Délai entre deux programmes, mode texte de `mx-node` (#714)

`sh scripts/mesures-714.sh` : deux `mx-node run --json` (`--release`) sur **une seule machine**,
lien UDP chiffré en boucle locale. Un passage est le temps entre l'écriture d'une demande sur
l'entrée de `a` et la lecture de la ligne `data` sur la sortie de `b`, pour une `obs` de nom neuf.
Les passages sont espacés de 100 à 200 ms au hasard, toutes les `flash` puis toutes les `routine`.

**Attendu, écrit avant la mesure** (calculé) : 20 à 40 ms en `flash` ; jusqu'à 100 ms de plus en
`routine`.

**Rien n'est mesuré entre deux machines** : ni réseau, ni radio, ni perte.

**Mesuré** le 2027-01-01, Linux x86_64, 8 cœurs, branche de #714 avant la reprise de `main`
(arbre de `4c62b07d`). La machine **n'était pas au repos** : d'autres travaux y tournaient. Les deux
passages faits sont donnés, 200 écritures par priorité, toutes arrivées : le tableau réunit ces
deux sorties du script, avec le rang du passage et la charge.

| passage | charge sur 1 min, avant et après | priorité | médiane (ms) | p99 (ms) | maximum (ms) |
|---|---|---|---:|---:|---:|
| 1, juste après la compilation | 7,2 et 4,3 | `flash` | 24,7 | 94,5 | 123,0 |
| 1 | 7,2 et 4,3 | `routine` | 29,1 | 40,7 | 41,5 |
| 2 | 5,3 et 4,4 | `flash` | 23,1 | 44,5 | 120,6 |
| 2 | 5,3 et 4,4 | `routine` | 27,4 | 40,1 | 40,6 |

- Médianes : `flash` dans l'attendu ; `routine` 4 ms de plus seulement, sous la borne de 100 ms.
- La queue de `flash` est plus longue que celle de `routine` dans les deux passages. **Supposé**,
  non vérifié : la validation sur disque qu'une `obs` `flash` demande à chaque tour (D-259).
- Deux passages sur une machine chargée : des ordres de grandeur, pas des garanties.

## Tris de `core` hors de l'image de classe 0 (#715)

**Mesuré**, même machine et même dossier des sources avant (`ed74e35f`) et après. Flash :
`mesure-taille-classe0.sh`. Pile : `mesures-mcu.sh`, Renode de l'hôte, cas `8x20`, `12x20` et
`20x12` de graine 1.

| classe 0 | avant | après | écart |
|---|---:|---:|---:|
| Flash du moteur (o, seuil d'alerte 450 000) | 453 392 | 433 584 | -19 808 |
| pic de pile, maximum des trois cas (o, plafond 24 576) | 22 500 | 22 508 | +8 |

Une cible sans système (`target_os = "none"`) prend le chemin compact de `mx_core::ordered` ; les
autres gardent `collect` et les tris de `core`. Temps des deux chemins sur l'hôte, **opérations
isolées** et non un nœud entier, identifiants de 32 o, médiane de 15 séries, en µs (chemin de
`core` → chemin compact) :

| opération | liste | 100 | 10 000 | 100 000 |
|---|---|---:|---:|---:|
| ensemble (`collect` / `extend`) | triée | 0,9 → 5,7 | 109 → 1 318 | 2 144 → 15 054 |
| table (`collect` / `extend`) | triée | 1,1 → 6,6 | 311 → 1 597 | 3 033 → 19 318 |
| liste (`sort` / tri par tas) | triée | 0,3 → 5,8 | 22,6 → 1 410 | 212 → 16 128 |
| paires par clé (`sort_unstable_by_key` / tri par tas) | triée | 0,5 → 7,1 | 66,7 → 1 616 | 798 → 18 985 |
| ensemble (`collect` / `extend`) | inversée | 0,9 → 3,7 | 120 → 515 | 1 218 → 5 272 |
| table (`collect` / `extend`) | inversée | 1,2 → 3,8 | 166 → 502 | 1 981 → 5 824 |
| liste (`sort` / tri par tas) | inversée | 0,3 → 5,0 | 27,6 → 1 252 | 285 → 15 434 |
| paires par clé (`sort_unstable_by_key` / tri par tas) | inversée | 0,6 → 6,0 | 82,5 → 1 502 | 1 122 → 19 795 |
| ensemble (`collect` / `extend`) | au hasard | 3,9 → 4,9 | 719 → 1 301 | 8 659 → 17 737 |
| table (`collect` / `extend`) | au hasard | 4,3 → 5,1 | 869 → 1 436 | 10 996 → 18 862 |
| liste (`sort` / tri par tas) | au hasard | 3,2 → 5,5 | 645 → 1 612 | 7 733 → 21 481 |
| paires par clé (`sort_unstable_by_key` / tri par tas) | au hasard | 3,7 → 6,5 | 735 → 1 924 | 8 838 → 25 296 |

Le chemin compact est toujours plus lent, jusqu'à plusieurs dizaines de fois sur une grande liste
déjà triée. Une cible sans système qui aurait beaucoup de données le paierait. Ces temps ne disent
rien de ceux d'un Cortex-M4.

## Démonstration : la même coupure avec et sans mx (#608)

Deux serveurs `taky`, un par site, et entre les deux sites **le même réseau Docker dans les trois
cas** (`lien-cd`, `10.214.3.0/24`), coupé par `netem` (100 % de pertes aux deux bouts).

| Cas | Entre les deux sites | Pourquoi ce montage est réaliste |
|---|---|---|
| S1, diffusion simple | une passerelle par site envoie à l'autre chaque position, une fois, en datagramme UDP ; aucune mémoire, aucun renvoi | c'est la diffusion de positions CoT sur UDP : ce qui est perdu attend l'envoi suivant de son auteur |
| S2, relais honnête | un petit relais relié aux deux `taky` en TLS ; il garde la dernière version de chaque objet (heure CoT la plus récente), sonde chaque serveur toutes les 5 s, se reconnecte après 12 s de silence et renvoie à chaque côté ce qui lui manque | c'est ce qu'un intégrateur écrirait : `taky` rend ses objets à la connexion, il suffit de se reconnecter et de fusionner |
| M, mx | la chaîne `a – b – c – d – e` de la démonstration | le code du commit mesuré ; `59e00001` contient `main` à `f62e6e09`, `9ae7ba2c` précède `#720`, `#728`, `#735` et `#737` |

mx traverse trois liens et deux relais d'un `taky` à l'autre, les cas sans mx un seul lien. S1 passe
en clair et sans authentification ; S2 en TLS ; mx en trames scellées.

Un tour joue les trois cas dans un ordre tiré au hasard, avec la même durée de coupure demandée (90
à 119 s, tirée par tour). La coupure réelle est plus longue de quelques secondes (contrôles faits
avant le rétablissement) ; chaque passage l'écrit désormais. Chaque passage part d'une pile neuve.
Avant la coupure, un objet de chaque site et un repère commun sont posés et l'accord des deux `taky`
attendu. Instants comptés depuis la coupure : +10 s un objet `a1` sur le site a et `d1` sur le site
d ; +20 s le repère modifié sur a ; +30 s le même repère modifié sur d (la dernière modification) ;
+40 s un objet de chaque site, `r-a` et `r-d`, **renvoyés** 60 s après le retour du lien. La fin du
passage est 180 s après le retour.

Octets : « passés » sont ceux sortis des interfaces, comptés pareil dans les trois cas ; ce qu'un
montage tente en vain pendant la coupure n'y est pas. « Émis » sont ceux arrivés à un filtre `tc`
placé avant `netem` : **un minimum** pendant la coupure, dans les trois cas, car après environ 30 s
le noyau ne trouve plus l'adresse du voisin (ARP) et retient les paquets avant le filtre (essai : S1
envoie environ 3 300 o, « émis » en donne 2 302).

### Attendu, écrit avant la première mesure

Les nombres d'objets manquants comptent les couples (site, objet) faux ou absents.

| Mesure | S1 | S2 | M |
|---|---|---|---|
| Manquants 55 s après le retour (avant le renvoi) | 5 | 0 | 0 à 3 : mx peut ne pas avoir fini |
| Manquants 180 s après le retour | 3 : `a1`, `d1`, le repère | 0 | 0 |
| Retour à un état commun (`a1`, `d1`, repère) | jamais | 10 s au plus | médiane de 20 à 60 s, 90 s au plus : **moins bon que S2** |
| Repère final identique sur les deux sites | non | oui, celui de d | oui, celui de d |
| Octets sur `lien-cd` | les plus bas | plus que S1 | plus que S1 |

Contre S2 sur les octets, le pari est faible : mx plus bas sur le seul `lien-cd` (le relais sonde
toutes les 5 s), plus haut en comptant ses quatre liens.

### Mesuré : deux séries, 6 passages par montage, médiane (étendue)

Mesuré sur conteneurs, une seule machine, ni radio ni terrain. La série `9ae7ba2c` précède le relevé
de la coupure réelle et des octets émis.

| Mesure | S1 `59e00001` | S2 `59e00001` | M `59e00001` | S1 `9ae7ba2c` | S2 `9ae7ba2c` | M `9ae7ba2c` |
|---|---|---|---|---|---|---|
| Manquants 55 s après le retour | 5 | 0 | 0 | 5 | 0 | 0 |
| Manquants 180 s après le retour | 3 | 0 | 0 | 3 | 0 | 0 |
| Retour à un état commun | jamais 6 sur 6 | 1,5 (1,0 à 2,0) s | 33,5 (24,8 à 43,5) s | jamais 6 sur 6 | 1,4 (1,1 à 2,2) s | 39,2 (23,4 à 44,6) s |
| Repère final identique | 0 sur 6 | 6 sur 6 | 6 sur 6 | 0 sur 6 | 6 sur 6 | 6 sur 6 |
| Coupure réelle | 119,8 (102,7 à 126,8) s | 119,7 (101,6 à 126,6) s | 118,8 (102,7 à 127,0) s | non relevée | non relevée | non relevée |
| Octets passés sur `lien-cd` | 876 (834 à 918) | 37 768 (37 722 à 38 133) | 11 622 (10 714 à 12 465) | 834 | 37 726 (37 721 à 38 543) | 12 192 (10 678 à 13 582) |
| Octets émis (au moins) sur `lien-cd` | 2 302 (2 260 à 3 050) | 48 463 (47 572 à 49 315) | 13 410 (12 856 à 14 278) | non mesurés | non mesurés | non mesurés |
| Octets passés, tous les liens | 876 (834 à 918) | 37 768 (37 722 à 38 133) | 62 518 (61 611 à 67 665) | 834 | 37 726 (37 721 à 38 543) | 61 760 (58 888 à 64 599) |
| Octets émis (au moins), tous les liens | 2 302 (2 260 à 3 050) | 48 463 (47 572 à 49 315) | 64 494 (63 351 à 69 478) | non mesurés | non mesurés | non mesurés |

**Attendu**, jugé sur les octets passés (les émis ne sont que des minimums) : aucun écart hors des
bornes, dans les deux séries. **mx perd** contre S2 sur le retour, plus long à chaque passage, et
sur les octets passés par l'ensemble de ses liens, à chaque passage aussi ; il en passe plus que S1.
**D'une série à l'autre, aucun gain n'est établi** : les étendues du retour de mx se chevauchent,
les coupures tirées diffèrent, et D-271 et D-272 visent les alertes `Flash`, pas ces positions.

**Émis moins passés ne mesure pas la perte.** S1 perd 6 positions sur 8, alors que cet écart vaut
63 % de ses « émis ». Aux « émis » manque ce que le noyau retient, d'une ampleur non mesurée pour S2
et mx ; et sans aucune coupure le filtre compte déjà plus que l'interface en TCP, de 2,5 % (2 ko) à
4,4 % (2 Mo), essai à part au même commit.

Chaque série publiée : 3 blocs de 2 tours, aucun refait. Charge au plus 3,55 (`59e00001`) et 3,51
(`9ae7ba2c`), mémoire disponible au moins 12 760 et 12 340 Mio. **Non publiés** : deux séries de 15
passages d'avant ces règles (charge jusqu'à 18,6 ; arrêt faute de mémoire) et, au `59e00001` juste
avant sa série, un passage par montage refusé par le garde de charge (7,79, code 4) : retour de mx
37,4 s, de S2 2,0 s, jamais pour S1. Sur 6 passages, le p99 est le maximum.

**Limites.** Personne n'écrit pendant les 60 s qui suivent le retour : la relance sur réception
(D-260) ne joue donc pas pour mx. Le « jamais » de S1 vient de ce que `a1`, `d1` et le repère ne
sont pas renvoyés. Le temps de retour ne lit que les deux `taky` ; `b`, `c` et `e` ne sont lus qu'à
la fin, sur le seul repère. **Non établi** : TAK Server et sa fédération, la radio, les pertes
partielles, d'autres coupures, plus d'objets, un autre réglage de S2.
