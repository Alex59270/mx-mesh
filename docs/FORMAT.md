# Spécification normative du format sur le fil v1 (`mx`)

> **Statut** : spécification normative du format v1 (D-095, gel de la tranche 2).
> **Objet** : définir octet par octet l'encodage, le hachage, les arbres de Merkle,
> la vérification Ed25519, les formes canonique et compressée, leur résolution et les
> opérations du registre de clés, afin qu'une implémentation indépendante dans tout
> langage puisse produire, décoder et vérifier le format v1 sans lire le code Rust.

Le vocabulaire suit [`GLOSSARY.md`](../GLOSSARY.md). Les choix qui fondent ces règles
vivent dans [`docs/DECISIONS.md`](DECISIONS.md).

---

## 1. Portée, conventions et règles générales

### 1.1 Conventions de notation

- `a ‖ b` désigne la concaténation directe des suites d'octets `a` et `b`, **sans
  séparateur ni préfixe de longueur**.
- `0x..` note un octet ou une suite d'octets en hexadécimal (minuscules pour les
  chaînes de texte normatives).
- Les entiers CBOR et la taille de lot `N` dans le message de signature de racine sont
  encodés en **gros-boutiste** (*big-endian*).
- Les représentations internes d'Ed25519 (points compressés et scalaires) suivent le
  **petit-boutiste** (*little-endian*) de la RFC 8032.
- Abréviations de types CBOR utilisées dans les tableaux :
  - `uint` : entier non signé CBOR (type majeur `0`) ;
  - `nint` : entier strictement négatif CBOR (type majeur `1`) ;
  - `bstr` / `bstr(k)` : chaîne d'octets CBOR de longueur définie (exactement `k` octets
    de données quand `k` est précisé) ;
  - `tstr` : chaîne UTF-8 CBOR de longueur définie ;
  - `array` / `array(k)` : tableau CBOR de longueur définie (`k` éléments) ;
  - `map` / `map(k)` : table CBOR de longueur définie (`k` paires clé-valeur).

### 1.2 Versions et principe de sûreté

Le format distingue deux numéros de version indépendants :

1. **Version d'opération** : premier élément de la forme canonique d'une opération.
   Vaut `1`. Entre dans le calcul de l'`OpId`.
2. **Version d'enveloppe** : premier élément de toute enveloppe sur le fil (formes `0`
   à `5`). Vaut `1`. N'entre pas dans l'`OpId`.

**Règle de sûreté (forme canonique vs forme compressée).** L'identifiant d'opération
(`OpId`), la racine de lot, les preuves d'inclusion et toutes les signatures portent
**toujours sur la forme canonique** complète de l'opération. Les formes compressées
(`3`, `4`, `5`) ne compressent que les octets sur le fil : le récepteur reconstruit la
forme canonique à partir de ses références locales avant de calculer l'`OpId` et de
vérifier la signature. Une résolution fausse ne produit jamais une opération acceptée à
tort : elle échoue à la vérification cryptographique.

---

## 2. Encodage CBOR canonique

Tout objet CBOR du format v1 (enveloppes, opérations, et contenus définis par `mx`
tels que les opérations de registre) utilise l'encodage déterministe de la
**RFC 8949 §4.2**, appelé ici **forme canonique**.

### 2.1 Types majeurs admis

| Type majeur | 3 bits de poids fort | Valeur admise | Règle normative |
|---|---|---|---|
| `0` (`uint`) | `0x00` | Entier non signé `0 ..= 2^64 - 1` | Forme minimale (§2.2) |
| `1` (`nint`) | `0x20` | Entier strictement négatif `-1 - n`, avec `n` ∈ `0 ..= 2^64 - 1` | Forme minimale (§2.2) |
| `2` (`bstr`) | `0x40` | Chaîne d'octets de longueur définie `len` | En-tête minimal + `len` octets bruts |
| `3` (`tstr`) | `0x60` | Chaîne UTF-8 valide de longueur définie `len` en octets | En-tête minimal + `len` octets UTF-8 |
| `4` (`array`) | `0x80` | Tableau de longueur définie `len` | En-tête minimal + `len` valeurs canoniques |
| `5` (`map`) | `0xa0` | Table de longueur définie `len` | Clés uniques triées (§2.3) |
| `7` (simple) | `0xe0` | Uniquement `false` (`0xf4`), `true` (`0xf5`), `null` (`0xf6`) | 1 octet fixe |

### 2.2 Encodage minimal d'un en-tête CBOR

Pour un type majeur `M ∈ {0x00, 0x20, 0x40, 0x60, 0x80, 0xa0}` et un argument entier
non signé `arg` (`0 ..= 2^64 - 1`), l'unique encodage valide est le plus court :

| Plage de `arg` | En-tête CBOR | Taille d'en-tête |
|---|---|---|
| `0 ..= 23` | `[M \| arg]` | 1 o |
| `24 ..= 255` | `[M \| 24, arg as u8]` | 2 o |
| `256 ..= 65 535` | `[M \| 25, arg as u16 BE]` | 3 o |
| `65 536 ..= 2^32 - 1` | `[M \| 26, arg as u32 BE]` | 5 o |
| `2^32 ..= 2^64 - 1` | `[M \| 27, arg as u64 BE]` | 9 o |

### 2.3 Tri des clés de table (`map`)

Dans toute `map`, les clés sont **uniques** et ordonnées par **ordre lexicographique
strictement croissant octet par octet de leur encodage CBOR canonique** (RFC 8949
§4.2.1). Par exemple, pour les clés entières `0`, `1`, `2`, leurs encodages canoniques
sont `0x00`, `0x01`, `0x02` (`0x00 < 0x01 < 0x02`).

### 2.4 Formes interdites, profondeur et décodage strict

Sont **rejetés** au décodage :

- tous les nombres flottants (`f16`, `f32`, `f64`, informations additionnelles `25..=27`
  du type majeur `7`) ;
- toutes les étiquettes CBOR (*tags*, type majeur `6`) ;
- toutes les longueurs indéfinies (information additionnelle `31` sur `bstr`, `tstr`,
  `array`, `map`) et le code `break` (`0xff`) ;
- `undefined` (`0xf7`) et toute valeur simple autre que `false` (`0xf4`), `true`
  (`0xf5`) et `null` (`0xf6`) ;
- tout entier ou toute longueur encodé sur plus d'octets que sa forme minimale (§2.2) ;
- toute clé de `map` en double ou non triée selon §2.3 ;
- toute chaîne `tstr` contenant une séquence UTF-8 invalide ;
- tout octet résiduel après la fin de la valeur CBOR de premier niveau.

**Profondeur maximale.** `MAX_DEPTH = 32` :

- tout scalaire (`uint`, `nint`, `bstr`, `tstr`, `bool`, `null`) a la profondeur `0` ;
- un conteneur (`array` ou `map`) vide a la profondeur `1` ;
- un `array` non vide a la profondeur `1 + max(profondeur(élément))` ;
- une `map` non vide a la profondeur `1 + max(max(profondeur(clé), profondeur(valeur)))`.

Toute valeur dont la profondeur dépasse `32` est rejetée à l'encodage comme au
décodage (dès l'ouverture du conteneur fautif).

**Règle d'acceptation stricte au décodage.** Une suite d'octets `B` est un CBOR
canonique valide si et seulement si elle se décode sans erreur en une valeur `V`
respectant les règles ci-dessus **et** que le ré-encodage canonique de `V` produit
exactement `B`, octet par octet.

---

## 3. Types primitifs du domaine

### 3.1 Nom d'entité (`EntityName`)

Encodé en CBOR comme `tstr`. Syntaxe obligatoire :

```text
/<theatre>/<cell>/<class>/<type>/<id>
```

Règles normatives :

1. Commence obligatoirement par `/` (`0x2f`).
2. Comporte exactement **5 segments** séparés par `/` (donc exactement 5 caractères `/`
   dans toute la chaîne).
3. Chaque segment vérifie l'expression régulière ASCII `[a-z0-9_-]{1,64}` (minuscules
   ASCII uniquement ; majuscules, espaces et caractères hors ASCII interdits).
