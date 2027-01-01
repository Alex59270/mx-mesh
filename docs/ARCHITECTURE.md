# Architecture

> Les propositions `P-n` renvoient à [PLAN.md §2](PLAN.md#2-propositions-de-la-tranche-0-toutes-acceptées).
> Les choix marqués `D-xxx` sont détaillés, avec l'alternative écartée, dans
> [DECISIONS.md](DECISIONS.md). Chaque fait a une source unique (D-111) : le format sur le
> fil est dans [FORMAT.md](FORMAT.md), les traits dans la rustdoc de `mx-ports`.

## 1. Objet et périmètre

Brique de **synchronisation et de confiance** pour réseaux maillés dégradés (coupés,
intermittents, à faible débit), agnostique du transport et de l'application hôte (`mx-adapter-cot`
en vitrine v1, `mx-adapter-hydris` en adaptateur optionnel, D-132). mx est un prototype de
recherche ouvert au déploiement sur la robustesse des réseaux maillés : synchroniser des données
signées entre nœuds mobiles sur des liens dégradés, pour des communications civiles (sécurité
civile et secours hors couverture, robotique d'inspection longue endurance, maritime et capteurs
isolés) (D-124, D-136).

Dans le périmètre :

- nommage unique des données, journal d'opérations signé (DAG), identité par nœud ;
- fusion convergente des états (CRDT), dernière valeur pour les observations ;
- ordonnancement par priorité sur des liens à budget d'octets très limité ;
- supervision des liens et choix du lien quand un voisin est joignable par plusieurs
  liens (D-053) ;
- réconciliation après partition, garde (custody) des données jusqu'à acquittement, puis
  garde par réplication sur k gardiens (D-054) ;
- métriques du nœud (D-057).

**Périmètre d'usage** (source unique, D-124) : mx transporte et synchronise des données ; il
ne porte aucune logique de commande d'équipement. La classe `order` est réservée : toute
opération `order` reçue est rejetée à l'ingestion, sans stockage ni relais, et `OrderHandler`
reste une **interface vide**, sans implémentation dans ce dépôt (D-010, D-011 ; contrôlé par
`xtask check-hygiene`).

### Hors périmètre, phases suivantes

Sujets écartés du prototype, pour lesquels un point d'accroche est réservé (D-069). Aucun
code n'est écrit pour eux.

| Extension | Point d'accroche | Contrainte connue |
|---|---|---|
| chiffrement de bout en bout (HPKE, MLS) | contenu chiffré, opaque ; version d'enveloppe (D-019) | pas de chiffrement d'enveloppe v1 (D-089) : le chiffrement de lien est fourni par `mx-crypto-link`, que l'hôte branche lui-même, sans mode par défaut tant que `noise` n'est pas essayé sur radio et sur petite carte (D-134, D-240, D-256, [INTEGRATION.md §9](INTEGRATION.md), [SECURITE.md](SECURITE.md) M-1) ; en bout en bout (T15, D-108), un relais stocke et relaie sans lire mais ne peut plus fusionner le CRDT, et le surcoût entre dans le budget de trame |
| Bundle Protocol, mules de données | un `Transport` de plus ; la mule est un gardien (D-054) | aucune |
| valeur de l'information | fonction d'ordre de `mx-sched`, priorité sur le fil inchangée | à concilier avec D-013 |
| cryptographie post-quantique hybride | nouvelle forme de signature, version d'enveloppe (D-019) | hors budget de trame : ML-DSA-44 = 2 420 o (FIPS 204), FN-DSA-512 = 666 o de signature et 897 o de clé publique (L-6) ; v1 n'y évolue pas par simple changement de `version`, mais par changement de modèle (racines de lots + fragmentation, D-095, [FORMAT.md](FORMAT.md)) |
| classe `order` | `OrderHandler` vide (D-011) | aucune logique de commandement, jamais |
| WebAssembly | cœur sans entrées-sorties, sans `getrandom` (D-035, D-044) | compilation `wasm32` du cœur à vérifier |
| homologation | champ `version` (R-9), règle de dépendance | référentiel (FIPS, ANSSI) inconnu |

## 2. Hypothèses sur le réseau

| Contrainte | Hypothèse de dimensionnement |
|---|---|
| Débit | de 1 kbit/s à quelques Mbit/s, très asymétrique |
| Budget de trame | 200 octets objectif de compacité et minimum configuré (`transport.frame_bytes`), trois paliers assumés : `200 o` (radio ultra-serrée), `256–400 o` (palier terrain), `1 200 o` (IP sans fragmentation) (D-046, D-047, D-130). Mesure effective de l'essai Zenoh (D-048, [RESULTATS.md](RESULTATS.md)) : 10 à 65 o ajoutés par Zenoh (+28 o UDP/IPv4 = 38 à 93 o d'en-tête de transport), soit une trame de lien nécessaire de **242 o** dans le cas de référence (238 à 293 o selon le cas ; seuil de fragmentation `batch_size` = 214 o hors UDP/IP) |
| Partitions | de quelques secondes à plusieurs jours |
| Topologie | maillée, changeante, sans nœud central garanti |
| Horloges | dérive de plusieurs secondes possible, pas de NTP garanti |
| Nœuds | un nœud peut être perdu ou capturé : sa clé doit pouvoir être exclue ; le `Store` local d'un nœud est supposé non hostile (intégrité du support à la charge de l'hôte, D-157, D-179) |

Conséquence : le cœur doit fonctionner **sans aller-retour obligatoire**, tolérer la perte,
et ne jamais bloquer une donnée urgente derrière une donnée de routine.

## 3. Modèle de données

### 3.1 Nom unique

```
/theatre/cell/class/type/id        ex. /t1/c42/state/track/7f3a
```

