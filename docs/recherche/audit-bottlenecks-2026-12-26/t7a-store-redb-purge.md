# Fiche T7a : `mx-ports::Store`, `mx-store-redb`, purge L-5 et Flash classe 0 (`#342`)

> **Date** : 2026-12-26. **À lire** : au cadrage `/grill-with-docs` de la **Tranche 7a**,
> **avant d'écrire `mx-store-redb` ou `#342`**.
> **Portée** : constats vérifiés et arbitrages à trancher ; **ne décide rien** (`docs/DECISIONS.md`
> fait foi).

## 1. Prérequis immédiat : borner la garde (`#437`, L-30) avant toute persistance

- `StaticPolicy::ops` et `CustodyState::reported` croissent sans borne avec le nombre d'opérations
  `state` (~17–21 Mo à 100k ops ; OOM garanti en classe 0 même avec le journal sur Flash `#342`).
- **Ordre impératif** : mener `#437` (mesure + décision de ce que la garde peut oublier face à
  `Secured → Unsecured` sur révocation tardive de gardien) **avant** de persister l'état de garde
  en T7a.

## 2. Extensions `mx-ports::Store` à cadrer avant `mx-store-redb`

Le contrat actuel de `crates/mx-ports/src/lib.rs` (pensé pour `MemStore` en RAM) expose cinq murs
sur disque (`redb`) et NOR Flash (`#342`) :

1. **Mur `fsync` sur `Store::insert` (1 transaction par op)** (`mx-ports/src/lib.rs:394`) :
   - Sur `redb` (`Durability::Immediate`), 1 `WriteTransaction` + 1 `fsync` pour ~10 index par op
     plafonne à **25–100 ops/s** sur SD/eMMC (10 drones `obs` à 10 Hz saturent 100 % l'I/O et
     usent la carte SD ; un lot de 50 ops gèle le moteur 0,5–2 s).
   - **Piste & règle de sûreté** : ajouter un batch d'écriture (`insert_batch` / commit groupé par
     événement) et différencier la durabilité :
     - **`obs`** : durabilité différée / `Eventual` acceptable (perte tolérée par D-007) ;
     - **`state`** : **règle stricte — aucun `CustodyAck` (`03`) ne doit être émis avant l'écriture
       durable de l'opération**, sinon un gardien acquitte une donnée perdue au crash.
2. **Absence de `contains(&OpId)` / `get_meta(&OpId)` / `ReadTx`** :
   - De nombreux chemins appellent `store.get(&id)` (désérialisation complète de `VerifiedOp`,
     payload + attestation) juste pour tester l'existence ou lire `parents()` / `author()` /
     `hlc()`.
   - Sur `redb`, `Reconciler::handle` ouvre des dizaines de `ReadTransaction` séparées ; une portée
     de snapshot de lecture ou des accesseurs légers (avec défaut sur `get` pour la compatibilité
     `contract.rs`) évitent le N+1 disque.
3. **`Store::sync_digest` sur B-trees non augmentés (`redb`) + bug du repli** :
   - `MemStore` utilise 3 AVL augmentés (`~104 o/op` → `10,4 Mo` RAM à 100k ops, `104 Mo` à 1M ops,
     impossible en classe 0). `redb` offre des B-trees CoW sans agrégat de sous-arbre.
   - **Piste** : maintenir un index par **buckets disque** (blocs de 64 à 256 clés portant un
     `SyncDigest` agrégé) → RAM de boot divisée par ×64–256 (~150 Ko à 100k ops) et boot < 50 ms,
     tout en gardant `sync_digest` en `O(log N)` sans amplification d'écriture CoW excessive.
   - **Bug du repli par défaut** (`mx-ports/src/lib.rs:552`) : démarre à `let mut cursor = None` au
     lieu de `range.lower` → scanne depuis le tout début du journal à chaque sous-plage.
   - Ajouter `max_sync_key` (ou quantiles) supprimerait aussi les 64–128 appels `sync_digest`
     d'`extent()` en T6b.
4. **`note_equivocation` hors cas nominal** :
   - `#457` supprime le `O(M²)` du cas normal (quand tous les parents étaient des têtes). En cas de
     racines ou d'arrivées tardives, `note_equivocation` relit encore `entity_ops` + `N × get()`.
     À surveiller sur `redb`/Flash (et prévoir au besoin un index `(entity, author, parent)`).
