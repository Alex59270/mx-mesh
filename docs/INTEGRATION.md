# Intégrer mx dans un système hôte

> Statut : **contrat cible, rien n'est encore implémenté** (tranche 0). Les types échangés
> (`LocalWrite`, `EntityUpdate`, le trait `Adapter`) existent déjà dans `mx-ports` et seront
> figés à la tranche 1. `NodeConfig`, `NodeBuilder` et `Node` arrivent avec la façade
> `matrix` à la tranche 9 : les exemples ci-dessous ne compilent pas encore.

## 1. Ce que fait la brique, ce qu'elle ne fait pas

mx synchronise les données de votre système entre des nœuds reliés par un réseau maillé
dégradé. Elle nomme les données, signe chaque écriture, fusionne les écritures concurrentes
(CRDT), transmet en priorité ce qui est urgent et rattrape les écarts après une coupure.

Votre système garde : le sens des données, leur présentation, toute décision.

Hors périmètre, définitivement : la classe `order` (D-011). Une écriture sous un nom
`/…/…/order/…/…` est refusée.

Côté intégration, il y a trois choses à faire :

1. écrire un fichier de configuration TOML (§4) ;
2. implémenter le trait `Adapter`, qui relie mx à votre système (§6) ;
3. assembler le nœud avec `NodeBuilder` et le piloter (§5 et §7).

## 2. Dépendance et fonctionnalités

```toml
[dependencies]
matrix = { git = "<url du dépôt>", features = ["redb", "zenoh"] }
```

| Fonctionnalité | Apporte | Sans elle |
|---|---|---|
| `redb` | journal persistant sur disque (`mx-store-redb`) | journal en mémoire seulement, perdu à l'arrêt |
| `zenoh` | transport Zenoh (`mx-transport-zenoh`) et boucle asynchrone (`tokio`) | vous fournissez votre propre `Transport` |
| `fec` | correction d'erreurs RaptorQ sur le transport (`mx-fec`) ; seulement si la tranche 10 a lieu | pas de FEC |

Sans aucune fonctionnalité, `matrix` ne tire ni `tokio`, ni Zenoh, ni base de données.

## 3. Deux façons d'intégrer

| | A. Bibliothèque pilotée par l'hôte | B. Nœud autonome |
|---|---|---|
| Boucle | la vôtre : vous appelez `node.step(now)` | celle de mx : `node.run().await` |
| Transport | le vôtre (`NodeBuilder::transport`) ou Zenoh | Zenoh |
| Runtime asynchrone | aucun, sauf si vous choisissez Zenoh | `tokio` |
| Pour | un hôte qui a déjà sa boucle d'événements, un système embarqué | un processus dédié, un plugin qui tourne à côté de l'hôte |

Dans les deux cas, le cœur reste le même : une machine à états synchrone, sans
entrées-sorties, qui ne lit jamais l'horloge elle-même.

## 4. Configuration TOML

`NodeConfig::from_file` lit et **valide** le fichier : une clé inconnue, une valeur hors
bornes ou une fonctionnalité Cargo manquante (par exemple `backend = "redb"` sans la
fonctionnalité `redb`) est une erreur au démarrage, jamais une valeur ignorée.

```toml
# mx.toml

[node]
theatre = "t1"                     # 1er segment des noms écrits par ce nœud
cell = "c42"                       # 2e segment
identity = "/etc/mx/node.key"      # clé privée Ed25519 ; doit exister (voir §9)
max_clock_drift_ms = 5000          # une opération datée au-delà de maintenant + dérive est rejetée (D-008)

[store]
backend = "redb"                   # "redb" ou "memory"
path = "/var/lib/mx/journal.redb"  # ignoré si backend = "memory"

[transport]
backend = "zenoh"                  # "zenoh" ou "custom" (fourni par NodeBuilder::transport)
frame_bytes = 200                  # budget de trame : octets de mx par trame, en-têtes du transport non compris (D-046)
rate_bps = 1200                    # débit du lien, en bits par seconde

[transport.zenoh]
mode = "peer"                      # "peer" ou "client"
listen = ["udp/0.0.0.0:7447"]
connect = []

[scheduler]
routine_reserve_percent = 5        # part du débit réservée à Routine, de 0 à 50 (D-013)

[custody]
retransmit_after_ms = 5000         # première réémission d'une opération state non acquittée
max_backoff_ms = 300000            # plafond de l'attente entre deux réémissions

[sync]
interval_ms = 60000                # réconciliation périodique avec chaque voisin

[fec]                              # fonctionnalité fec seulement
enabled = false
repair_percent = 25                # symboles de réparation en plus des symboles source
```

