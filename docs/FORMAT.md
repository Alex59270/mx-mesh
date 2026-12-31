# Format v1 : spécification normative

> Statut : **normatif, format v1 gelé** (D-034, D-097). Référence : le tag `format-v1`, posé sur
> le commit de fusion du gel (PR #142) ; le gel ne modifie aucun octet sur le fil.
> Les versions d'opération et d'enveloppe valent 1 et sont figées : toute modification de
> l'opération ou de l'enveloppe est une nouvelle version d'enveloppe, que le décodeur v1 refuse (§3,
> D-108) ; les trames (§11) ne sont pas figées (D-275). Ce document décrit ce que fait le code
> fusionné, octet par octet ; si le code et ce texte divergent, c'est un défaut à signaler, pas une
> licence. Les mots DOIT, NE DOIT PAS et PEUT ont le sens de la RFC 2119.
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

Sources du code : `crates/mx-core/src/{value,operation,envelope,compressed,custody}.rs`,
`crates/mx-crypto/src/{unit,hash,merkle,batch,compressed,compressed_batch,custody,names}.rs`,
`crates/mx-registry/src/lib.rs` (§9).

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
| trame d'enveloppe, demande de parents, accusé de garde, indice de nom, empreinte du registre | §11 ; test `crates/mx-engine/tests/engine/frame.rs` |
| trame de réconciliation `06` | §11 ; test `crates/mx-sync/src/frame.rs` |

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

Le 4e segment (`type`) fixe, pour une entité `state`, le type CRDT (D-150) : `set-…` OR-set (§9),
`map-…` OR-map à valeurs registres LWW, `mapset-…` OR-map à valeurs OR-set (D-155), tout autre
type registre LWW. Les règles de forme ci-dessus ne changent pas.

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

