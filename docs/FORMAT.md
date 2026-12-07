# Format v1 : spécification normative

> Statut : **normatif**, gel du format v1 (D-034, D-095). Ce document décrit ce que fait le
> code fusionné, octet par octet ; si le code et ce texte divergent, c'est un défaut à
> signaler, pas une licence. Les mots DOIT, NE DOIT PAS et PEUT ont le sens de la RFC 2119.
> Les `D-NNN` renvoient à [DECISIONS.md](DECISIONS.md), les `L-n` à [LIMITES.md](LIMITES.md).
> Les exemples hexadécimaux de l'annexe A sont relus par un test
> (`crates/mx-crypto/tests/format_md.rs`).

## 0. Objet et sources

Ce document permet à une autre implémentation de lire et de produire le format sans lire le
Rust. Il couvre six formes sur le fil :

| Code de forme | Nom | Section |
|---|---|---|
| 0 | signature unitaire (canonique) | §3.1 |
| 1 | lot entier (canonique) | §3.2 |
| 2 | lot avec preuve (canonique) | §3.3 |
| 3 | signature unitaire, forme compressée | §5.2 |
| 4 | lot entier, forme compressée | §5.3 |
| 5 | lot avec preuve, forme compressée | §5.4 |

Sources du code : `crates/mx-core/src/{value,operation,envelope,compressed}.rs`,
`crates/mx-crypto/src/{unit,hash,merkle,batch,compressed,compressed_batch,names}.rs`.

Vecteurs de référence commités (valeurs que doit retrouver toute implémentation) :

| Vecteur | Fichier |
|---|---|
| clé, `OpId`, forme 0 de l'`obs` et du `state` de référence | `crates/mx-crypto/tests/vectors.rs` |
| lot entier (N = 1, 2, 3, 5, 8, 10, 50), racines, signatures de racine | `crates/mx-crypto/tests/batch_vectors.rs` |
| preuves d'inclusion, forme 2 | `crates/mx-crypto/tests/proof_vectors.rs` |
| formes 3 (nom complet et identifiant court), empreintes | `crates/mx-crypto/tests/compressed.rs` |
| formes 4 et 5 | `crates/mx-crypto/tests/compressed_batch.rs` |
| vecteurs 100 à 111 de l'errata de la RFC 8032 | `crates/mx-crypto/src/unit.rs` (module `tests`) |
| opérations de référence (graine, nom, contenu) | `crates/mx-crypto/examples/surcout/reference.rs` |
| exemples pas à pas de ce document | annexe A ; test `crates/mx-crypto/tests/format_md.rs` |

## 1. Conventions

- Entiers de longueur fixe (`N` dans le message de signature) : 32 bits **gros-boutiste**.
- « o » : octet. `bstr(n)` : chaîne d'octets CBOR de `n` octets de données ; `tstr` : chaîne
  de texte CBOR (UTF-8) ; `uint` : entier non signé CBOR ; `array(n)` : tableau CBOR de `n`
  éléments.
- `‖` : concaténation d'octets.
- Une `tête` CBOR occupe 1 o pour un argument de 0 à 23, 2 o de 24 à 255, 3 o de 256 à
  65 535, 5 o jusqu'à 2³² − 1, 9 o au-delà.

## 2. Forme canonique des valeurs et de l'opération

### 2.1 CBOR canonique

Tout ce qui circule est du CBOR (RFC 8949) sous la **forme canonique** suivante.

- Tête de longueur minimale (RFC 8949 §4.2.1) ; longueurs définies ; aucun flottant, aucune
  étiquette, aucune valeur simple hors `false`, `true` et `null`.
- Les enveloppes et les opérations n'emploient que `uint`, `bstr`, `tstr` et `array`.
  Les contenus définis par mx peuvent employer en plus les entiers négatifs, `map` (clés
  triées selon l'ordre des octets de leur encodage canonique, sans doublon), `false`,
  `true` et `null`.
- Profondeur maximale d'une valeur générique : 32. Un scalaire est à la profondeur 0 ; un
  tableau ou une map vide à 1, sinon à 1 plus la plus grande profondeur de ses éléments
  (clés comprises). Au décodage, un conteneur qui ouvre une profondeur au-delà de 32 est
  refusé sans lire la suite.
- **Règle de décodage** : l'entrée entière est lue comme une valeur CBOR, puis ré-encodée
  canoniquement ; si le résultat n'est pas identique aux octets reçus (taille non minimale,
  octets en trop, clés non triées ou en double, longueur indéfinie, flottant, étiquette),
  l'entrée est refusée. Texte non UTF-8, type coupé, tête réservée : refusés.

### 2.2 Nom d'entité

Texte `/theatre/cell/class/type/id` :

- commence par `/` ; exactement 5 segments séparés par `/` ;
- chaque segment : de 1 à 64 caractères de `[a-z0-9_-]` (ASCII minuscule) ;
- le 3e segment est `obs`, `state` ou `order` ;
- texte complet, `/` compris, d'**au plus 40 o** (D-092).

### 2.3 Opération

Tableau CBOR positionnel de **8 éléments**, dans cet ordre (`Operation::encode`) :