4. Longueur totale du texte complet, les 5 `/` compris : **`MAX_NAME_LEN = 40` octets**
   au plus. (Un nom valide a donc entre `12` et `40` octets — le plus court étant
   `/a/b/obs/c/d`, soit `12` octets — et son en-tête CBOR `tstr` fait `1` octet pour
   `12..=23` octets ou `2` octets pour `24..=40` octets.)
5. Le troisième segment (`class`, indice 2 à partir de 0) est exactement `"obs"`,
   `"state"` ou `"order"`.
6. La cellule `_mx` (deuxième segment, indice 1) est réservée aux opérations de
   registre (§10). Le nom de théâtre d'un registre est donc borné à `8` octets
   (constante interne `MAX_THEATRE_LEN = 8` dans `mx-registry`, non exportée
   publiquement), car `/{theatre}/_mx/state/key/{16 hex}` fait `theatre.len() + 32`
   octets (`<= 40`).
7. **Clé Zenoh associée** : le texte du nom d'entité sans son `/` initial (conversion
   bijective, utilisée uniquement hors du protocole de trame de `mx`).

### 3.2 Classe (`DataClass`) et priorité (`Priority`)

Les deux énumérations sont encodées en `uint` (1 octet CBOR : `0x00`, `0x01` ou `0x02`).
Tout autre entier est rejeté au décodage.

| Type | Valeur | Segment textuel | Code sur le fil (`uint`) | Remarque |
|---|---|---|---|---|
| `DataClass` | `Obs` | `"obs"` | `0` (`0x00`) | Hors DAG, `parents` vide, contenu opaque |
| `DataClass` | `State` | `"state"` | `1` (`0x01`) | DAG par entité, CRDT, sous garde |
| `DataClass` | `Order` | `"order"` | `2` (`0x02`) | Décodable en CBOR ; **rejetée à l'ingestion** |
| `Priority` | `Routine` | — | `0` (`0x00`) | Priorité la plus basse |
| `Priority` | `Immediate` | — | `1` (`0x01`) | Passe avant `Routine` |
| `Priority` | `Flash` | — | `2` (`0x02`) | Priorité maximale (`Routine < Immediate < Flash`) |

### 3.3 Horodatage logique hybride (`Hlc`)

Un `Hlc` est un entier non signé de 64 bits composé par décalage binaire :

```text
raw: u64 = (unix_ms << 16) | counter
```

- **48 bits de poids fort** (`raw >> 16`) : temps physique en millisecondes Unix
  (`0 ..= 2^48 - 1`).
- **16 bits de poids faible** (`raw & 0xFFFF`) : compteur logique (`0 ..= 65 535`).
- **Encodage CBOR** : `uint` standard sous sa forme la plus courte (`1` à `9` octets ;
  une date courante en 2026 dépasse `2^32 - 1` après décalage de 16 bits et s'encode
  donc sur 9 octets : `0x1b` suivi de `raw` en `u64` gros-boutiste).

**Règles d'avancement et de dérive :**

- Plafond de dérive par défaut à la réception : `DEFAULT_MAX_DRIFT_MS = 5 000` ms. Une
  opération reçue dont `(remote >> 16) > now_ms + max_drift_ms` (addition saturée) est
  rejetée.
- Événement local ou réception : le successeur d'une valeur `seen` au temps physique
  `physical = now_ms << 16` est `max(seen + 1, physical)`. Quand le compteur 16 bits
  vaut `0xFFFF`, l'ajout de `1` avance la milliseconde de `1` et remet le compteur à
  `0`. Seul `u64::MAX` échoue (`Exhausted`).
- Ordre total de départage entre opérations : `(hlc, author, OpId)` (comparaisons en
  octets non signés).

---

## 4. Hachage SHA-256 et séparation de domaine

Toutes les empreintes et hachages du format v1 reposent sur **SHA-256** (FIPS 180-4)
avec séparation de domaine par préfixe ASCII :

```text
domain_hash(contexte, partie_0, partie_1, ...) =
    SHA-256(contexte_ascii ‖ partie_0 ‖ partie_1 ‖ ...)
```

La concaténation est **directe** : il n'y a ni octet nul `0x00` ni préfixe de longueur
entre le contexte et les parties. Aucun des 8 contextes ASCII ci-dessous n'est préfixe
d'un autre ; les contextes de signature sont transmis tels quels à Ed25519 (qui hache
en interne par SHA-512 selon la RFC 8032).

### Table normative des 8 contextes et dérivations

| # | Contexte ASCII | Octets | Construction exacte | Sortie | Usage |
|---|---|---|---|---|---|
| 1 | `"mx/v1/op-id"` | 11 | `SHA-256("mx/v1/op-id" ‖ cbor_canonique(op))` | 32 o | `OpId` |
| 2 | `"mx/v1/merkle-leaf"` | 17 | `SHA-256("mx/v1/merkle-leaf" ‖ OpId)` | 32 o | Feuille d'arbre de Merkle |
| 3 | `"mx/v1/merkle-node"` | 17 | `SHA-256("mx/v1/merkle-node" ‖ gauche(32 o) ‖ droite(32 o))` | 32 o | Nœud interne d'arbre de Merkle |
| 4 | `"mx/v1/sig-op"` | 12 | `M = "mx/v1/sig-op" ‖ OpId` | 44 o (message signé) | Signature unitaire (formes `0`, `3`) |
| 5 | `"mx/v1/sig-batch-root"` | 20 | `M = "mx/v1/sig-batch-root" ‖ N_be32(4 o) ‖ racine(32 o)` | 56 o (message signé) | Signature de racine de lot (formes `1`, `2`, `4`, `5`) |
| 6 | `"mx/v1/key-name"` | 14 | `SHA-256("mx/v1/key-name" ‖ cle_publique(32 o))[0..8]` | 8 o (16 hex min.) | `KeyFingerprint` (segment 4 du nom de registre) |
| 7 | `"mx/v1/author-fp"` | 15 | `SHA-256("mx/v1/author-fp" ‖ cle_publique(32 o))[0..4]` | 4 o | `AuthorFingerprint` (formes `3`, `4`, `5`) |
| 8 | `"mx/v1/name-id"` | 13 | `SHA-256("mx/v1/name-id" ‖ nom_complet_utf8)[0..8]` | 8 o | `ShortNameId` (`/` initial compris, formes `3`, `4`, `5`) |
| — | *(sans hachage)* | — | `OpId[0..16]` | 16 o | `ParentPrefix` (formes `3`, `4`, `5`) |

> **Remarque.** `KeyFingerprint` (`"mx/v1/key-name"`) et `AuthorFingerprint`
> (`"mx/v1/author-fp"`) utilisent deux contextes distincts : les 4 premiers octets de
> `KeyFingerprint` ne sont **pas** égaux à `AuthorFingerprint`.

---

## 5. Forme canonique d'une opération (`Operation`)

Une opération sous sa forme canonique est un **tableau CBOR de longueur définie 8**
(`0x88` en tête) :

| Indice | Champ | Type CBOR | Encodage exact | Taille sur le fil |
|---|---|---|---|---|
| `0` | `version` | `uint` | Toujours `1` (`0x01`) | 1 o |
| `1` | `id` | `tstr` | Nom d'entité complet (`12..=40` o UTF-8, §3.1) | 13 ..= 42 o |
| `2` | `parents` | `array` | `0..=3` éléments, chacun `bstr(32)` (`0x58 0x20` + 32 o) | 1 + 34 × `len` o (`1`, `35`, `69` ou `103` o) |
| `3` | `hlc` | `uint` | Valeur brute `u64` de l'HLC (§3.3) | 1 ..= 9 o |
| `4` | `author` | `bstr(32)` | Clé publique Ed25519 de l'auteur (`0x58 0x20` + 32 o) | 34 o |
| `5` | `class` | `uint` | `0` (`obs`), `1` (`state`) ou `2` (`order`) | 1 o |
| `6` | `priority` | `uint` | `0` (`Routine`), `1` (`Immediate`) ou `2` (`Flash`) | 1 o |
| `7` | `payload` | `bstr` | Contenu de l'opération (en-tête minimal + octets) | 1 ..= 9 + `len` o |

### Règles de validité d'une opération

Un décodeur **doit** rejeter une opération si l'une des règles suivantes est violée :

1. La structure n'est pas un CBOR canonique (§2) ou n'est pas un `array` dont le premier
   élément est `uint`.