L'HLC **n'est pas un ordre causal** (D-137, L-29) : aucune règle du format ni de l'ingestion
n'impose `HLC(enfant) > HLC(parent)`. Même un nœud honnête peut émettre `HLC(enfant) <
HLC(parent)` du fait du plafond de tirage d'horloge (`max_clock_pull`), et imposer un ordre HLC
strict sur les parents ouvrirait un déni de service permanent par publication à `HLC ≈ u64::MAX`.
L'ordre causal est défini exclusivement par le graphe acyclique des `parents` ; l'HLC sert au
départage LWW et au découpage par plage de réconciliation.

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

## 4. Hachage, contextes et arbre de Merkle

### 4.1 Fonction de hachage et contextes de séparation de domaine

La fonction est **SHA-256** (D-087). Toute valeur hachée est `SHA-256(contexte ‖ données)` :
le contexte est la chaîne ASCII ci-dessous, **sans** octet de longueur ni séparateur. Aucun
contexte n'est préfixe d'un autre (c'est vérifié par un test).

| Contexte (ASCII exact) | Données | Résultat | Usage |
|---|---|---|---|
| `mx/v1/op-id` | encodage canonique de l'opération (§2.5) | 32 o | `OpId` |
| `mx/v1/merkle-leaf` | `OpId` (32 o) | 32 o | feuille de Merkle |
| `mx/v1/merkle-node` | gauche ‖ droite (2 × 32 o) | 32 o | nœud de Merkle |
| `mx/v1/author-fp` | clé publique (32 o) | 4 premiers octets | empreinte d'auteur (forme compressée) |
| `mx/v1/name-id` | texte du nom complet (octets UTF-8) | 8 premiers octets | identifiant court de nom |
| `mx/v1/key-name` | clé publique (32 o) | 8 premiers octets | segment de nom de registre (16 hexadécimaux minuscules), hors fil |
| `mx/v1/registry-fp` | contenu canonique du registre (§11) | 32 o | empreinte du registre |

Les dix contextes du format v1 se répartissent en sept contextes de hachage ci-dessus et
trois contextes qui ne servent pas à hacher mais à préfixer un message signé par Ed25519
(Ed25519 hache lui-même) :

| Contexte | Message signé |
|---|---|
| `mx/v1/sig-op` | `"mx/v1/sig-op" ‖ OpId` (12 + 32 = 44 o) |
| `mx/v1/sig-batch-root` | `"mx/v1/sig-batch-root" ‖ N ‖ racine` (20 + 4 + 32 = 56 o), `N` en `u32` gros-boutiste |
| `mx/v1/sig-custody` | `"mx/v1/sig-custody" ‖ empreinte du gardien (4 o) ‖ HLC (u64 gros-boutiste) ‖ préfixes (16 o chacun)` (§11) |

Changer l'une de ces chaînes change le format.

### 4.2 Arbre de Merkle (RFC 9162 §2.1)

Pour un lot de `N` opérations dans l'ordre du fil, d'`OpId` `id₀ … id_{N−1}` :

- feuille `i` = `SHA-256("mx/v1/merkle-leaf" ‖ idᵢ)` ;
- pour `n > 1` feuilles, `split` = plus grande puissance de 2 **strictement inférieure** à
  `n` ; racine = `SHA-256("mx/v1/merkle-node" ‖ racine(gauche) ‖ racine(droite))`, la gauche
  portant les `split` premières feuilles, la droite le reste ;
- un nœud impair n'est **jamais** dupliqué ; pour `N = 1`, la racine est la feuille et la
  preuve est vide ;
- le chemin d'une feuille liste les frères **de la feuille vers la racine**, au plus 10 pour
  `N ≤ 1 024`.

**Recalcul de la racine depuis une preuve** (RFC 9162 §2.1.3.2) : après contrôle de la forme
(§3.3), `fn = position`, `sn = N − 1`, `r = feuille(OpId)`. Pour chaque frère `p`, dans l'ordre :
si `sn = 0`, échec ; si `fn` est impair ou `fn = sn`, alors `r = nœud(p, r)` puis, tant que
`fn` est pair et non nul, `fn = fn / 2` et `sn = sn / 2` ; sinon `r = nœud(r, p)` ; dans les
deux cas ensuite `fn = fn / 2` et `sn = sn / 2`. À la fin, `sn` DOIT valoir 0 ; `r` est la
racine.

## 5. Forme compressée

### 5.1 Principe (D-081)

La forme compressée n'existe que **sur le fil**. L'`OpId` et les signatures sont toujours
ceux de la forme canonique complète (§2, §3) : le récepteur reconstruit la forme canonique,
puis vérifie (§6). Trois références remplacent des données par un identifiant que le
récepteur résout avec son état (registre, dictionnaire de noms, journal) :

| Donnée canonique | Référence compressée | Taille de données | Gain |
|---|---|---|---|
| clé d'auteur (`bstr(32)`) | empreinte d'auteur : 4 premiers octets de `SHA-256("mx/v1/author-fp" ‖ clé)` (D-085) | 4 o (`bstr(4)`, 5 o) | −29 o |
| nom complet (`tstr`, jusqu'à 40 o) | au choix : le **nom complet** (`tstr`) ou l'**identifiant court**, 8 premiers octets de `SHA-256("mx/v1/name-id" ‖ nom)` (`bstr(8)`, 9 o) (D-086, D-092) | 9 o ou le nom | selon le nom |
| chaque parent (`bstr(32)`) | **préfixe** : 16 premiers octets de l'`OpId` (`bstr(16)`, 17 o) (D-084) | 16 o | −17 o par parent |

Le nom complet DOIT être envoyé à la première opération d'une entité et en réponse à une
demande (D-092). Une référence qu'un récepteur ne sait pas résoudre est une donnée
manquante (D-081) ; ce que le moteur en fait (attente bornée, demande ciblée) n'est pas une
règle de format. Quand un dictionnaire a vu deux noms pour un même identifiant court, il ne
résout plus rien et l'émetteur DOIT envoyer le nom complet (D-086).

### 5.2 Opération compressée et forme 3

L'**opération compressée** est un tableau de **7 éléments** :

| # | Champ | Type CBOR | Taille de données | Règle |
|---|---|---|---|---|
| 0 | nom | `tstr` ou `bstr(8)` | 1 à 40 o, ou 8 o | texte : un nom valide (§2.2) ; octets : 8 exactement |
| 1 | parents | `array` de `bstr(16)` | 0 à 3 éléments | préfixes **strictement croissants** (ordre des octets) ; au plus 3 ; aucun pour une `obs` |
| 2 | hlc | `uint` | comme §2.4 | identique à la forme canonique |
| 3 | empreinte d'auteur | `bstr(4)` | 4 o | |
| 4 | classe | `uint` | 1 o | 0, 1 ou 2 ; égale à la classe du nom **quand le nom est complet** |
| 5 | priorité | `uint` | 1 o | 0, 1 ou 2 |
| 6 | contenu | `bstr` | libre | identique à la forme canonique |

La version de l'opération (1) n'est pas transportée ; la reconstruction la rétablit.

**Forme 3** : `[1, 3, nom, [préfixes], hlc, empreinte, classe, priorité, contenu, signature]`,
tableau de **10 éléments** : la version d'enveloppe `01`, le code de forme `03`, les 7
champs ci-dessus, puis `signature` (`bstr(64)`), qui est **la signature de la forme 0**
reprise telle quelle. Les règles de décodage du §3 s'appliquent : version, puis forme, puis
champs ; un préfixe, une empreinte ou une signature de mauvaise longueur est refusé.

### 5.3 Forme 4 : lot compressé

`[1, 4, [opération compressée…], signature de racine]`, tableau de 4 éléments ; de 1 à
1 024 entrées. **Chaque entrée est une opération compressée complète** : l'auteur n'est pas
mis en facteur (D-094). Toutes les entrées DOIVENT porter la même empreinte d'auteur
(contrôle à l'ouverture). La signature de racine est celle de la forme 1.

### 5.4 Forme 5 : lot avec preuve compressé

`[1, 5, opération compressée, position, N, [frère…], signature de racine]`, tableau de 7
éléments. Position, N, frères et signature suivent la forme 2 (§3.3, mêmes contrôles de
forme de preuve). Les parents internes au lot (§5.6) ne s'appliquent pas : la forme 5 ne
porte qu'une entrée.

### 5.5 Résolution d'une forme 3 ou 5

Le récepteur dispose d'un **résolveur** qui, pour une empreinte d'auteur, rend les clés
enrôlées d'empreinte égale ; pour un identifiant court, les noms complets connus ; pour un
préfixe, les `OpId` connus qui commencent par lui. Un candidat n'est jamais cru : il est
vérifié par la signature.

1. Noms candidats : le nom complet reçu, ou ceux du résolveur pour l'identifiant court. Clés
   candidates. Pour chaque préfixe : `OpId` candidats.
2. Si une liste est vide (nom court sans nom, auteur sans clé, préfixe sans `OpId`),
   l'ouverture s'arrête : références non résolues, avec la liste de ce qui manque. Rien n'est
   vérifié.
3. **Borne** (§7) : produit `nombre de clés × nombre de noms × Π (nombre de candidats de
   chaque préfixe, compté pour chaque occurrence dans la liste des parents)`. Au-delà de 16,
   l'ouverture s'arrête, sans vérifier aucune signature.
4. Pour chaque nom candidat **dont la classe est celle du champ classe**, chaque clé, chaque
   choix d'un `OpId` par parent (dans l'ordre du fil) : forme 3 : la combinaison est ignorée
   si les `OpId` choisis ne sont pas strictement croissants ; on reconstruit l'opération
   (§2.3 avec le nom, la clé et les parents choisis, version 1), on calcule son `OpId` et on
   vérifie la signature (§6.1) sous la clé candidate. La première combinaison qui vérifie
   gagne : c'est l'opération, avec son `OpId`.
5. Aucune combinaison ne vérifie (y compris quand une clé candidate est illisible ou
   d'ordre faible, ce qui écarte seulement sa combinaison) : signature invalide. Une
   opération reconstruite invalide (par exemple une `obs` à parent) est une erreur.

Forme 5 : mêmes étapes avec la vérification de la forme 2 (§6.3) au lieu de la forme 0, les
combinaisons étant parcourues par clé, puis par nom, puis par parents. Le décodage ayant
refusé tout préfixe égal ou décroissant, aucune reconstruction ne trie ni ne dédoublonne.

### 5.6 Résolution d'une forme 4 (D-104)

1. Toutes les entrées DOIVENT avoir la même empreinte, sinon l'ouverture est refusée.
2. Les clés candidates sont celles de l'empreinte commune. Aucune : toutes les entrées sont
   listées comme non résolues (les parents ne sont listés que pour l'entrée de position 0,
   les `OpId` des suivantes étant inconnus). Plus de 16 clés : borne dépassée.
3. Chaque clé candidate ouvre une combinaison partielle. Les entrées sont traitées **dans
   l'ordre du fil**. Pour un préfixe de parent d'une entrée, les candidats sont ceux du
   résolveur **puis** les `OpId` des entrées **antérieures** du même lot, tels qu'ils sont
   dans la combinaison en cours, dont le préfixe est égal. Une entrée ne peut donc désigner
   qu'une entrée antérieure.
4. Après chaque entrée, la **borne** (§7) est contrôlée sur le nombre de combinaisons en
   cours. Une entrée à nom court sans nom, ou dont un préfixe n'a aucun candidat (ni
   résolveur ni lot), est notée non résolue et sautée ; les autres entrées sont
   poursuivies.
5. À la fin : s'il n'existe aucune combinaison complète et qu'au moins une entrée est non
   résolue, les entrées non résolues sont rendues. Sinon chaque combinaison complète est
   ouverte comme une forme 1 (§6.2) avec la signature de racine reçue ; la première qui
   vérifie gagne. Aucune : signature invalide.

Le résultat est celui de l'ouverture de la forme 1 correspondante : mêmes opérations, même
ordre, mêmes preuves d'inclusion.

## 6. Vérification

Une opération reçue n'est ni stockée ni relayée avant d'avoir été vérifiée.

### 6.1 Forme 0 (et 3 après reconstruction)

1. Recalculer l'`OpId` (§2.5).
2. Construire `message = "mx/v1/sig-op" ‖ OpId`.
3. Vérifier la signature de 64 o sous la clé `auteur` par la règle Ed25519 stricte du §6.4.

### 6.2 Forme 1 (et 4 après reconstruction)

1. Le lot a de 1 à 1 024 opérations ; toutes ont la clé d'auteur de la première ; aucun
   `OpId` n'est répété.
2. Calculer les `OpId`, les feuilles et la racine (§4.2).
3. Vérifier la signature sur `"mx/v1/sig-batch-root" ‖ N ‖ racine` sous la clé de l'auteur
   commun (§6.4).
4. Chaque opération reçoit sa preuve d'inclusion (position, N, chemin) et la signature de
   racine : elle peut être relayée seule en forme 2 sans nouvelle signature.

### 6.3 Forme 2 (et 5 après reconstruction)

1. Recalculer l'`OpId` ; contrôler la forme de la preuve (§3.3) ; recalculer la racine
   (§4.2). Un échec de forme ou de recalcul rend la preuve incohérente.
2. Vérifier la signature sur `"mx/v1/sig-batch-root" ‖ N ‖ racine` sous la clé `auteur` de
   l'opération.

### 6.4 Règle de vérification Ed25519 (D-079, D-083, L-8)

La vérification est celle de `verify_strict` d'`ed25519-dalek` 3.0. Elle DOIT être
appliquée **signature par signature** : aucune vérification groupée, aucune règle ZIP-215.
Pour la clé publique `A` (32 o), la signature `R ‖ S` (`R` : 32 o, `S` : 32 o petit-boutiste) et
le message `M` :

1. **Clé** : `A` DOIT se décompresser en un point de la courbe Edwards25519 ; sinon la clé
   est illisible. Le point NE DOIT PAS être d'ordre faible (ordre divisant 8, soit les huit
   points de petit ordre) ; sinon la clé est refusée.
2. **`S`** : `S` DOIT être un scalaire canonique, `S < ℓ` avec
   `ℓ = 2²⁵² + 27742317777372353535851937790883648493`. Sinon refus.
3. **`R`** : `R` DOIT se décompresser en un point ; ce point NE DOIT PAS être d'ordre faible.
4. Calculer `k = SHA-512(R ‖ A ‖ M) mod ℓ`, avec `R` et `A` **tels que reçus** (32 o chacun)
   et `M` le message entier (pas de préhachage, pas de contexte Ed25519ph).
5. **Équation sans cofacteur** : calculer `R' = [S]B − [k]A` et l'encoder sous forme
   compressée ; la signature est acceptée si et seulement si `R'` encodé est **égal octet
   pour octet** à `R`. Cette comparaison d'octets rend inutile une multiplication par le
   cofacteur 8 et refuse tout `R` non canonique.

Les vecteurs 100 à 111 de l'errata de la RFC 8032 sont commités dans
`crates/mx-crypto/src/unit.rs` avec leur verdict (seul le 103 est accepté).

**Clé canonique (D-083).** Le point décompressé de `A` DOIT, une fois recompressé, redonner
les 32 octets reçus. Un encodage non canonique d'un point (ordonnée `y ≥ 2²⁵⁵ − 19`, par
exemple `y = 3` écrit `f0 ff … ff 7f`) est refusé : la clé a un seul encodage accepté, celui
qui entre dans `k` et dans l'`OpId`.