| # | Champ | Type CBOR | Taille des données | Règle |
|---|---|---|---|---|
| 0 | version | `uint` | 1 o (tête seule) | vaut 1 ; autre valeur : version inconnue |
| 1 | nom | `tstr` | 1 à 40 o | §2.2 |
| 2 | parents | `array` de `bstr(32)` | 0 à 3 éléments, 34 o chacun (tête de 2 o + 32) | `OpId` des têtes de la même entité, **strictement croissants** (octets, ordre lexicographique) ; au plus 3 (D-091) ; aucun pour une `obs` |
| 3 | hlc | `uint` | tête minimale ; 9 o dès que la valeur dépasse 2³² − 1, donc pour tout temps physique de plus de 65 535 ms (§2.4) | entier de 64 bits |
| 4 | auteur | `bstr(32)` | 32 o (34 o avec la tête) | clé publique Ed25519 |
| 5 | classe | `uint` | 1 o | 0 `obs`, 1 `state`, 2 `order` ; DOIT égaler le 3e segment du nom |
| 6 | priorité | `uint` | 1 o | 0 `Routine`, 1 `Immediate`, 2 `Flash` |
| 7 | contenu | `bstr` | longueur libre | opaque pour une `obs` écrite par l'hôte ; CBOR canonique pour les contenus définis par mx |

Un décodeur refuse : un tableau de longueur différente de 8 ; un champ d'un autre type ; un
parent qui n'a pas 32 o ou une clé qui n'a pas 32 o ; un code de classe ou de priorité hors
de 0 à 2 ; une classe différente de celle du nom ; plus de 3 parents ; des parents non
strictement croissants (donc aussi dupliqués) ; un parent sur une `obs`. La version est
jugée avant la forme des champs suivants. Le décodeur NE DOIT PAS trier : l'ordre reçu est
celui qui est haché. La classe `order` se décode ; son rejet à l'ingestion n'est pas une
règle du format.

Un écrivain qui construit une opération trie et dédoublonne les parents avant d'encoder.

### 2.4 Horloge logique hybride

Le champ `hlc` est un `uint` de 64 bits : les **48 bits de poids fort** sont des
millisecondes Unix, les **16 bits de poids faible** un compteur. Le HLC brut est transporté
tel quel (D-088). Exemple : 2026-01-01T00:00:00Z, compteur 0 = 1 767 225 600 000 × 2¹⁶ =
`0x019b76daa8000000`, encodé `1b 019b76daa8000000` (9 o).

### 2.5 Identifiant d'opération

`OpId = SHA-256("mx/v1/op-id" ‖ encodage canonique de l'opération)` (32 o), où l'encodage
est celui du tableau de 8 éléments **seul** (sans enveloppe). L'`OpId` n'est jamais
transporté dans la forme canonique ; il est toujours recalculé.

## 3. Enveloppe canonique

Une enveloppe est un tableau CBOR dont les deux premiers éléments sont la **version
d'enveloppe** (`uint` 1) et le **code de forme** (`uint`). La version est jugée d'abord
(version ≠ 1 : refusée), puis la forme (forme inconnue : refusée), puis le reste. L'opération
y est imbriquée comme tableau CBOR, **pas** comme chaîne d'octets.

### 3.1 Forme 0 : signature unitaire

`[1, 0, opération, signature]` : tableau de 4 éléments.

| # | Champ | Type CBOR | Taille |
|---|---|---|---|
| 0 | version d'enveloppe | `uint` | 1 o (`01`) |
| 1 | forme | `uint` | 1 o (`00`) |
| 2 | opération | `array(8)` | §2.3 |
| 3 | signature | `bstr(64)` | 64 o (66 o avec la tête `5840`) |

La signature est Ed25519 sur le message `"mx/v1/sig-op" ‖ OpId` (12 + 32 = 44 o), sous la
clé `auteur` de l'opération.

### 3.2 Forme 1 : lot entier

`[1, 1, [opération…], signature de racine]` : tableau de 4 éléments.

| # | Champ | Type CBOR | Taille |
|---|---|---|---|
| 0, 1 | `01`, `01` | `uint` | 1 o chacun |
| 2 | opérations | `array` de `array(8)` | de **1 à 1 024** éléments |
| 3 | signature de racine | `bstr(64)` | 64 o |

Règles : toutes les opérations ont le **même auteur** (le lot n'a pas d'auteur mis en
facteur, D-094 : chaque opération porte sa clé) ; aucun `OpId` n'apparaît deux fois ; un lot
de 0 opération ou de plus de 1 024 est refusé. Le décodage ne contrôle pas les auteurs ni
les `OpId` : ce contrôle est celui de l'ouverture (§6). La signature est Ed25519 sur le
message de racine de la §4.2, sous la clé de l'auteur commun.

### 3.3 Forme 2 : lot avec preuve

`[1, 2, opération, position, N, [frère…], signature de racine]` : tableau de 7 éléments.

| # | Champ | Type CBOR | Taille |
|---|---|---|---|
| 0, 1 | `01`, `02` | `uint` | 1 o chacun |
| 2 | opération | `array(8)` | §2.3 |
| 3 | position | `uint` | doit tenir sur 32 bits ; 0 ≤ position < N |
| 4 | N (taille du lot) | `uint` | 1 ≤ N ≤ 1 024 |
| 5 | frères | `array` de `bstr(32)` | autant que la longueur du chemin de (position, N), au plus 10 ; 34 o chacun |
| 6 | signature de racine | `bstr(64)` | 64 o |

Longueur du chemin (RFC 9162 §2.1.3) : on part de `taille = N` et `p = position`, `len = 0` ;
tant que `taille > 1` : `split` = plus grande puissance de 2 strictement inférieure à
`taille` ; si `p < split`, `taille = split`, sinon `p = p − split` et `taille = taille −
split` ; puis `len = len + 1`. Un décodeur refuse (même erreur de forme de preuve) : une
position ou un N qui ne tient pas sur 32 bits, N hors de 1 à 1 024, position ≥ N, un nombre de
frères différent de `len`, un frère qui n'a pas 32 o.

La preuve sert à relayer **une** opération d'un lot reçu entier, sans re-signer : la signature
est celle de la racine du lot.
