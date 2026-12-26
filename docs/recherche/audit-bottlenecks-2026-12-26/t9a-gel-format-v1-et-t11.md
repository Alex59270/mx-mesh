# Fiche T9a (pré-gel `format-v1.0`, `matrix`, CoT) et T11 (longue durée)

> **Date** : 2026-12-26. **À lire** : avant le gel immuable **`format-v1.0`** en **Tranche 9a**,
> lors du cadrage de `matrix` / `mx-adapter-cot`, et au cadrage de la **Tranche 11**.
> **Portée** : constats vérifiés et arbitrages à trancher ; **ne décide rien** (`docs/DECISIONS.md`
> fait foi).

## 1. Verrous §11 à vérifier avant le gel immuable `format-v1.0` (T9a)

Les constantes ci-dessous ont été dimensionnées pour le Palier 1 (`200 o`) et font partie de
`FORMAT.md` §11 (hors gel d'enveloppe §10, modifiables avant le tag `format-v1.0`, D-175). Ne pas
les relever à l'aveugle : les trancher **d'après les mesures T6b et T8** avant de poser le tag
immuable :

1. **`MAX_CUSTODY_PREFIXES = 5`** (`crates/mx-core/src/custody.rs:6`, `FORMAT.md:717`) : calibré
   pour `168 o`. Sur Palier 3 (`~1 150 o`), impose 1 signature Ed25519 tous les 5 ops alors que
   ~60 préfixes tiendraient (×12 de coût crypto/octets de garde sur liens IP).
2. **`MAX_REQUEST_REFS = 8`** (`crates/mx-engine/src/frame.rs:20`, `FORMAT.md:649`) : calibré pour
   `140 o`. Sur Palier 3, ~65 préfixes tiendraient par trame `01`.
3. **`MAX_COMPOSITE_ITEMS = 8`** (`crates/mx-sched/src/lib.rs:49`, `FORMAT.md:629`) : empêche de
   remplir une trame Palier 3 avec de petits messages (`obs`, `NameHint`, `CustodyAck`).
4. **`MAX_NAME_LEN = 40`** (`crates/mx-core/src/lib.rs:55`, `FORMAT.md:70`) : **recommandé de le
   garder à 40** ; D-125 prévoit déjà un identifiant dérivé de l'UID CoT dans `mx-adapter-cot`
   (un UUID brut ou UID ATAK + préfixe `/t1/c42/obs/cot/` dépasse 40 o).
5. **Palier 3 définitif** : fixer `budget_mx_utile` à partir des surcoûts réels mesurés en T8
   (`1 232 − surcoûts`, IPv6-safe), pas sur une valeur théorique de `1 200 o`.

## 2. Points d'intégration `matrix` (T9a)

- **Refus des budgets `< 200 o` dans la configuration de `matrix`** : D-046 impose ≥ 200 o en
  déploiement, tandis que D-180 mesure `128/160/184 o` dans le moteur. Valider `frame_bytes ≥ 200`
  (et l'absence de fragmentation après surcoûts transport + crypto) dans `NodeConfig` /
  `NodeBuilder`.
- **Thread dédié pour `Engine`** : exécuter `Engine` sur un `std::thread` hors du runtime `tokio`
  de Zenoh pour éviter tout gel des sessions réseau pendant un `recompute` ou un commit `redb`.
- **Cohérence redémarrage** : aligner la persistance de boot (`last_local_hlc`, ops sous garde
  actives, LRU `NameTable`) avec `docs/INTEGRATION.md:332` et `:645`.

## 3. Scalabilité longue durée (T11, grands théâtres et lots Forme 1/4)

Ces goulots sont secondaires pour le MVP initial mais apparaîtront dès qu'un théâtre dépasse
quelques centaines de clés/ACL, fonctionne plusieurs mois, ou active les lots Forme 1/4 :

- **`mx-registry::author_candidates` en `O(N_keys)` SHA-256** (`crates/mx-registry/src/lib.rs:1010`) :
  recalcule SHA-256 sur toutes les clés `anchor` + `enrolments` à chaque trame compressée et chaque
  `CustodyAck` (pour 0 crédit `verifs_spent` en cas d'empreinte inconnue). Un index secondaire
  `AuthorFingerprint -> Vec<PublicKey>` ramène la recherche à `O(log N)` sans SHA-256.
- **`mx-registry` : `within_solo_quota` et `describe()`** (`lib.rs:777-885, 1089-1149`) :
  `#355` a retiré l'allocation, mais `within_solo_quota` scanne toujours 100 % des `revocations` et
  `acl_retractions` sur chaque vote solo légitime, et `describe()` dans `apply()` fait un scan
  linéaire de `acl_retractions.keys()` → `O(C × |acl_retractions|)` lors d'une révocation d'admin.
- **`mx-registry::compute_fingerprint` non streaming + doublons `_mx`** (`lib.rs:1175-1244`,
  `engine.rs:2656`) : matérialise tout le registre en arbre `Value` + `Vec<u8>` contigu (~500 Ko de
  pic à 1 000 clés), et `apply_registry` invalide le cache même sur un doublon `_mx` déjà présent.
  De plus `enrolments` et `acl_grants` imbriquent des `BTreeSet` (11 slots par clé et par préfixe).
- **`mx-custody::on_guardian_revoked` en `O(G × |ops|)`** (`mx-custody/src/lib.rs:413-475`,
  `engine.rs:2808-2811`) : sur révocation d'un admin ayant enrôlé `G` gardiens, balaye `G` fois
  tout `ops` synchronement dans un seul `FrameReceived` (hors budget `max_recalc_per_tick`).
  Important en T11 (`ScoredPolicy`, révocations de gardiens plus fréquentes).
- **`mx-crypto` lots Forme 1/4** (`batch.rs:80, 166-171`, `compressed_batch.rs:266, 331-355, 433`) :
  - `open_batch` calcule `N` `op_id` + arbre Merkle + `N` preuves (~320 Ko à `N=1024`) **avant** de
    vérifier `UsableKey` et la signature racine (vecteur DoS Forme 1) ;
  - `seal_batch` calcule puis jette immédiatement les `N` chemins Merkle ;
  - `open_compressed_batch_try` lance jusqu'à `3 072` `ops_by_prefix` avant de vérifier
    `authors.is_empty()` et calcule `op_id` deux fois par entrée.
- **`mx-crdt` amplification RAM ×11 des `BTreeMap` mono-élément** (`register.rs:21`,
  `orset.rs:12-13`, `ormap.rs:18-28`) : chaque cellule alloue un `LeafNode` de 11 slots (~1 072 o
  pour ~96 o utiles ; un tombstone pèse ~550–600 o réels contre ~40 o rapportés par
  `retained_bytes()`). Remplacer par un petit `Vec<(OpId, V)>` trié (façon `#443`) réduit la RAM
  CRDT de ~85 % et repousse L-5 d'un facteur ×10.
- **Doublons mineurs restants** : `mx-dag::insert` calcule `Insertion::equivocation` (`H` clones
  `VerifiedOp`) jamais lu par `mx-engine` ; `fold_heads` en `O(H²)` ; `mx-store-mem::cited`
  redondant avec `missing` (~48 o/op) et `author_entities` gardant des `BTreeSet` vides ; double
  `is_authorized` (`admit`/`relayable` + `can_write`) ; `op_id()` allouant un AST `Value` au lieu
  de streamer dans `Sha256` ; `signed_message`/`root_message` allouant un `Vec<u8>` pour 44/56 o ;
  `name_answer` parcourant `entity_ops` même quand `AnswerQueue` est pleine ; `LinkBootstrap::held`
  et `reported_equivocations` non bornés.
- **CI hors `#462`** : `tools/mesure-mcu` et `scripts/no-std-croise.sh` ne sont pas vérifiés en
  CI ; `fuzz` et `mesure-alloc` sont compilés en double (dans `check` et dans leurs jobs dédiés).