| Clé | Défaut | Bornes |
|---|---|---|
| `node.theatre`, `node.cell` | aucun : obligatoires | `[a-z0-9_-]{1,64}` (D-015) |
| `node.identity` | aucun : obligatoire | fichier lisible par le seul utilisateur du service |
| `node.max_clock_drift_ms` | 5000 | 0 à 3 600 000 |
| `store.backend` | `memory` | `memory`, `redb` |
| `transport.frame_bytes` | 200 | 200 à 65 535 |
| `transport.rate_bps` | aucun : obligatoire | > 0 |
| `scheduler.routine_reserve_percent` | 5 | 0 à 50 |
| `custody.retransmit_after_ms` | 5000 | > 0 |
| `custody.max_backoff_ms` | 300 000 | ≥ `retransmit_after_ms` |
| `sync.interval_ms` | 60 000 | > 0 |

Les valeurs par défaut et les bornes sont provisoires ; elles seront ajustées par les
mesures des tranches 5 et 6.

`transport.frame_bytes` est le budget de trame de mx, sans l'en-tête du transport (D-046).
Un transport écrit par l'intégrateur doit pouvoir émettre une trame de `frame_bytes` plus
son propre en-tête sans la fragmenter ; l'adaptateur Zenoh le vérifie au démarrage et
refuse de démarrer sinon.

## 5. Assembler un nœud : `NodeBuilder`

```rust
use matrix::{NodeBuilder, NodeConfig};

let config = NodeConfig::from_file("mx.toml")?;
let mut node = NodeBuilder::new(config)
    .adapter(HostAdapter::new(writes_rx, updates_tx)) // obligatoire (§6)
    .build()?;                                         // ouvre l'identité, le journal, le transport
```

`NodeBuilder` part de la configuration ; chaque méthode facultative remplace ce que le
fichier aurait choisi :

| Méthode | Obligatoire | Rôle |
|---|---|---|
| `new(config)` | oui | point de départ |
| `adapter(impl Adapter)` | oui | lien avec votre système (§6) |
| `transport(impl Transport)` | si `transport.backend = "custom"` | votre propre lien radio, série, etc. |
| `store(impl Store)` | non | un autre journal que celui du fichier |
| `signer(impl Signer)` | non | une clé tenue ailleurs que dans un fichier (module matériel, par exemple) |
| `build()` | oui | vérifie la cohérence et rend un `Node`, ou une erreur |

`build()` échoue, sans rien démarrer, si : l'adaptateur manque ; le transport est
`custom` sans `transport(…)` ; la clé est illisible ou faible ; le journal ne s'ouvre pas ;
le journal a été écrit par une autre identité.

## 6. Implémenter `Adapter`

C'est le seul trait que vous devez écrire. La façade l'appelle à chaque pas :

```rust
pub trait Adapter {
    fn poll_write(&mut self) -> Option<LocalWrite>;
    fn publish(&mut self, update: EntityUpdate);
}
```

- **`poll_write`** : rend la prochaine écriture de votre système, ou `None` s'il n'y en a
  pas. Ne bloque jamais. Une `LocalWrite` porte le nom de l'entité, la priorité
  (`Flash`, `Immediate`, `Routine`) et le contenu.
- **`publish`** : vous remet l'état fusionné d'une entité, qu'il vienne d'une écriture
  locale ou d'un autre nœud. Remplacez votre valeur courante par celle-ci. Le même état
  peut arriver plusieurs fois : traitez-le comme un remplacement, pas comme un événement.
  Ne bloque jamais.
- Aucune des deux méthodes ne doit paniquer : une erreur de votre côté se traite de votre
  côté.

Exemple avec deux canaux, alimentés et lus par votre système :

```rust
use std::sync::mpsc::{Receiver, Sender};
use matrix::ports::{Adapter, EntityUpdate, LocalWrite};

pub struct HostAdapter {
    writes: Receiver<LocalWrite>,     // votre système y envoie ses écritures
    updates: Sender<EntityUpdate>,    // votre système y lit l'état fusionné
}

impl Adapter for HostAdapter {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.writes.try_recv().ok()
    }

    fn publish(&mut self, update: EntityUpdate) {
        // Si votre système est arrêté, la mise à jour est perdue ici ; mx la republiera
        // au prochain changement de l'entité.
        let _ = self.updates.send(update);
    }
}
```

## 7. Piloter le nœud

**Mode A, votre boucle** :

```rust
loop {
    let now = Millis(monotonic_ms()); // temps local monotone, en millisecondes
    node.step(now)?;                  // écritures, trames reçues, échéances, émissions, publications
    wait_until(node.next_deadline()); // ou jusqu'à un événement de votre système
}
```

`step` traite tout ce qui est prêt et rend la main ; `next_deadline` indique quand
rappeler au plus tard. mx ne crée aucun fil d'exécution en mode A.