**Préfixes de parents (D-105).** Les formes 3, 4 et 5 exigent des préfixes de parents
strictement croissants (§5.2) ; le décodage refuse sinon, sans trier ni dédoublonner. Deux
parents d'une opération qui partagent leurs 16 premiers octets ne peuvent donc pas être
compressés : l'émetteur n'a pas de forme compressée pour cette opération et envoie une forme
0, 1 ou 2.

## 7. Borne de candidats (D-102, D-104)

`MAX_RESOLUTION_TRIES = 16`.

- Forme 3 ou 5 : le produit (saturé) du nombre de clés, de noms et, pour chaque occurrence
  de préfixe, de candidats de parent ne dépasse pas 16. Au-delà, rien n'est vérifié.
- Forme 4 : la borne s'applique **entrée après entrée** (§5.6, étape 4) au nombre de
  combinaisons en cours (somme, sur les combinaisons partielles, du produit des noms et des
  candidats de parent de l'entrée, parents internes compris, minimum 1 par combinaison). Le
  nombre de clés candidates est lui aussi borné par 16. Il y a au plus 16 combinaisons
  complètes, donc au plus 16 vérifications de signature de racine.
- Le coût d'ouverture est d'au plus 16 vérifications strictes.

Une implémentation conforme DOIT appliquer la même borne : une borne plus large rend
possible une charge de vérification que d'autres nœuds refusent d'engager.

## 8. Voie post-quantique (D-095, L-6)

Aucune signature post-quantique ne tient dans une trame de 200 o (ML-DSA-44 : 2 420 o ;
FN-DSA-512 : environ 666 o, norme non finalisée). **Le format v1 n'évolue donc pas vers le
post-quantique par un simple changement de version d'enveloppe** : un changement de modèle
est nécessaire. La voie envisagée, non implémentée, est :

- signer seulement la **racine** des lots (§4.2) avec un algorithme post-quantique, un lot
  amortissant la taille de la signature sur ses N opérations ;
- **fragmenter** cette signature sur plusieurs trames ;
- garder l'`OpId` et la racine de Merkle (SHA-256) inchangés.

Il n'y a pas d'octet d'algorithme réservé dans v1. Les signatures à état (LMS, XMSS) sont
écartées : une clé d'état copiée sur un nœud capturé permet de forger.

## 9. Opérations de registre

Le registre d'un théâtre (`mx-registry`) ne retient que des opérations ordinaires (§2.3, forme 0
ou compressée) de nature particulière. Elles ne changent rien au fil : seul compte ce qui suit.

| Champ | Valeur imposée |
|---|---|
| nom | `/{théâtre}/_mx/state/key/{empreinte}` pour une clé ou `/{théâtre}/_mx/state/acl/{empreinte}` pour une règle ACL : théâtre de 1 à 8 o (segment du §2.2), cellule `_mx`, `empreinte` = 16 hexadécimaux minuscules de la clé visée (`mx/v1/key-name`, §4.1) ; le nom complet tient donc dans 40 o |
| classe | `state` (1) |
| priorité | `Flash` (2) |
| auteur | une clé de l'ancre de confiance du théâtre (clés d'administration) |
| parents | ignorés à l'admission |
| contenu | `map` CBOR canonique à clés entières, ci-dessous |

Contenu (`bstr(32)` : clé Ed25519 visée, d'empreinte égale à celle du nom ; `uint` : HLC brut,
§2.4) :

| Opération | Contenu | Remarque |
|---|---|---|
| enrôlement | `{0: 0, 2: bstr(32)}` ou `{0: 0, 2: bstr(32), 3: expires_at}` | clé `3` optionnelle (`uint`, HLC brut, +10 o) ; refusé si la clé visée est une clé d'administration |
| révocation | `{0: 1, 1: uint, 2: bstr(32)}` | la clé `1` est l'horizon de révocation ; une révocation PEUT viser une clé d'administration |
| octroi ACL | `{0: 2, 2: bstr(32), 3: tstr}` | clé cible et préfixe relatif au théâtre ; refusé si la clé visée est une clé d'administration |
| retrait ACL | `{0: 3, 1: uint, 2: bstr(32), 3: tstr}` | la clé `1` est l'horizon du retrait ; refusé si la clé visée est une clé d'administration |

Toute autre map, tout autre type, une clé de longueur différente de 32 o ou une clé faible est
refusé. Le sens de l'horizon et la décision d'autorisation sont ceux de `Registry::is_authorized`.

Un enrôlement sans clé `3` n'ajoute aucun octet au contenu. Avec `3: expires_at` (HLC brut,
`uint`), l'enrôlement n'autorise la clé cible qu'aux HLC inférieurs ou égaux à `expires_at` :
`Registry::is_authorized` est vrai si la clé n'est pas révoquée à l'HLC demandé, si l'auteur de
l'enrôlement n'est pas révoqué à l'HLC de cet enrôlement, et si au moins un enrôlement valide
n'a pas d'expiration ou vérifie `hlc <= expires_at`. Les enrôlements d'une même clé se
fusionnent par union (commutatif, associatif, idempotent) : un nouvel enrôlement renouvelle la
clé, et une révocation l'emporte toujours. L'HLC étant choisi par l'auteur, une clé volée peut
antidater ses opérations sous `expires_at` : l'expiration ne couvre qu'un nœud honnête oublié
hors ligne, jamais un vol de clé (qui relève de la révocation à horizon).

Vecteur de contenu, relu par `crates/mx-registry/tests/registry/vector.rs` : enrôlement de la
clé de graine `01` × 32 (empreinte `6171a7afa3e2221c`), `expires_at` égal au HLC
`0x019b76daa8000000` (2026-01-01T00:00:00Z), 48 o.

```hex enrolement-expirant
a3                                         | map(3)
00 00                                      | clé 0 : enrôlement
02 58 20 8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c | clé 2 : clé cible
03 1b 019b76daa8000000                     | clé 3 : expires_at (HLC brut)
```

Les entités de type `acl` portent les règles de contrôle d'accès (D-174). L'empreinte du nom
est celle de la clé cible (`mx/v1/key-name`, comme pour `key`), si bien que le nom tient dans
40 o même pour un théâtre de 8 o. La cible est une clé de nœud utilisable ; une clé
d'administration, une clé faible ou une empreinte non concordante est refusée. Le préfixe est
un `tstr` validé comme `EntityPrefix` relatif au théâtre (§2.2) : segments complets, sans
joker, jamais sous `_mx` ni `order`, au plus 4 segments et 37 o. Tout autre champ, code ou
CBOR non canonique est refusé.

Un octroi autorise la clé cible en écriture (`AccessPolicy::can_write`) sous son préfixe, par
segments complets (`"c42"` ne couvre pas `"c420"`), si la clé est autorisée à l'HLC demandé et
si l'auteur de l'octroi n'est pas révoqué à l'HLC de l'octroi. Un retrait du même couple
`(cible, préfixe)` coupe l'octroi à partir de l'HLC suivant son horizon : `horizon == 0 || hlc >
horizon` (coupure totale à 0), et sur plusieurs retraits valides du même couple le plus petit
horizon l'emporte ; un retrait dont l'auteur est révoqué à l'HLC de l'opération ne compte pas.
Sans octroi valide, aucune écriture n'est autorisée (*fail-closed*).

Vecteurs de contenu, relus par `crates/mx-registry/tests/registry/vector.rs` : octroi (49 o)
puis retrait (59 o) ACL de la clé de graine `01` × 32 (empreinte `6171a7afa3e2221c`) sous le
préfixe `c42/state` ; le retrait porte l'horizon HLC `0x019b76daa8000000`. Ces contenus ne
portent ni la clé d'administration signataire ni la priorité de l'opération.

```hex octroi-acl
a3                                         | map(3)
00 02                                      | clé 0 : octroi
02 58 20 8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c | clé 2 : clé cible
03 69 63 34 32 2f 73 74 61 74 65            | clé 3 : préfixe « c42/state »
```

```hex retrait-acl
a4                                         | map(4)
00 03                                      | clé 0 : retrait ACL
01 1b 019b76daa8000000                     | clé 1 : horizon (HLC brut)
02 58 20 8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c | clé 2 : clé cible
03 69 63 34 32 2f 73 74 61 74 65            | clé 3 : préfixe « c42/state »
```

### Contenu d'une opération `state` hors registre

Le contenu (`payload`, §2.3) d'une opération `state` dont la cellule n'est pas `_mx` est une
mutation de registre LWW. Il est à l'intérieur de l'octet-chaîne du contenu : l'enveloppe v1 et
l'opération ne changent pas d'un octet.

