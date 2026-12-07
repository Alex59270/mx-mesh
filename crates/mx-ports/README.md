# `mx-ports`

Contrats figés de l'architecture hexagonale entre le cœur pur de **mx** et les adaptateurs externes.

Voir aussi : [docs/ARCHITECTURE.md](../../docs/ARCHITECTURE.md), [docs/INTEGRATION.md](../../docs/INTEGRATION.md), [GLOSSARY.md](../../GLOSSARY.md), [docs/DECISIONS.md](../../docs/DECISIONS.md).

## Rôle et règles communes

`mx-ports` définit les traits et types d'échange figés dès la tranche 1. Ses dépendances directes uniques sont `mx-core` et `thiserror` `2` ; il applique `#![forbid(unsafe_code)]` et les 9 lints anti-panique hors tests.

Principes partagés par tous les ports :

- **Synchrones, sans entrées-sorties cachées dans le cœur** : le temps local monotone arrive toujours en paramètre (`Millis`). Seuls `Store`, `Transport` et `Adapter` touchent au monde extérieur, sans bloquer durablement.
- **Budgets en octets** : toute méthode qui produit des octets pour le fil (`Scheduler::next_frame`, `Reconciler::initiate`, `Reconciler::handle`) reçoit un `budget_bytes` qu'elle ne dépasse jamais.
- **Erreurs typées** : toutes les erreurs de port sont `#[non_exhaustive]` et implémentent `Display` et `std::error::Error`.

Ne sont **pas** des ports :
- l'encodage/décodage canonique (fonctions pures de `mx-core`),
- la vérification cryptographique et le hachage (fonctions pures de `mx-crypto`),
- le résolveur de formes compressées `mx_core::Resolver` (trait pur de `mx-core`).

## Inventaire des 8 ports

| Port | Méthodes | Implémenté par | Appelé par |
|---|---|---|---|
| `Signer` | `public_key`, `sign` | `mx-crypto` (`Ed25519Signer`) ou adaptateur clé matérielle | Le moteur (`mx-engine`) |
| `Store` | `insert`, `get`, `heads`, `latest_obs`, `missing_parents`, `sync_keys` | `mx-store-mem`, `mx-store-redb` | Le moteur, le journal (`mx-dag`), la réconciliation (`mx-sync`) |
| `Scheduler` | `enqueue`, `promote`, `next_frame` | `mx-sched` (une instance par lien) | Le moteur |
| `CustodyPolicy` | `take_custody`, `on_ack`, `due_for_retransmit` | `mx-custody` | Le moteur |
| `Reconciler` | `initiate`, `handle` | `mx-sync` (par plages et ligne de base `NaiveHeads`) | Le moteur |
| `Transport` | `send`, `poll_recv` | `mx-transport-sim`, `mx-transport-zenoh`, `mx-fec` (décorateur) | La façade (`matrix`) ou le simulateur (`mx-sim`) |
| `Adapter` | `poll_write`, `publish` | L'intégrateur (ex. `mx-adapter-hydris`) | La façade (`matrix`) |
| `OrderHandler` | *(volontairement vide)* | **Personne** | **Personne** |

### Invariant `OrderHandler`

`OrderHandler` est une interface **volontairement vide**, sans aucune implémentation dans le dépôt : aucune logique de contrôle d'armes ni de décision d'engagement n'est admise, et toute opération de classe `order` est rejetée à l'ingestion sans stockage ni relais.

### Invariant `VerifiedOp` à la frontière du `Store`

`Store::insert` n'accepte qu'une `mx_core::VerifiedOp`, et `Store::get` / `Store::latest_obs` ne rendent que des `VerifiedOp`. Aucune opération non vérifiée ne peut donc être stockée ni relue depuis le journal ; le seul constructeur de `VerifiedOp` en production est réservé à `mx-crypto`.

## Types d'échange et erreurs

- **Types d'échange** :
  - `Frame` : bloc d'octets remis au transport (taille ≤ budget de trame, en-tête de transport non compris).
  - `Destination` : `Peer(NodeId)` ou `Broadcast`.
  - `Outgoing` : `OpMeta` et enveloppe encodée `bytes` à mettre en file dans le `Scheduler`.
  - `SyncKey` : clé d'ordre `(hlc, id)` de la réconciliation.
  - `SyncMessage` : message opaque de réconciliation respectant `budget_bytes`.
  - `ReconcileStep` : résultat d'un pas de réconciliation (`reply`, `to_send`, `to_request`).
  - `Inserted` : résultat idempotent de `Store::insert` (`New` ou `AlreadyPresent`).
  - `LocalWrite` : écriture issue du système hôte (`entity`, `priority`, `payload`).
  - `EntityUpdate` : état fusionné publié vers le système hôte (`entity`, `hlc`, `value`).
- **Erreurs `#[non_exhaustive]`** :
  - `StoreError` : `Corrupted`, `Backend(String)`.
  - `TransportError` : `Unreachable`, `FrameTooLarge { len, max }`, `Closed`.
  - `ReconcileError` : `Malformed`, `Store(#[source] StoreError)`.

## Vue hexagonale

```mermaid
flowchart LR
    subgraph Core["Cœur pur (mx-engine et bibliothèques du cœur)"]
        Engine["mx-engine"]
    end

    subgraph Ports["mx-ports (8 traits figés)"]
        P_Sign["Signer"]
        P_Store["Store (frontière VerifiedOp)"]
        P_Sched["Scheduler"]
        P_Cust["CustodyPolicy"]
        P_Rec["Reconciler"]
        P_Trans["Transport"]
        P_Adap["Adapter"]
        P_Order["OrderHandler (vide, bloqué)"]
    end

    subgraph Adapters["Implémentations et adaptateurs"]
        A_Sign["mx-crypto (Ed25519Signer)"]
        A_Store["mx-store-mem / mx-store-redb"]
        A_Sched["mx-sched"]
        A_Cust["mx-custody"]
        A_Rec["mx-sync"]
        A_Trans["mx-transport-sim / mx-transport-zenoh / mx-fec"]
        A_Adap["mx-adapter-hydris / intégrateur"]
        A_None["Aucune implémentation autorisée"]
    end

    Engine --> P_Sign --> A_Sign
    Engine --> P_Store --> A_Store
    Engine --> P_Sched --> A_Sched
    Engine --> P_Cust --> A_Cust
    Engine --> P_Rec --> A_Rec
    Engine --> P_Trans --> A_Trans
    Engine --> P_Adap --> A_Adap
    Engine -. "rejet à l'ingestion" .-> P_Order
    P_Order -. "contrôlé par xtask" .-> A_None
```

## Garde-fous automatiques

- **`tests/contract.rs`** : fige la surface minimale de `Signer` et vérifie que `StoreError`, `TransportError` et `ReconcileError` implémentent `std::error::Error + Send + Sync + 'static` tout en conservant la chaîne de cause (`source()`).
- **`tests/vocabulary.rs`** : parcourt tous les `.rs` sous `crates/` pour empêcher le retour de termes supprimés ou interdits (`SignedOp`, `fn node_id`, `.node_id()`, et « CBOR déterministe »).
- **`xtask check-hygiene`** : vérifie dans tout le dépôt que le trait `OrderHandler` reste vide et qu'aucun `impl OrderHandler` n'existe.