2. `version != 1` (la version est vérifiée **avant** la forme des champs suivants).
3. Le tableau n'a pas exactement 8 éléments ou un champ n'a pas le type/longueur requis.
4. `id` viole la syntaxe `EntityName` (§3.1).
5. `class` ou `priority` porte un code hors `{0, 1, 2}`.
6. `class` diffère du segment `class` de `id`.
7. `class == obs` et `parents` n'est pas vide.
8. `parents.len() > MAX_PARENTS` (`MAX_PARENTS = 3`). Au-delà de 3 têtes à fusionner,
   l'écrivain enchaîne des opérations de fusion en cascade d'au plus 3 parents chacune.
9. `parents` n'est pas en ordre **strictement croissant** octet par octet (`parents[i] <
   parents[i + 1]` en comparaison lexicographique non signée ; aucun doublon admis).
   Le décodeur **ne trie jamais** les parents à la réception.

**Identifiant d'opération.** Une fois décodée (ou encodée en forme canonique `op_bytes`),
son identifiant est :

```text
OpId = SHA-256("mx/v1/op-id" ‖ op_bytes)
```

L'`OpId` est toujours recalculé localement et ne figure jamais comme champ de
l'opération.

---

## 6. Arbre de Merkle et preuves d'inclusion (RFC 9162)

Les lots (formes `1`, `2`, `4`, `5`) authentifient une suite ordonnée de `N` opérations
(`1 <= N <= MAX_BATCH_OPS`, avec `MAX_BATCH_OPS = 1 024`) par la racine d'un arbre de
Merkle conforme à la **RFC 9162 §2.1 et §2.1.3**, avec les hachages séparés par domaine
du §4 :

```text
leaf(op_id)       = SHA-256("mx/v1/merkle-leaf" ‖ op_id)
node(left, right) = SHA-256("mx/v1/merkle-node" ‖ left ‖ right)
```

### 6.1 Calcul de la racine d'un lot de `N` feuilles (`1 <= N <= 1 024`)

Soit `L[0..N]` le tableau des `N` feuilles `leaf(OpId_i)` :

- Si `N == 1` : `root(L[0..1]) = L[0]`, preuve d'inclusion `siblings = []`.
- Si `N >= 2` : soit `k` la **plus grande puissance de 2 strictement inférieure à `N`**
  (équivalent à `k = ceil(N / 2).next_power_of_two()`, soit par exemple `k = 1` pour
  `N = 2`, `k = 2` pour `N = 3`, `k = 4` pour `N = 5`, `k = 8` pour `N = 10`, `k = 32`
  pour `N = 50`). Alors :
  ```text
  root(L[0..N]) = node(root(L[0..k]), root(L[k..N]))
  ```

Aucun nœud impair n'est jamais dupliqué : `[A, B, C]` et `[A, B, C, C]` ont toujours
des racines distinctes.

### 6.2 Ordre et longueur d'une preuve d'inclusion (`proof_path_len`)

Une preuve d'inclusion pour la feuille à l'indice `position` (`0 <= position < N`) dans
un lot de taille `N` (`1 <= N <= 1 024`) est une liste `siblings` de hachages de 32
octets, ordonnée **de la feuille vers la racine** (du frère le plus proche au plus
éloigné).

La longueur exacte attendue de `siblings` est donnée par :

```text
fonction proof_path_len(position: u32, N: u32) -> Option<usize>:
    si N == 0 ou N > 1024 ou position >= N:
        retourner Aucun
    pos  <- position
    size <- N
    len  <- 0
    tant que size > 1:
        k <- plus grande puissance de 2 strictement inférieure à size
        si pos < k:
            size <- k
        sinon:
            pos  <- pos - k
            size <- size - k
        len <- len + 1
    retourner Quelque(len)
```

Tout décodage ou ouverture dont `siblings.len() != proof_path_len(position, N)` est
rejeté.

### 6.3 Reconstruction de la racine depuis une preuve (`root_from_proof`)

Algorithme normatif conforme à la RFC 9162 §2.1.3.2 :

```text
fonction root_from_proof(op_id: [u8; 32], position: u32, N: u32, siblings: &[[u8; 32]]) -> Option<[u8; 32]>:
    si proof_path_len(position, N) != Quelque(siblings.len()):
        retourner Aucun
    at   <- position
    last <- N - 1
    acc  <- leaf(op_id)
    pour chaque sibling dans siblings:
        si last == 0:
            retourner Aucun
        si (at & 1) == 1 ou at == last:
            acc <- node(sibling, acc)
            tant que (at & 1) == 0 et at != 0:
                at   <- at >> 1
                last <- last >> 1
        sinon:
            acc <- node(acc, sibling)
        at   <- at >> 1
        last <- last >> 1
    si last != 0:
        retourner Aucun
    retourner Quelque(acc)