| Mutation | Contenu |
|---|---|
| sans effet | vide (c'est le contenu d'une opération de fusion de têtes) |
| poser | tableau CBOR canonique `[0, bstr]` : l'étiquette `0`, puis la valeur, opaque pour mx |

Tout autre contenu est refusé : CBOR non canonique (§2.1), étiquette inconnue, forme ou longueur
de tableau différente. Le contenu d'une `obs` reste opaque.

Ce tableau vaut pour une entité dont le type n'est préfixé ni `set-`, ni `map-`, ni `mapset-`
(§2.2, D-150, D-155).
Une entité dont le type est préfixé `set-` est un OR-set à ajout gagnant (D-139) :

| Mutation | Contenu |
|---|---|
| sans effet | vide |
| ajouter | tableau CBOR canonique `[1, bstr]` : l'étiquette `1`, puis l'élément, opaque pour mx |
| retirer | tableau CBOR canonique `[2, bstr]` : l'étiquette `2`, puis l'élément |

Une suppression n'efface que les ajouts du même élément dont elle descend dans le DAG ; un ajout
concurrent survit. Une étiquette qui n'appartient pas au type du nom (`0` dans un OR-set, `1` ou
`2` dans un registre) est refusée. La valeur publiée d'un OR-set est le tableau CBOR canonique
des éléments vivants (`bstr`), sans doublon, triés par ordre lexicographique des octets ; elle est
publiée, vide (`80`) comprise, dès qu'une opération de l'entité a eu un effet : un état qui n'a
reçu que des contenus vides n'a pas de valeur.

Une entité dont le type est préfixé `map-` ou `mapset-` est une OR-map (D-155). Chaque mutation
ne porte que la clé touchée :

| Mutation | Contenu | Types |
|---|---|---|
| poser | tableau CBOR canonique `[3, bstr, bstr]` : l'étiquette `3`, la clé, la valeur (opaque) | `map-` |
| ajouter | `[4, bstr, bstr]` : l'étiquette `4`, la clé, l'élément | `mapset-` |
| ôter | `[5, bstr, bstr]` : l'étiquette `5`, la clé, l'élément | `mapset-` |
| retirer une clé | `[6, bstr]` : l'étiquette `6`, la clé | `map-`, `mapset-` |
| sans effet | vide | les deux |

Une pose ou un ajout concurrent d'un retrait survit ; un retrait n'efface que les poses, ajouts
ou éléments de la clé dont il descend dans le DAG, et une pose descendante remplace son ancêtre
(départage des écritures concurrentes : HLC, auteur, `OpId`). Une étiquette étrangère au type du
nom est refusée. La valeur publiée est le tableau CBOR canonique des clés vivantes, triées par
ordre lexicographique des octets : pour `map-`, `[[clé, valeur], …]` ; pour `mapset-`,
`[[clé, [élément, …]], …]` avec les éléments triés ; une clé sans élément vivant n'y figure pas.
Elle est publiée, vide (`80`) comprise, dès qu'une opération de l'entité a eu un effet.

## 10. Gel et évolution

Le format v1 est **gelé** : la version d'opération (1, §2.3) et la version d'enveloppe (1,
§3, commune aux six formes) ne changent plus, et ce qui suit est figé :
formes 0 à 5, contextes et fonction de hachage (§4), forme compressée (§5), règle de
vérification (§6), borne de candidats (§7), contenus du registre (§9). Un octet d'une de ces
règles qui change est une **nouvelle version**, jamais une modification de v1. Les trames (§11) ne
sont pas figées (D-275) ; le message signé de l'accusé de garde (`mx/v1/sig-custody`, §4) l'est,
bien que cet accusé voyage dans une trame.

- Un décodeur v1 juge la version d'abord et refuse toute version inconnue par
  `CodecError::UnsupportedVersion`, pour chacune des six formes, sans paniquer (D-108).
- Un chiffrement d'en-tête propre à mx serait une version d'enveloppe v2 ; v1 ne réserve ni
  champ ni octet pour lui (D-089, D-108).
- Un seuil k sur n pour la révocation d'une clé d'administration ne change pas le fil
  (D-107, D-113).
- Une autre primitive (hachage, signature) passe aussi par une nouvelle version ; la voie
  post-quantique est au §8.

## 11. Trame

La trame est ce que mx remet au transport (`Transport::send`) : une étiquette de trame, puis
son contenu. Elle ne fait pas partie de l'enveloppe et n'appartient pas au gel du §10 : le
format v1 de l'enveloppe ne change pas d'un octet. Sa taille ne dépasse pas le budget de
trame ; l'en-tête de transport n'en fait pas partie.