**Mode B, la boucle de mx** (fonctionnalité `zenoh`) :

```rust
node.run().await?; // jusqu'à node.shutdown()
```

## 8. Noms et contenus

- Un nom d'entité a exactement 5 segments : `/theatre/cell/class/type/id`, chacun en
  `[a-z0-9_-]{1,64}`, par exemple `/t1/c42/state/track/7f3a` (D-015).
- La **classe** se lit dans le nom :

  | Classe | À utiliser pour | Comportement |
  |---|---|---|
  | `obs` | des mesures qui se remplacent (position, capteur) | seule la dernière valeur compte ; une perte est acceptable |
  | `state` | des données qui ne doivent jamais être perdues | fusion CRDT, garde et réémission jusqu'à acquittement |
  | `order` | rien | refusée (D-011) |

- **Contenu `obs`** : vos octets, transmis tels quels. Un encodage déterministe (CBOR) est
  recommandé.
- **Contenu `state`** : un delta CRDT, dont le format sera défini à la tranche 4.
- Gardez les contenus petits : une opération courante doit tenir dans une trame, et
  son enveloppe ne doit pas dépasser 196 octets (budget de trame de 200 o moins 4 o
  d'étiquette de trame, D-046, D-047 ; l'en-tête du transport vient en plus). L'en-tête
  d'opération et la signature en occupent déjà environ 142 pour une `obs` et 179 pour un
  `state` à un parent (estimation, mesurée à la tranche 1 ; voir le risque R-1 dans
  PLAN.md). La cellule `_mx` est réservée au registre : une écriture de l'hôte sous `_mx`
  est refusée.

## 9. Identité et sécurité

- Chaque nœud a sa propre clé Ed25519, générée une fois avec
  `matrix::identity::generate("/etc/mx/node.key")`, lisible par le seul utilisateur du
  service. mx ne crée jamais de clé en silence : une nouvelle clé est un nouveau nœud.
- Ne copiez jamais une clé d'un nœud à l'autre.
- Toute opération reçue est vérifiée (signature stricte) avant d'être stockée, fusionnée ou
  relayée. L'émetteur annoncé par le transport n'est pas une preuve d'identité.
- **En partie tranché (Q-1)** : l'exclusion de la clé d'un nœud perdu ou capturé passe par
  le registre de clés (enrôlement et révocation signés par une clé d'administration de
  l'ancre de confiance, horizon de révocation ; D-026 à D-029). Le registre est écrit à la
  tranche 1 et branché dans le moteur aux tranches 3 à 5. Reste ouvert : qui a le droit
  d'écrire sous quel préfixe (`AccessPolicy`, tranche 5). D'ici là, toute clé enrôlée peut
  écrire partout : ne déployez pas hors d'un réseau de confiance.

### Chiffrement par lien : prérequis de déploiement (D-089)

mx v1 **ne chiffre pas**. Il signe chaque opération, ce qui prouve l'auteur et l'intégrité,
pas la confidentialité. Sur le fil, un observateur lit en clair :

- l'identifiant court du nom de l'entité (ou le nom complet, au choix par opération), la
  priorité et l'HLC ;
- l'empreinte d'auteur de 4 o.

Les identifiants courts restent stables d'une opération à l'autre : une **analyse de trafic**
reste possible. Un observateur peut suivre un nœud dans le temps et repérer le moment d'un
`Flash`.

Ce que vous devez faire :

- Mettre en place un **chiffrement par lien** (AEAD à tag court, à la façon d'OSCORE ou de
  Meshtastic) sous mx, dans le transport ou sous lui. C'est un prérequis de déploiement, au
  même titre que la politique d'accès (R-8, ci-dessus).
- Compter son surcoût en plus du budget de trame : environ 9 à 17 o par trame (estimation,
  D-089). Ces octets s'ajoutent à l'en-tête du transport ; `transport.frame_bytes` ne les
  inclut pas (D-046).
- Ne pas déployer sur un lien non chiffré si le nom, la priorité ou le rythme des écritures
  sont sensibles.

mx ne fournit pas ce chiffrement. Un chiffrement d'en-tête propre à mx est reporté à la
tranche 15. La menace est inscrite dans `docs/SECURITE.md`.

## 10. Cycle de vie

- **Démarrage** : `build()` ouvre le journal ; les opérations `state` encore sous garde
  reprennent leur réémission. Au premier contact avec un voisin, mx réconcilie les
  journaux.
- **Arrêt** : `node.shutdown()` termine les écritures en cours. Avec `redb`, rien de ce qui
  a été écrit dans le journal n'est perdu ; avec `memory`, tout est perdu.
- **Coupure** : rien à faire. Les écritures continuent localement et sont rattrapées au
  retour du lien, `Flash` d'abord.