5. **`xtask check-deps` bloque `VerifiedOp::assume_verified` dans `mx-store-redb`** :
   - `xtask/src/calls.rs:88` restreint `assume_verified` à `mx-crypto` et aux tests. Or D-179 acte
     que le `Store` local n'est pas re-vérifié en Ed25519 à la relecture (CRC32/CRC64 contre la
     corruption matérielle seulement). Re-vérifier Ed25519 sur `Store::get` ralentirait
     `rebuild_state` d'un facteur ~×500.
   - **Action au cadrage T7a** : décision `D-NNN` ouvrant la liste blanche `xtask/src/calls.rs:88`
     aux stores persistants vérifiant un CRC (prévu par D-025).

## 3. État volatile au redémarrage & contradiction `INTEGRATION.md`

`Engine::complete_boot` ne relit aujourd'hui que `store.max_local_hlc(&signer.public_key())`.
Points à trancher en T7a/T9a :

- **`CustodyState`** : `docs/INTEGRATION.md:312` indique « vit en mémoire seulement » alors que
  `docs/INTEGRATION.md:648-649` indique « les opérations `state` encore sous garde reprennent leur
  réémission » après `build()`. Sans persistance latérale minimale (opérations actives + accusés
  reçus), un crash avant `k` accusés perd silencieusement la garde.
- **`max_local_hlc` non monotone après éviction/purge `obs`** : si la dernière `obs` locale est
  supplantée par un autre auteur (ou purgée en T7a), `max_local_hlc` déduit du seul journal recule
  au redémarrage → persister un compteur monotone `last_local_hlc` dans les métadonnées locales.
- **`NameTable` vide au boot** : déclenche une rafale de `Unresolved` / `ParentsRequest` (noms) /
  `NameHint` sur les 16 slots `unverified`. Un petit LRU persisté des derniers noms actifs l'évite.
- **`Registry`** : reconstruire au boot via `entities_by_author` sur les clés d'ancre (quelques ms
  sur `redb`), pas par scan complet du journal.

## 4. Purge L-5, coupe causale (L-29) et registre longue durée

- **Coupe causale obligatoire (L-29)** : l'HLC n'est **pas** causal (`HLC(enfant) < HLC(parent)`
  possible même chez un nœud honnête). La purge T7a ne doit **jamais** couper sur un simple seuil
  HLC : elle doit reposer sur une **coupe causale** (point de contrôle signé), compatible avec
  `mx-dag::check_parents`, `RangeReconciler` (`SyncRange::ALL`) et `rebuild_state`.
- **Rétroactivité D-028** : arbitrer explicitement qu'une révocation n'agit plus sous la coupe
  causale de purge, et qui signe le point de contrôle (ancre admin ou nœud local).
- **Purge des clés expirées (`expires_at`, D-176)** : aujourd'hui `Registry` est purement croissant
  (`enrolments`, `acl_grants`, `revocations`, `acl_retractions` jamais purgés → croissance RAM,
  `fingerprint()` et trafic `05`). À lier à l'horizon de purge commun T7a.

## 5. Spécificités Classe 0 & NOR Flash (`#342`)

- **Contrat D-194** : 1 copie interne, moteur **≤ 450 Ko** avec vraie signature (`#446` déjà à
  ~440–443 Ko), `ed25519/fast` conservé jusqu'à `#283`, **32 Ko pile réservés / pic ≤ 24 Ko**.
  Réserve mesurée sur branche locale `exp/flash-classe0` : tables plates hybrides (`359,5 Ko`,
  −80,5 Ko, mais ~600 LOC + 2e passe CI + risque bloc contigu mesuré avec 30 Ko libres).
- **Piège écosystème NOR Flash Rust** : `tweedegolf/sequential-storage` et `embassy-rs/ekv` sont
  **asynchrones** (`embedded-storage-async`), donc non branchables directement sur `mx-ports::Store`
  synchrone sans adaptateur ou store dédié.
- **Allocateur MCU en production** : le harnais `tools/mesure-mcu` utilise `linked_list_allocator`
  en `O(F)` sous `cortex_m::interrupt::free` (sans `realloc`). En production nRF52840 avec
  SoftDevice BLE, couper les IRQ en `O(F)` viole les fenêtres radio temps réel : documenter pour
  l'intégrateur l'usage d'un allocateur `O(1)` (ex. TLSF / `rlsf`) et mesurer la RAM SoftDevice sur
  `#283`.
- **Harnais `mesure-mcu`** : pour `#342` (`64×20` sans `AllowAll`), exercer aussi `LinkUp`,
  Forme 3, `Registry::can_write`, `k > 0` et un vrai `Ed25519Signer` (le scénario `12×20` historique
  n'exerce aucun de ces chemins).
