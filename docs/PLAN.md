# Plan

> Statut : **tranche 1 en préparation**, mis à jour après questions/01 (D-017 à D-034).
> P-4, P-5, P-6 et P-8 sont acceptées (D-020, D-030, D-031, D-032) ; P-1, P-2, P-3 et
> P-7 restent proposées.
> Versions des crates vérifiées le 2026-11-25 sur crates.io et dans leurs sources.

## 1. Découpage par tranches

Chaque tranche se termine par : tests verts, `sh scripts/ci.sh` propre (formatage,
clippy `-D warnings`, tests, documentation), un commit, un résumé (fait / chiffres mesurés
/ risques / décision à valider), puis un arrêt pour validation. Revue d'architecture après
les tranches 3, 6 et 9.

À partir de la tranche 3, le moteur `mx-engine` existe et chaque tranche l'enrichit : une
tranche se teste donc de bout en bout, de l'écriture locale à la publication, dans un seul
processus (P-1).

| # | Tranche | Livrable | Mesures |
|---|---|---|---|
| 0 | Fondations | ce plan, `ARCHITECTURE.md`, `INTEGRATION.md`, `DECISIONS.md` ; workspace de 18 crates vides ; ports documentés (`mx-ports`) ; types déclarés ; CI locale | aucune |
| 1 | Modèle, codec, crypto et registre (D-034) | `mx-core` (types, validation des noms, HLC avec `UnixMillis`, forme canonique de l'opération, de l'enveloppe et des valeurs génériques) ; `mx-ports` figé, sans `Codec` ; `mx-crypto` (`OpId`, signature unitaire, vérification stricte et groupée, arbre de Merkle RFC 9162, lot entier et lot avec preuve, rejet des clés faibles) ; `mx-registry` (enrôlement, révocation, horizon, requête d'autorisation) ; vecteurs de référence ; proptest (aller-retour, rejet du non-canonique, indépendance à l'ordre d'insertion, monotonie HLC, preuves, convergence du registre) ; test de règle de dépendance | surcoût par opération selon D-033 (deux opérations de référence ; contenus de 32, 64 et 256 o ; trois formes de signature ; N = 1, 10, 50 ; tient ou non : enveloppe ≤ 196 o, D-047) ; µs/op en signature et vérification (unitaire, groupée, lot) |
| 2 | Leviers de surcoût (D-034) | à partir des chiffres de la tranche 1 : choix et mise en œuvre des leviers (index court d'auteur attribué par le registre, théâtre et cellule implicites, auteur mis en facteur dans un lot, champ de classe redondant…) ; essai jetable de mesure de l'en-tête Zenoh, bloquant pour le gel (D-048) ; puis **gel du format v1** | surcoût par opération avant et après chaque levier ; octets d'en-tête Zenoh par message et trame de lien nécessaire (D-048) |
| 3 | Journal | `mx-dag`, `mx-store-mem`, `mx-engine` minimal : écriture locale → signature → insertion → têtes ; réception → vérification → contrôle du registre → insertion ou attente des parents | ops/s en insertion |
| 4 | CRDT | `mx-crdt` (LWW pour `obs`, deltas pour `state`), branché dans le moteur ; recalcul en excluant un auteur révoqué au-delà de son horizon (D-028) ; proptest : commutativité, associativité, idempotence | taille des deltas |
| 5 | Priorités, garde et accès | `mx-sched`, `mx-custody`, branchés dans le moteur ; port `AccessPolicy` (droits par préfixe, reste de Q-1) | délai `Flash` sous saturation `Routine` |
| 6 | Réconciliation et simulateur | `mx-sync` (réconciliation par plages, P-2), `mx-transport-sim`, `mx-sim` (D-016) | octets et allers-retours pour converger ; convergence à 10/30/50 % de perte ; part des réémissions dans les octets émis |
| 7 | Stockage persistant | `mx-store-redb` | débit d'écriture, reprise après crash |
| 8 | Transport Zenoh | `mx-transport-zenoh` | latence et surcoût réels sur boucle locale |
| 9 | Façade et intégration | `matrix` (`NodeConfig` TOML, `NodeBuilder`, `Node`), exemple de bout en bout, `mx-adapter-hydris` (selon Q-2b) | scénario de démonstration |
| 10 | FEC, conditionnelle | `mx-fec`, décorateur RaptorQ de `Transport` (P-3) | octets pour converger avec et sans FEC, à 30 et 50 % de perte |

Les numéros de tranche ne changent pas (D-034) : la tranche 1 absorbe l'ancienne tranche
« Crypto » et le cœur du registre ; la tranche 2 devient celle des leviers de surcoût.

Dépendances entre tranches : 1 → 2 → 3 → 4 → 5 → 6, puis 7 et 8 indépendantes l'une de
l'autre (crates différentes, parallélisables), puis 9. La tranche 10 n'a lieu que si la
tranche 6 en remplit le critère de déclenchement (P-3).

## 2. Propositions de cette étape, à valider

| # | Proposition | Pourquoi | Touche |
|---|---|---|---|
| P-1 | **Nouveau crate `mx-engine`** : la machine à états du nœud, sans entrées-sorties, générique sur les ports. `matrix` et `mx-sim` le pilotent tous deux. | Sans lui, l'assemblage d'un nœud est écrit deux fois (`mx-sim` puis `matrix`) : c'est le risque de doublon noté par D-016. Il rend aussi chaque tranche testable de bout en bout dès la tranche 3. | ARCHITECTURE §4, D-016 (`mx-sim` dépend de `mx-engine`) |
| P-2 | **Réconciliation par plages écrite par nous**, pas la crate `negentropy`. `negentropy` reste en dépendance de test, comme oracle. | `negentropy` 0.5.3 refuse toute limite de trame inférieure à 4096 octets (`FrameSizeLimitTooSmall`). Nos trames font 200 octets (budget de trame, D-046) : un message serait découpé en 20 morceaux et la perte d'un seul le ferait perdre en entier. | `mx-sync`, tranche 6 |
| P-3 | **FEC en décorateur de `Transport`** (`mx-fec`), sans nouveau port, et **conditionnelle** : tranche 10 seulement si, dans `mx-sim` à 30 % de perte, les réémissions dépassent 50 % des octets utiles, ou si la convergence à 50 % n'est pas atteinte (seuils à valider). | La FEC ajoute du CPU et des octets à chaque trame ; elle ne se justifie que par une mesure. Un décorateur s'applique à n'importe quel transport. | `mx-fec`, tranche 10 |
| P-4 | **Arbre de Merkle écrit par nous** dans `mx-crypto`, pas `rs_merkle`. **Acceptée (D-020)**, étendue aux preuves d'inclusion (environ 100 lignes). | On garde la main sur la séparation de domaine (feuille/nœud, BLAKE3 `derive_key`) et sur la règle du nœud impair, qui font partie du format. | `mx-crypto`, tranche 1 |
| P-5 | **`ed25519-dalek` 3.x** au lieu de 2.x. **Acceptée (D-030).** | La 3.0.0 est publiée ; partir sur la 2.x imposerait une migration. | D-012, tranche 1 |
| P-6 | **Ports affinés** par rapport à l'esquisse de l'ARCHITECTURE (détail au §4.2 de celle-ci), sans le port `Codec`. **Acceptée (D-031).** | Cohérence sans entrées-sorties (temps passé en paramètre), budgets d'octets explicites, invariant « rien n'est stocké sans vérification » porté par le type `VerifiedOp`. | `mx-ports`, figé à la tranche 1 |
| P-7 | **Configuration TOML et `NodeBuilder` dans `matrix`** ; `serde` et `toml` y sont admis pour la configuration seulement. | Point d'entrée unique pour un intégrateur (voir `INTEGRATION.md`). Étend la règle de D-016 : `serde` sert à lire la configuration et les scénarios, jamais au format sur le fil. | `matrix`, tranche 9 |
| P-8 | **`rust-version` = 1.90** dans le workspace ; édition 2021 conservée. **Acceptée (D-032).** | `redb` 5 exige 1.90 et `ed25519-dalek` 3 exige 1.85. Passer à l'édition 2024 est possible (stable depuis 1.85) : à décider. | `Cargo.toml` |

## 3. Choix de crates

| Besoin | Choix | Écarté | Crate qui l'utilise | Tranche |
|---|---|---|---|---|
| Encodage canonique | encodeur maison sur `minicbor` 2.3 (D-004, D-021) | `ciborium` 0.2.2 | `mx-core` | 1 |
| Hachage | `blake3` 1.8 | `sha2` (SHA-256) | `mx-crypto` | 1 |
| Signature | `ed25519-dalek` 3.0, fonctionnalités `batch` et `zeroize` | `ring`, `ed25519-zebra` 5.0 (solution de repli) | `mx-crypto` | 1 |
| Arbre de Merkle | maison, avec preuves (D-020) | `rs_merkle` 1.5 | `mx-crypto` | 1 |
| Stockage persistant | `redb` 5.0 | `sled`, `fjall`, `rocksdb`, SQLite | `mx-store-redb` | 7 |
| Transport | `zenoh` 1.10 (et `tokio`) | UDP maison, `libp2p` | `mx-transport-zenoh` | 8 |
| Réconciliation | maison, par plages (P-2) | `negentropy` 0.5.3 (gardée comme oracle de test) | `mx-sync` | 6 |
| FEC | `raptorq` 2.0, conditionnelle (P-3) | Reed-Solomon (`reed-solomon-simd`), à comparer | `mx-fec` | 10 |
| Propriétés, mesures | `proptest` 1.12, `criterion` 0.8 | — | dev-dependencies | 1 |
| Configuration, scénarios | `serde` 1, `toml` 1.2 | — | `matrix`, `mx-sim` | 6, 9 |
| Aléa à graine | `rand_chacha` 0.10 | — | `mx-sim` | 6 |
| Erreurs | `thiserror` 2 | — | toutes | 1 |

### Encodage : encodeur canonique maison plutôt que `ciborium`

`ciborium` passe par `serde` : rien ne garantit l'ordre des clés d'une map ni la forme la
plus courte des entiers, et le décodeur accepte des entrées non canoniques (entiers trop
longs, longueurs indéfinies). Or deux nœuds doivent produire exactement les mêmes octets
pour une même opération, puisque `OpId` en est le haché (D-005). Nous écrivons donc
l'opération comme un tableau CBOR positionnel avec les primitives de `minicbor`, et nous
rejetons au décodage toute entrée qui ne se ré-encode pas à l'identique (D-004). Le format
est petit (8 champs), ce qui rend l'écriture à la main sûre et testable par vecteurs.

### Hachage : `blake3`

Implémentation officielle, rapide sans accélération matérielle, avec une séparation de
domaine native (`derive_key`) pour distinguer `OpId`, feuille et nœud de Merkle. SHA-256
est plus répandu dans les référentiels de certification (FIPS) ; si l'intégration en
impose un, le changement passe par le champ `version` du format (R-9).

### Signature : `ed25519-dalek` 3.x, vérification stricte et par lot

`verify_strict` rejette les clés et les points `R` d'ordre faible (anti-malléabilité).
`verify_batch` est plus rapide sur un lot mais **ne fait pas ces contrôles** (vérifié dans
le source de la 3.0.0) : un lot peut donc accepter une signature que `verify_strict`
refuserait (R-4). La tranche 1 retient la parade suivante (D-024) : clés faibles refusées à
l'enrôlement (`VerifyingKey::is_weak`), `R` d'ordre faible refusé avant le lot, et repli
sur `verify_strict` signature par signature quand un lot échoue, pour trouver la fautive.
Solution de repli si cela ne suffit pas : `ed25519-zebra` (règles ZIP-215, mêmes
acceptations en unitaire et en lot). `ring` est écarté : pas de vérification par lot, et du
C et de l'assembleur à compiler.

### Arbre de Merkle : écrit par nous

`rs_merkle` permet de personnaliser le hachage des nœuds, mais son intérêt principal (les
preuves d'inclusion et les multi-preuves) ne sert pas : dans D-018, une preuve ne porte que sur une opération. Une soixantaine de lignes, testées par vecteurs de
référence, évitent une dépendance et figent dans notre code des choix qui font partie du
format : préfixes de domaine façon RFC 6962 et règle du nœud impair. Si les preuves
deviennent nécessaires (R-2), on réévalue `rs_merkle`.

### Stockage : `redb`

Base clé-valeur embarquée en Rust pur, transactions ACID, un seul fichier, sans C à
compiler sous MSVC. `sled` est en bêta prolongée ; `rocksdb` et SQLite demandent une
chaîne C ; `fjall` (LSM en Rust pur) est l'alternative crédible si les écritures dominent.
`redb` est passé de 1.x à 5.x : la compatibilité du format de fichier entre versions
majeures est à vérifier à la tranche 7, avec la reprise après crash.

### Transport : `zenoh`

Imposé par le brief, et pertinent : publication et souscription sans nœud central (mode
pair), plusieurs liens (UDP, TCP, série), `zenoh-pico` pour les petites cibles. En
revanche, l'arbre de dépendances est lourd (dont `tokio`) : c'est pourquoi il reste dans un
adaptateur. La fiabilité est assurée par notre garde, pas par celle de Zenoh : on utilise
son mode « au mieux » pour ne pas empiler deux mécanismes de réémission (R-6).

### Réconciliation : par plages, écrite par nous

La réconciliation d'ensembles par plages (Meyer, 2023) convient bien : l'ensemble est
trié, on compare les empreintes de plages et on subdivise celles qui diffèrent. Le coût en
octets est proportionnel à la différence, pas à la taille des ensembles. `negentropy` en
est l'implémentation de référence, avec des éléments `(u64, [u8; 32])` qui correspondent
exactement à notre `SyncKey` `(Hlc, OpId)`. Mais sa limite de trame minimale de 4096
octets ne convient pas à des trames de 200 octets (P-2). Nous écrivons donc notre version :
messages bornés par le budget d'une trame, taille d'empreinte réglable selon le lien, et
plages `Flash` réconciliées en premier. `negentropy` sert d'oracle dans les tests : sur les
mêmes ensembles, les deux implémentations doivent trouver la même différence.

### FEC : `raptorq`, si la mesure le demande

RaptorQ (RFC 6330) reconstruit un bloc de K symboles à partir de K + h symboles reçus,
avec une probabilité d'échec de 1/256^(h+1). Le surcoût fixe est de 4 octets par trame
(identifiant de symbole), plus 12 octets de paramètres par objet, qu'on peut fixer par
configuration. Le code est systématique : sans perte, les symboles source sont utilisables
dès leur arrivée, et un `Flash` n'attend pas la fin du bloc. Sur les petits blocs typiques
de nos liens (K de 10 à 50), un code Reed-Solomon (MDS : exactement K symboles suffisent)
est un concurrent sérieux : la tranche 10 mesure les deux.

## 4. Risques

| # | Risque | Effet | Parade | Tranche |
|---|---|---|---|---|
| R-1 | Surcoût fixe par opération : `author` 34 o, signature 66 o, 34 o par parent ; ≈ 142 o estimés pour une `obs` (D-033) | Une `obs` de 64 o ne tiendrait pas dans une trame (enveloppe > 196 o, D-047) | Mesure en tranche 1 (D-033) ; leviers et gel du format en tranche 2 (D-034) | 1, 2 |
| R-2 | Une opération reçue dans un lot Merkle ne peut pas être relayée seule sans preuve d'inclusion | Le relais d'opérations isolées casse le gain du mode lot | **Résolu par D-018** : le récepteur d'un lot entier calcule et conserve la preuve de chaque opération, puis la relaie en forme lot avec preuve | 1 |
| R-3 | Nom du projet (D-001) | Conflit de marque si « Lattice » est repris | Préfixe neutre `mx-` ; renommage limité aux noms de paquets | — |
| R-4 | `verify_batch` n'applique pas les contrôles de `verify_strict` | Un lot accepte une signature malléable | Rejet des clés faibles et des `R` d'ordre faible, repli en unitaire (D-024) ; sinon `ed25519-zebra` | 1 |
| R-5 | Réconciliation maison (P-2) | Bugs de protocole subtils | Tests différentiels contre `negentropy`, proptest, scénarios `mx-sim` | 6 |
| R-6 | Surcoût et fiabilité propres à Zenoh | Octets d'en-tête en plus ; deux couches de réémission | Mode « au mieux » ; essai jetable en boucle locale avant le gel du format (D-048) ; mesure sur l'adaptateur réel et refus de démarrer si une trame de `frame_bytes` est fragmentée (D-046) | 2, 8 |
| R-7 | Horloge d'un nœud très en avance | Ses écritures gagnent tous les LWW | Plafond de dérive (D-008) : rejet d'un HLC au-delà de `maintenant + dérive_max` | 1, 4 |
| R-8 | Politique d'accès absente (Q-1) | Toute clé enrôlée écrit partout ; impossible d'exclure un nœud capturé | Exclusion : registre avec révocation et horizon (D-026 à D-029) en tranche 1, branché aux tranches 3 à 5 ; droits par préfixe : port `AccessPolicy` en tranche 5 ; bloquant avant tout déploiement | 1, 5 |
| R-9 | Référentiel cryptographique imposé par l'intégrateur (FIPS, ANSSI) | BLAKE3 n'y figure pas | Le changement de primitive passe par le champ `version` | 1 |
| R-10 | Croissance des CRDT `state` (OR-Set : marqueurs de suppression) | Le stockage grossit sans fin sur des partitions longues | Compaction seulement sous stabilité causale, qui peut ne jamais arriver si un nœud est perdu : à traiter en tranche 4 | 4 |
| R-11 | `Store` synchrone sur un disque lent (D-002) | Le pas du moteur bloque | Mesure en tranche 7 ; sinon tampon côté adaptateur | 7 |
| R-12 | Hypothèses HYDRIS non confirmées (Q-2b) | `mx-adapter-hydris` repose sur du code non documenté | `integrateur-hydris` vérifie avant toute implémentation | 9 |
| R-13 | Dépendances lourdes (Zenoh, `tokio`) | Temps de compilation, surface d'attaque | Confinées aux adaptateurs, derrière des fonctionnalités Cargo de `matrix` | 8, 9 |

## 5. CI locale

`sh scripts/ci.sh` (ou `powershell -File scripts/ci.ps1` sous Windows) enchaîne :

1. `cargo fmt --all --check`
2. `cargo clippy --workspace --all-targets --all-features -- -D warnings`
3. `cargo test --workspace --all-features`
4. `cargo doc --workspace --no-deps --all-features`, avec `RUSTDOCFLAGS="-D warnings"`

`.github/workflows/ci.yml` appelle le même script : une seule définition de la CI. Le
workspace refuse les dépendances déclarées et inutilisées (`cargo::unused_dependencies =
"deny"`) : un crate ne déclare une dépendance que lorsqu'il s'en sert.