- 5 segments exactement ; chaque segment : `[a-z0-9_-]{1,64}` (D-015) ; texte complet de 40 o
  au plus, `/` compris (`MAX_NAME_LEN = 40`, D-092). Le nom de théâtre d'un registre est limité à
  8 o (borne interne à `mx-registry`, D-098) pour que le nom de registre tienne dans 40 o.
- `class` ∈ `obs` | `state` | `order` (D-010).
- Le nom est l'**identifiant d'entité**. La clé Zenoh correspondante est le même nom
  **sans le `/` initial** : Zenoh interdit les clés commençant par `/` ainsi que les
  caractères `* $ ? #` (D-015).

### 3.2 Opération et enveloppe

Le format sur le fil n'est pas décrit ici : [FORMAT.md](FORMAT.md) en est la source unique
(D-095, D-111). L'opération et ses champs sont au §2.3, l'horloge logique hybride au §2.4,
l'identifiant d'opération au §2.5, l'enveloppe canonique au §3, les contextes de hachage et
l'arbre de Merkle au §4, les formes compressées au §5, la vérification au §6 et la borne de
candidats au §7.

Ce que l'architecture ajoute :

- l'encodage est un ensemble de fonctions de `mx-core`, pas un port (D-017) ; une
  `Operation` en mémoire est toujours valide et son encodage infaillible (D-077) ;
- le temps Unix est passé en paramètre ; seule une `obs` reçue au-delà de `maintenant + dérive`
  est rejetée, `state` et `_mx` n'ont pas de plafond de dérive, et l'horloge locale ne suit un
  HLC reçu que jusqu'au plafond de tirage ; les deux plafonds sont des paramètres (D-008,
  D-022, D-137) ;
- **portée réelle de l'HLC sous partition** (D-137) : sur `state`, l'ordre causal du DAG prime
  toujours ; l'HLC ne sert qu'à départager des écritures concurrentes (têtes concurrentes d'un
  registre LWW ou d'une clé d'`OR-map`, ou deux `obs` reçues sous dérive). Sans NTP garanti,
  les horloges physiques dérivent sous partition multi-jours : le gagnant du départage
  `(hlc, author, OpId)` est **déterministe** (tous les nœuds convergent vers la même valeur),
  mais **sémantiquement arbitraire** — ce n'est pas un *last-write-wins* chronologique garanti ;
- selon le principe « compresser le fil, pas la forme signée » (D-081), le récepteur
  reconstruit la forme canonique avant de vérifier ; la résolution passe par le trait pur
  `Resolver` de `mx-core` (non un port) et par le `NameDictionary` de `mx-crypto`, et un
  candidat n'est jamais cru sans vérification cryptographique (D-093, D-102, D-103) ;
- seule une `VerifiedOp`, construite par `VerifiedOp::assume_verified` depuis `mx-crypto`, des
  tests ou la relecture du journal par `mx-store-redb` (hors `_mx`, sans revérifier la signature),
  entre dans le `Store` (D-025, D-217) ;
- les cibles de surcoût et le gel du format sont décidés en D-033, D-034 et D-080.

### 3.3 Classes

| Classe | Sémantique | DAG causal | Perte | Garde |
|---|---|---|---|---|
| `obs` | dernière valeur par entité, ordre `(hlc, author, OpId)` ; fusionnable | non : `parents = []` (D-007) | acceptable | non |
| `state` | CRDT à opérations pures adossées au DAG : registre LWW à valeur opaque, OR-set et OR-map à ajout gagnant, type fixé par le préfixe du nom (D-139, D-150, D-155) ; compteurs reportés (D-060) | oui, par entité | **jamais** | oui |
| `order` | réservée, interface vide | — | — | — |

### 3.4 Priorités

`Flash` > `Immediate` > `Routine`, avec priorité stricte, **héritage de priorité** (une
opération `Flash` promeut ses parents encore en attente) et petite réserve anti-famine
pour `Routine` (D-013).

### 3.5 Identité et confiance

- Une paire Ed25519 par nœud ; `NodeId` = clé publique (32 octets).
- Une opération reçue n'est ni stockée ni relayée avant vérification de sa signature ; une
  écriture locale est signée par le nœud. À la relecture de son journal, `mx-store-redb` ne
  revérifie que les signatures `_mx` (D-217).
- **Registre de clés** (`mx-registry`, tranches 1 et 2, D-026 à D-029, D-074, D-085, D-098) :
  - l'**ancre de confiance** est une liste de clés d'administration fixée par la
    configuration ; chacune suffit seule pour enrôler ou révoquer (D-027) ; une clé
    d'administration ne peut pas être enrôlée mais peut être révoquée (D-074) ;
  - **enrôlement** et **révocation** sont des opérations `state` de priorité `Flash`, dans la
    cellule `_mx`, réservée aux clés d'administration (D-029, D-098) ; leur nom et leur contenu
    sont décrits par [FORMAT.md](FORMAT.md) §9 ;
  - une révocation porte un **horizon de révocation** (HLC) : les opérations de la clé
    au-delà sont rejetées partout, y compris celles déjà reçues ; horizon 0 = coupure
    totale, y compris pour un HLC 0 (D-074) ; une clé révoquée ne se réenrôle pas (D-026,
    D-028) ;
  - le registre ne fait que croître et sa fusion est une union, donc convergente ; il répond
    à « la clé K est-elle autorisée pour une opération d'HLC h ? » (`is_authorized`) et
    fournit les clés enrôlées correspondant à une empreinte d'auteur (`author_candidates`,
    D-085) pour la résolution des formes compressées.
  - **règles ACL par préfixe** (tranche 5b, D-174) : octroi et retrait à horizon sur
    `/{théâtre}/_mx/state/acl/{empreinte}` ; `Registry` implémente `AccessPolicy` en mode
    *fail-closed* par défaut, et le moteur l'applique aux écritures, au filtre de relais et au
    recalcul CRDT (D-138, D-162).