```

### 6.4 Message signé de la racine de lot

La signature d'un lot (formes `1`, `2`, `4`, `5`) porte sur exactement **56 octets** :

```text
M_lot = "mx/v1/sig-batch-root" (20 o) ‖ N en u32 gros-boutiste (4 o) ‖ racine (32 o)
```

Inclure `N` dans le message signé lie la signature à la taille exacte du lot.

---

## 7. Règle de vérification Ed25519 (`verify_strict`)

Les bibliothèques Ed25519 divergent sur les points d'ordre faible, les encodages non
canoniques et l'équation avec ou sans cofacteur. Pour garantir la convergence entre
implémentations indépendantes, `mx` v1 impose la **vérification stricte** (équivalente à
`VerifyingKey::verify_strict` d'`ed25519-dalek` 3.x, D-079, D-083).

### 7.1 Contrôles normatifs

Étant donnés une clé publique `A` (32 o), un message `M` (suite d'octets arbitraire) et
une signature `sig = R (32 o) ‖ S (32 o)` (64 o), la signature est **valide** si et
seulement si **toutes** les conditions suivantes tiennent :

1. **Clé publique `A` canonique sur Ed25519** : les 32 octets encodent canoniquement un
   point `A` de la courbe Ed25519 au sens strict : la coordonnée `y` (255 bits
   petit-boutistes) satisfait `y < p = 2^255 - 19`, `x` existe dans `GF(p)`, et si
   `x == 0`, le bit de signe (bit de poids fort de l'octet 31) vaut `0`.
2. **`A` n'est pas d'ordre faible** : `A` ne figure pas parmi les 8 points du
   sous-groupe de torsion d'ordre divisant 8 (`[8]A != O`, où `O` est l'identité).
3. **Point `R` canonique et non d'ordre faible** : les 32 premiers octets de `sig`
   encodent canoniquement un point `R` sur Ed25519 selon la même règle que `A`, **et**
   `[8]R != O` (refus des 8 points d'ordre faible).
4. **Scalaire `S` canonique** : les 32 derniers octets de `sig`, lus comme entier non
   signé petit-boutiste, satisfont strictement `0 <= S < L`, où `L` est l'ordre du
   sous-groupe premier :
   ```text
   L = 2^252 + 27742317777372353535851937790883648493
     = 0x1000000000000000000000000000000014def9dea2f79cd65812631a5cf5d3ed
   ```
5. **Équation de vérification sans cofacteur** : avec
   `k = SHA-512(R_bytes ‖ A_bytes ‖ M) mod L` (hachage interprété en petit-boutiste),
   l'égalité exacte dans le groupe de la courbe tient **sans multiplication par 8** :
   ```text
   [S]B == R + [k]A
   ```
   (où `B` est le point de base standard de la RFC 8032). La vérification avec cofacteur
   `[8][S]B == [8]R + [8][k]A` et la règle ZIP-215 sont **interdites**.

**Les 8 points d'ordre faible refusés (pour `A` comme pour `R`) :**

| # | Encodage canonique (32 octets en hexadécimal) | Ordre |
|---|---|---|
| 1 | `0100000000000000000000000000000000000000000000000000000000000000` | 1 (identité) |
| 2 | `ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f` | 2 |
| 3 | `0000000000000000000000000000000000000000000000000000000000000000` | 4 |
| 4 | `0000000000000000000000000000000000000000000000000000000000000080` | 4 |
| 5 | `c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a` | 8 |
| 6 | `c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa` | 8 |
| 7 | `26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05` | 8 |
| 8 | `26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85` | 8 |

### 7.2 Vérification groupée (`open_all`)

Lorsqu'une implémentation vérifie plusieurs enveloppes en un appel (vérification
groupée), elle **doit** produire pour chaque enveloppe le verdict exact de la
vérification stricte ci-dessus. En particulier, les combinaisons linéaires de type
`verify_batch` qui multiplient par le cofacteur ou annulent une composante de torsion
`T` sur un point `R = rB + T` sont **interdites** : `mx` vérifie chaque signature une à
une par `verify_strict`.

### 7.3 Conformité aux vecteurs 100 à 111 de l'errata RFC 8032

Toute implémentation conforme **doit** passer les 12 vecteurs 100 à 111 de l'errata de
la RFC 8032 (tirés de *Taming the many EdDSAs* et commités dans
[`crates/mx-crypto/src/unit.rs`](../crates/mx-crypto/src/unit.rs)) avec les verdicts
suivants — **seul le vecteur 103 est accepté** :

| Vecteur | Cas testé | Verdict exigé |
|---|---|---|
| `100` | `S = 0`, `A` et `R` d'ordre faible | Refusé |
| `101` | `A` d'ordre faible seul | Refusé |
| `102` | `R` d'ordre faible seul | Refusé |
| **`103`** | **`A` et `R` mixtes (ordre complet non exigé, équation sans cofacteur satisfaite)** | **Accepté** |
| `104` | `A` et `R` mixtes : satisfait avec cofacteur, échoue sans cofacteur | Refusé |
| `105` | Échoue avec cofacteur si `k` est pré-réduit, échoue sans cofacteur | Refusé |
| `106` | `S > L` | Refusé |
| `107` | `S >> L` non canonique | Refusé |
| `108` | `R` non canonique (réduit pour le hachage) | Refusé |
| `109` | `R` non canonique (non réduit pour le hachage) | Refusé |
| `110` | `A` non canonique (réduit pour le hachage) | Refusé |
| `111` | `A` non canonique (non réduit pour le hachage) | Refusé |

---

## 8. Enveloppes canoniques (formes `0`, `1`, `2`)

Toute enveloppe sur le fil est un tableau CBOR canonique commençant par deux `uint` :
`[version_enveloppe, forme, ...]`. Au décodage, `version_enveloppe` (doit valoir `1`)
puis `forme` sont jugées **avant** la structure des champs suivants.

### 8.1 Forme `0` — Signature unitaire (`Envelope::Unit`)

Tableau CBOR de **4 éléments** (`0x84`) :

| Indice | Champ | Type CBOR | Encodage exact | Taille |
|---|---|---|---|---|
| `0` | `envelope_version` | `uint` | `1` (`0x01`) | 1 o |
| `1` | `form` | `uint` | `0` (`0x00`) | 1 o |
| `2` | `op` | `array(8)` | Forme canonique de l'opération (§5) | variable |
| `3` | `signature` | `bstr(64)` | Signature Ed25519 (`0x58 0x40` + 64 o) | 66 o |

**Vérification :** calculer `id = OpId(op)` (§5), puis vérifier strictement (§7)
`signature` sous `op.author` sur le message de 44 octets `"mx/v1/sig-op" ‖ id`.

### 8.2 Forme `1` — Lot entier (`Envelope::Batch`)

Tableau CBOR de **4 éléments** (`0x84`) :

| Indice | Champ | Type CBOR | Encodage exact | Taille |
|---|---|---|---|---|
| `0` | `envelope_version` | `uint` | `1` (`0x01`) | 1 o |
| `1` | `form` | `uint` | `1` (`0x01`) | 1 o |
| `2` | `ops` | `array(N)` | `1 <= N <= 1 024` opérations canoniques (`array(8)`) | en-tête (1..=3 o) + somme des `op` |
| `3` | `root_signature` | `bstr(64)` | Signature Ed25519 de la racine (`0x58 0x40` + 64 o) | 66 o |

**Contrôles et vérification :**

1. `1 <= N <= 1 024` (`MAX_BATCH_OPS`).
2. Toutes les opérations du lot ont **exactement la même clé d'auteur** `author`.
3. Tous les `OpId` recalculés `id_0, ..., id_{N-1}` sont **distincts** deux à deux.
4. Calculer l'arbre de Merkle (§6.1) sur `[id_0, ..., id_{N-1}]` pour obtenir `racine`
   et les `N` chemins `siblings_0, ..., siblings_{N-1}`.
5. Vérifier strictement (§7) `root_signature` sous `author` sur le message de 56 octets
   `"mx/v1/sig-batch-root" ‖ N_be32 ‖ racine`.
6. À l'ouverture, chaque opération `i` est conservée avec son attestation
   `BatchProof(position = i, batch_size = N, siblings = siblings_i, root_signature)`
   afin de pouvoir être relayée seule en forme `2` (ou `5`) sans re-signer.

### 8.3 Forme `2` — Lot avec preuve (`Envelope::BatchProof`)

Tableau CBOR de **7 éléments** (`0x87`) :

| Indice | Champ | Type CBOR | Encodage exact | Taille |
|---|---|---|---|---|
| `0` | `envelope_version` | `uint` | `1` (`0x01`) | 1 o |
| `1` | `form` | `uint` | `2` (`0x02`) | 1 o |
| `2` | `op` | `array(8)` | Forme canonique de l'opération (§5) | variable |
| `3` | `position` | `uint` | Indice de la feuille dans le lot (`0 <= position < N`) | 1 ..= 3 o |
| `4` | `batch_size` | `uint` | Taille `N` du lot (`1 <= N <= 1 024`) | 1 ..= 3 o |
| `5` | `siblings` | `array(d)` | `d = proof_path_len(position, N)` éléments `bstr(32)` (feuille → racine) | 1 + 34 × `d` o (`0 <= d <= 10`) |
| `6` | `root_signature` | `bstr(64)` | Signature Ed25519 de la racine (`0x58 0x40` + 64 o) | 66 o |

**Vérification :** contrôler `proof_path_len(position, N) == siblings.len()`, calculer
`id = OpId(op)`, reconstruire `racine = root_from_proof(id, position, N, siblings)`
(§6.3), puis vérifier strictement (§7) `root_signature` sous `op.author` sur
`"mx/v1/sig-batch-root" ‖ N_be32 ‖ racine`.

---

## 9. Formes compressées (formes `3`, `4`, `5`) et résolution

Les formes compressées remplacent sur le fil la clé publique d'auteur (32 o → 4 o),
chaque parent (32 o → 16 o) et, au choix de l'émetteur opération par opération, le nom
d'entité complet (12..=40 o → 8 o). La version d'opération (`1`, fixe) est omise sur le
fil et restaurée à `1` lors de la reconstruction canonique.

### 9.1 Structure d'une entrée compressée (`CompressedOp`)

Une entrée compressée regroupe **7 champs** (encodés à plat en forme `3`, ou dans un
sous-tableau `array(7)` (`0x87`) en formes `4` et `5`) :

| Position | Champ | Type CBOR | Encodage exact | Taille |
|---|---|---|---|---|
| `0` | `name` | `tstr` **ou** `bstr(8)` | Nom complet (`12..=40` o, §3.1) **ou** `ShortNameId` (`0x48` + 8 o, §4) | 13..=42 o (complet) ou **9 o** (court) |
| `1` | `parents` | `array` | `0..=3` éléments `bstr(16)` (`0x50` + 16 o = `ParentPrefix`) | 1 + 17 × `len` o (`1`, `18`, `35` ou `52` o) |
| `2` | `hlc` | `uint` | Valeur brute `u64` de l'HLC (§3.3) | 1 ..= 9 o |
| `3` | `author_fp` | `bstr(4)` | `AuthorFingerprint` (`0x44` + 4 o, §4) | **5 o** |
| `4` | `class` | `uint` | `0` (`obs`), `1` (`state`) ou `2` (`order`) | 1 o |
| `5` | `priority` | `uint` | `0` (`Routine`), `1` (`Immediate`) ou `2` (`Flash`) | 1 o |
| `6` | `payload` | `bstr` | Contenu de l'opération | 1 ..= 9 + `len` o |

**Invariants de décodage d'une entrée compressée :**

1. `name` est soit un `tstr` valide au sens `EntityName` (§3.1), soit un `bstr`
   d'exactement `8` octets. Tout autre type ou longueur est rejeté.
2. Si `name` est un nom complet (`tstr`), `class` doit égaler son segment de classe.
   (Si `name` est court, la classe est portée par le champ `class`.)
3. `class` et `priority` appartiennent à `{0, 1, 2}`.
4. `parents.len() <= 3` (`MAX_PARENTS = 3`), et `parents` est vide si `class == obs`.
5. `parents` est en ordre **non décroissant** octet par octet (`parents[i] <= parents[i + 1]`).
   L'égalité de deux préfixes consécutifs est admise au décodage (deux `OpId` distincts
   pouvant partager leurs 16 premiers octets), mais l'ouverture impose l'ordre strict
   sur les `OpId` reconstruits (§9.5).

### 9.2 Forme `3` — Unitaire compressée (`CompressedUnit`)

Tableau CBOR **plat de 10 éléments** (`0x8a`) — l'absence de sous-tableau et de version
d'opération économise 2 octets supplémentaires par rapport à la forme `0` :

| Indice | Champ | Type CBOR | Encodage exact | Taille |
|---|---|---|---|---|
| `0` | `envelope_version` | `uint` | `1` (`0x01`) | 1 o |
| `1` | `form` | `uint` | `3` (`0x03`) | 1 o |
| `2` | `name` | `tstr` ou `bstr(8)` | Nom complet ou `ShortNameId` | 13..=42 o ou 9 o |
| `3` | `parents` | `array` | `0..=3` `bstr(16)` (`ParentPrefix`) | 1 + 17 × `len` o |
| `4` | `hlc` | `uint` | Valeur brute `u64` de l'HLC | 1 ..= 9 o |
| `5` | `author_fp` | `bstr(4)` | `AuthorFingerprint` | 5 o |
| `6` | `class` | `uint` | `0`, `1` ou `2` | 1 o |
| `7` | `priority` | `uint` | `0`, `1` ou `2` | 1 o |
| `8` | `payload` | `bstr` | Contenu de l'opération | 1 ..= 9 + `len` o |
| `9` | `signature` | `bstr(64)` | Signature unitaire Ed25519 (identique à forme `0`) | 66 o |

### 9.3 Forme `4` — Lot entier compressé (`CompressedBatch`)

Tableau CBOR de **4 éléments** (`0x84`). L'auteur n'est **pas** mis en facteur (D-094) :
chaque entrée porte sa propre `author_fp`, ce qui permet une structure d'entrée unique.

| Indice | Champ | Type CBOR | Encodage exact | Taille |
|---|---|---|---|---|
| `0` | `envelope_version` | `uint` | `1` (`0x01`) | 1 o |
| `1` | `form` | `uint` | `4` (`0x04`) | 1 o |
| `2` | `entries` | `array(N)` | `1 <= N <= 1 024` entrées `CompressedOp` (`array(7)`) | en-tête (1..=3 o) + somme des entrées |
| `3` | `root_signature` | `bstr(64)` | Signature de racine Ed25519 (identique à forme `1`) | 66 o |

À l'ouverture, toutes les entrées doivent porter la **même** `author_fp` ; sinon rejet
immédiat (`MixedAuthors`).

### 9.4 Forme `5` — Lot avec preuve compressé (`CompressedBatchProof`)

Tableau CBOR de **7 éléments** (`0x87`) :

| Indice | Champ | Type CBOR | Encodage exact | Taille |
|---|---|---|---|---|
| `0` | `envelope_version` | `uint` | `1` (`0x01`) | 1 o |
| `1` | `form` | `uint` | `5` (`0x05`) | 1 o |
| `2` | `entry` | `array(7)` | Une `CompressedOp` (§9.1) | variable |
| `3` | `position` | `uint` | Indice de la feuille (`0 <= position < N`) | 1 ..= 3 o |
| `4` | `batch_size` | `uint` | Taille `N` du lot (`1 <= N <= 1 024`) | 1 ..= 3 o |
| `5` | `siblings` | `array(d)` | `d = proof_path_len(position, N)` éléments `bstr(32)` | 1 + 34 × `d` o |
| `6` | `root_signature` | `bstr(64)` | Signature de racine Ed25519 (identique à forme `2`) | 66 o |

### 9.5 Algorithme normatif de résolution et bornes

Pour ouvrir une forme compressée, le récepteur interroge un **résolveur** local qui
fournit trois listes de candidats :

- `name_candidates(short: ShortNameId) -> [EntityName]` (dictionnaire de noms, appelé
  seulement si `name` est court) ;
- `author_candidates(fp: AuthorFingerprint) -> [PublicKey]` (clés enrôlées du registre) ;
- `parent_candidates(prefix: ParentPrefix) -> [OpId]` (journal local).

Les candidats fournis par le résolveur ne sont **jamais crus** : seule la vérification
cryptographique sur la forme canonique reconstruite valide une combinaison.

**Borne d'essais (`MAX_RESOLUTION_TRIES = 16`, D-102).** Le nombre total de
combinaisons candidates est calculé en arithmétique saturée **avant toute vérification
cryptographique**. Si ce nombre dépasse `16`, l'ouverture échoue immédiatement avec
`TooManyCandidates` sans appeler Ed25519.

#### Forme `3` (unitaire) et forme `5` (lot avec preuve)

1. Récupérer `names` (`[nom]` si complet, `name_candidates(short)` si court), `authors
   = author_candidates(author_fp)`, et pour chaque préfixe distinct de `parents`,
   `parent_candidates(prefix)`.
2. Si `names` est vide, ou `authors` est vide, ou au moins un préfixe a une liste vide :
   rejeter `Unresolved` en listant toutes les références manquantes (dans l'ordre du
   fil, préfixes dédoublonnés), **sans vérifier**.
3. Calculer `combinaisons = |names| × |authors| × ∏_{p ∈ parents} |candidats(p)|`
   (produit saturé). Si `combinaisons > 16` : rejeter `TooManyCandidates`.
4. Pour chaque `nom ∈ names` tel que **`nom.class == entry.class`** (les noms d'une
   autre classe sont écartés), chaque `auteur ∈ authors`, et chaque tuple d'`OpId`
   choisi `(p_0, ..., p_{m-1})` :
   - **Contrôle d'ordre strict des parents** : exiger `p_0 < p_1 < ... < p_{m-1}` (en
     octets non signés, sans doublon). Sinon écarter la combinaison : un préfixe répété
     sur le fil ne doit **jamais** être dédoublonné silencieusement en une opération à
     moins de parents.
   - Reconstruire l'`Operation` canonique (`version = 1`), calculer `OpId`.
   - En forme `3`, vérifier `verify_strict(auteur, "mx/v1/sig-op" ‖ OpId, signature)`.
     En forme `5`, calculer `racine = root_from_proof(OpId, position, N, siblings)` et
     vérifier `verify_strict(auteur, "mx/v1/sig-batch-root" ‖ N_be32 ‖ racine,
     root_signature)`.
   - Une clé candidate invalide ou faible est écartée silencieusement (elle ne produit
     pas d'erreur dédiée).
   - Le premier essai valide l'emporte et retourne l'opération vérifiée identique à
     l'ouverture canonique.
5. Si aucun essai ne réussit : rejeter `InvalidSignature`.

#### Forme `4` (lot entier compressé) et parents internes (D-104)

Un lot compressé peut contenir une chaîne causale dont l'entrée `i` cite comme parent
une entrée antérieure `j < i` du même lot. L'ouverture procède donc entrée par entrée
dans l'ordre du fil :

1. Vérifier `1 <= N <= 1 024` et que toutes les entrées portent la même `author_fp`
   (sinon `MixedAuthors`).
2. Interroger `authors = author_candidates(author_fp)` et, pour chaque entrée, les
   candidats de nom et de parents issus du résolveur.
3. Si `authors` est vide : rejeter `Unresolved` pour toutes les entrées (pour `position
   == 0`, signaler ses parents manquants ; pour `position > 0`, ne pas signaler de
   parents manquants car les `OpId` des entrées antérieures dépendent de la clé
   d'auteur et ne peuvent pas être calculés).
4. Si `authors.len() > 16` : rejeter `TooManyCandidates`.
5. Initialiser la frontière de combinaisons partielles à une entrée par `author ∈
   authors` (chaque combinaison partielle retient `author`, les opérations et les `OpId`
   reconstruits pour `0..i`).
6. Pour chaque entrée `i` de `0` à `N - 1` :
   - Pour chaque combinaison partielle de la frontière et chaque préfixe `pref` de
     l'entrée `i`, les candidats de `pref` sont l'union (sans doublon) des candidats du
     résolveur **et** des `OpId` déjà calculés aux rangs `0..i` (strictement antérieurs,
     jamais `> i`) de cette combinaison partielle dont `OpId[0..16] == pref`.
   - Calculer le nombre de combinaisons ouvertes par l'entrée `i` : pour chaque
     combinaison partielle, `max(1, |names_i| × ∏_{pref} |candidats_partiels(pref)|)`,
     puis faire la somme saturée sur toute la frontière. Si cette somme dépasse `16` :
     rejeter immédiatement `TooManyCandidates` sans vérifier.
   - Si, pour une combinaison partielle, le nom court ou un préfixe n'a aucun candidat,
     consigner les références manquantes pour `position = i` et marquer cette
     combinaison incomplète ; elle reste dans la frontière avec une entrée vide
     (contribuant `max(1, ...) = 1` au décompte des combinaisons des étapes suivantes)
     afin de continuer à recenser les références manquantes des entrées ultérieures.
   - Sinon, étendre la combinaison partielle pour chaque `nom` de classe `entry.class`
     et chaque tuple de parents strictement croissant `(p_0 < ... < p_{m-1})`, en
     calculant immédiatement l'`OpId` de l'opération reconstruite.
7. Après l'entrée `N - 1`, ne garder que les combinaisons complètes (sans entrée
   manquante). S'il n'en reste aucune et que des références manquantes ont été
   consignées : rejeter `Unresolved` (avec toutes les entrées concernées).
8. Pour chaque combinaison complète, ouvrir le lot reconstruit selon la forme `1` (§8.2 :
   `OpId` tous distincts, arbre de Merkle, `verify_strict`). Le premier succès gagne ;
   sinon rejeter `InvalidSignature`.

> **Remarque.** Les parents internes ne s'appliquent **pas** à la forme `5` (lot avec
> preuve), qui ne transporte qu'une seule opération.

> **Écart connu de l'implémentation Rust actuelle (formes `4` et `5`).** Aujourd'hui,
> seule la forme `3` ([`crates/mx-crypto/src/compressed.rs`](../crates/mx-crypto/src/compressed.rs))
> applique le contrôle d'ordre strict `is_sorted_by(|a, b| a < b)` sur les parents
> reconstruits. En formes `4` et `5`
> ([`crates/mx-crypto/src/compressed_batch.rs`](../crates/mx-crypto/src/compressed_batch.rs)),
> `open_compressed_batch` et `open_compressed_proof` appellent directement
> `entry.rebuild(...)` → `Operation::new(...)`, qui trie et dédoublonne silencieusement
> les parents : un préfixe répété sur le fil pourrait donc être dédoublonné au lieu
> d'être écarté. Cet écart est identifié et doit être corrigé dans une issue dédiée
> avant le gel du format v1.

### 9.6 Ordre de précédence des erreurs de résolution

Dans toutes les formes compressées, le décodage CBOR canonique et les invariants
structurels de la forme (`Malformed`, `NonCanonical`, `UnsupportedVersion`,
`UnsupportedForm`, etc.) sont contrôlés en premier. Ensuite, l'ordre normatif des
contrôles d'ouverture diffère entre les formes unitaires (`3`, `5`) et le lot entier
compressé (`4`), qui résout entrée par entrée :

**Formes `3` (`open_compressed`) et `5` (`open_compressed_proof`) :**

1. Références sans candidat (`Unresolved`, listant toutes les références manquantes,
   avant toute vérification).
2. Dépassement de `MAX_RESOLUTION_TRIES = 16` (`TooManyCandidates`, avant toute
   vérification).
3. Essais cryptographiques (`verify_strict` ; une clé candidate invalide ou faible est
   écartée ; premier succès gagne ; sinon `InvalidSignature`).

**Forme `4` (`open_compressed_batch`) :**

1. Lot vide (`BatchSize(0)`, contrôle défensif).
2. Auteur mixte (`MixedAuthors`, contrôlé avant tout appel au résolveur).
3. `authors` vide → `Unresolved` (avec `parents` renseignés pour `position == 0`
   uniquement).
4. `authors.len() > 16` → `TooManyCandidates`.
5. Boucle entrée par entrée dans l'ordre du fil : si `combinations > 16` à une étape,
   **coupure immédiate avec `TooManyCandidates` avant** le renvoi éventuel d'`Unresolved`
   final (sans lancer aucune vérification).
6. Après la boucle, s'il ne reste aucune combinaison complète et qu'au moins une référence
   manquante a été consignée → `Unresolved`.
7. Essais cryptographiques sur chaque combinaison complète via l'ouverture de forme `1`
   (`verify_strict` ; premier succès gagne ; sinon `InvalidSignature`).

### 9.7 Règles du dictionnaire de noms local (`NameDictionary`)

Le dictionnaire local associe `ShortNameId -> EntityName` pour un nœud :

- **Périmètre** (D-093) : n'apprend que les noms des entités reçues, relayées ou écrites
  par le nœud (jamais la carte globale du théâtre).
- **Capacité bornée et éviction** : lorsque la capacité est atteinte à l'insertion d'un
  nouvel identifiant court, le dictionnaire évince la plus ancienne entrée marquée
  **inactive**, ou à défaut la plus ancienne entrée **active** (l'ancienneté est celle
  du dernier apprentissage). Un nom évincé redevient une référence manquante.
- **Conflit collant** (D-086) : si deux noms distincts produisent le même `ShortNameId`,
  l'entrée passe définitivement en état `Conflict` (tant qu'elle n'est pas évincée).
  Dans cet état, elle ne retourne **aucun candidat** (`[]`), elle compte dans la
  capacité, et l'émetteur doit se replier sur le **nom complet** pour cette entité.

### 9.8 Tableau récapitulatif des 6 formes d'enveloppe (version `1`)

| Forme | Nom | Tableau racine | Contenu principal | Signature |
|---|---|---|---|---|
| `0` | Signature unitaire | `array(4)` | `Operation` (`array(8)`) | `"mx/v1/sig-op" ‖ OpId` |
| `1` | Lot entier | `array(4)` | `array(N)` d'`Operation` | `"mx/v1/sig-batch-root" ‖ N_be32 ‖ racine` |
| `2` | Lot avec preuve | `array(7)` | `Operation`, `pos`, `N`, `[siblings]` | `"mx/v1/sig-batch-root" ‖ N_be32 ‖ racine` |
| `3` | Unitaire compressée | `array(10)` plat | 7 champs `CompressedOp` à plat | Identique à forme `0` |
| `4` | Lot entier compressé | `array(4)` | `array(N)` de `CompressedOp` (`array(7)`) | Identique à forme `1` |
| `5` | Lot avec preuve compressé | `array(7)` | `CompressedOp` (`array(7)`), `pos`, `N`, `[siblings]` | Identique à forme `2` |

---

## 10. Opérations du registre de clés

Les opérations d'enrôlement et de révocation sont des opérations `mx` ordinaires portant
un nom réservé et un contenu CBOR canonique (D-029, D-043, D-074, D-098).

### 10.1 En-tête d'opération exigé

| Champ | Valeur exigée |
|---|---|
| `id` | `/{theatre}/_mx/state/key/{fp}` avec `theatre` valide de `1..=8` octets et `fp` = `KeyFingerprint(cle_cible)` en 16 hexadécimaux minuscules |
| `class` | `state` (`1`) |
| `priority` | `Flash` (`2`) |
| `author` | Une clé d'administration appartenant à l'ancre de confiance du théâtre |
| `parents` | Ignorés par l'évaluation du registre (mais soumis aux règles d'`Operation`) |

### 10.2 Contenu (`payload`) en CBOR canonique

Le champ `payload` contient une `map` CBOR canonique à clés entières :

**Enrôlement — `map(2)` (`{0: 0, 2: cle_cible}`), exactement 38 octets CBOR :**

| Clé CBOR | Valeur CBOR | Encodage hexadécimal | Taille |
|---|---|---|---|
| En-tête `map(2)` | — | `a2` | 1 o |
| `0` (`0x00`) | `uint(0)` (`0x00`, action = enrôlement) | `00 00` | 2 o |
| `2` (`0x02`) | `bstr(32)` (clé publique Ed25519 cible) | `02 58 20 <32 o>` | 35 o |

**Révocation — `map(3)` (`{0: 1, 1: horizon, 2: cle_cible}`), 40 à 48 octets CBOR :**

| Clé CBOR | Valeur CBOR | Encodage hexadécimal | Taille |
|---|---|---|---|
| En-tête `map(3)` | — | `a3` | 1 o |
| `0` (`0x00`) | `uint(1)` (`0x01`, action = révocation) | `00 01` | 2 o |
| `1` (`0x01`) | `uint` (valeur brute `u64` de l'horizon de révocation) | `01 <uint minimal>` | 2 ..= 10 o |
| `2` (`0x02`) | `bstr(32)` (clé publique Ed25519 cible) | `02 58 20 <32 o>` | 35 o |

### 10.3 Contrôles et sémantique d'autorisation

1. La `map` ne comporte aucune clé supplémentaire et respecte la forme canonique (§2).
2. `KeyFingerprint(cle_cible)` (§4, contexte `"mx/v1/key-name"`) **doit** égaler le
   cinquième segment du nom d'entité ; sinon rejet.
3. `cle_cible` doit être une clé Ed25519 canonique et **non faible** (§7.1).
4. Un **enrôlement** dont `cle_cible` appartient à l'ancre de confiance est refusé. Une
   **révocation** peut viser une clé d'administration de l'ancre (D-074).
5. **Règle d'horizon** : pour une clé ayant reçu une ou plusieurs révocations, seul le
   **plus petit** horizon `h_min` est retenu :
   - si `h_min == 0` (**coupure totale**), la clé est révoquée pour **tout** HLC, y
     compris `Hlc(0)` ;
   - si `h_min > 0`, la clé est révoquée pour tout `hlc > h_min` et reste valide pour
     tout `hlc <= h_min`.
6. Une révocation signée par une clé de l'ancre compte toujours, même si son auteur est
   lui-même révoqué. Une clé `K` est autorisée à un `hlc` donné si et seulement si :
   - `K` n'est pas dans l'ancre de confiance ;
   - `K` n'est pas révoquée à `hlc` ;
   - `K` possède au moins un enrôlement `(auteur_admin, hlc_enrol)` dont `auteur_admin`
     n'est pas révoquée à `hlc_enrol`.

---

## 11. Budget de trame et réserve

Dans l'hypothèse de dimensionnement de `mx` (D-046, D-047) :

- **Budget de trame** : **`200` octets** pour `mx`, en-tête de transport non compris.
- **Réserve d'étiquette de trame** : **`4` octets** en tête de trame.
- **Seuil d'enveloppe (« tient »)** : une enveloppe tient seule dans une trame si sa
  taille encodée est **d'au plus `196` octets**.

À titre indicatif (opérations de référence de contenu `32` octets, vérifiées par les
vecteurs du §13 et l'annexe A) :

| Exemple | Forme | Taille totale | Surcoût | Tient (`<= 196` o) |
|---|---|---|---|---|
| `OBS_ENVELOPE` (contenu 32 o) | `0` (canonique) | 174 o | 142 o | Oui |
| `STATE_ENVELOPE` (1 parent, contenu 32 o) | `0` (canonique) | 211 o | 179 o | Non |
| `STATE_COMPRESSED` (1 parent, nom complet, contenu 32 o) | `3` (compressée) | 163 o | 131 o | Oui |
| `STATE_SHORT` (1 parent, nom court, contenu 32 o) | `3` (compressée) | 146 o | 114 o | Oui |
| Enrôlement de référence (contenu 38 o) | `0` (canonique) | 193 o | 155 o | Oui |

---

## 12. Voie post-quantique (hors v1)

Le format v1 utilise Ed25519 (signature `64` o, clé publique `32` o) et SHA-256 (`32` o,
voie FIPS 180-4 / FIPS 186-5, D-087). Aucun algorithme de signature post-quantique
standardisé ne rentre dans le budget de trame de `200` octets (ni dans le seuil de
`196` octets) :

- **ML-DSA-44** (FIPS 204) : signature de **`2 420` octets** ;
- **FN-DSA-512** (Falcon) : signature de **`666` octets** et clé publique de **`897`
  octets** (norme FIPS 206 non finalisée à la date du gel, implémentation en temps
  constant délicate) ;
- **LMS / XMSS** (signatures à état basées sur hachages) : **écartées** car le maintien
  d'un compteur d'état de signature est dangereux sur des nœuds exposés susceptibles
  d'être capturés, copiés ou rejoués.

**Conséquence normative (L-6, D-069, D-095) :**

1. Le format v1 **n'évolue pas** vers le post-quantique par simple changement du numéro
   de `version` : un passage post-quantique impose un **changement de modèle** (les
   signatures unitaires isolées ne tiennent plus dans une trame).
2. Aucun octet d'identifiant d'algorithme n'est réservé en v1 : le champ
   `envelope_version` (`1`) suffit comme point d'extension.
3. La voie envisagée hors v1 consiste à **signer uniquement la racine de lots entiers de
   grande taille** (pour amortir la signature sur de nombreuses opérations), combiné à
   une **fragmentation** au niveau trame ou transport.

---

## 13. Vecteurs de référence commités

Toute implémentation indépendante peut valider sa conformité contre les vecteurs de
référence commités dans le dépôt :

| Fichier | Ce que les vecteurs figent |
|---|---|
| [`crates/mx-core/tests/value.rs`](../crates/mx-core/tests/value.rs) | CBOR canonique, tri des maps, profondeur `MAX_DEPTH = 32`, rejets non canoniques |
| [`crates/mx-core/tests/operation.rs`](../crates/mx-core/tests/operation.rs) | Encodage et rejets de la forme canonique d'`Operation` |
| [`crates/mx-core/tests/envelope.rs`](../crates/mx-core/tests/envelope.rs) | Encodage/décodage forme `0` et erreurs de version/forme |
| [`crates/mx-core/tests/batch_envelope.rs`](../crates/mx-core/tests/batch_envelope.rs) | Encodage/décodage forme `1` et bornes `1..=1 024` |
| [`crates/mx-core/tests/proof_envelope.rs`](../crates/mx-core/tests/proof_envelope.rs) | Encodage/décodage forme `2` et `proof_path_len` |
| [`crates/mx-core/tests/compressed.rs`](../crates/mx-core/tests/compressed.rs) | Encodage/décodage forme `3` (`CompressedUnit`) et invariants de `CompressedOp` |
| [`crates/mx-core/tests/compressed_batch.rs`](../crates/mx-core/tests/compressed_batch.rs) | Encodage/décodage formes `4` et `5` (`CompressedBatch`, `CompressedBatchProof`) |
| [`crates/mx-crypto/src/unit.rs`](../crates/mx-crypto/src/unit.rs) | Les 12 vecteurs `100` à `111` de l'errata RFC 8032 (`verify_strict`, seul `103` accepté) |
| [`crates/mx-crypto/tests/signer.rs`](../crates/mx-crypto/tests/signer.rs) | Dérivation graine → clé publique et signature Ed25519 (RFC 8032 §7.1 test 1) |
| [`crates/mx-crypto/tests/vectors.rs`](../crates/mx-crypto/tests/vectors.rs) | Forme `0` : clé publique, `OpId`, signatures, `OBS_ENVELOPE` et `STATE_ENVELOPE` |
| [`crates/mx-crypto/tests/batch_vectors.rs`](../crates/mx-crypto/tests/batch_vectors.rs) | Forme `1` : racines de Merkle et signatures pour `N = 1, 2, 3, 5, 8, 10, 50` ; `THREE_OP_BATCH` |
| [`crates/mx-crypto/tests/proof_vectors.rs`](../crates/mx-crypto/tests/proof_vectors.rs) | Forme `2` : 37 chemins d'inclusion (RFC 9162) et `THREE_OP_PROOF_AT_1` |
| [`crates/mx-crypto/tests/key_fingerprint.rs`](../crates/mx-crypto/tests/key_fingerprint.rs) | Empreintes `KeyFingerprint` (`"mx/v1/key-name"`) et formatage 16 hex minuscules |
| [`crates/mx-crypto/tests/compressed.rs`](../crates/mx-crypto/tests/compressed.rs) | Forme `3` : `AuthorFingerprint`, `ShortNameId`, `OBS_COMPRESSED`, `STATE_COMPRESSED`, `OBS_SHORT`, `STATE_SHORT` |
| [`crates/mx-crypto/tests/compressed_batch.rs`](../crates/mx-crypto/tests/compressed_batch.rs) | Formes `4` et `5` : `COMPRESSED_BATCH`, `COMPRESSED_BATCH_SHORT`, `COMPRESSED_PROOF`, parents internes |
| [`crates/mx-crypto/tests/open_all.rs`](../crates/mx-crypto/tests/open_all.rs) | Signature forgée à composante de torsion `R = rB + T` refusée par `open_all` |
| [`crates/mx-registry/tests/registry/vector.rs`](../crates/mx-registry/tests/registry/vector.rs) | Enrôlement et révocation de référence (théâtre `t1`, `OpId`, signatures, enveloppes complètes) |

---

## Annexe A — Décomposition pas à pas de deux vecteurs

Cette annexe permet à un relecteur indépendant de reconstruire intégralement à la main
deux vecteurs commités (forme canonique `0` et forme compressée `3`) en appliquant
uniquement les règles des §2 à §9.

### A.1 Vecteur `OBS_ENVELOPE` (forme `0`, 174 octets)

Source : [`crates/mx-crypto/tests/vectors.rs`](../crates/mx-crypto/tests/vectors.rs).

**Entrées :**

- Graine Ed25519 : 32 octets `0x07` → clé publique `A` =
  `ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c`
- Nom d'entité : `"/t1/c42/obs/track/7f3a"` (22 octets UTF-8)
- Parents : `[]`
- HLC : `2026-01-01T00:00:00Z`, compteur `0` → `1_767_225_600_000 << 16` =
  `0x019b76daa8000000`
- Classe : `obs` (`0`) ; priorité : `Routine` (`0`)
- Contenu (`payload`) : 32 octets `0x22`

**Encodage canonique de l'opération (octets `3..108`, soit 105 octets) :**

| Offset | Octets hexadécimaux | Taille | Interprétation CBOR |
|---|---|---|---|
| `0` | `84` | 1 o | `array(4)` : enveloppe forme `0` |
| `1` | `01` | 1 o | `uint(1)` : `envelope_version = 1` |
| `2` | `00` | 1 o | `uint(0)` : `form = 0` (signature unitaire) |
| `3` | `88` | 1 o | `array(8)` : début de `Operation` |
| `4` | `01` | 1 o | `uint(1)` : `version = 1` |
| `5` | `76 2f74312f6334322f6f62732f747261636b2f37663361` | 23 o | `tstr(22)` (`0x60 \| 22 = 0x76`) = `"/t1/c42/obs/track/7f3a"` |
| `28` | `80` | 1 o | `array(0)` : `parents = []` |
| `29` | `1b 019b76daa8000000` | 9 o | `uint64` (`0x1b`) : `hlc = 0x019b76daa8000000` |
| `38` | `58 20 ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c` | 34 o | `bstr(32)` : clé publique `author` |
| `72` | `00` | 1 o | `uint(0)` : `class = obs` |
| `73` | `00` | 1 o | `uint(0)` : `priority = Routine` |
| `74` | `58 20 2222222222222222222222222222222222222222222222222222222222222222` | 34 o | `bstr(32)` : `payload` (32 × `0x22`) |
| `108` | `58 40 c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403` | 66 o | `bstr(64)` : signature Ed25519 |

**Calculs cryptographiques intermédiaires :**

1. `op_bytes` = octets `3..108` ci-dessus (105 octets).
2. `OBS_OP_ID` = `SHA-256("mx/v1/op-id" ‖ op_bytes)` =
   `015383c95d87b7db630c79b07772a81fd1fddc432da201b31b74885a2c626599`
3. Message signé (44 o) = `"mx/v1/sig-op" ‖ OBS_OP_ID`
4. `OBS_SIGNATURE` = Ed25519(`seed = [0x07; 32]`, message) =
   `c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403`

**Flux hexadécimal complet (174 octets) :**

```text
8401008801762f74312f6334322f6f62732f747261636b2f37663361801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c0000582022222222222222222222222222222222222222222222222222222222222222225840c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403
```

---

### A.2 Vecteur `STATE_SHORT` (forme `3`, 146 octets)

Source : [`crates/mx-crypto/tests/compressed.rs`](../crates/mx-crypto/tests/compressed.rs).

**Entrées :**

- Même graine `[0x07; 32]` et même clé publique `A` qu'en A.1.
- Nom d'entité complet : `"/t1/c42/state/track/7f3a"` (24 octets UTF-8)
- Parent unique : `OpId([0x33; 32])`
- HLC : `0x019b76daa8000000`
- Classe : `state` (`1`) ; priorité : `Immediate` (`1`)
- Contenu (`payload`) : 32 octets `0x22`

**Références dérivées (§4) :**

- `ShortNameId` = `SHA-256("mx/v1/name-id" ‖ "/t1/c42/state/track/7f3a")[0..8]` =
  `f8e10db66412f32c`
- `ParentPrefix` = `OpId([0x33; 32])[0..16]` = `33333333333333333333333333333333`
- `AuthorFingerprint` = `SHA-256("mx/v1/author-fp" ‖ A)[0..4]` = `e200fc09`

**Décomposition octet par octet (146 octets) :**

| Offset | Octets hexadécimaux | Taille | Interprétation CBOR |
|---|---|---|---|
| `0` | `8a` | 1 o | `array(10)` (`0x80 \| 10`) : forme `3` à plat |
| `1` | `01` | 1 o | `uint(1)` : `envelope_version = 1` |
| `2` | `03` | 1 o | `uint(3)` : `form = 3` (unitaire compressée) |
| `3` | `48 f8e10db66412f32c` | 9 o | `bstr(8)` (`0x48`) : `ShortNameId` |
| `12` | `81 50 33333333333333333333333333333333` | 18 o | `array(1)` de `bstr(16)` (`0x50`) : `[ParentPrefix]` |
| `30` | `1b 019b76daa8000000` | 9 o | `uint64` (`0x1b`) : `hlc = 0x019b76daa8000000` |
| `39` | `44 e200fc09` | 5 o | `bstr(4)` (`0x44`) : `AuthorFingerprint` |
| `44` | `01` | 1 o | `uint(1)` : `class = state` |
| `45` | `01` | 1 o | `uint(1)` : `priority = Immediate` |
| `46` | `58 20 2222222222222222222222222222222222222222222222222222222222222222` | 34 o | `bstr(32)` : `payload` (32 × `0x22`) |
| `80` | `58 40 34dc3fe97110231bff3a86b99f512f2010a1267fdc3b15316cc667b4c8d3b04f6ea326edc5e72cd33591abab135a12f313140154124421f2f74db161e4bf3200` | 66 o | `bstr(64)` : signature Ed25519 (reprise de forme `0`) |

**Vérification par reconstruction canonique :**

1. Le résolveur fournit `"/t1/c42/state/track/7f3a"`, `A` et `OpId([0x33; 32])` (1
   combinaison `<= 16`).
2. La forme canonique reconstruite (`array(8)` avec `version = 1`, 142 octets) donne
   `STATE_OP_ID` = `SHA-256("mx/v1/op-id" ‖ op_bytes)` =
   `472d20c11c804b83e93cdc26d3873a1947838053d6d880cd7dc677fe8dc26a54`.
3. `verify_strict(A, "mx/v1/sig-op" ‖ STATE_OP_ID, signature)` réussit (signature
   identique octet par octet à `STATE_SIGNATURE` de `STATE_ENVELOPE`, qui fait 211 o).

**Flux hexadécimal complet (146 octets) :**

```text
8a010348f8e10db66412f32c8150333333333333333333333333333333331b019b76daa800000044e200fc09010158202222222222222222222222222222222222222222222222222222222222222222584034dc3fe97110231bff3a86b99f512f2010a1267fdc3b15316cc667b4c8d3b04f6ea326edc5e72cd33591abab135a12f313140154124421f2f74db161e4bf3200
```