Le tag `format-v1.0` ne fige pas les trames (D-275). Un nœud annoncera à son voisin les versions de
trames qu'il comprend ; chacun n'enverra que ce que l'autre comprend, et le plus ancien jeu commun
en cas de doute. Cette annonce n'existe pas encore : sa forme, sa taille et sa protection sont à
concevoir (#611).

**Étiquette de trame.** Le premier octet est le **type de trame**. Une trame vide est refusée.

| Type | Nom | Contenu après l'étiquette |
|---|---|---|
| `00` | trame d'enveloppe | une enveloppe, seule, jusqu'à la fin de la trame : canonique (§3, formes 0 à 2) ou compressée (§5, formes 3 à 5) |
| `01` | demande de parents | une demande (ci-dessous) |
| `02` | trame composite | de 1 à 8 éléments unitaires (ci-dessous) |
| `03` | accusé de garde | un accusé (ci-dessous) |
| `04` | indice de nom | un indice (`NameHint`, ci-dessous) |
| `05` | empreinte du registre | une empreinte (ci-dessous) |
| `06` | message de réconciliation | un message (ci-dessous) |
| `07` à `ff` | non définis | une trame de ce type est refusée |

**Trame d'enveloppe.** `00 ‖ enveloppe`. L'étiquette consomme **1 o**, sous la réserve de
4 o du budget de trame (D-047) : une enveloppe de 196 o tient donc dans une trame de 197 o.
L'enveloppe est décodée sous sa seule forme canonique (§2.1, §3, §5) : un octet de trop ou un
encodage non canonique refuse la trame entière. Un nœud qui émet n'écrit que les formes que
son moteur sait émettre ; un nœud qui reçoit accepte les formes 0 à 5.

Vecteur : la trame qui porte l'enveloppe de forme 0 de l'`obs` de référence (annexe A, étape
4, 174 o ; la trame fait 175 o). Il est relu par `crates/mx-engine/tests/engine/frame.rs`.

```hex trame-enveloppe
00                                         | type de trame : enveloppe
@obs-enveloppe-0                           | l'enveloppe de forme 0 de l'annexe A
```

Refusées : la trame vide ; `7f ‖ enveloppe` (type inconnu) ; `00 ‖ enveloppe ‖ 00` (octet
après l'enveloppe).

**Trame composite** (`02`, D-163, D-169). Elle réunit de 1 à 8 éléments unitaires, chacun avec son
type et son corps, dans l'ordre de priorité décidé par l'ordonnanceur. Le format est
`02 ‖ [type][longueur][corps]…` : `type` est l'étiquette de l'élément seul (`00` enveloppe,
`01` demande de parents, ou le type d'un autre élément défini), `longueur` est le nombre
d'octets du corps en entier non signé gros-boutiste sur **2 o**, et `corps` est exactement le
corps que l'élément porte dans une trame simple. Un émetteur qui n'a qu'un élément le met sous
son type simple, jamais sous `02` ; un récepteur accepte `02` dès un élément. Chaque appel à
`next_frame` respecte le budget de trame, étiquette `02` et longueurs comprises : un élément
coûte `1 + 2 + longueur` octets dans une trame composite.

Refusées : `02` sans élément ; plus de 8 éléments ; longueur ou corps tronqué ; un élément de
type `02` imbriqué ; un type d'élément inconnu ; un corps d'élément invalide pour son type.

**Trame de demande de parents** (`01`, D-123). `01 ‖ demande`, où la demande est la valeur CBOR
canonique (§2.1) `array(2)` : `[préfixes, noms]`.

| # | Champ | Type CBOR | Règle |
|---|---|---|---|
| 0 | préfixes | `array` de `bstr(16)` | préfixes d'`OpId` demandés, **strictement croissants** (ordre des octets) ; un `OpId` complet s'y ramène par ses 16 premiers octets |
| 1 | noms | `array` de `bstr(8)` | identifiants courts de nom (§5.1) dont le nom complet est demandé, **strictement croissants** |

Il y a de 1 à 8 références en tout (préfixes et noms confondus) : la demande la plus longue
fait 1 + 1 + 1 + 8 × 17 + 1 = 140 o au plus, sous le budget de trame. Une demande vide, de plus de
8 références, aux listes non strictement croissantes, à un élément de mauvaise longueur ou
suivie d'un octet de trop est refusée. La demande part vers le lien d'où est venue l'opération
en attente et bascule, après trois échecs par défaut sur ce voisin (réglable par classe), vers
un autre lien direct ouvert
(D-163) ; la réponse est faite d'opérations ordinaires, dans des trames d'enveloppe ou
composites : aucun type de trame ne la porte. La demande et la réponse passent par
l'ordonnanceur du lien. Le voisin renvoie, pour un préfixe, les opérations dont l'`OpId`
commence par lui ; pour un identifiant de nom, la plus petite opération de l'entité qui tient
avec son nom complet. Il peut ne pas répondre (nom oublié, identifiant en conflit, aucune forme
qui tienne dans le budget de trame) : une demande n'est jamais acquittée par un refus.

Vecteurs, relus par `crates/mx-engine/tests/engine/frame.rs` : un préfixe `11`×16 ; un
identifiant court `22`×8 ; deux préfixes (`11`×16 et `12`×16) et un identifiant (`22`×8).

```hex demande-prefixe
01                                         | type de trame : demande de parents
82                                         | array(2)
81 50 11111111111111111111111111111111     | un préfixe
80                                         | aucun nom
```

```hex demande-nom
01                                         | type de trame : demande de parents
82                                         | array(2)
80                                         | aucun préfixe
81 48 2222222222222222                     | un identifiant court
```

```hex demande-mixte
01                                         | type de trame : demande de parents
82                                         | array(2)
82 50 11111111111111111111111111111111     | deux préfixes, croissants
   50 12121212121212121212121212121212     |
81 48 2222222222222222                     | un identifiant court
```

Refusées : `01 82 80 80` (demande vide) ; deux fois le même préfixe, ou deux préfixes
décroissants ; neuf références ; `01 ‖ demande ‖ 00` (octet après la demande).

**Trame d'accusé de garde** (`03`, D-164). `03 ‖ accusé`, où l'accusé est la valeur CBOR
canonique (§2.1) `array(4)` :

| # | Champ | Type CBOR | Taille des données | Règle |
|---|---|---|---|---|
| 0 | empreinte du gardien | `bstr(4)` | 4 o | empreinte d'auteur du gardien (§4.1, D-085) |
| 1 | HLC du gardien | `uint` | comme §2.4 | horodatage du gardien au moment de l'accusé |
| 2 | préfixes | `array` de `bstr(16)` | 1 à 5 éléments, 17 o chacun | préfixes d'`OpId` gardés (§5.1), **strictement croissants** (ordre des octets) |
| 3 | signature | `bstr(64)` | 64 o | signature Ed25519 du gardien (§6.4) |

La signature porte sur le message
`"mx/v1/sig-custody" ‖ empreinte (4 o) ‖ HLC (u64 gros-boutiste, 8 o) ‖ préfixes (16 o chacun,
dans l'ordre du fil)`, sous la clé de nœud du gardien. Un accusé ne porte donc que des
préfixes de 16 o : au palier 1 (196 o utiles), 5 préfixes font une trame de **168 o** (167 o
de corps au HLC nominal de 9 o, plus l'étiquette), soit 4 à 5 opérations par accusé (D-159,
D-164). Un émetteur groupe au plus 5 préfixes par accusé et envoie les suivants dans un autre
accusé.

Refusées : une trame `03` sans accusé ou suivie d'un octet de trop ; une valeur non canonique ;
un tableau de longueur différente de 4 ou un champ d'un autre type ; une empreinte de longueur
différente de 4, une signature de longueur différente de 64 ou un préfixe de longueur
différente de 16 ; aucun préfixe, plus de 5 préfixes, ou des préfixes non strictement
croissants.

Vecteur, relu par `crates/mx-engine/tests/engine/frame.rs` : gardien de graine `11` × 32
(empreinte `7110ada8`), HLC `0x019b76daa8000000`, préfixes `11`×16 et `12`×16.

```hex trame-accuse-gardien
03                                         | type de trame : accusé de garde
84                                         | accusé : array(4)
44 7110ada8                                | empreinte du gardien
1b 019b76daa8000000                        | HLC du gardien
82                                         | préfixes : array(2)
50 11111111111111111111111111111111        | préfixe croissant 1
50 12121212121212121212121212121212        | préfixe croissant 2
58 40 8c696ee17de736cd039ab30afe02da9110af3a50f3e2178ab18900cead011c8bf897f5edfba63e4e3da69709dd75c69628e4f44dc0c1854d717030bda3b81a0a | signature
```

**Trame d'indice de nom** (`04`, D-163, D-169). `04 ‖ indice`, où l'indice est la valeur CBOR
canonique (§2.1) `array(2)` :

| # | Champ | Type CBOR | Taille des données | Règle |
|---|---|---|---|---|
| 0 | identifiant court | `bstr(8)` | 8 o | 8 premiers octets de `SHA-256("mx/v1/name-id" ‖ nom)` (§4.1) |
| 1 | nom complet | `tstr` | 1 à 40 o | nom d'entité valide (§2.2) |

L'indice est **auto-certifiant** : le récepteur recalcule l'identifiant court du nom complet
(§4.1) et refuse l'indice si les deux diffèrent, sans accorder aucune foi à l'émetteur et
sans effet sur son dictionnaire de noms. Un indice valide ne certifie qu'un nom et son
identifiant court : il ne prouve ni signature ni autorisation d'auteur.

Refusées : une trame `04` sans indice ou suivie d'un octet de trop ; une valeur non canonique ;
un tableau de longueur différente de 2 ou un champ d'un autre type ; un identifiant de longueur
différente de 8 ; un nom qui n'est pas un nom d'entité valide ; un identifiant différent du
recalcul ; un corps d'indice invalide dans une trame composite.

Vecteur, relu par `crates/mx-engine/tests/engine/frame.rs` : l'indice du nom de l'`obs` de
référence (`/t1/c42/obs/track/7f3a`, identifiant court `f151ff9325f1eae6`), 34 o.

```hex trame-indice-nom
04                                         | type de trame : indice de nom
82                                         | indice : array(2)
48 f151ff9325f1eae6                        | identifiant court de nom (8 o)
76 2f74312f6334322f6f62732f747261636b2f37663361 | nom complet
```

**Trame d'empreinte du registre** (`05`, D-142, D-163). Elle sert à l'amorçage d'un lien, puis
est répétée sur le lien ouvert pour détecter un écart de registre (cadence : D-195, D-200, D-267) :
`05 ‖ empreinte`, où l'empreinte est la valeur CBOR canonique (§2.1) `bstr(32)`. Le type `05`
est l'étiquette de la trame seule et celle de l'élément dans une trame composite.

L'empreinte du registre est `SHA-256("mx/v1/registry-fp" ‖ contenu)`, où `contenu` est la
valeur CBOR canonique `array(6)` : `[théâtre, ancre, enrôlements, révocations, octrois ACL,
retraits ACL]`. Le théâtre est un `tstr` (§2.2) ; l'ancre est un `array` de `bstr(32)` en ordre
croissant des octets ; les enrôlements sont un `array` de `array(3)` `[clé enrôlée bstr(32),
auteur bstr(32), HLC uint]` sans expiration ou de `array(4)` `[clé enrôlée bstr(32), auteur
bstr(32), HLC uint, expires_at uint]` avec expiration, triés par clé, puis auteur, puis HLC,
puis absence d'expiration avant expiration croissante ; les révocations sont un `array` de
`array(4)` `[clé révoquée bstr(32), auteur bstr(32), HLC de l'opération uint, horizon uint]`
triées par clé, auteur, HLC, horizon ; les octrois ACL sont un `array` de `array(4)` `[cible
bstr(32), préfixe tstr, auteur bstr(32), HLC uint]` triés par cible, préfixe, auteur, HLC ; les
retraits ACL sont un `array` de `array(5)` `[cible bstr(32), préfixe tstr, auteur bstr(32),
HLC de l'opération uint, horizon uint]` triés par cible, préfixe, auteur, HLC, horizon. Deux
registres de même contenu ont la même empreinte ; toute différence de contenu la change, y
compris un vote de révocation partiel d'administration.

Une trame `05` fait 35 o (étiquette, tête `58 20`, 32 o). Refusées : une trame `05` sans
empreinte ou suivie d'un octet de trop ; une valeur non canonique ; un champ d'un autre type
qu'un `bstr` ou d'une longueur différente de 32.

Vecteur, relu par `crates/mx-engine/tests/engine/frame.rs` et
`crates/mx-registry/tests/registry/fingerprint.rs` : registre du théâtre `t1`, ancre clé de
graine `a1` × 32, enrôlement par cette ancre de la clé de graine `07` × 32 à l'HLC 1000
(empreinte `d8ba738e9591902947fc9fb801b98e4b02fb6d16aed8881aa15898829ff29daf`).

```hex trame-empreinte-registre
05                                         | type de trame : empreinte du registre
5820                                       | bstr(32)
d8ba738e9591902947fc9fb801b98e4b02fb6d16aed8881aa15898829ff29daf | empreinte du registre
```

Vecteur du même registre avec `expires_at` égal à 2000, relu par
`crates/mx-engine/tests/engine/frame.rs` et
`crates/mx-registry/tests/registry/fingerprint.rs` : l'enrôlement est l'`array(4)`
`[clé, auteur, 1000, 2000]` (empreinte
`d0ec2feeec6ecc683c1cea6aea62558a53fca65217352494b4a51dc0ff38b4de`).

```hex trame-empreinte-registre-expirant
05                                         | type de trame : empreinte du registre
5820                                       | bstr(32)
d0ec2feeec6ecc683c1cea6aea62558a53fca65217352494b4a51dc0ff38b4de | empreinte du registre avec expiration
```

Vecteur du même registre avec une révocation de la clé de graine `07` × 32 par l'ancre à
l'HLC 1000, horizon 500, relu par `crates/mx-engine/tests/engine/frame.rs` et
`crates/mx-registry/tests/registry/fingerprint.rs` : la révocation est l'`array(4)`
`[clé, auteur, 1000, 500]` (empreinte
`a846eb3833423f385a4e35df0492721a198f61ca054e4e60b15e070ed3a7e975`).

```hex trame-empreinte-registre-revocation
05                                         | type de trame : empreinte du registre
5820                                       | bstr(32)
a846eb3833423f385a4e35df0492721a198f61ca054e4e60b15e070ed3a7e975 | empreinte du registre avec révocation
```

**Trame de réconciliation** (`06`, D-056, D-066, D-181). Elle porte un message de
réconciliation par plages entre deux pairs : `06 ‖ message`, où le message est la valeur CBOR
canonique (§2.1) `array(3)` : `[session, drapeaux, plages]`. Le type `06` est l'étiquette de la
trame seule et celle de l'élément dans une trame composite. La trame entière, étiquette
comprise, ne dépasse jamais le budget de trame.

| # | Champ | Type CBOR | Règle |
|---|---|---|---|
| 0 | session | `uint` | de 0 à 2³² − 1 ; choisie par l'initiateur, recopiée par le répondeur ; `Range` en prend un neuf à chaque message de l'initiateur et ignore la réponse d'un numéro qu'il a quitté |
| 1 | drapeaux | `uint` | bit 0 : passe (0 `Flash`, 1 `Immediate` et `Routine`) ; bit 1 : émetteur (0 initiateur, 1 répondeur) ; bit 2 : empreintes de 8 o (0 : 16 o) ; bit 3 : destinataire de l'échange de têtes `NaiveHeads` (0 l'initiateur de la session, 1 le pair qui l'a reprise ; 0 pour tout autre message, que `Range` et `NaiveIds` refusent s'il est posé) ; les autres bits valent 0 |
| 2 | plages | `array` de 0 à 255 entrées | ci-dessous |

La réconciliation porte sur les opérations applicatives du journal : celles de la cellule `_mx`
n'y figurent pas, le registre se synchronise par la trame `05` (D-171). Elle se fait en deux
passes : la passe 0 réconcilie les opérations de priorité `Flash`, la passe 1 celles de
priorité `Immediate` et `Routine`, ensemble. Un message ne mêle jamais deux passes.

**Position.** Les opérations sont rangées par HLC (§2.4) puis par `OpId` : la position d'une
opération est l'entier gros-boutiste de 40 o `HLC (8 o) ‖ OpId (32 o)`.

**Plages.** Une entrée est un `array(2)` `[borne, corps]`. La borne est la borne supérieure,
exclue, de la plage ; la plage commence à la borne de l'entrée précédente, ou à la position 0
pour la première. La borne est `null` (jusqu'à la fin de l'espace) ou un `array(2)`
`[hlc, préfixe]` : `hlc` est un `uint` et `préfixe` un `bstr` de 0 à 32 o qui ne se termine pas
par `00` ; la position est `hlc ‖ préfixe`, complétée de zéros à 40 o. Les bornes sont
strictement croissantes, la première est supérieure à la position 0, et `null` ne peut figurer
qu'en dernière entrée. Au-delà de la dernière borne, les deux ensembles sont réputés égaux : un
message sans entrée signifie « tout est égal ».

Le corps de l'entrée est l'un des trois :

| Corps | Type CBOR | Sens |
|---|---|---|
| égal | `uint` 0 | l'émetteur tient les deux ensembles de la plage pour égaux |
| empreinte | `bstr` de 16 o (8 o si le bit 2 est posé) | empreinte de la plage de l'émetteur |
| liste | `array` de `bstr(32)` | tous les `OpId` de la plage de l'émetteur, **strictement croissants** (ordre des octets) |

L'**empreinte** d'une plage de `n` opérations est `SHA-256(somme ‖ n)` tronqué à 16 ou 8 o :
`somme` est la somme, modulo 2²⁵⁶, des `OpId` lus petit-boutiste (32 o petit-boutiste) et `n`
un entier de base 128 gros-boutiste, le bit de poids fort de chaque octet sauf le dernier étant
posé (`0` pour 0, `81 00` pour 128). C'est l'empreinte de `negentropy` : aucun contexte de
séparation de domaine n'y est ajouté (§4.1).

**Échange.** L'initiateur ouvre la passe 0 par une entrée `null` couvrant tout l'espace : une
liste si sa plage est assez petite, sinon son empreinte. Le répondeur ne garde aucun état : il
répond à chaque message, même vide, par un message de même session et de même passe, dont le
bit 1 est posé. Pour chaque entrée reçue, il applique la première règle qui convient :

1. corps « égal » : il répond « égal » ;
2. empreinte : si la sienne est identique, « égal » ; sinon il traite la plage comme une
   plage à éclaircir (règle 4) ;
3. liste : soit `mine` le nombre d'opérations de sa plage, `fenêtre` la fenêtre d'envoi (deux fois
   `(budget − 80) / 34`) et `room` le minimum entre le travail restant et : pour une liste vide,
   ce qui reste d'**une** fenêtre après les opérations que le message rend déjà à envoyer ; pour
   une liste non vide, ce qui reste de **deux** fenêtres (`NaiveIds` ne borne pas ce nombre). Si
   `mine <= room`, il compare les deux listes, répond « égal », et en déduit les `OpId` qu'il doit
   envoyer (les siens, absents de la liste) et demander (ceux de la liste qu'il n'a pas). Un
   message ne rend donc jamais à envoyer plus de deux fenêtres. Sinon :
   - pour une liste vide (que la fusion ci-dessous étend à toute une plage), il lit les premières
     clés que `room` permet, les rend à envoyer, répond « égal » jusqu'à la clé suivante, puis
     traite le reste de la plage comme une plage à éclaircir. Si aucune clé n'est permise (`room`
     nul, ou un seul point de travail restant, gardé pour l'empreinte du reste), il clôt le message
     par l'empreinte du reste ;
   - pour une liste non vide : si sa plage tient dans un message neuf (`mine` d'au plus deux
     fenêtres) et que le message rend déjà des opérations à envoyer, il le clôt par l'empreinte du
     reste (`null`) afin que la plage soit comparée entière au message suivant ; sinon il traite la
     plage comme une plage à éclaircir (règle 4) ;
4. plage à éclaircir : si elle compte au plus `(budget − 80) / 34` identifiants (au moins un, et
   `mx-sync` n'en écrit pas plus de 32 par défaut, la fenêtre de la règle 3 n'en dépendant pas), il
   répond par sa liste ; sinon il la coupe en parts de largeur voisine et répond pour chaque part
   par sa liste si elle est assez petite et tient, sinon par son empreinte. `mx-sync` prend le plus
   grand nombre de parts, de 2 à 16, dont les empreintes tiennent toutes dans le budget restant en
   laissant 68 o libres. Si aucun nombre ne tient et que le message porte déjà autre chose que des
   « égal », il le clôt par l'empreinte du reste ; sinon il prend le plus grand nombre qui tient
   sans ces 68 o, ou à défaut écrit ce qui tient d'un découpage en 2. Une plage trop étroite pour
   ce nombre de parts est coupée en 2. Les bornes des parts sont arrondies à la forme la plus
   courte qui reste après la précédente. `mx-sync` coupe à partir de la première clé de la plage
   (la première part commençant à la borne de la plage) ; une plage sans borne supérieure se coupe
   entre cette clé et une position qui suit son plus grand HLC, que le répondeur cherche par au
   plus 11 empreintes par priorité de la passe : elle dépasse ce HLC d'au plus un seizième de son
   écart à la première clé. Le nombre de parts et la précision de cette fin sont des choix de
   l'émetteur : toutes les bornes sont sur le fil, le pair n'a pas à les connaître.

Les entrées « égal » consécutives, et les listes vides consécutives, se fusionnent en une seule
entrée. Les « égal » de fin de message sont omis. Si le budget de trame ne laisse plus la place
d'une entrée, ou si le plafond de travail est atteint, le message se termine par une entrée
`null` portant l'empreinte du reste de l'espace, depuis la dernière borne écrite ; l'autre pair
reprend la réconciliation de ce reste. Une liste qui ne tient pas est coupée à la dernière clé
qui tient : la borne de la plage écrite est cette clé, et le reste suit dans l'entrée `null`.
Le message d'un pair ne dépasse jamais le budget de trame de ce pair ; un budget inférieur à
160 o est servi comme s'il valait 160 o. Le plafond de travail borne, par message reçu, le nombre
d'appels au journal et d'éléments lus ; le répondeur ne parcourt jamais le journal entier.

L'initiateur applique les mêmes règles aux réponses. Un message du répondeur dont le traitement
ne produit aucune entrée termine la passe : l'initiateur ouvre alors la passe 1 sous un numéro de
session neuf (`Range` en change à chaque message, champ session), puis, la passe 1 terminée,
referme la session. Chaque pair rend les opérations à envoyer et à demander qu'il a déduites des
listes qu'il a comparées ; la réunion de ce que
déduisent les deux pairs est la différence exacte des deux ensembles.

**Ligne de base `NaiveIds`** (D-056, D-188). Elle emploie la même trame : l'initiateur envoie, passe
après passe, des entrées « égal » puis liste couvrant ses identifiants par tranches ordonnées qui
remplissent le budget, et attend l'acquittement du répondeur avant la tranche suivante.

**Ligne de base `NaiveHeads`** (D-056, D-188). Chaque pair interroge l'autre à son tour, sur la
même trame : le *pilote* interroge, l'autre pair ne garde aucun état et répond à chaque message
depuis son journal seul. Les **têtes** d'un pair, dans une passe, sont celles de ses opérations de
cette passe qu'aucune autre ne remplace : une opération `state` qu'aucune autre ne cite comme
parent, et pour une `obs` l'opération que le journal retient pour son entité (la dernière selon
`(hlc, auteur, OpId)`). La cellule `_mx` n'y figure pas. Le bit 3 des drapeaux désigne le
destinataire : 0 pour l'initiateur de la session, 1 pour le pair qui l'a reprise ; le répondeur
répond avec le bit inverse de celui qu'il a reçu.

Quatre messages, tous de borne `null` sauf la réponse de têtes :

| Message | Émetteur | Forme |
|---|---|---|
| demande de têtes | pilote | entrée « égal » de borne le curseur (omise au curseur 0), puis entrée `null` de liste vide |
| têtes | pair | comme une tranche de `NaiveIds` : « égal » jusqu'au curseur (omis au curseur 0), puis liste des têtes de la passe à partir du curseur, de borne la position de la première tête non écrite, `null` si c'est la dernière ; au plus `(budget − 104) / 34` identifiants, au moins un |
| demande de parents | pilote | entrée de borne `null` (refusée sinon) de corps `array(2)` `[1, ids]` : `ids` sont des `bstr(32)` strictement croissants |
| parents | pair | entrée `null` de corps `array(2)` `[2, réponses]` : une réponse par identifiant demandé, dans l'ordre, autant que le budget en permet |

Une réponse est un `array` : `[id]` si le pair n'a pas l'opération ; `[id, parents]` pour une
opération `state`, `parents` étant les 0 à 3 `OpId` de ses parents, strictement croissants ;
`[id, nom, hlc, auteur]` pour une `obs`, avec le nom de son entité (`tstr`), son HLC (`uint`) et
son auteur (`bstr(32)`). Une réponse au nom d'une entité qui n'est pas de classe `obs` est
refusée.

Le pilote rapproche chaque réponse de parents de sa demande par identifiant : l'ordre n'importe
pas ; une réponse à un identifiant qui n'a pas été demandé, ou répétée, est ignorée ; un identifiant
demandé sans réponse est demandé de nouveau tant que la réponse en contient au moins une.

Un message de l'initiateur ou du pair qui ne contient aucune entrée *relaie* : il donne le tour de
pilote pour la passe de son en-tête. Un message de répondeur sans entrée, adressé à l'initiateur,
clôt la session. L'ordre des tours est : l'initiateur sur la passe 0, le pair sur la passe 0,
l'initiateur sur la passe 1, le pair sur la passe 1.

Le pilote d'une passe lit les têtes de l'autre par tranches, du curseur 0 à la dernière. Dans la
passe 0, il commence par demander les parents que son propre journal cite sans les détenir
(`Store::missing_parents`) : le pair les cite, ils ne sont donc la tête de personne. Pour
chaque tête qu'il n'a pas, il demande les parents, par groupes qui tiennent dans le budget, puis
ceux de chaque parent qu'il n'a pas non plus, jusqu'à ce qu'il n'en reste aucun ; il ne demande
jamais deux fois un identifiant dans une passe. Il demande ensuite à son pair (`to_request`) toute
opération `state` dont il a reçu la réponse, et toute `obs` qu'il n'a pas ou que la sienne ne
remplace pas : il ne demande jamais une `obs` plus ancienne que celle qu'il détient pour la même
entité. Un identifiant que le pair n'a pas est abandonné. Une réponse qui ne répond à aucun
identifiant demandé termine la poursuite, et une borne de têtes qui n'avance pas termine la
lecture. Aucun pair ne rend d'opération à envoyer (`to_send`) : chacun demande ce qui lui manque
pendant son tour.

Refusées : une trame `06` sans message ou suivie d'un octet de trop ; une valeur non canonique ;
une session au-delà de 2³² − 1 ; un drapeau inconnu ; plus de 255 entrées ; une entrée qui n'est
pas un `array(2)` ; une borne d'une autre forme que `null` ou `[uint, bstr]`, un préfixe de plus
de 32 o ou terminé par `00`, des bornes qui ne croissent pas strictement ou une borne `null`
suivie d'une entrée ; une empreinte d'une longueur différente de celle des drapeaux ; un
identifiant de longueur différente de 32 o ou des identifiants qui ne croissent pas
strictement ; un corps `array` dont le premier élément est un `uint` autre que 1 ou 2, ou dont
le second n'est pas un `array` ; une réponse de parents qui n'est pas de l'une des trois formes, qui
cite plus de 3 parents, ou dont le nom n'est pas celui d'une entité `obs`.

Vecteur, relu par `crates/mx-sync/src/frame.rs` : l'ouverture de la passe 0 de la session 1 par
une empreinte de 16 o (24 o).

```hex trame-synchro-ouverture
06                                         | type de trame : réconciliation
83                                         | message : array(3)
01                                         | session 1
00                                         | drapeaux : passe 0, initiateur, empreintes de 16 o
81                                         | plages : array(1)
82 f6                                      | entrée : borne null (fin de l'espace)
50 1fd4247443c9440cb3c48c2885193719        | corps : empreinte de 16 o
```

Vecteur, relu par `crates/mx-sync/src/frame.rs` : une réponse du répondeur, session 300, passe 1,
empreintes de 8 o, avec une plage égale, une liste de deux identifiants et le reste de l'espace.

```hex trame-synchro-reponse
06                                         | type de trame : réconciliation
83                                         | message : array(3)
19 012c                                    | session 300
07                                         | drapeaux : passe 1, répondeur, empreintes de 8 o
83                                         | plages : array(3)
82 82 1b 019b76daa8000000 41 11            | borne : HLC et préfixe `11`
00                                         | corps : égal
82 82 1b 019b76daa8001000 40               | borne : HLC, préfixe vide
82                                         | corps : liste de deux identifiants
5820 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | identifiant 1
5820 bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb | identifiant 2
82 f6                                      | dernière entrée : borne null
48 0102030405060708                        | corps : empreinte de 8 o
```

Vecteur, relu par `crates/mx-sync/src/frame.rs` : l'acquittement qui termine la passe 0 de la
session 1.

```hex trame-synchro-fin
06                                         | type de trame : réconciliation
83                                         | message : array(3)
01                                         | session 1
02                                         | drapeaux : passe 0, répondeur, empreintes de 16 o
80                                         | plages : aucune entrée
```

Vecteur, relu par `crates/mx-sync/src/frame.rs` : la demande des parents de deux identifiants,
session 7, passe 0, envoyée par l'initiateur au pair qui a repris la session (bit 3 posé).

```hex trame-synchro-demande-parents
06                                         | type de trame : réconciliation
83                                         | message : array(3)
07                                         | session 7
08                                         | drapeaux : passe 0, initiateur, empreintes de 16 o, destinataire repris
81                                         | plages : array(1)
82 f6                                      | entrée : borne null
82                                         | corps : array(2)
01                                         | étiquette 1 : demande de parents
82                                         | identifiants : array(2)
5820 1111111111111111111111111111111111111111111111111111111111111111 | identifiant 1
5820 2222222222222222222222222222222222222222222222222222222222222222 | identifiant 2
```

Vecteur, relu par `crates/mx-sync/src/frame.rs` : la réponse, avec un `state` de deux parents, une
`obs` et un identifiant que le pair n'a pas.

```hex trame-synchro-parents
06                                         | type de trame : réconciliation
83                                         | message : array(3)
07                                         | session 7
02                                         | drapeaux : passe 0, répondeur, destinataire l'initiateur
81                                         | plages : array(1)
82 f6                                      | entrée : borne null
82                                         | corps : array(2)
02                                         | étiquette 2 : parents
83                                         | réponses : array(3)
82                                         | réponse 1, un `state` : array(2)
5820 1111111111111111111111111111111111111111111111111111111111111111 | identifiant
82                                         | parents : array(2)
5820 0101010101010101010101010101010101010101010101010101010101010101 | parent 1
5820 0202020202020202020202020202020202020202020202020202020202020202 | parent 2
84                                         | réponse 2, une `obs` : array(4)
5820 2222222222222222222222222222222222222222222222222222222222222222 | identifiant
72 2f74312f63312f6f62732f747261636b2f61    | nom : `/t1/c1/obs/track/a`
1b 019b76daa8000000                        | HLC
5820 0909090909090909090909090909090909090909090909090909090909090909 | auteur
81                                         | réponse 3, absent : array(1)
5820 3333333333333333333333333333333333333333333333333333333333333333 | identifiant
```

Vecteur, relu par `crates/mx-sync/src/frame.rs` : le relais qui donne le tour de pilote de la
passe 1 au pair qui a repris la session.

```hex trame-synchro-relais
06                                         | type de trame : réconciliation
83                                         | message : array(3)
07                                         | session 7
09                                         | drapeaux : passe 1, initiateur, destinataire repris
80                                         | plages : aucune entrée
```

## Annexe A. Exemple pas à pas : l'`obs` de référence

Entrées : graine `07` × 32 (Ed25519) ; nom `/t1/c42/obs/track/7f3a` ; aucun parent ; HLC
`0x019b76daa8000000` ; priorité `Routine` (0) ; contenu : 32 octets `22`. Définition en code :
`crates/mx-crypto/examples/surcout/reference.rs`. Dans les blocs, « `|` » commence un
commentaire et `@nom` reprend un autre bloc.

**Étape 1 : l'opération canonique (§2.3), 105 o.**

```hex obs-op
88                                         | array(8)
01                                         | version 1
76 2f74312f6334322f6f62732f747261636b2f37663361 | tstr(22) : le nom
80                                         | parents : array(0)
1b 019b76daa8000000                        | hlc : uint 64 bits
58 20 ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c | auteur : bstr(32)
00                                         | classe : obs
00                                         | priorité : Routine
58 20 2222222222222222222222222222222222222222222222222222222222222222 | contenu : bstr(32)
```

**Étape 2 : l'`OpId` (§2.5)** = SHA-256(`"mx/v1/op-id"` ‖ les 105 octets ci-dessus).

```hex obs-op-id
015383c95d87b7db630c79b07772a81fd1fddc432da201b31b74885a2c626599
```

**Étape 3 : le message signé (§3.1)** = `"mx/v1/sig-op"` ‖ `OpId`, 44 o.

```hex obs-message-signe
6d782f76312f7369672d6f70                   | "mx/v1/sig-op"
015383c95d87b7db630c79b07772a81fd1fddc432da201b31b74885a2c626599 | OpId
```

**Étape 4 : l'enveloppe de forme 0 (§3.1), 174 o.** La signature Ed25519 du message de
l'étape 3 est `c02ad5d8…0b403` (64 o).

```hex obs-enveloppe-0
84                                         | array(4)
01                                         | version d'enveloppe
00                                         | forme 0
@obs-op                                    | l'opération de l'étape 1
58 40 c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403 | signature : bstr(64)
```

**Étape 5 : les références (§5.1).** Empreinte d'auteur = 4 premiers octets de
SHA-256(`"mx/v1/author-fp"` ‖ clé) ; identifiant court = 8 premiers octets de
SHA-256(`"mx/v1/name-id"` ‖ `"/t1/c42/obs/track/7f3a"`).

```hex obs-empreinte-auteur
e200fc09
```

```hex obs-id-court
f151ff9325f1eae6
```

**Étape 6 : la forme 3, nom complet (§5.2), 143 o.** Mêmes HLC, classe, priorité, contenu et
signature ; l'auteur devient l'empreinte ; la liste des parents est vide.

```hex obs-compressee
8a                                         | array(10)
01                                         | version d'enveloppe
03                                         | forme 3
76 2f74312f6334322f6f62732f747261636b2f37663361 | nom complet : tstr(22)
80                                         | préfixes de parents : array(0)
1b 019b76daa8000000                        | hlc
44 e200fc09                                | empreinte d'auteur : bstr(4)
00                                         | classe
00                                         | priorité
58 20 2222222222222222222222222222222222222222222222222222222222222222 | contenu
58 40 c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403 | signature de la forme 0
```

**Étape 7 : la même, avec l'identifiant court (§5.1), 129 o.**

```hex obs-compressee-courte
8a                                         | array(10)
01 03                                      | version, forme 3
48 f151ff9325f1eae6                        | identifiant court : bstr(8)
80                                         | préfixes : array(0)
1b 019b76daa8000000                        | hlc
44 e200fc09                                | empreinte d'auteur
00 00                                      | classe, priorité
58 20 2222222222222222222222222222222222222222222222222222222222222222 | contenu
58 40 c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403 | signature
```

**Étape 8 : ouverture (§5.5).** Le récepteur résout l'empreinte `e200fc09` en la clé
`ea4a6c63…d22c` (la seule clé enrôlée d'empreinte égale) et, pour l'étape 7, l'identifiant
`f151ff9325f1eae6` en `/t1/c42/obs/track/7f3a`. Il reconstruit les 105 octets de l'étape 1,
retrouve l'`OpId` de l'étape 2 et vérifie la signature sur le message de l'étape 3.

## Annexe B. Exemple de racine de lot : trois opérations

Trois `obs` du même auteur : le nom est `/t1/c42/obs/track/000i` (`i` = 0, 1, 2), même HLC et
même clé qu'à l'annexe A, `Routine`, contenu `bstr(4)` égal à `i` en `u32` gros-boutiste.
Leurs `OpId` se calculent comme à l'annexe A ; les feuilles sont
`SHA-256("mx/v1/merkle-leaf" ‖ OpId)` :

```hex lot-3-feuille-0
a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c
```

```hex lot-3-feuille-1
62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d2
```

```hex lot-3-feuille-2
fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d
```

Pour N = 3, `split` = 2 : la gauche porte les feuilles 0 et 1, la droite la feuille 2.

```hex lot-3-noeud-01
128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda
```

La racine est `SHA-256("mx/v1/merkle-node" ‖ nœud₀₁ ‖ feuille₂)`.

```hex lot-3-racine
f94207a553e23605e5c3cf964d2ea4d5bf7395991c7c7e1e3c0c543270b6b435
```

Le message de la signature de racine (§4.1) est :

```hex lot-3-message-racine
6d782f76312f7369672d62617463682d726f6f74   | "mx/v1/sig-batch-root"
00000003                                   | N = 3
f94207a553e23605e5c3cf964d2ea4d5bf7395991c7c7e1e3c0c543270b6b435 | racine
```

Preuves de ce lot : position 0 : `[feuille₁, feuille₂]` ; position 1 : `[feuille₀,
feuille₂]` ; position 2 : `[nœud₀₁]`. Octets complets d'une forme 2 : `THREE_OP_PROOF_AT_1`
dans `crates/mx-crypto/tests/proof_vectors.rs`.