- **Droits par préfixe (Q-1, tranche 5b)** : le port `AccessPolicy` (écriture seule, règles par
  préfixe relatif propagées dans `_mx` en mode *fail-closed* avec retrait à horizon) est
  implémenté par `Registry` (D-161, D-174). Le branchement du registre dans le moteur (rejet à
  la réception, retrait de la fusion CRDT) est en place depuis les tranches 3 à 5.

## 4. Architecture hexagonale

Le cœur est **sans entrées-sorties (sans-IO)** (D-002) : une machine à états qui reçoit
des événements (octets reçus, écriture locale, tic d'horloge) et produit des actions
(trames à émettre, état à publier). Pas d'`async`, pas de runtime, pas de réseau, pas de
disque. Ce sont la façade `matrix` et le simulateur `mx-sim` qui pilotent la boucle.

```mermaid
flowchart TB
  subgraph Hote[Systèmes hôtes]
    HY[mx-adapter-hydris]
    COT[mx-adapter-cot]
  end
  F[matrix : façade, NodeConfig, NodeBuilder, boucle]
  SIM[mx-sim : simulation, hors façade]
  subgraph Core[Cœur sans entrées-sorties]
    ENG[mx-engine : machine à états du nœud]
    DAG[mx-dag]
    CRDT[mx-crdt]
    REG[mx-registry]
    SCH[mx-sched]
    CUS[mx-custody]
    SYN[mx-sync]
    LNK[mx-link]
    MET[mx-metrics]
  end
  subgraph Contrat[Contrat]
    P[mx-ports : traits]
    M[mx-core : types et forme canonique]
  end
  subgraph Pures[Bibliothèques pures]
    CRY[mx-crypto]
    LCR[mx-crypto-link : décorateur de Transport]
  end
  subgraph IO[Adaptateurs d'entrées-sorties]
    SM[mx-store-mem]
    SR[mx-store-redb]
    TS[mx-transport-sim]
    TU[mx-transport-udp]
    TZ[mx-transport-zenoh]
    FEC[mx-fec : décorateur de Transport]
  end
  HY --> F
  COT --> F
  F --> ENG
  F --> IO
  F --> LCR
  SIM --> ENG
  SIM --> SM
  SIM --> TS
  TZ --> TU
  ENG --> DAG
  ENG --> CRDT
  ENG --> CRY
  ENG --> REG
  ENG --> LNK
  ENG --> MET
  REG --> CRY
  REG -. implémente .-> P
  ENG -. générique sur .-> P
  SCH -. implémente .-> P
  CUS -. implémente .-> P
  SYN -. implémente .-> P
  CRY -. implémente Signer .-> P
  LCR -. décore Transport .-> P
  IO -. implémente .-> P
  P --> M
```

Tous les crates dépendent de `mx-core`, et ceux qui implémentent ou utilisent un port
dépendent de `mx-ports`. Le moteur est **générique** sur les ports : `matrix` et `mx-sim`
choisissent les implémentations (`mx-sched`, `mx-custody`, `mx-sync`, un `Store`, un
`Signer`) et les lui donnent. L'encodage n'est pas un port : le moteur appelle `mx-core`
directement (D-017). L'assemblage d'un nœud n'existe donc qu'à un endroit (P-1).

### 4.1 Crates

| Crate | Responsabilité | Dépendances autorisées | État |
|---|---|---|---|
| `mx-core` | types du domaine (`EntityName`, `Operation`, `Envelope`, `Attestation`, `VerifiedOp`, `OpMeta`, `Hlc`, `UnixMillis`, `Millis`, `DataClass`, `Priority`, `OpId`, `PublicKey`, `NodeId`, `Signature`), formes compressées et résolution (`CompressedOp`, `CompressedUnit`, `CompressedBatch`, `CompressedBatchProof`, `Resolver`, `AuthorFingerprint`, `ShortNameId`, `NameRef`, `ParentPrefix`), valeurs génériques (`Value`, `Map`), bornes (`MAX_NAME_LEN`, `MAX_PARENTS`, `MAX_DEPTH`, `MAX_BATCH_OPS`), validation des noms, HLC, encodage et décodage canoniques, `CodecError` (D-017, D-019, D-021, D-022, D-050, D-077, D-081, D-084 à D-086, D-091, D-092) | `minicbor`, `thiserror` | existe ; tranches 1, 2 |
| `mx-ports` | les traits (voir 4.2) et les types qu'ils échangent ; figé en fin de tranche 1 (D-031, D-045, D-051, D-078) | `mx-core`, `thiserror` | existe ; tranche 1 |
| `mx-crypto` | `Signer`, `OpId` (SHA-256), signature unitaire, vérification stricte et groupée (`open_all`), arbre de Merkle RFC 9162 et preuves, lot entier et lot avec preuve, formes compressées 3 à 5 (compression et résolution, `MAX_RESOLUTION_TRIES`), `NameDictionary`, empreintes (`key_fingerprint`, `author_fingerprint`, `name_short_id`) (D-018, D-020, D-079, D-083 à D-087, D-093, D-094, D-098, D-102 à D-104) | `mx-core`, `mx-ports`, `sha2` (`default-features = false`), `ed25519-dalek` 3 (`fast`, `zeroize`), `thiserror` | existe ; tranches 1, 2 |
| `mx-registry` | registre de clés : enrôlements, révocations, horizon, empreinte 64 bits dans le nom (borne interne de 8 o sur le théâtre), requête d'autorisation (`is_authorized`), candidats par empreinte d'auteur (`author_candidates`) et règles ACL par préfixe : octrois et retraits à horizon, `AccessPolicy` *fail-closed* (D-026 à D-029, D-074, D-085, D-098, D-174) | `mx-core`, `mx-ports`, `mx-crypto`, `thiserror` | existe ; tranches 1, 2, 5b |
| `mx-dag` | journal : insertion causale par entité, têtes, parents manquants | `mx-core`, `mx-ports`, `thiserror` | existe ; tranche 3 |
| `mx-store-mem` | `Store` en mémoire (tests, simulation) | `mx-core`, `mx-ports` | existe ; tranche 3 |
| `mx-engine` | machine à états du nœud : événements en entrée, actions en sortie ; générique sur les ports (D-065). Les événements `LinkUp`, `LinkDown`, `FrameReceived` et l'action `Send` portent un identifiant de lien dès la tranche 3 (D-051), `LinkRestored` aussi (D-260). Depuis la tranche 4 : publication de l'état fusionné par `mx-crdt`, cache d'états borné à éviction LRU et reconstruction depuis le journal (D-142, D-160), recalcul immédiat après révocation à horizon et filtre de relais (D-138), action `Retract` (D-156) ; l'étalement du recalcul sur plusieurs `Tick` suit en tranche 5 (D-160). En tranche 5, l'émission passe par un `Scheduler` par lien (D-163, D-167), la garde par un `CustodyPolicy` : accusés de garde et `Action::Secured` (D-164) ; en tranche 5b, le port `AccessPolicy` contrôle les écritures, le relais et le recalcul en mode *fail-closed* par défaut via `Registry` (D-174) | `mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-dag`, `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync`, `mx-metrics`, `thiserror` ; `mx-link` (11) | existe ; tranche 3, enrichi jusqu'à 11 |
| `mx-crdt` | état fusionné d'une entité : dernière valeur pour `obs` ; pour `state`, registre LWW à valeur opaque, OR-set et OR-map (valeurs LWW ou OR-set) à ajout gagnant, type fixé par le préfixe du nom (D-139, D-150, D-155) ; mutations canoniques ; la relation causale lui est fournie par le trait `Causality`, il ne lit pas le journal ; `#![no_std]` + `alloc` (D-149, D-158) | `mx-core`, `thiserror` | existe ; tranche 4 |
| `mx-sched` | `Scheduler` : files par priorité stricte, réserve `Routine` (D-013), budget d'octets, coalescence `obs`, trame composite ; en tranche 11, choix du lien par classe, fonction pure (D-053) | `mx-core`, `mx-ports`, `thiserror` ; le PRD de la tranche 11 fixe où vit le type « état des liens » (D-053) | existe ; tranches 5, 11 |
| `mx-custody` | `CustodyPolicy` : garde, acquittements, réémission ; garde par réplication : `StaticPolicy` (k fixe, gardiens déclarés), accusé de garde, état « sécurisé » (T5) ; quotas et purge après le MVP (D-221) ; `ScoredPolicy` en T11 (D-054, D-133) | `mx-core`, `mx-ports`, `thiserror` | existe ; tranches 5, 11 |
| `mx-sync` | `Reconciler` : réconciliation par plages, messages bornés (D-066) ; `NaiveHeads` et `NaiveIds`, lignes de base (D-056, D-188) | `mx-core`, `mx-ports`, `sha2` (D-183) ; `negentropy` et `mx-store-mem` en test seulement | existe ; tranche 6 |
| `mx-metrics` | compteurs et instantané rendus par le moteur (octets par classe et par lien, réémissions, rejets par motif, files), sans export (D-057) ; proxy énergétique à 4 compteurs (D-152) ; `no_std`, sans dépendance | aucune | existe ; tranche 6 |
| `mx-transport-sim` | `Transport` simulé : perte, latence, partitions, débit ; plusieurs liens par paire (une instance par lien) et fenêtres de disponibilité (D-055) ; canal partagé à l'alternat et préréglages LoRa de Meshtastic (D-205, D-206, D-210) | `mx-core`, `mx-ports` | existe ; minimal en tranche 3 (un lien par paire, perte et latence, D-120) ; étendu en tranche 6 |
| `mx-sim` | simulation déterministe : scénarios (`scenarios/*.toml`, liens multiples et fenêtres, D-055), exécuteur à temps virtuel et graine, mesures (D-016) | `mx-core`, `mx-ports`, `mx-engine`, les crates du cœur, `mx-metrics`, `mx-crypto`, `mx-registry`, `mx-store-mem`, `mx-transport-sim`, `serde`, `toml`, `rand_chacha` ; `mx-crdt` en test seulement (D-149) ; `mx-crypto-link` à partir de la tranche 8 (D-196) ; `mx-fec` si la tranche 10 a lieu | existe ; minimal en tranche 3 (temps virtuel, graine, scénarios en Rust, D-120) ; étendu en tranche 6 (TOML, mesures) |
| `mx-store-redb` | `Store` persistant : journal sur disque, index en mémoire rechargé au démarrage (D-214), signatures `_mx` revérifiées (D-217) ; suppression pour la purge après le MVP (D-051, D-054, D-221) | `mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-store-mem`, `redb` | existe ; tranche 7a |
| `mx-transport-udp` | `Transport` UDP minimal sans `tokio`, une socket par lien (Palier 1 MVP, D-133, D-196) | `mx-core`, `mx-ports` ; `mx-engine`, `mx-store-mem` et les crates qu'exige leur assemblage en test et exemple seulement | existe ; tranche 8 |
| `mx-crypto-link` | décorateur de `Transport` (`#![no_std] + alloc`, D-134) : `AEAD-PSK` AES-256-GCM ou XChaCha20-Poly1305, trois clés au plus, rotation sans rouvrir le lien (D-227), et `External` livrés (D-212) ; poignée de main `Noise_XX` attestée livrée, répondeur sans état (D-226, D-228) ; trames de données `Noise` et lien `NoiseLink` livrés (D-226, D-228) | `mx-core`, `mx-ports`, `mx-crypto`, `snow`, `aes-gcm`, `chacha20poly1305`, `hkdf`, `sha2`, `zeroize`, `thiserror` (sans features par défaut) ; `mx-transport-udp`, `mx-engine`, `mx-store-mem` et les crates qu'exige leur assemblage en test seulement | existe ; tranche 8 |
| `mx-transport-zenoh` | `Transport` Zenoh : une session par lien, mode « au mieux », congestion `drop` (D-058), runtime interne (D-199) | `mx-core`, `mx-ports`, `mx-transport-udp` (budget et débit déclaré), `thiserror`, `zenoh`, `tokio` ; mêmes crates de test que `mx-transport-udp` | existe ; tranche 8 |
| `matrix` | façade : `NodeConfig` (TOML), `NodeBuilder`, `Node`, boucle de pilotage (D-068) ; export JSON des métriques (D-057) ; Prometheus, derrière la fonctionnalité `prometheus`, après le MVP (D-242) | toutes sauf `mx-sim` et les adaptateurs ; `serde`, `toml` ; `mx-store-redb`, `mx-transport-udp`, `mx-crypto-link`, `mx-transport-zenoh` et `mx-fec` derrière fonctionnalités Cargo ; crates d'export à fixer au PRD de la tranche 9a | existe ; tranche 9a |
| `mx-node` | programme d'un nœud relié à TAK (D-136) ou à un programme (`run --json`) : configuration TOML, clés, fichier des droits signés, lien UDP chiffré ou `external`, époque de clé partagée sur disque, assemblage et, sous Linux, boucle, lignes d'état du voisin et du serveur TAK et arrêt propre (`run`), mode texte (`text` : lecture des demandes et écriture des lignes JSON, adaptateur à files bornées, fils d'entrée et de sortie de `run --json`) ; séparé de `matrix`, qui ne dépend d'aucun adaptateur | `matrix`, `mx-adapter-cot`, `mx-crypto-link`, `mx-store-redb`, `mx-transport-udp`, `serde`, `serde_json`, `toml`, `thiserror` ; sous Linux `rustix` et `signal-hook` ; `mx-store-mem`, `proptest`, `rcgen` et `rustls` en test seulement | existe ; tranche 9a (configuration, droits, lien) |
| `mx-adapter-cot` | `Adapter` Cursor-on-Target : XML CoT (D-063, D-125, D-132, D-133) ; TAK Protobuf v2 après le MVP (D-242) | `quick-xml`, `rustls` (avec `ring`), et `rcgen` en test seulement (D-213) ; `mx-core`, `mx-ports`, `sha2`, `thiserror`, analyseur Protobuf (prévu après le MVP, pas encore une dépendance) ; `matrix`, `mx-engine`, `mx-store-mem` et les crates qu'exige leur assemblage en test seulement | existe ; tranche 9a (nom, contenu, réception, client TLS) |
| `mx-adapter-hydris` | `Adapter` optionnel vers HYDRIS (Q-2b fermée, point d'extension `engine/world.go`, D-061, D-132) | `matrix` | existe ; tranches 9b, 14 (optionnelle) |
| `mx-fec` | décorateur de `Transport` : RaptorQ ; redondance selon la perte mesurée (D-067) | `mx-core`, `mx-ports`, `raptorq` | existe ; tranche 10, conditionnelle |
| `mx-link` | supervision des liens : signes de vie, suspicion phi accrual, pertes, RTT, débit estimé, ETX, sondes indirectes, classification lien coupé / nœud perdu / partition ; temps reçu en paramètre (D-053) | `mx-core` | prévu, tranche 11 |

« existe » : le répertoire est sous `crates/`, y compris quand le crate n'est encore qu'un
squelette ; « prévu » : il n'y est pas encore. Le numéro est celui de la tranche qui
l'écrit ou l'enrichit (`docs/PLAN.md` §1). L'avancement de chaque tranche vit dans
`UNDERSTANDING.md` seul (D-111).

Hors des crates : `bench/` à la racine (Docker Compose, profils `tc netem`, scripts) pour le
banc réel de la tranche 13 ; il ne contient pas de code Rust (D-059). Les adaptateurs vivent
sous `crates/` (D-072).

**Règle de dépendance** : aucune crate du cœur (`mx-core`, `mx-ports`, `mx-crypto`,
`mx-registry`, `mx-dag`, `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync`, `mx-engine`,
`mx-metrics`, `mx-crypto-link`, `mx-link`) ne
dépend de Zenoh, d'HYDRIS, d'un stockage précis ni d'un runtime asynchrone. La règle est une
**liste blanche de crates externes par crate du cœur** (D-017, D-035) : `minicbor` et
`thiserror` pour `mx-core` ; `thiserror` pour `mx-ports` ; `mx-core`, `mx-ports`, `mx-crypto`
et `thiserror` pour `mx-registry` ; `sha2` (`default-features = false`), `ed25519-dalek`
(`fast`, `zeroize`) et `thiserror` pour `mx-crypto` (D-087), etc. Le contrôle est en place via
`xtask` (`check-deps`, qui vérifie
aussi que `VerifiedOp::assume_verified` n'est appelé que par `mx-crypto`, `mx-store-redb` et du
code de test, D-025, D-217 ; `check-core-lints` ; `check-hygiene`).

Le workspace refuse les dépendances inutilisées (`cargo::unused_dependencies = "deny"`) :
chacune est ajoutée par l'issue qui s'en sert.

### 4.2 Ports

Source de vérité : [`crates/mx-ports/src/lib.rs`](../crates/mx-ports/src/lib.rs), où chaque
trait est documenté. Contrat **figé** à la fin de la tranche 1 (D-031, D-045, D-051,
D-078). Résumé :

```rust
// Pas de port Codec : l'encodage canonique est un ensemble de fonctions de mx-core
// (D-017, D-031).

pub trait Signer {
    fn public_key(&self) -> PublicKey;
    fn sign(&self, msg: &[u8]) -> Signature;
}
// La vérification est une fonction pure de mx-crypto, pas un port.

pub trait Store {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError>; // idempotent
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError>;
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError>;
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError>;
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError>;
    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError>; // révocation (D-235)
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize)
        -> Result<Vec<SyncKey>, StoreError>; // parcours ordonné pour la réconciliation
    // méthodes indexées, balayage du journal par défaut ; un adaptateur indexé les surcharge :
    // ops_by_prefix(prefix), entity_ops(entity), entities_by_author(author) et le parcours
    // paginé entities_by_author_page(author, after: Option<&EntityName>, limit: usize) (D-168)
}

pub enum Outgoing { // D-167 : chaque variante porte sa priorité (méthode priority())
    Operation { meta: OpMeta, bytes: Vec<u8> }, // priorité de meta
    CustodyAck { priority: Priority, bytes: Vec<u8> },
    ParentRequest { priority: Priority, bytes: Vec<u8> },
    NameHint { priority: Priority, bytes: Vec<u8> },
}

pub trait Scheduler { // une instance par lien ; range tous les Outgoing en priorité stricte
    fn enqueue(&mut self, item: Outgoing);
    fn promote(&mut self, id: &OpId, to: Priority); // héritage de priorité (D-013)
    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame>;
}

pub trait CustodyPolicy {
    fn take_custody(&mut self, op: &OpMeta, from: &NodeId, now: Millis) -> bool;
    fn on_ack(&mut self, op: &OpId, by: &NodeId); // proche en proche
    fn is_secured(&self, op: &OpId) -> bool; // k gardiens distincts de l'auteur (D-054, D-164)
    fn on_custody_ack(&mut self, op: &OpId, guardian: &NodeId, hlc: Hlc); // accusé de garde
    // rend les opérations redevenues non sécurisées ; sur plusieurs révocations d'un même
    // gardien, le plus petit horizon l'emporte ; un accusé postérieur à l'horizon ne compte pas
    fn on_guardian_revoked(&mut self, guardian: &NodeId, horizon: Hlc) -> Vec<OpId>;
    fn due_for_retransmit(&mut self, now: Millis) -> Vec<OpId>;
    // gardiens déclarés de l'opération qui ne l'ont pas encore accusée ; vide si sécurisée
    // ou inconnue
    fn pending_guardians(&self, op: &OpId) -> Vec<NodeId>;
    // plus proche échéance de réémission connue, ou `None`
    fn next_retransmit_deadline(&self) -> Option<Millis> { None }
    // réarme l'attente des opérations dont le voisin `neighbor` est un gardien déclaré non
    // encore accusé, au minimum à partir de `now`, sans repousser une échéance déjà fixée
    fn on_link_up(&mut self, neighbor: &NodeId, now: Millis);
    // vrai s'il reste moins de `k` gardiens valides pour atteindre le facteur de garde
    fn is_k_unreachable(&self) -> bool { false }
    fn is_retransmit_stopped(&self, _op: &OpId) -> bool { false }
}

pub trait Reconciler {
    fn initiate(&mut self, store: &dyn Store, peer: &NodeId, budget_bytes: usize)
        -> Result<SyncMessage, StoreError>;
    fn handle(&mut self, store: &dyn Store, peer: &NodeId, msg: &SyncMessage,
              budget_bytes: usize) -> Result<ReconcileStep, ReconcileError>;
    // ReconcileStep : réponse éventuelle + OpId à envoyer + OpId à demander
}

pub trait Transport { // implémenté par les adaptateurs, piloté par la façade
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError>;
    fn poll_recv(&mut self) -> Option<(NodeId, Frame)>; // émetteur annoncé, non authentifié
}

pub trait Adapter { // côté système hôte, implémenté par l'intégrateur
    fn poll_write(&mut self) -> Option<LocalWrite>;
    fn publish(&mut self, update: EntityUpdate);
}

pub trait AccessPolicy { // écriture seule : ni la garde ni le relais (D-174)
    fn can_write(&self, author: &PublicKey, entity: &EntityName, hlc: Hlc) -> bool;
}
// AllowAll : hors `_mx` et `order` ; StaticAccessPolicy : règles `(PublicKey, EntityPrefix)`
// statiques, *fail-closed* par défaut ; `mx-registry::Registry` l'implémente avec les octrois
// et retraits propagés dans `_mx` (D-174).

pub trait OrderHandler {} // volontairement vide, aucune implémentation (D-011)
```

Écarts par rapport à l'esquisse de la version précédente de ce document (P-6) :

- `Store` reçoit et rend des `VerifiedOp` : le type porte l'engagement « signature vérifiée à la
  réception ou produite par le nœud » (§3.5). `sync_keys` remplace « itération ordonnée pour la
  réconciliation ».
- `Scheduler::promote` rend explicite l'héritage de priorité de D-013 ; une instance par
  lien.
- `CustodyPolicy` prend `now: Millis`, du temps local monotone, et non un `Hlc` : une
  échéance de réémission ne voyage pas et n'a pas à être ordonnée entre nœuds.
  `take_custody` prend `&mut self`, puisqu'elle arme une réémission.
- `Reconciler` reçoit le `Store` à parcourir et le budget d'octets d'une trame.
- `Adapter::poll_write` remplace `on_local_write` : la façade relève les écritures de
  l'hôte, au lieu d'appeler une méthode d'écriture sur l'adaptateur.
- Le port `Codec` et `CodecError` sont retirés (D-017, D-031) : un port implémenté par
  `mx-core` créerait un cycle avec `mx-ports`, et le format, qui définit `OpId`, n'a
  qu'une implémentation légitime. L'encodage devient des fonctions de `mx-core`.

- `Outgoing` est une énumération (D-167) : opération, accusé de garde, demande de parents,
  `NameHint`. `Scheduler` garde sa forme et range tous ces éléments dans la trame composite ;
  la priorité vit à ce seul endroit (D-163).
- `Store::entities_by_author_page` (D-168) : parcours paginé des entités d'un auteur, curseur
  exclusif et nombre maximal, implémentation par défaut repliée sur `entities_by_author` (qui
  matérialise toute la liste de l'auteur) ;
  `mx-store-mem` la sert par son index `author_entities`, et le moteur ne garde qu'un curseur
  par auteur révoqué au lieu de la liste des noms en attente : le pic de tas du recalcul ne
  dépend plus du nombre d'entités (#298).
- `CustodyPolicy` reçoit les accusés de garde (D-167, D-164) : `is_secured`,
  `on_custody_ack` et `on_guardian_revoked`. Le moteur vérifie la signature de l'accusé et
  l'autorisation du gardien avant d'appeler le port ; le port tient le compte par gardien,
  leur HLC et l'horizon de révocation de chacun. `on_ack` reste l'acquittement de proche en
  proche.

- `CustodyPolicy` reçoit `pending_guardians`, `on_link_up` et `next_retransmit_deadline`
  (#293) : l'auteur réémet une opération échue à la priorité propre de celle-ci, sur les
  seuls liens ouverts vers un gardien déclaré qui ne l'a pas encore accusée, dans la limite
  du budget d'octets par fenêtre de `Tick` et par envoi ; l'attente exponentielle avec aléa
  de l'appelant est plafonnée aléa compris, sans limite d'essais, et repart du minimum au
  `LinkUp` d'un lien vers un gardien non accusé, sans repousser une échéance déjà fixée : la plus
  proche des deux dates est gardée (D-204). Un voisin inconnu au `LinkUp` n'appelle pas
  `on_link_up`. `next_deadline` annonce l'échéance de réémission et réveille pour un envoi
  différé à la fenêtre suivante. `StaticPolicy` ne relance une opération que tant que ses accusés
  comptés, plus les gardiens valides qui ne l'ont pas accusée, atteignent `k` : sinon elle n'a plus
  d'échéance de réémission, jusqu'à ce que la règle redevienne vraie (renouvellement d'un gardien,
  accusé tardif) ; d'ici là, seul le `LinkUp` d'un gardien valide qui ne l'a pas accusée rapproche
  son attente. `is_retransmit_stopped` (faux par défaut) le dit
  au moteur : un envoi différé d'une opération arrêtée attend sans échéance, les autres partent à
  la fenêtre suivante (D-164), et celui d'une opération sécurisée ou inconnue, ou vers un gardien
  qui n'est plus attendu, est jeté. Le moteur n'annonce pas d'échéance de réémission
  antérieure au dernier événement daté.

- `AccessPolicy` (D-174) : port d'écriture seule `can_write(author, entity, hlc)`. `AllowAll`
  autorise hors `_mx` et `order` ; `StaticAccessPolicy` est *fail-closed* par défaut avec des
  règles statiques `(PublicKey, EntityPrefix)`. `mx-registry::Registry` l'implémente avec les
  octrois et retraits propagés dans `_mx` ; la garde ne consulte pas ce port et le relais
  vérifie les droits de l'auteur de l'écriture, jamais ceux du relais.

Après le gel (D-051) : chaque ajout à un port passe par une décision, dans la tranche qui
en a besoin (requête « l'opération est-elle sécurisée ? » de `CustodyPolicy`
en tranche 5, livrée par D-167 ; `AccessPolicy` en tranche 5b, D-174 ;
suppression dans `Store` après le MVP, D-221). `Transport` ne change pas pour les multi-liens :
une instance par lien, et c'est le moteur qui porte l'identifiant de lien dès la tranche 3.

## 5. Flux d'une opération

Le moteur reçoit des **événements** et rend des **actions**. Leur liste exacte est fixée à
la tranche 3 ; la forme visée est :

| Événement (entrée) | Action (sortie) |
|---|---|
| `LocalWrite(write, now)` | `Publish(update)` ; mise en file dans le `Scheduler` du lien |
| `FrameReceived { from, frame, now }` | `Publish(update)` ; `Send { to, frame }` (relais, réponses) |
| `Tick(now)` | `Send { to, frame }` |
| `LinkUp(peer)`, `LinkDown(peer)` | `Send` de l'empreinte du registre au `LinkUp` ; le trafic attend l'empreinte du voisin |
| `LinkRestored(peer, now)` | `Send` de l'empreinte du registre et ouverture d'une réconciliation, sans rien jeter de ce qui attend (D-260) |

La boucle de la façade (ou de `mx-sim`, en temps virtuel) :

```text
répéter :
    tant que Adapter::poll_write() rend une écriture : moteur ← LocalWrite
    tant que Transport::poll_recv() rend une trame    : moteur ← FrameReceived
    moteur ← Tick(maintenant)
    pour chaque action : Send → Transport::send ; Publish → Adapter::publish
```

### 5.1 Écriture locale `state`

```mermaid
sequenceDiagram
  participant H as Hôte (Adapter)
  participant F as matrix
  participant E as mx-engine
  participant S as Store
  participant C as CustodyPolicy
  participant Q as Scheduler (par lien)
  F->>H: poll_write()
  H-->>F: LocalWrite
  F->>E: LocalWrite(write, now)
  E->>S: heads(entity)
  Note over E: Operation (parents = têtes, au plus 3 ; HLC)
  Note over E: mx-core encodage canonique ; OpId = SHA-256 (mx-crypto)
  Note over E: Signer::sign(contexte ‖ OpId) ; compression éventuelle sur le fil (formes 3 à 5)
  E->>S: insert(VerifiedOp)
  Note over E: fusion CRDT (mx-crdt)
  E->>C: take_custody(meta, soi, now)
  E->>Q: enqueue(Outgoing), promote(parents) si Flash
  E-->>F: Publish(update), puis Send(trame) quand un lien a du budget
  F->>H: publish(update)
```

Une écriture `obs` suit le même chemin, sans parents ni garde ; la file de l'ordonnanceur
ne garde que la dernière `obs` de chaque entité.

### 5.2 Réception

```mermaid
sequenceDiagram
  participant T as Transport
  participant F as matrix
  participant E as mx-engine
  participant S as Store
  T-->>F: poll_recv() → (émetteur, trame)
  F->>E: FrameReceived
  Note over E: mx-core décodage (rejet du non-canonique)
  Note over E: forme compressée → résolution (dictionnaire, registre, journal, borne 16 essais)
  Note over E: classe order ou cellule _mx de l'hôte → rejet (D-011, D-029)
  Note over E: vérification stricte (verify_strict, unitaire ou une à une, mx-crypto)
  Note over E: registre auteur autorisé à cet HLC (mx-registry) ; AccessPolicy (tranche 5b)
  Note over E: `obs` seulement : HLC ≤ maintenant + dérive max (D-137)
  alt parents absents
    Note over E: mise en attente, demande ciblée des parents
    E-->>F: Send(demande)
  else parents présents
    E->>S: insert(VerifiedOp)
    Note over E: fusion CRDT, garde, mise en file pour les autres liens
    E-->>F: Publish(update), Send(acquittement)
  end
```

### 5.3 Retour de partition

`LinkUp(peer)` → `Reconciler::initiate` → échange de messages bornés par le budget d'une
trame → `to_send` est mis en file avec la priorité de chaque opération (les `Flash`
partent d'abord) ; `to_request` produit des demandes ciblées. Les plages `Flash` sont
réconciliées en premier (P-2).

### 5.4 Échéances

`Tick(now)` → `CustodyPolicy::due_for_retransmit(now)` → les opérations échues sont remises
en file. La réconciliation périodique se déclenche de la même façon.

## 6. Mesures attendues

Chaque tranche mesure ce qui la concerne et le note dans son résumé :

- surcoût en octets par opération (en-tête, signature, preuve de lot) ;
- coût CPU de la signature et de la vérification par opération et par lot ;
- octets et allers-retours nécessaires pour converger après une partition de N opérations ;
- délai de livraison `Flash` sous charge `Routine` saturante ;
- débit utile, délai et convergence sous 5, 10, 20, 30 et 50 % de perte (simulateur) ;
- temps de détection d'une coupure de lien.

Les quatre chiffres qui comptent (D-060) : surcoût par opération (tranches 1 et 2) ;
rattrapage par plages contre `NaiveHeads` (tranche 6) ; délai `Flash` sur liens
hétérogènes (tranche 11) ; pertes et reconvergence HYDRIS seul contre HYDRIS avec mx
(tranche 14). Le détail par tranche est dans [PLAN.md §1](PLAN.md#1-découpage-par-tranches).

## 7. Risques et questions ouvertes

Les risques (R-1 à R-15), avec leur parade et leur tranche, sont suivis dans
[PLAN.md §4](PLAN.md#4-risques). Questions ouvertes :

- **Q-1** (FERMÉE) : l'enrôlement et la révocation de clés sont tranchés
  (D-026 à D-029, registre en tranche 1) ; la politique d'accès par préfixe
  (`AccessPolicy`) est livrée en tranche 5b (D-161, D-174). Voir 3.5.
- **Q-2a** (FERMÉE) : API publique d'HYDRIS. Protobuf sur gRPC (`projectqai/proto`) ;
  envoi d'entités via `WorldService.push` ; plugins TypeScript via `attach()` de
  `@projectqai/proto/device`. Sources : <https://projectqai.github.io/docs/developer> et
  <https://projectqai.github.io/docs/developer/plugins>.
- **Q-2b** (FERMÉE, D-132) : audit lecture seule sur `projectqai/hydris@cf304aa` (2026-12-11).
  Confirmés : `HYDRIS_SERVER`/`HYDRIS_TOKEN` (`builtin/plugins/native.go`), `proto/rust`,
  `WatchEntities` diff (`engine/consumer.go`), `builtin/federation` désactivé par défaut
  (`enabled: false`), et verrou dur `engine/world.go:728-731, 884-887` (`only federation may set
  Controller.Node to a foreign value`). Corrigés : `plugins/ros2` est en Go ; `Controller.node`
  identifie le nœud étranger (`Controller.origin` désigne le lien/radio local) ; entités Proto3
  complètes = 176–251 o (Palier 2), diff minimal `obs` = 55–89 o. `mx-adapter-cot` devient la
  vitrine prioritaire `T9a` ; `mx-adapter-hydris` passe en adaptateur optionnel (`T9b`/`T14`),
  point d'extension documenté dans `docs/INTEGRATION.md`.
