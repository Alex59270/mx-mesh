# Intégrer mx dans un système hôte

> Contrat cible : les exemples utilisent la façade `matrix` (`NodeConfig`, `NodeBuilder`,
> `Node`). Les crates qui existent et la tranche de la façade sont dans
> [ARCHITECTURE.md §4.1](ARCHITECTURE.md#41-crates) ; les traits échangés, dont `Adapter`,
> sont dans la rustdoc de `mx-ports`.
>
> **Disponible aujourd'hui** : le mode A (§3) avec un `Transport` donné à `NodeBuilder::transport`
> et le journal en mémoire ou un `Store` fourni par l'hôte. Ce `Transport` est le vôtre, ou celui
> d'un crate de mx que vous assemblez vous-même : `UdpTransport` (`mx-transport-udp`, une socket par
> lien, sans chiffrement) ou `ZenohTransport` (`mx-transport-zenoh`, une session par lien). Le
> chiffrement de lien (§9) et le journal sur disque (`mx-store-redb`, §10) sont aussi des crates à
> part, que l'hôte assemble. Le mode de chiffrement `noise` s'emploie avec la façade `matrix` par
> `NodeBuilder::session_transport` (§9) et avec `mx-node`, **et une révocation ne ferme pas encore
> le lien du voisin révoqué**. Le mode B et les fonctionnalités Cargo du §2
> ne sont pas encore livrés.

Pour voir deux nœuds s'échanger des données avant de lire la suite :
[« Essayer en 5 minutes »](../README.md#essayer-en-5-minutes), sans chiffrement ni droits d'écriture.

## 1. Ce que fait la brique, ce qu'elle ne fait pas

mx synchronise les données de votre système entre des nœuds reliés par un réseau maillé
dégradé. Elle nomme les données, signe chaque écriture, fusionne les écritures concurrentes
(CRDT), transmet en priorité ce qui est urgent et rattrape les écarts après une coupure.

Votre système garde : le sens des données, leur présentation, toute décision.

Hors périmètre, définitivement : la classe `order` (D-011). Une écriture sous un nom
`/…/…/order/…/…` est refusée.

Côté intégration, il y a six choses à faire :

1. donner à chaque nœud une clé (§9) ;
2. construire le registre : qui est enrôlé, qui a le droit d'écrire quoi (§5) ;
3. écrire un fichier de configuration TOML (§4) ;
4. implémenter le trait `Transport`, qui porte les trames entre voisins (§5) ;
5. implémenter le trait `Adapter`, qui relie mx à votre système (§6) ;
6. assembler le nœud avec `NodeBuilder` et le piloter (§5 et §7).

**Parcours le plus court** : copiez la dépendance (§2) et l'exemple complet (§5), qui relie deux
nœuds en mémoire ; puis remplacez l'adaptateur par celui de TAK (§6). Pour des drones ou des
robots, voir « Exemple : deux engins et un poste » (§5). Pour exclure un nœud perdu,
voir §11.

## 2. Dépendance et fonctionnalités

```toml
[dependencies]
matrix = { git = "https://github.com/Alex59270/mx-mesh" }
```

Selon ce que vous branchez, ajoutez des crates du même dépôt, avec la même source :
`mx-store-mem` (journal en mémoire, à nommer pour l'adaptateur TAK), `mx-store-redb` (journal sur
disque, §10), `mx-adapter-cot` (TAK, §6), `mx-transport-udp` ou `mx-transport-zenoh`, et
`mx-crypto-link` (chiffrement de lien, §9). Il faut Rust 1.90 au moins. Par exemple, pour TAK :

```toml
mx-adapter-cot = { git = "https://github.com/Alex59270/mx-mesh" }
mx-store-mem = { git = "https://github.com/Alex59270/mx-mesh" }
```

**Pas encore livré** : `matrix` n'a aucune fonctionnalité Cargo. Le tableau ci-dessous est la
cible ; demander `features = ["redb", "zenoh"]` aujourd'hui est refusé par Cargo.

| Fonctionnalité (cible) | Apporterait | Sans elle |
|---|---|---|
| `redb` | journal persistant sur disque (`mx-store-redb`) | journal en mémoire seulement, perdu à l'arrêt |
| `zenoh` | transport Zenoh (`mx-transport-zenoh`) et boucle asynchrone (`tokio`) | vous fournissez votre propre `Transport` |
| `fec` | correction d'erreurs RaptorQ sur le transport (`mx-fec`) ; seulement si la tranche 10 a lieu | pas de FEC |

Aujourd'hui, `matrix` ne tire ni `tokio`, ni Zenoh, ni base de données.

## 3. Deux façons d'intégrer

| | A. Bibliothèque pilotée par l'hôte | B. Nœud autonome |
|---|---|---|
| Boucle | la vôtre : vous appelez `node.step(now)` | celle de mx : `node.run().await` |
| Transport | le vôtre (`NodeBuilder::transport`) ou Zenoh | Zenoh |
| Runtime asynchrone | aucun, sauf si vous choisissez Zenoh | `tokio` |
| Pour | un hôte qui a déjà sa boucle d'événements, un système embarqué | un processus dédié, un plugin qui tourne à côté de l'hôte |
| Livré | oui | **non** : ni `node.run()` ni Zenoh dans `matrix` |

Dans les deux cas, le cœur reste le même : une machine à états synchrone, sans
entrées-sorties, qui ne lit jamais l'horloge elle-même.

Si vous employez `Engine` sans la façade `matrix` : le journal `redb` n'est écrit qu'à
`Engine::commit` (ou `Store::commit`). Appelez-le après chaque `handle`, erreur comprise, avant
d'envoyer, de publier ou de tenir pour durable quoi que ce soit ; s'il échoue, jetez les actions et
arrêtez. Sans cet appel, rien de ce que le moteur a rangé n'est gardé au redémarrage. La façade
valide elle-même, au plus une fois par tour (D-225, D-259 ; voir `Node::step`).

## 4. Configuration TOML

`NodeConfig::from_file` lit et **valide** le fichier (`NodeConfig::from_toml` fait de même depuis un
texte) : une clé inconnue ou une valeur hors bornes est une erreur au démarrage, jamais une valeur
ignorée.

**Lues aujourd'hui** : `node.identity` (obligatoire : fichier de 32 octets bruts, la graine
Ed25519), `transport.frame_bytes`, `transport.resend_min_ms` et `transport.resend_max_backoff`
(facultatives ; voir « Régler le renvoi » ci-dessous). Toute autre clé de l'exemple ci-dessous est
la cible et est refusée. La section `[store]` arrive avec la tranche 9a ; d'ici là, le journal se
choisit par `NodeBuilder::store(...)`. Les droits du fichier d'identité ne sont pas encore
contrôlés : c'est à l'intégrateur de les poser.

Un fichier accepté aujourd'hui :

```toml
# mx.toml
[node]
identity = "/etc/mx/node.key"

[transport]
frame_bytes = 1200                 # 200 à 65535 ; absente, 200
resend_min_ms = 500                # 100 à 120000 ; absente, 500
resend_max_backoff = 4             # 1 à 1000 ; absente, 4
```

Dans le fichier de `mx-node`, ces clés s'écrivent sous `[matrix.transport]`.

Le théâtre n'est pas dans ce fichier : c'est celui de `Registry::new` (§5). La cellule est le
2e segment des noms que vous écrivez (§8).

**Cible, refusée aujourd'hui** (ne la copiez pas : `from_file` rend `ConfigError::Toml`) :

```toml
# mx.toml (cible)

[node]
theatre = "t1"                     # 1er segment des noms écrits par ce nœud, 8 octets au plus
cell = "c42"                       # 2e segment
identity = "/etc/mx/node.key"      # clé privée Ed25519 ; doit exister (voir §9)
max_clock_drift_ms = 600000        # une obs datée au-delà de maintenant + dérive est rejetée (D-137)
max_clock_pull_ms = 5000           # avance maximale prise par l'horloge locale sur un HLC reçu (D-137)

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
| `node.theatre` (cible) | aucun | `[a-z0-9_-]{1,8}` (`docs/FORMAT.md` §9) |
| `node.cell` (cible) | aucun | `[a-z0-9_-]{1,64}` (D-015), nom entier de 40 o au plus |
| `node.identity` | aucun : obligatoire | fichier lisible par le seul utilisateur du service |
| `node.max_clock_drift_ms` | 600000 (`obs` seulement, D-137) | 0 à 3 600 000 |
| `node.max_clock_pull_ms` | 5000 (D-137) | 0 à 3 600 000 |
| `store.backend` | `memory` | `memory`, `redb` |
| `transport.frame_bytes` | 200 | 200 à 65 535 |
| `transport.resend_min_ms` | 500 | 100 à 120 000 |
| `transport.resend_max_backoff` | 4 | 1 à 1 000 |
| `transport.rate_bps` | aucun : obligatoire | > 0 |
| `scheduler.routine_reserve_percent` | 5 | 0 à 50 |
| `custody.retransmit_after_ms` | 5000 | > 0 |
| `custody.max_backoff_ms` | 300 000 | ≥ `retransmit_after_ms` |
| `sync.interval_ms` | 60 000 | > 0 |

Les valeurs par défaut et les bornes sont provisoires ; elles seront ajustées par les
mesures des tranches 5 et 6.

### Régler le renvoi d'une requête de réconciliation

Une requête restée sans réponse est renvoyée, quatre fois au plus. Le premier délai vaut 4 fois
l'aller-retour mesuré du lien, sans descendre sous `resend_min_ms` ni dépasser 120 s ; il double à
chaque renvoi, sans dépasser `resend_max_backoff` fois ce premier délai ni 120 s. Après une requête
renvoyée, répondue ou abandonnée, l'attente allongée sert encore à la suivante, jusqu'à une mesure
prise sur un échange sans renvoi. Tant que rien n'est mesuré, le premier délai est de 2 s et le
plafond de 120 s. Avec `NodeBuilder`, seules ces deux clés TOML les règlent ; qui construit le
moteur lui-même pose `EngineConfig::sync_resend_min` et `sync_resend_max_backoff` (un minimum nul y
compte pour 1 ms, au-delà de 120 s pour 120 s). Ces règles sont la décision D-266.

| Votre lien | Ce qui compte | Quand changer |
|---|---|---|
| IP (aller-retour de quelques dizaines de ms) | le minimum : 4 fois l'aller-retour reste sous lui | **baisser** vers 200 ms pour rattraper plus vite sous pertes ; **monter** vers 1 ou 2 s si les octets coûtent |
| Radio lente (9,6 kbit/s, LoRa) | le facteur : 4 fois l'aller-retour dépasse souvent le minimum | le minimum change peu les temps ; un facteur de 2 ou 3 rattrape un peu plus vite, avec plus d'octets ou de trames refusées sur certains scénarios |

Coût mesuré d'un minimum court : sur lien IP à 10 % de pertes, pour 10 entités `state`, 879 ko à
2 s, 1 017 ko à 1 s, 1 078 ko à 500 ms et 1 412 ko à 200 ms, pour 286, 157, 97 et 88 s. Un renvoi
parti trop tôt coûte aussi sur un lien dont l'aller-retour saute (file qui se remplit). Chiffres et
montage : `docs/RESULTATS.md`, « Attente de renvoi d'une requête de réconciliation (#629) ».

### Profil de classe 0 (`EngineConfig::class_0()`)

Réglages du moteur, pas des clés TOML hors les deux du renvoi ci-dessus : un intégrateur de
microcontrôleur construit `EngineConfig::class_0()` (D-131, D-142). Les valeurs sont provisoires ;
la mesure de classe 0 sur l'hôte (`docs/RESULTATS.md`, section « Tranche 4 : profil de classe 0 sur
l'hôte et compilation croisée no_std », #241, D-160) ne change aucune valeur : le cache de 8 entités
garde le moteur à 20 Ko hors journal, mais rend le recalcul de révocation 12 fois plus long, d'où le
recalcul étalé (`max_recalc_per_tick`, #275, D-162, ci-dessous). La mesure sur cible MCU réelle les
confirmera ou les corrigera.

**Prérequis d'allocation (D-158)** : le cœur compile en `#![no_std]` mais **exige un allocateur
global (`alloc` / *heap*)**. Le *bare metal* sans *heap* (Cortex-M0, RTOS statique sans `malloc`)
est **hors périmètre v1** (un profil minimal `obs`-only sans `alloc` reste envisageable en v2).

**Taille du binaire sur un hôte embarqué (#435, L-28)** : deux réglages de construction, à poser
chez l'intégrateur (la brique ne peut pas les imposer à votre binaire).

```toml
# .cargo/config.toml de votre firmware, lu seulement si Cargo est lancé depuis ce dossier
[target.thumbv7em-none-eabihf]
rustflags = [
    "--cfg", 'sha2_backend_soft="compact"',  # compression SHA-2 en boucle au lieu de déroulée
    "-C", "link-arg=--icf=all",              # rust-lld : une seule copie des fonctions identiques
]
```

- Une variable `RUSTFLAGS` remplace ces `rustflags` : ajoutez-y alors les deux réglages.
- Ne les posez pas pour un hôte PC : il perdrait la version rapide de `sha2`.
- Coût : `sha2` compact exécute plus d'instructions à chaque hachage. `--icf=all` donne la même
  adresse à des fonctions identiques : n'y recourez pas si votre code (ou un SDK lié avec lui)
  compare des pointeurs de fonction ou accroche un symbole qui pourrait être fusionné.
- Gain et coût mesurés sur émulateur, pas sur carte : `docs/RESULTATS.md`, « Réglages de taille du
  firmware de classe 0 ».
- Le firmware de mesure (`tools/mesure-mcu/firmware`) pose les deux et refuse une construction sans
  `sha2` compact.

| Réglage | Défaut hors classe 0 | Classe 0 |
|---|---|---|
| `admission.verif_budget` (rafale, par seconde) | 256, 10 000 | 3, 33 |
| `admission.max_resolution_tries` | 16 (`MAX_RESOLUTION_TRIES`) | 4 |
| `unverified_wait_capacity` | 16 | 16 |
| `parents_wait_capacity` | 64 | 16 |
| `parents_answer_capacity` | 64 | 8 |
| `state_cache_capacity` | aucune borne | 8 entités |
| `max_recalc_per_tick` | aucune limite | 8 entités |
| `name_dictionary_capacity` | 1 024 | 64 |
| `parents_retry_limit` | 8 | 3 |
| `parents_failover_after` | 3 | 3 |
| `leaf` | `false` | `true` |
| places de l'antichambre (fixées par `leaf`) | 96 | 12 |
| `max_heads_per_author` | 16 | 8 |
| `sync_period` | 30 s | 120 s |
| `sync_period_max` | 1 h | 1 h |
| `sync_resend_min` | 500 ms | 2 s |
| `sync_resend_max_backoff` | 4 | 4 |
| `sync_messages_per_tick` | 16 | 4 |
| `sync_frames_per_tick` | 64 | 16 |
| `sync_requests_per_tick` | 64 | 16 |
| `sync_refill` | 100 ms | 100 ms |
| `routine_flush_delay` | 100 ms | 100 ms |
| `custody_ack_delay` | 0 | 0 |
| `link_credit_frames` | `Some(4)` | `Some(4)` |

- **Sortie d'écriture locale et contre-pression par crédit (`Event::LinkReady`, D-193)** :
  `Event::LocalWrite` en `Flash` ou `Immediate` déclenche un vidage immédiat des liens prêts dans
  la même sortie `Output`, dans la limite du crédit disponible. En `Routine`, il n'émet pas
  immédiatement mais arme une échéance `routine_flush_delay` (100 ms par défaut) annoncée par
  `Engine::next_deadline` et recalée par `confirm_wall_clock`, afin de préserver les trames
  composites et la coalescence `obs`. Sur chaque lien, `link_credit_frames` (`Some(4)` par défaut,
  surchargeable par `Engine::set_link_credit_frames`) plafonne les octets en vol à `n × budget` ;
  le transport signale la fin de sérialisation ou de transmission par `Event::LinkReady { link,
  bytes: ReleasedBytes, now }`, qui recharge le crédit et libère les trames suivantes depuis
  `LinkScheduler` (où `Flash` passe devant `Routine` et les `obs` continuent de se fusionner en
  place). Un transport sans `LinkReady` règle `link_credit_frames = None`. Sous la façade
  `matrix`, le crédit est coupé et s'active voisin par voisin (§5, « Débit, budget et crédit »).

- `admission.verif_budget` est le seau des vérifications de signature du nœud, en temps monotone
  (`HostTime::monotonic`) : plein à la création, il rend `per_second` vérifications par seconde,
  jusqu'à `burst` en réserve ; `None` retire la borne. Un saut de l'horloge murale ne le remplit ni
  ne le vide. L'hôte doit fournir un temps monotone qui avance : figé, rien ne se remplit et ce qui
  attend n'est jamais traité.
  - **Part par lien** : chaque lien ouvert en a une égale ; les liens non ouverts dont des trames
    attendent en partagent une. Ce qu'une part pleine ne prend pas va aux autres. Un lien seul
    dispose de toute la rafale ; à deux, de la moitié chacun. Avec plus de parts que `burst`,
    chacune peut en contenir une et la réserve peut dépasser `burst`. Ouvrir ou fermer un lien ne
    crée aucune vérification : une part qui entre quand les autres n'ont rien à rendre attend le
    remplissage, même sur un nœud au repos. C'est le cas d'un lien qui vient de s'ouvrir et de la
    première trame d'un lien non ouvert.
  - **Seau vide** : la trame est mise en attente (`Ingestion::Deferred`), derrière celles déjà en
    attente du même lien, et traitée par un `Tick` ultérieur ; une trame composite coupée ne garde
    que ses éléments non traités, et un accusé de garde à plusieurs clés candidates reprend à la
    suivante. La file contient au plus `unverified_wait_capacity` trames (au-delà, les plus
    anciennes du voisin qui en détient le plus sont évincées : la réconciliation ou le voisin doit
    les renvoyer). `next_deadline` annonce le prochain jeton : un hôte qui ne l'écoute pas laisse
    la file attendre. Des trames livrées bien plus vite que `per_second` à `Engine::handle` sont
    donc perdues une fois la file pleine. La façade `matrix` retient alors les trames de ce
    voisin dans une file à lui (§7).
  - **Ce qui ne coûte rien** : une opération canonique d'un auteur inconnu (hors cellule
    réservée), une trame compressée non résolue et une demande de parents. L'ouverture d'une
    forme compressée compte pour une vérification, même si plusieurs candidats en font essayer
    davantage (au plus `max_resolution_tries`). Cet écart est accepté pour le MVP : en classe 0,
    au pire 4 fois le temps de calcul attendu, soit 60 ms pour une forme (calculé : 4 essais de
    15 ms), plus que la moitié du processeur.

| Profil (`AdmissionConfig`) | Rafale | Par seconde | Durée supposée d'une vérification |
|---|---:|---:|---|
| `class_0()` | 3 | 33 | 15 ms : **hypothèse**, à recalibrer sur carte |
| `class_1()` | 32 | 1 000 | 0,5 ms : **hypothèse**, à mesurer |
| `class_2()`, défaut | 256 | 10 000 | environ 47 µs, mesurée sur PC x86_64 (`docs/RESULTATS.md`, tranche 1) |
| `class_3()` | 16 | 500 | 1 ms : **hypothèse**, à mesurer (WASM) |

  Le débit vise au plus la moitié d'un processeur à la durée supposée. Une machine de classe 1, 2
  ou 3 plus lente doit abaisser `per_second`.
- **Auteur inconnu** : sa trame attend dans le tampon des non vérifiées, sans aucune
  vérification de signature ; une signature fausse n'est refusée qu'après l'enrôlement. Elle
  expire ou est évincée comme les autres entrées du tampon.
- **Propagation du registre (`_mx`)** : une opération `_mx` reçue et nouvelle est relayée sur les
  autres liens ouverts, dans la même sortie ; jamais vers son lien d'origine, jamais par un nœud
  feuille. Chaque lien ouvert porte aussi une empreinte de registre `05` par `sync_period`, au
  `Tick` ou en réponse à celle du voisin ; `next_deadline` ne l'annonce pas, donc l'hôte doit
  envoyer un `Tick` au moins une fois par `sync_period`. Une empreinte différente fait renvoyer les
  opérations `_mx` stockées : trois fois à une période d'écart, puis en doublant l'attente jusqu'à
  `sync_period_max` (D-195, D-200 ; `docs/LIMITES.md` L-31). Aucun renvoi ne part tant que le
  précédent attend dans la file du lien : sur un lien lent ou bloqué, acquittez par `LinkReady`.
  L'envoi d'amorçage et le premier renvoi d'un écart partent à pleine vitesse ; à partir du deuxième
  renvoi du même écart, les opérations sont mises en file à 15 par seconde, rafale de 3, et
  `next_deadline` annonce la suite : un voisin de classe 0, qui vérifie 33 signatures par seconde,
  finit par tout recevoir. À la réception, une opération `_mx` déjà appliquée est reconnue à son
  `OpId` sans vérifier de signature, au prix d'un tiers de jeton de vérification du lien ; la copie
  reçue n'est ni gardée ni relayée. Un lot complet (`CompressedBatch`) n'est pas reconnu, et un
  accusé de garde coûte un jeton entier, même pour une opération reconnue (#704). Une `sync_period`
  nulle coupe l'empreinte périodique. Coûts et délais mesurés : `docs/RESULTATS.md` (`#453`). Ni le
  relais ni l'empreinte ne dépendent de `reconcile`. Un lien dont le budget ne porte pas la trame
  est passé sans erreur. Un nœud répond à une empreinte au plus une fois par lien et par période,
  plus une fois quand un envoi du registre vient d'être accordé parce que les registres diffèrent
  (D-267).
- **Renvoi des alertes `Flash`** (D-272) : `Engine::set_link_flash_repeat(link, true)` fait repartir
  sur `link` une opération `Flash` hors `_mx`, écrite par le nœud ou relayée par lui, deux fois au
  plus, 3 s et 8 s après son premier envoi, au temps monotone et sans attendre d'accusé. Coupé par
  défaut dans le moteur ; **la façade `matrix` l'allume vers tout voisin**, quelle que soit la
  nature de son lien, et `flash_repeat(id, false)` le coupe pour un voisin. `LinkDown` vide
  l'attente. Les échéances sont annoncées par `next_deadline`.
  - Un renvoi reste dans le budget du lien et ne part que si aucune donnée `Flash` ou `Immediate`
    n'attend dans le moteur, un seul à la fois. Avec un crédit de lien, il attend ce crédit ;
    sans crédit, l'ordre est celui de votre transport.
  - Il s'arrête si l'alerte est remplacée par une version plus récente du même objet, révoquée,
    interdite, trop grosse pour le lien, ou si la garde la renvoie déjà à ce voisin.
  - **32 alertes au plus** attendent un renvoi par lien. La suivante part une fois et attend la
    réconciliation : `levels().flash_repeats_capped` la compte (`Node::metrics`).
  - Le voisin peut la recevoir deux ou trois fois : l'`OpId` absorbe les doublons, l'hôte n'en
    voit qu'une. Aucun format de trame ne change. Rien ne dit qu'elle est arrivée.
  - Une alerte écrite plus de 8 s avant le retour d'un lien coupé n'en profite pas : elle attend
    la relance (§7) ou la réconciliation. Coûts simulés : `docs/RESULTATS.md` (`#564`).
  - **Lien lent sans crédit** : les renvois d'une rafale sont dus presque ensemble et partent d'un
    bloc (simulé, 9 600 bit/s, 50 alertes : environ 4 s d'antenne, devant les `Routine`). Deux
    parades : déclarez `link_credit` si le transport annonce ses octets libérés (§5), ce qui laisse
    les renvois attendre leur tour, ou coupez-les pour ce voisin avec `flash_repeat(id, false)`.
- **Relais `Flash`** : `Engine::set_link_flash_relay(link, true)` fait partir sur `link`, dès sa
  réception, une opération `Flash` hors `_mx` venue d'un autre lien, admise et nouvelle dans le
  journal. Coupé par défaut, lien par lien ; le réglage survit à `LinkDown`. `Immediate` et
  `Routine` ne sont jamais relayées, et un nœud feuille ne relaie rien.
  - **Façade `matrix`** (§5) : le `Transport` ne dit pas la nature d'un lien, c'est à vous de la
    déclarer. `neighbor_over(id, LinkKind::Ip)` allume le relais vers ce voisin,
    `neighbor_over(id, LinkKind::Radio)` et `neighbor(id)` le laissent éteint. La nature `Ip`
    allume aussi la relance sur réception (§7), que `flash_relay` ne touche pas.
    `flash_relay(id, true)` ou `flash_relay(id, false)` impose le réglage. C'est le réglage du
    lien de sortie : sur une chaîne A, B, C, c'est B qui règle son lien vers C. Le réglage est
    fixé à l'assemblage ; il n'a pas de clé TOML.
  - **Stockage en panne** : le relais, comme celui de `_mx`, part de l'opération reçue, sans la
    relire dans le journal. Si l'insertion échoue, `handle` rend une erreur, sans relais ni
    `Publish`, et une nouvelle réception traite l'opération comme neuve. Après l'insertion,
    d'autres lectures du journal peuvent encore échouer : `handle` rend alors une erreur et la
    sortie est perdue, `Publish` compris ; l'opération reste dans le journal et une nouvelle
    réception la dit déjà présente ; sa valeur est rendue au redémarrage. Le sort du relais
    dépend du moment. Panne avant sa mise en file (fusion, détection d'équivoque, recalcul
    qu'entraîne une opération `_mx`) : rien n'est relayé. Panne après (reprise des opérations en
    attente, ouverture d'une réconciliation) : le relais reste en file et part au prochain vidage
    du lien, par exemple au `Tick` suivant. Avec la façade `matrix`, qui s'arrête sur cette panne
    (§7), il ne part jamais.
  - **Activez-le** quand des nœuds sans lien direct se joignent par celui-ci (chaîne, grappes
    reliées par un nœud) : sans lui, chaque saut après le premier attend la réconciliation, donc
    jusqu'à une `sync_period`.
  - **Évitez-le** quand le voisin reçoit déjà l'opération autrement : transport qui route ou
    diffuse lui-même (Meshtastic, MeshCore, Zenoh en mode routé), liens tous directs entre les
    nœuds, plusieurs liens vers le même voisin. Sur un maillage cyclique, l'`OpId` arrête les
    boucles, mais des copies en double sont émises et coûtent du débit. Avec la façade, déclarez
    Meshtastic ou MeshCore `Radio` ; pour un lien IP dans un de ces cas, ajoutez
    `flash_relay(id, false)`. Coût mesuré : `docs/RESULTATS.md` (`#454`, `#565`).
  - **Ce qu'il ne garantit pas** : une copie relayée n'attend aucun accusé. Le renvoi des alertes
    (ci-dessus), s'il est actif sur ce lien, la fait repartir deux fois au plus ; au-delà, et pour
    une opération que le budget du lien ne porte pas, passée sans erreur, seule la
    réconciliation rattrape. Une opération `state` dont le voisin n'a pas les parents y attend qu'il
    les obtienne. La file d'un lien n'est pas refiltrée : ce qui y attend (amorçage, crédit épuisé)
    avant une révocation part ensuite, et le voisin le refuse ou le retire quand il applique la
    révocation.
  - Coûts et délais mesurés : `docs/RESULTATS.md` (`#454`).
- **Retour d'un lien (`Event::LinkRestored`)** : à donner au moteur quand le voisin d'un lien ouvert
  est de nouveau joignable. Ne rejouez pas `LinkUp` pour cela : il jette ce qui attend sur le lien.
  `LinkRestored` renvoie l'empreinte du registre, rend ses relances à un amorçage en attente, sinon
  ouvre une réconciliation sans attendre `sync_period`, et vide la file du lien dans la limite du
  crédit. Au plus une fois par seconde monotone et par lien ; une demande arrivée trop tôt est faite
  par le premier `Tick` passé la seconde, à l'échéance de `next_deadline`. La session neuve
  garde l'attente de renvoi acquise et ses quatre renvois au plus (D-266). Avec la façade,
  `link_restored` (§7).
  `Engine::set_link_auto_restore` l'ajoute à la réception sur un lien donné (lien IP ; coupée par
  défaut) : après un silence du voisin adapté à son rythme, et en renvoyant la requête restée sans
  réponse au lieu d'en ouvrir une autre, sauf si une alerte `Flash` a été écrite ou
  reçue depuis. La façade le règle par la nature du lien (§7).
- **Réconciliation (`mx-sync`)** : à l'ouverture d'un lien, une fois l'amorçage `_mx` terminé et
  le voisin connu, le moteur ouvre une réconciliation `Flash` puis `Immediate`/`Routine` et émet
  ses messages (`06`) par l'ordonnanceur du lien. Il en ouvre une nouvelle toutes les
  `sync_period` sur chaque lien, au `Tick` ou à la trame qui suit l'échéance ; `next_deadline`
  ne l'annonce pas, donc l'hôte doit envoyer un `Tick` au moins une fois par `sync_period`.
  **Ne la règle pas plus courte que le temps de vidage de la file du lien** (taille de la file en
  octets × 8 / débit) : à 1 kbit/s et 1 024 o, soit 8 s, le rattrapage échoue avec 1 ou 2 s
  (`docs/LIMITES.md` L-25). Règle prudente, tirée d'essais jetables de `mx-sim`
  à 3 graines, non publiés.
  Le travail qu'un voisin demande est borné par unité de temps, lien par lien, par trois seaux
  qui se remplissent chacun en entier en `sync_refill` au plus (100 ms par défaut, temps monotone).
  Chaque seau reçoit un nombre entier de jetons par seconde, arrondi au-dessus, donc au moins un :
  il se remplit plus vite que réglé quand l'arrondi joue, ce qui n'arrive pas à 100 ms. **Évitez
  une valeur au-delà d'une seconde avec une petite rafale** : avec une rafale de 4 et 60 s, 63
  messages sont traités en une minute au lieu de 8 (essai de relecture, non publié).
  `sync_messages_per_tick` est la rafale des travaux, messages de réconciliation et demandes de
  parents : sans jeton, un travail attend dans une file du même nombre de places par lien, et
  `next_deadline` annonce l'instant où il pourra être fait (file pleine, il est écarté). Des
  demandes de parents en attente sont regroupées, jusqu'à 8 références par demande.
  Une requête de
  session restée sans réponse alors que le pair a déjà répondu est renvoyée à l'échéance que
  `next_deadline` annonce, quatre fois au plus (délai et réglages : « Régler le renvoi » ci-dessus,
  D-190, D-266).
  `sync_frames_per_tick` (trames du budget du lien, en octets de corps d'opération) est la rafale du
  seau d'octets. Un message part en entier et le seau peut finir endetté : le message de
  réconciliation suivant du lien n'est traité que quand la dette est payée et qu'une trame tient de
  nouveau. Une demande de parents arrivée après lui passe après lui, sauf si elle rejoint une
  demande plus ancienne ; elle n'attend pas la dette elle-même. `sync_requests_per_tick` est la
  rafale des identifiants demandés ; le reste attend la réconciliation suivante, dont la période
  revient à `sync_period` (D-191, D-192, D-202, D-241). Un message qui
  rend à envoyer au moins une fenêtre d'opérations (`mx_sync::send_window`) fait mettre sa requête
  suivante derrière elles. `RangeReconciler` borne ses sessions par pair, et numérote chaque
  étape : la réponse d'une étape franchie est ignorée (D-192).
  Une opération qui dépasse le budget du lien n'est
  pas envoyée sur ce lien, ni ses descendants. Une réconciliation terminée qui ne transfère rien
  d'utile alors que les ensembles diffèrent double la période du lien, jusqu'à `sync_period_max` ;
  elle revient à `sync_period` à l'ouverture du lien ou à l'insertion d'une opération nouvelle
  (D-189) ; une session datée après l'heure courante (heure corrigée vers le passé) est échue.
  `reconcile = false` coupe tout cela.
  `Engine::with_reconciler` remplace `RangeReconciler` (par exemple par `NaiveIds`, une ligne de
  base des mesures).
- **Mode feuille (`leaf`)** : un nœud feuille n'émet ni accusé de garde ni réponse de relais
  (réponse à une demande de parents ou de noms, relais à la réception) pour les opérations des
  autres. Il continue d'émettre ses propres écritures locales et son empreinte de registre, et de
  recevoir et fusionner les opérations des autres. Le registre fait exception : à l'amorçage ou sur
  écart d'empreinte, il envoie les opérations `_mx` stockées, celles des autres comprises, comme un
  nœud complet (D-270). Le mode
  est actif par défaut en classe 0 (`EngineConfig::class_0().leaf == true`), désactivable en
  classe 0 et activable dans toute classe par `EngineConfig::leaf` (D-131, D-165). Un gardien
  déclaré en mode feuille (`Guardian::leaf`) ne compte pas dans la vérification de `k` à
  l'assemblage et ne reçoit pas de réémission de garde. `leaf` fixe aussi les places de
  l'antichambre, où les écritures retirées attendent leur rangement : 12 en mode feuille, 96 sinon,
  quelle que soit la classe. En mode feuille, un seul voisin qui doit de longues chaînes retirées
  sur plusieurs entités à la fois peut suffire : des écritures honnêtes peuvent ne jamais entrer au
  journal (`docs/LIMITES.md` L-44).
- `max_resolution_tries` ne peut qu'abaisser le plafond du protocole (0 et plus de 16 sont
  refusés à la construction) ; une trame compressée qui demande plus de combinaisons est
  refusée avec `TooManyCandidates`.
- Le tampon des trames non vérifiées et la file des trames en attente de vérification partagent
  `unverified_wait_capacity`. Pleins, ils évincent la plus ancienne trame du voisin qui en
  détient le plus (la trame entrante comptée pour son voisin) : un voisin qui inonde
  n'évince que ses propres trames.

- `max_recalc_per_tick` borne les entités que `Event::Tick` recalcule après une révocation à
  horizon. Sans limite, le recalcul a lieu en entier dans l'événement qui abaisse l'horizon.
  Avec un budget, le moteur garde un curseur par auteur révoqué et lit ses entités par pages
  via `Store::entities_by_author_page` (`Engine::awaiting_recalc` donne le nombre d'entités en
  attente de recalcul) ; chaque `Tick` en recalcule au plus `max_recalc_per_tick`, puis publie
  les `Action::Publish` ou `Action::Retract` correspondantes. Une entité en attente que touche
  une écriture locale ou une opération reçue est recalculée d'abord, hors budget. Le pic de tas
  du recalcul (`M_recalc`) est borné par le budget et une page, indépendant du nombre d'entités
  de l'auteur, avec un `Store` qui implémente nativement le parcours paginé (`mx-store-mem`,
  D-168, #298) ; le repli par défaut du port, replié sur `entities_by_author`, matérialise la
  liste complète des entités de l'auteur. Gardez le budget égal à `state_cache_capacity` : un
  test lie les deux valeurs de la classe 0.
- **Fenêtre de valeur périmée (L-19)** : pendant l'attente, l'hôte garde la valeur déjà publiée
  d'une entité de l'auteur révoqué, qui peut contenir une écriture révoquée, au plus `ceil(N /
  budget)` `Tick` (N : entités de l'auteur ; 8, 32 et 125 `Tick` pour 64, 256 et 1 000 entités avec
  le budget de 8). Aucune écriture révoquée n'est relayée pendant ce temps ; un nœud qui n'est pas
  une feuille peut encore en redonner une à un voisin de même registre qui la demande comme parent
  d'une écriture valide (D-234). Un hôte qui ne peut pas tolérer cette fenêtre fixe un budget plus
  grand, au prix d'un `Tick` plus long (0,8 ms sur l'hôte pour 8 entités de 20 opérations).

Relances de parents (D-141) : réglées dans `EngineConfig` (`parents_retry_limit`, dont les
valeurs sont ci-dessus, et `parents_retry_delay`, 1 000 ms avant la première relance dans les
deux profils), pas dans le TOML. L'attente double à chaque relance, plus un aléa d'au plus la
moitié du délai ; la graine de l'aléa dérive de la clé du nœud, `parents_retry_seed` ne fait que
la décaler. Après `parents_failover_after` échecs sur un même voisin (3 par défaut, réglable
par classe), la demande de parents bascule vers un autre lien direct ouvert, sans multi-sauts,
et revient au premier quand tous les autres ont échoué ; sans autre voisin ouvert, elle reste
sur le premier. Les demandes de parents et leurs réponses passent par l'ordonnanceur du lien.
La file des réponses est bornée par lien (`parents_answer_capacity`) : quand elle est pleine,
l'excédent est écarté et compté par `Engine::answers_dropped`. Pour un même lien, les réponses
émises sont plafonnées à un budget de trame par `Tick` (un `LinkReady` qui rend du crédit rouvre
cette part) ; les réponses en excès attendent le `Tick` suivant, que `next_deadline` annonce comme
immédiat, et les autres liens restent servis (L-13). Sur un lien sans crédit, les réponses
`Routine` restent dans cette file bornée. Les urgentes passent aussitôt à l'ordonnanceur du lien,
toutes, sans attendre la part d'un `Tick`, et partent quand le crédit revient ; `next_deadline`
n'annonce rien pour ces réponses. La file d'envoi d'un
lien n'a pas de capacité : une opération, une réponse ou une demande de mêmes octets n'y entre
qu'une fois, mais des demandes ou des réponses de réconciliation différentes les unes des autres
s'y accumulent tant que le crédit ne revient pas (L-27).

`transport.frame_bytes` est le budget de trame de mx, sans l'en-tête du transport (D-046).
Un transport écrit par l'intégrateur doit pouvoir émettre une trame de `frame_bytes` plus
son propre en-tête sans la fragmenter ; l'adaptateur Zenoh le vérifie au démarrage et
refuse de démarrer sinon.

### Protocole d'un lien Zenoh : UDP, TCP ou QUIC

L'adaptateur `mx-transport-zenoh` prend UDP sans réglage ; TCP et QUIC sont possibles (voir son
`README.md`). En QUIC, l'hôte fournit les certificats (D-232). TCP et QUIC sont **déconseillés sur
un lien dégradé** : sous mx, ils réémettent et livrent dans l'ordre, si bien qu'une perte retient
les trames suivantes, `Flash` comprises. Ils coûtent aussi plus cher par trame qu'UDP, accusés en
sus (`docs/RESULTATS.md`, `#477`). QUIC exige un chemin qui porte des datagrammes de 1 200 o et ne
joint pas une adresse IPv6 avec zone.

### Rafale d'objets nouveaux (façade `matrix`)

Quand le nom complet d'une entité et le contenu ne tiennent pas dans la trame, celle-ci part avec
l'identifiant court du nom. Un voisin qui ne connaît pas ce nom garde la trame et demande le nom.
La façade `matrix` garde **64** trames dans ce cas, tous voisins confondus (une par voisin au-delà
de 64 voisins). Le moteur seul en garde 16 par défaut (`unverified_wait_capacity`), comme la
classe 0. Ce n'est pas une clé TOML. La mémoire prise par cette file pleine est mesurée dans
`docs/RESULTATS.md` (`#519`).

Cette limite porte sur les seuls noms inconnus. La borne de vérifications, elle, fait attendre
les trames dans une file par voisin (§7).

**Limite.** Plus de 64 objets nouveaux d'un coup sur un lien à 200 o peuvent dépasser la file. La
plus ancienne trame du voisin qui en détient le plus est alors écartée, **sans signalement**. Son
objet n'arrive qu'à la réconciliation périodique suivante (toutes les 30 s), et une très grosse
rafale peut finir après elle. Mesuré entre deux nœuds en mémoire, sans perte : 65 objets sont tous
reçus après 26 s, 1 000 après 44 s (essai non versionné). Un `transport.frame_bytes` plus grand,
si le transport le permet, évite le cas tant que le nom complet et le contenu tiennent dans la
trame.

### Plafond de têtes par auteur (`max_heads_per_author`, L-21)

`EngineConfig::max_heads_per_author` borne le nombre de têtes concurrentes non fusionnées
qu'un même auteur peut maintenir sur une entité `state` hors cellule `_mx` : par défaut **16**
hors classe 0 et **8** dans `EngineConfig::class_0()`. La valeur se construit avec
`MaxHeadsPerAuthor::try_new(n)` ou `TryFrom<usize>` ; `0` est refusé à la construction par
`MaxHeadsError::Zero`.

À l'ingestion d'une opération `state` entrante, le moteur calcule les têtes que l'insertion
produirait, `(heads(entity) \ op.parents) ∪ {op.id}`, et compte celles dont l'auteur est
`op.author`. Au-delà du plafond, l'opération est refusée localement avec
`Refusal::TooManyHeads` : elle n'entre pas dans le `Store`, n'est ni fusionnée ni relayée. Le
plafond est propre à chaque auteur : atteindre le sien ne bloque pas les écritures d'un autre
auteur sur la même entité, et une opération de cet auteur qui cite et fusionne ses propres
têtes reste admise tant que le nombre de têtes de l'auteur ne dépasse pas le plafond.

Si l'opération refusée forme avec une opération déjà reçue une preuve d'équivoque
(`EquivocationProof`) et qu'aucune `Action::Equivocation` n'a encore été émise pour ce couple
`(auteur, entité)`, le moteur émet quand même `Action::Equivocation` avant de rendre
`Refusal::TooManyHeads`, sauf si l'une des deux opérations est bloquée (D-252, §11). Cette limite
est un compromis anti-DoS assumé contre la convergence des branches excédentaires d'un auteur
fautif : voir **L-21** dans `docs/LIMITES.md`.

### Garde k, actions `Secured` / `Unsecured` et k inatteignable (D-054, D-159, D-164)

Un nœud déclare ses gardiens et son facteur de garde `k` dans sa politique `StaticPolicy`
(`mx-custody`) : `k = 2` par défaut pour une opération `state` ou `_mx` (gardiens distincts de
l'auteur), `0` pour une `obs`. Un petit réseau peut régler `k` explicitement à 1 ou 0
(`GuardFactor::new(1)` ou `GuardFactor::NONE`), en connaissance de L-3. L'assemblage de la
politique échoue avec l'erreur nommée `CustodyError::TooFewGuardians` si le nœud déclare
moins de `k` gardiens autres que lui-même : le nœud local ne compte jamais parmi ses gardiens
déclarés (l'accusé de l'auteur ne compte pas pour `k`, D-159). Un nœud dont le `k` est
inatteignable ne s'assemble donc pas. Un gardien déclaré en mode feuille (`Guardian::leaf`) ne
compte pas dans cette vérification et n'est retenu ni pour les accusés ni pour les réémissions
(D-165). Le moteur reçoit la politique explicitement à sa construction
(`Engine::new(..., custody)`) ; `StaticPolicy::unsecured()` écrit `k = 0`.

Un gardien déclaré qui reçoit une `state` ou une opération `_mx` émet un accusé de garde signé
et horodaté (`docs/FORMAT.md` §11). Les préfixes d'un lien s'accumulent jusqu'à
`custody_ack_delay` après le premier, échéance que `Engine::next_deadline` annonce ; par défaut
l'attente est nulle et le lot part au `Tick` suivant. Une attente non nulle regroupe davantage et
retarde « sécurisé » (`docs/RESULTATS.md`, #490). Un lot plein (5 préfixes) ou un accusé `Flash`
part sans attendre, donc aussi celui d'une opération `_mx`. Un lot en attente est perdu si son
lien se ferme ou se rouvre : l'auteur réémet et le gardien accuse de nouveau. Quand `k` gardiens
distincts de l'auteur ont accusé une
opération, le moteur rend `Action::Secured(OpId)` une seule fois ; `Engine::is_secured(op)`
répond à la même question tant que le moteur tourne. L'état de garde vit en mémoire seulement :
`is_secured` n'est pas conservé après un redémarrage de l'hôte.

En cours de vie, si un gardien est révoqué, ses accusés postérieurs à son horizon de révocation
ne comptent plus (les accusés antérieurs ou égaux à l'horizon restent valides, sauf coupure
totale à l'horizon 0). Toute opération qui repasse sous `k` redevient non sécurisée : le moteur
rend `Action::Unsecured(OpId)` et l'auteur réémet vers les gardiens restants. S'il reste moins
de `k` gardiens valides, `Engine::is_k_unreachable()` passe à `true` et le nœud continue sans
s'arrêter. Les relances cessent alors opération par opération, pas toutes ensemble : une opération
reste relancée tant que ses accusés comptés, plus les gardiens valides qui ne l'ont pas accusée,
atteignent `k`. Sinon elle n'a plus d'échéance, et la reprend dès que la règle redevient vraie
(enrôlement renouvelé, accusé tardif).
Attention à **L-20** (`docs/LIMITES.md`) : en tranche 5, la mort d'un gardien non
révoqué n'est pas détectée avant `mx-link` (tranche 11) ; ses accusés comptent encore tant que
l'opérateur n'a pas révoqué la clé du gardien perdu.

## 5. Assembler un nœud : `NodeBuilder`

```rust
use matrix::{LinkKind, NodeBuilder, NodeConfig};

let config = NodeConfig::from_file("mx.toml")?;
let mut node = NodeBuilder::new(config)
    .adapter(HostAdapter::new(writes_rx, updates_tx)) // §6
    .transport(my_link)                               // votre `Transport`
    .registry(registry)                               // voir « Construire le registre »
    .neighbor_over(peer_id, LinkKind::Ip)             // un appel par voisin
    .build()?;
```

| Méthode | Obligatoire | Rôle |
|---|---|---|
| `new(config)` | oui | point de départ |
| `adapter(impl Adapter)` | oui | lien avec votre système (§6) |
| `transport(impl Transport)` | oui | lien radio, série, etc. |
| `registry(Registry)` | oui | `mx_registry::Registry` : ancre de confiance et opérations déjà provisionnées |
| `neighbor(NodeId)` | non | voisin joint par le transport ; une trame d'un autre émetteur est écartée ; relais `Flash` éteint (§4) |
| `neighbor_over(NodeId, LinkKind)` | non | même déclaration, avec la nature du lien : `Ip` allume le relais `Flash`, `Radio` non ; `Ip` allume aussi la relance sur réception (§7) |
| `flash_relay(NodeId, bool)` | non | impose le relais `Flash` vers un voisin déclaré, avant ou après sa déclaration ; le dernier appel l'emporte |
| `flash_repeat(NodeId, bool)` | non | coupe ou rétablit le renvoi des alertes `Flash` vers un voisin déclaré (actif par défaut, §4) ; le dernier appel l'emporte |
| `frame_budget(NodeId, FrameBudget)` | non | budget de trame de ce voisin, à la place de `transport.frame_bytes` (§5, « Débit, budget et crédit ») |
| `link_credit(NodeId, NonZeroUsize)` | non | borne les octets en vol vers ce voisin ; **seulement sur un lien qui les annonce** (même section) |
| `store(impl Store)` | non | journal (défaut : en mémoire) ; ses `_mx` sont rejouées dans le registre, sauf exceptions (§7) |
| `build()` | oui | vérifie et rend un `Node`, sans rien émettre |

Le contrôle d'accès est celui du registre, *fail-closed* (§9) : sans octroi, aucune écriture. Le
nœud ne demande aucune garde des écritures.
`build()` échoue, sans rien démarrer, si : l'adaptateur, le transport, le registre ou
`node.identity` manque ; le fichier d'identité est illisible ou ne fait pas 32 octets ; un voisin
est déclaré deux fois ; `flash_relay`, `flash_repeat`, `frame_budget` ou `link_credit` vise un
voisin jamais déclaré ; un `frame_budget` sort de 200..=65 535 ; le journal ne se lit pas (un
journal sur disque abîmé est refusé avant, par `RedbStore::open`, §10) ; une opération `_mx` signée
par une clé de l'ancre
est refusée par le registre (par exemple : autre théâtre), sauf l'ancien enrôlement et les anciens
droits d'une clé devenue clé d'administration (§7).

### Construire le registre

Le registre part d'un **théâtre** (1 à 8 octets) et d'une **ancre de confiance** : les clés
publiques d'administration. Un registre vide n'accepte aucune écriture. Pour chaque nœud qui
écrit, il faut deux opérations signées par une clé de l'ancre :

- un **enrôlement** : `mx_registry::enrolment(theatre, &cle)` ;
- un **octroi** : `mx_registry::acl_grant(theatre, &cle, &prefixe)`. Le préfixe est relatif au
  théâtre : `""` couvre tout, `"c42/obs"` les observations de la cellule `c42`.

Chacune rend un nom et un contenu. Vous en faites une `Operation` de priorité `Flash`, sans parent,
signée avec `seal`, puis `registry.admit` après `open` (fonction `signed` de l'exemple). **Tous les
nœuds doivent recevoir les opérations de tous les auteurs** : un nœud refuse l'écriture d'une clé
que son registre ne connaît pas. La clé d'administration n'a rien à faire sur les nœuds : signez
ailleurs, et transportez les octets de `seal(...)?.encode()`, que le nœud relit par
`open(Envelope::decode(&octets)?)?`. Une opération donnée au seul `registry` n'est **pas**
transmise aux voisins : seul ce qui est au journal l'est (§11). `mx-node` range pour cette raison au
journal, au démarrage, les opérations de son fichier des droits (`Store::insert`, puis `commit` ;
D-277).

### Transport et `NodeId`

```text
fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError>;
fn poll_recv(&mut self) -> Option<(NodeId, Frame)>;
fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)>;  // `None` par défaut
```

- Le `NodeId` d'un nœud est sa clé publique : `NodeId(cle_publique.0)`. Vous la connaissez à la
  provision ; c'est celle que vous enrôlez.
- `poll_recv` rend le `NodeId` du **voisin qui a émis** la trame et ses octets tels quels, ou
  `None` s'il n'y a rien. Il ne bloque pas. C'est à votre transport de savoir qui émet (adresse,
  port, canal). Ce `NodeId` n'est pas une preuve d'identité (§9).
- Une trame d'un `NodeId` non déclaré par `neighbor` est écartée (`Notice::UnknownPeer`).
- `send` reçoit `Destination::Peer(id)` ; la façade n'émet pas vers d'autres que les voisins
  déclarés.

### Débit, budget et crédit par voisin

Sur un lien lent, une file qui se remplit dans votre transport fait attendre les alertes derrière le
reste, ou les perd. Le crédit borne les octets émis et pas encore écoulés : ce qui attend reste dans
le moteur, où `Flash` passe devant et les `obs` se fusionnent. **Il est coupé par défaut.**

```rust,ignore
let udp = UdpTransport::bind(ici, la_bas, voisin)?
    .with_rate(BitsPerSecond(NonZeroU64::new(64_000).ok_or("débit")?));
let node = NodeBuilder::new(config)
    // …
    .transport(udp)
    .neighbor_over(voisin, LinkKind::Radio)
    .frame_budget(voisin, FrameBudget(200))           // la taille que ce lien porte
    .link_credit(voisin, NonZeroUsize::new(4).ok_or("crédit")?) // 4 trames en vol
    .build()?;
```

- **Un budget propre à un voisin ne borne pas les écritures.** Celles que le moteur admet se
  mesurent au plus grand budget du nœud, `transport.frame_bytes` compris même si aucun voisin ne
  l'utilise. Avec 200 o vers ce voisin et davantage ailleurs, une écriture de plus de 200 o une fois
  mise en trame ne part jamais sur ce lien, alertes comprises : sans avis si un autre voisin peut la
  porter, avec `Notice::Action(NoLinkFits)` si aucun ne le peut.
- **Le débit** se déclare au transport (`with_rate` en UDP, `LinkConfig::rate` en Zenoh) ; un
  transport à vous l'implémente par `poll_released`, qui rend un voisin et les octets de trames mx
  émis pour lui depuis l'appel précédent, surcoûts déduits, jusqu'à `None`.
- **N'activez le crédit que sur un voisin dont le lien annonce ses octets.** Sinon le lien se bloque
  sans erreur une fois le crédit dépensé. UDP et Zenoh sans débit déclaré n'annoncent rien.
- Toute trame remise à `send` doit finir par être annoncée, **refusée ou perdue comprise**.
- Un transport qui en enveloppe un autre doit transmettre `poll_released`, sinon la façade ne voit
  rien. `ExternalLink`, `AeadPskLink`, `XChaChaPskLink` et `NoiseLink` le font ; le lien interne
  doit l'implémenter lui aussi, `PacedTransport::released` ne suffit pas. Sous la façade, ne
  rappelez pas `release` vous-même : les deux vident le même compteur.
- **Remplacer un lien par un neuf perd le compte des octets en vol.** `AeadPskLink` et
  `XChaChaPskLink` demandent à l'hôte de les rouvrir quand leurs compteurs sont épuisés. Sous la
  façade, qui possède le transport, seul un type à vous qui l'enveloppe peut le faire, et le lien
  neuf n'annonce rien de ce qui avait été remis à l'ancien. Ce crédit ne revient pas seul, et les
  pertes s'ajoutent d'une réouverture à l'autre : quand il reste moins d'un budget de trame, les
  files de ce voisin ne partent plus, alertes comprises, sans erreur. `link_restored` ne rend pas le
  crédit. **Après chaque réouverture, votre type annonce une fois, par `poll_released`,
  `ReleasedBytes(usize::MAX)` pour ce voisin** : le moteur plafonne le crédit à son maximum. Ce qui
  attend encore dans le lien interne peut alors s'ajouter à un crédit plein.
  `NoiseLink` épuisé se rouvre sans lien neuf, par `SessionTransport::close` puis `reopen` : quand
  `poll_released` sert, comme sous la façade, le compte est gardé et il n'y a rien à annoncer.
- `next_deadline` n'annonce pas le retour du crédit : appelez aussi `step` à période courte (10 à
  100 ms). Avec un lien à session, c'est en plus de l'échéance, qui reste à suivre (« Rythme »
  ci-dessous).
- À `shutdown`, ce que le crédit retient n'est pas émis, alertes comprises.

`Node` est générique (`Node<A, T, S = MemStore>`) : adaptateur, transport et journal font partie
de son type, et `.store()` le change.

### Exemple complet : deux nœuds en mémoire

Un projet neuf : `cargo new relais`, puis ces dépendances et ce `src/main.rs`. `getrandom` tire les
clés au hasard.

```toml
[dependencies]
matrix = { git = "https://github.com/Alex59270/mx-mesh" }
getrandom = { version = "0.3", features = ["std"] }
```

```rust
use std::cell::RefCell;
use std::collections::VecDeque;
use std::error::Error;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use matrix::mx_core::{
    EntityName, EntityPrefix, Hlc, Millis, NodeId, Operation, Priority, UnixMillis, Value,
    VerifiedOp,
};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry::{self, Registry};
use matrix::ports::{
    Adapter, Destination, EntityUpdate, Frame, LocalWrite, Signer, Transport, TransportError,
};
use matrix::{HostTime, NodeBuilder, NodeConfig};

/// Le système hôte : deux canaux.
struct HostAdapter {
    writes: Receiver<LocalWrite>,
    updates: Sender<EntityUpdate>,
}

impl Adapter for HostAdapter {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.writes.try_recv().ok()
    }

    fn publish(&mut self, update: EntityUpdate) {
        let _ = self.updates.send(update);
    }
}

type Queue = Rc<RefCell<VecDeque<(NodeId, Frame)>>>;

/// Transport en mémoire : ce que l'un émet, l'autre le reçoit.
struct Wire {
    me: NodeId,
    inbox: Queue,
    outbox: Queue,
}

impl Transport for Wire {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        // Deux nœuds seulement : le destinataire est l'autre bout.
        self.outbox.borrow_mut().push_back((self.me, frame));
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.inbox.borrow_mut().pop_front()
    }
}

/// Tire une clé, l'écrit dans `path` (32 octets bruts) et rend de quoi la désigner.
fn new_identity(path: &Path) -> Result<Ed25519Signer, Box<dyn Error>> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed)?;
    std::fs::write(path, seed)?; // en production : lisible par le seul service
    Ok(Ed25519Signer::from_seed(seed))
}

/// Une opération de registre signée par la clé d'administration.
fn signed(
    (entity, payload): (EntityName, Vec<u8>),
    admin: &Ed25519Signer,
    now: Hlc,
) -> Result<VerifiedOp, Box<dyn Error>> {
    let op = Operation::new(
        entity,
        Vec::new(),
        now,
        admin.public_key(),
        Priority::Flash,
        payload,
    )?;
    Ok(open(seal(&op, admin)?)?)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::temp_dir().join("mx-relais");
    std::fs::create_dir_all(&dir)?;

    // Clés : une d'administration (hors des nœuds), une par nœud.
    let admin = new_identity(&dir.join("admin.key"))?;
    let key_a = new_identity(&dir.join("a.key"))?.public_key();
    let key_b = new_identity(&dir.join("b.key"))?.public_key();

    // Registre : les deux nœuds enrôlés et autorisés à écrire sous tout le théâtre `t1`.
    let now = Hlc::from_raw(unix_ms() << 16); // 48 bits de millisecondes, 16 de compteur
    let everything: EntityPrefix = "".parse()?;
    let mut registry = Registry::new("t1", [admin.public_key()])?;
    for key in [key_a, key_b] {
        for content in [
            mx_registry::enrolment("t1", &key)?,
            mx_registry::acl_grant("t1", &key, &everything)?,
        ] {
            registry.admit(&signed(content, &admin, now)?)?;
        }
    }

    let config = |key: &str| {
        let path = dir.join(key);
        NodeConfig::from_toml(&format!(
            "[node]\nidentity = {path:?}\n[transport]\nframe_bytes = 1200\n"
        ))
    };
    let (id_a, id_b) = (NodeId(key_a.0), NodeId(key_b.0));
    let (to_a, to_b) = (Queue::default(), Queue::default());

    let (write_a, writes) = channel();
    let (updates, _read_a) = channel();
    let mut a = NodeBuilder::new(config("a.key")?)
        .adapter(HostAdapter { writes, updates })
        .transport(Wire { me: id_a, inbox: to_a.clone(), outbox: to_b.clone() })
        .registry(registry.clone())
        .neighbor(id_b)
        .build()?;

    let (_write_b, writes) = channel::<LocalWrite>();
    let (updates, read_b) = channel();
    let mut b = NodeBuilder::new(config("b.key")?)
        .adapter(HostAdapter { writes, updates })
        .transport(Wire { me: id_b, inbox: to_b, outbox: to_a })
        .registry(registry)
        .neighbor(id_a)
        .build()?;

    // Une écriture `state` sur A : `[0, octets]`, « poser la valeur » (§8).
    let value = Value::Array(vec![Value::Unsigned(0), Value::Bytes(b"pret".to_vec())]);
    write_a.send(LocalWrite {
        entity: "/t1/c42/state/status/alpha".parse()?,
        priority: Priority::Immediate,
        payload: value.encode()?,
    })?;

    // La boucle : chacun son tour, jusqu'à ce que B publie.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        let monotonic = u64::try_from(start.elapsed().as_millis())?;
        let clock = HostTime::new(UnixMillis(unix_ms()), Millis(monotonic));
        for notice in a.step(clock)?.into_iter().chain(b.step(clock)?) {
            eprintln!("avis : {notice:?}");
        }
        if let Ok(update) = read_b.try_recv() {
            println!("B lit {} = {:?}", update.entity.as_str(), update.value);
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("B n'a rien reçu".into())
}
```

`cargo run` affiche `B lit /t1/c42/state/status/alpha = [112, 114, 101, 116]` : les octets posés,
sans leur enveloppe de mutation.

### Exemple : deux engins et un poste

```sh
cargo run -p matrix --example engins
```

Sous Linux, depuis le dépôt. Le code est dans `crates/matrix/examples/engins/` et n'emploie que
l'API publique des crates : `matrix`, `mx-store-redb`, `mx-transport-udp` et `mx-crypto-link`.

**Ce qu'il montre.** Deux engins reliés à un poste par des liens UDP chiffrés (XChaCha20-Poly1305,
une clé par lien), chacun avec son journal sur disque, en boucle locale pendant six secondes : une
coupure, une alerte par engin, un engin arrêté net puis relancé, le retour du lien, que l'hôte dit
par `link_restored` (§7). Il affiche ce que le poste a à la fin.

| Donnée | Écriture |
|---|---|
| position courante | une `obs` `Routine` par engin, à 10 Hz |
| alerte | une `obs` `Flash`, chacune sous son propre nom, tiré au hasard : deux alertes de la même milliseconde, ou d'avant et d'après un redémarrage, ne se remplacent pas |
| trace | une `obs` `Routine` par segment de positions, sous un nom numéroté |

Les noms de la trace tournent en anneau de 240 : un nom repris remplace l'ancien segment. Un segment
dure 5 s en usage réel (1 s dans la démonstration), soit 20 min de trace. Le numéro suivant se
relit dans les segments que le nœud republie à son démarrage (§6) : il n'y a pas de compteur à
garder.

**Ce qu'il ne garantit pas.**

- Un engin perdu avant d'avoir revu un voisin : ce qu'il n'a pas transmis est perdu avec lui.
- À l'arrêt brutal, le segment en cours est perdu.
- Arrêt brutal ou coupure de courant : les `obs` `Routine` vont sur le disque en 30 s au plus
  (D-225). Jusqu'à 30 s de trace peuvent donc être perdues, et non le seul segment en cours. Un
  arrêt propre écrit tout. Les alertes `Flash` sont écrites à la fin du pas (D-259).
- Coupure plus longue que l'anneau (20 min) : le début de la trace est remplacé par la suite. Un
  anneau plus long en garde plus et prend plus de place.
- Chaque alerte a un nom neuf : le journal grandit avec elles, sans borne (`docs/LIMITES.md` L-35).
- Aucune vraie radio n'a été essayée.
- Pas d'usage pour l'urgence.

**Sur un lien lent, le rattrapage de la trace retarde la position courante et les alertes.** Cet
exemple n'active pas le crédit de lien (`link_credit`) : la file du lien y reste non bornée. La
façade remet au transport ce que le moteur émet, le rattrapage remplit cette file, et tout ce qui
part après lui attend derrière, les alertes `Flash` comprises. Le critère des 5 s sur la position,
après une coupure de 10 min, ne tient pas sous environ 384 kbit/s. Le crédit est un remède, sur un
lien qui annonce ses octets (§5, « Débit, budget et crédit »).

Mesuré **en temps simulé, sans radio et sans perte** : deux engins, positions à 10 Hz, segments de
5 s, liens chiffrés, 20 ms de latence, débit donné par lien et par sens, observé 150 s après le
retour. « Position » est le pire âge de la position courante au poste, la plus vieille des deux.
« Alerte » est le pire délai jusqu'au poste d'une alerte levée après le retour, à raison d'une par
seconde et par engin pendant 140 s ; il est relevé dans un second passage, où ces alertes partent
aussi.

Coupure de 10 min :

| Débit (kbit/s) | Trace rendue | Position, avec trace | Alerte, avec trace | Position, sans trace (témoin) | Alerte, sans trace |
|---:|---:|---:|---:|---:|---:|
| 64 | 12 000 sur 12 000 | 60,1 s | 60,2 s | 0,1 s | 0,1 s |
| 128 | 12 000 sur 12 000 | 22,1 s | 21,8 s | 0,1 s | 0,1 s |
| 256 | 12 000 sur 12 000 | 7,8 s | 7,7 s | 0,1 s | 0,1 s |
| 384 | 12 000 sur 12 000 | 4,0 s | 3,8 s | 0,1 s | 0,1 s |
| 512 | 12 000 sur 12 000 | 2,9 s | 2,6 s | 0,1 s | 0,1 s |

**Le seuil de 384 kbit/s ne vaut que pour 10 min.** Plus la coupure est longue, plus le retard
grandit. Coupure de 15 min, avec trace :

| Débit (kbit/s) | Trace rendue | Position | Alerte |
|---:|---:|---:|---:|
| 384 | 18 000 sur 18 000 | 7,1 s | 6,9 s |
| 512 | 18 000 sur 18 000 | 4,4 s | 4,1 s |

Les débits auxquels les essais exigent 5 s, 384 et 512 kbit/s après 10 min de coupure, ont été
retenus après la mesure. Si le lien est plus lent, ou la coupure plus longue : n'envoyez pas la
trace, ou acceptez que la position **et les alertes** arrivent avec ce retard. Les tables se
rejouent par `cargo test -p matrix --example engins print_the_delay -- --ignored --nocapture`.

## 6. Implémenter `Adapter`

C'est le seul trait que vous devez écrire. Le trait `Adapter`, ses méthodes, les types
`LocalWrite` et `EntityUpdate` et les règles à respecter sont dans la rustdoc de `mx-ports`
(`cargo doc -p mx-ports --open`) : ils ne sont pas recopiés ici (D-111).

Exemple avec deux canaux, alimentés et lus par votre système :

```rust
use std::sync::mpsc::{Receiver, Sender};
use matrix::ports::{Adapter, EntityUpdate, LocalWrite};

pub struct HostAdapter {
    writes: Receiver<LocalWrite>,     // votre système y envoie ses écritures
    updates: Sender<EntityUpdate>,    // votre système y lit l'état fusionné
}

impl HostAdapter {
    pub fn new(writes: Receiver<LocalWrite>, updates: Sender<EntityUpdate>) -> Self {
        Self { writes, updates }
    }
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

Une révocation à horizon retire aussi ce qui a déjà été reçu : la valeur d'une entité `obs` peut
disparaître (D-138). Le moteur le signale par `Action::Retract(entité)` ; le trait `Adapter` n'a pas
encore de méthode correspondante (port gelé, D-051), l'appelant de `Engine::handle` traite l'action.

Avec `matrix::Node`, l'hôte reçoit l'action dans les avis de `step`, et ne reçoit un `Retract` que
si l'entité est encore sans valeur à la fin du pas : une publication du même nom rend caduc le
`Retract` pas encore rendu, y compris celui qu'un pas en erreur a gardé. `shutdown` et les avis de
`NodeError::Storage` suivent la même règle.

Un hôte qui publie vers TAK avec `mx-adapter-cot` **doit** passer chaque retrait à la sortie de
l'adaptateur, sans quoi l'objet retiré est renvoyé à chaque connexion jusqu'à son `stale` :

```rust
use matrix::{Action, Notice};

let output = adapter.output(); // avant de confier l'adaptateur au nœud
// …
for notice in node.step(clock())? {
    if let Notice::Action(Action::Retract(name)) = &notice {
        output.retract(name);
    }
    handle(notice);
}
```

Les notifications de `NodeError::Storage` et de `node.shutdown` se traitent de même. Ce que le
serveur TAK a déjà reçu y reste affiché jusqu'au `stale` : mx n'envoie pas de suppression.

**Observation retirée par une révocation** (D-235) : le nœud l'enlève de son journal, et range une
`obs` honnête plus ancienne reçue ensuite. Un `Store` fourni par l'hôte doit implémenter
`remove_obs` et `commit`, sans corps par défaut : sans eux, la compilation échoue. `commit` rend
durable tout ce que `insert` et `remove_obs` ont rangé ; un journal en mémoire l'écrit vide, et un
journal qui en enveloppe un autre transmet l'appel. Si le retrait échoue, les
événements suivants rendent l'erreur du journal, sans rien traiter, tant qu'il échoue ; de même au
démarrage tant que le journal ne se lit pas ou que le retrait à achever échoue. Avec `Engine`, un
`LinkDown` ainsi rejeté est à renvoyer. `matrix::Node` reste arrêté même si le support guérit :
assemblez-en un neuf. Après un arrêt entre la révocation et le retrait, le premier événement
l'achève, après avoir parcouru toutes les entités des clés révoquées. Aucun effacement des octets
sur le support n'est promis.

**Après un redémarrage** : aucun objet ne part vers TAK avant le premier `step`, à faire tout de
suite (`next_deadline` le demande). Ce pas republie les valeurs du journal que le registre admet
d'après ce que le nœud sait alors, donc sans celles qu'une révocation, un retrait du droit
d'écriture ou l'expiration d'un enrôlement écarte. Avec `Engine`, rien ne part avant que l'hôte ait
passé à `Adapter::publish` les `Action::Publish` de sa première sortie réussie. Une observation
valide, plus ancienne qu'une autre écartée et reçue après elle, peut manquer après un redémarrage,
jusqu'à la suivante (`docs/LIMITES.md`, « Publication vers TAK : doublons et position plus
ancienne »).

**Contenu à l'UID d'un autre objet** : publié sous un nom que son UID ne donne pas, il est ignoré,
et la dernière valeur valide reste à publier. Limite acceptée pour le MVP (utilisateur,
2026-12-28) : si l'auteur de cette valeur est ensuite révoqué, ou perd son droit d'écriture, tant
que ce contenu couvre le nom, aucun `Retract` ne vient, et l'objet est encore envoyé jusqu'à son
`stale`.

L'hôte doit traiter `Action::Publish` et `Action::Retract` comme idempotentes. Un recalcul
(révocation, retrait ACL) peut republier une valeur inchangée, ou retirer une entité que l'hôte n'a
jamais reçue : au premier recalcul après un redémarrage, ou, avec `state_cache_capacity` fixée,
quand le moteur a oublié l'empreinte d'une entité hors cache (au-delà de `4 × capacity`).

**Au redémarrage, tout est republié** (D-215) : un nœud reconstruit sur son journal rend un
`Action::Publish` par entité `obs` ou `state` qui a une valeur, avec sa date d'origine, sans voisin
et sans émettre de trame. Avec `Engine`, ils sont en tête de la première sortie réussie, après les
`ClockFault` : `next_deadline` ne l'annonce pas, envoyez un premier événement (un `Tick`) au
démarrage. Avec `matrix::Node`, le premier `step` les passe à `Adapter::publish`.

- Une valeur écartée par une révocation ou un retrait ACL, ou écrite après l'expiration de
  l'enrôlement de son auteur, n'est pas republiée, et aucun `Retract` ne la signale.
- Si cette relecture du journal échoue, l'événement rend une erreur sans être traité ni rien
  publier. Tant qu'aucune sortie n'a réussi, l'événement suivant relit tout.
- Tout sort d'un coup : une sortie porte toutes les valeurs, et le démarrage lit tout le journal.
- Ne sont pas rendues : une `obs` qui n'était pas au journal (`AppliedNotStored`), et, sans erreur,
  une entité dont un contenu est illisible.

### Relier un serveur TAK

`mx-adapter-cot` est un `Adapter` prêt à l'emploi. Une démonstration joue la chaîne entière :
serveur TAK 1, nœud A, mx, nœud B, serveur TAK 2, dans les deux sens, avec la provenance, les
refus sur les temps et l'absence d'écho :

```sh
cargo test -p mx-adapter-cot --test demonstration
```

Elle tourne sans réseau externe : faux serveurs TLS sur `127.0.0.1`, certificats créés pendant le
test, nœuds reliés en mémoire. Elle ne prouve rien d'un vrai serveur TAK ni d'un vrai lien radio.

La **réception** est active dès que le client tourne. La **présentation**, que certains serveurs
exigent avant d'envoyer quoi que ce soit, et la **publication** vers le serveur se règlent sur le
client.

Montage d'un nœud relié à TAK. La configuration, le registre et le transport sont ceux du §5 ;
seul l'adaptateur change. Ajoutez au `Cargo.toml` `mx-adapter-cot` et `mx-store-mem`. Réglez
`transport.frame_bytes = 1200` (ci-dessous) et octroyez au nœud au moins le préfixe `c42/obs`
(le `""` de l'exemple le couvre).

Placez la fonction dans `src/tak.rs` et ajoutez `mod tak;` à `main.rs`. Dans `main`, gardez la
construction du nœud B, supprimez celle du nœud A, son canal d'écriture et la boucle, et appelez
`tak::run_tak_node` avec : `config("a.key")?`, `registry.clone()` (avant que B ne prenne
`registry`), le `Wire` de A, `id_b`, le contenu du fichier PEM de l'autorité, puis deux fermetures.
La seconde rend l'heure, calculée comme le `clock` de la boucle. La première dit s'il faut
s'arrêter ; `run_tak_node` ne rend pas la main avant, et B n'avance que si on l'appelle : faites
son `b.step(...)` dans cette première fermeture, puis rendez `false`.

```rust
use std::error::Error;
use std::time::{SystemTime, UNIX_EPOCH};

use matrix::mx_core::{NodeId, UnixMillis};
use matrix::mx_registry::Registry;
use matrix::ports::Transport;
use matrix::{Action, HostTime, LinkKind, NodeBuilder, NodeConfig, Notice};
use mx_adapter_cot::{ConnectionId, CotAdapter, CotClient, CotClientConfig, CotLimits, EntityArea};
use mx_store_mem::MemStore;

fn unix_clock() -> UnixMillis {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    UnixMillis(since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)))
}

/// `authorities_pem` : l'autorité qui a signé le certificat du serveur TAK.
pub fn run_tak_node<T: Transport>(
    config: NodeConfig,
    registry: Registry,
    link: T,
    peer: NodeId,
    authorities_pem: &[u8],
    mut stop_requested: impl FnMut() -> bool,
    mut clock: impl FnMut() -> HostTime,
) -> Result<(), Box<dyn Error>> {
    // Les objets TAK sont nommés `/t1/c42/obs/cot/…` : théâtre et cellule, 5 octets à eux deux.
    let area = EntityArea::new("t1", "c42")?;
    // L'adaptateur relit le journal que le nœud recevra : avec `redb`, ouvrez-le avant.
    let store = MemStore::new();
    let adapter = CotAdapter::new(area, unix_clock, CotLimits::default(), &store)?;
    let (input, output) = (adapter.input(), adapter.output()); // avant de le confier au nœud
    let server = CotClientConfig::new(
        "tak.exemple:8089",
        "tak.exemple",                // nom porté par le certificat du serveur
        authorities_pem,
        None,                         // ou le certificat client, pour mTLS
        ConnectionId::new("tak")?,    // désigne le serveur, le même sur tous ses nœuds
    )?
    .with_presentation("mx-poste-1")?
    .with_publication(output.clone())?; // exige la présentation
    let client = CotClient::start(server, input)?;

    let mut node = NodeBuilder::new(config)
        .adapter(adapter)
        .transport(link)
        .registry(registry)
        .store(store)
        .neighbor_over(peer, LinkKind::Ip)
        .build()?;
    while !stop_requested() {
        for notice in node.step(clock())? {
            if let Notice::Action(Action::Retract(name)) = &notice {
                output.retract(name);
            }
            eprintln!("avis : {notice:?}"); // dont les objets refusés (`WriteRejected`)
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    client.stop(); // avant `shutdown`
    for notice in node.shutdown(clock())? {
        if let Notice::Action(Action::Retract(name)) = &notice {
            output.retract(name);
        }
    }
    Ok(())
}
```

**Taille de trame.** Une écriture est refusée par un avis `Notice::WriteRejected` quand elle ne
tient dans aucun budget du nœud : le moteur la compare au plus grand, entre `transport.frame_bytes`
et les `frame_budget` des voisins. Trop grande pour le budget d'un voisin, elle est admise et ne
part pas sur ce lien ; **aucun avis ne le dit si un autre voisin peut la porter**, et
`Notice::Action(NoLinkFits)` le dit si aucun ne le peut (§5, « Débit, budget et crédit »). Le
contenu d'un objet TAK fait jusqu'à 179 o, auxquels s'ajoutent l'en-tête, le nom et la signature :
**à 200 o, des objets TAK valides ne passent pas**. Réglez `frame_bytes = 1200`, la valeur de
`mx-node` et des tests de l'adaptateur, identique sur tous les nœuds, si les liens la portent.

**Un identifiant par serveur** : deux serveurs TAK différents demandent deux `ConnectionId` ; avec
le même, rien ne passe de l'un à l'autre, sans avis (seul `status().publication.own_origin` monte
sur le client). À la publication, le `how` d'origine n'est pas repris : l'événement envoyé porte
`how="h-g-i-g-o"`.

La rustdoc du crate détaille le client, la réception et la publication ; les limites connues de la
publication sont dans `docs/LIMITES.md` (« Publication vers TAK : doublons et position plus
ancienne »). Le programme `mx-node` (`crates/mx-node/README.md`) fait ce montage sous Linux avec un
lien UDP par voisin, chiffré à clé partagée (`aead_psk`) ou protégé ailleurs (`external`), sans code
à écrire.

Depuis un autre langage, et sans serveur TAK, `mx-node run --json` échange une ligne JSON par
écriture et par valeur reçue : format, exemple en Python et limites dans `crates/mx-node/README.md`,
« Mode texte ».

## 7. Piloter le nœud

**Mode A, votre boucle** :

`stop_requested`, `handle`, `alert`, `report`, `wait_until`, `unix_ms` et `monotonic_ms` sont vos
fonctions.

```rust
use matrix::mx_core::{Millis, UnixMillis};
use matrix::{HostTime, NodeError};

// Temps Unix et temps monotone, lus ensemble (voir ci-dessous).
let clock = || HostTime::new(UnixMillis(unix_ms()), Millis(monotonic_ms()));
while !stop_requested() {
    match node.step(clock()) {
        // Ce que l'adaptateur et le transport ne portent pas.
        Ok(notices) => notices.into_iter().for_each(&mut handle),
        Err(NodeError::Storage { error, notices }) => {
            notices.into_iter().for_each(&mut handle); // elles ne seront pas rendues deux fois
            return Err(alert(error)); // le nœud est arrêté : réparer le support
        }
        Err(error) => report(error), // erreur du moteur : le nœud continue
    }
    wait_until(node.next_deadline()); // ou jusqu'à une trame ou une écriture
}
// `shutdown` peut aussi rendre `NodeError::Storage`, avec ses notifications.
node.shutdown(clock())?.into_iter().for_each(&mut handle);
```

Le premier `step` ouvre un lien par voisin (avec un lien à session, §9, chacun quand sa session de
lien l'est) ; chaque `step` fait au plus 64 écritures et lit au plus 1 024 trames, et
`next_deadline` demande un appel immédiat quand il en reste. `Notice` rend les actions autres
que `Send` et `Publish` (`Retract`, `ClockFault`…), les écritures en échec, les trames non émises
ou d'un émetteur non déclaré. Une opération reçue que le moteur refuse n'est pas signalée. mx ne
crée aucun fil d'exécution en mode A.

**Borne de vérifications : une file par voisin.** La façade garde le seau par défaut
(`admission.verif_budget`, §4 : 256 d'avance, 10 000 par seconde, part égale par voisin ; pas de
clé TOML). `step` lit le transport, range chaque trame dans la file de son voisin, puis donne les
files au moteur à tour de rôle. Un voisin dont la part est vide cesse d'être servi et sa file se
remplit. Il ne reprend pas seul : les voisins à court de vérifications reprennent ensemble, quand
une échéance a traité toutes les trames différées ; `next_deadline` annonce l'instant. Un voisin
resté sous sa part peut donc attendre les autres s'il l'épuise un moment. À prévoir côté hôte :

- **Perte.** Une file garde au plus 1 000 trames et 1 000 × le budget de trame en octets (1,2 Mo
  avec 1 200 o). Au-delà, les plus anciennes du voisin qui l'a remplie sont jetées, **sans
  signalement** : elles ne reviennent qu'à la réconciliation. Les éléments d'une trame composite
  entamée, 7 au plus par voisin, sont hors de ces plafonds. Plus grande rafale instantanée sans
  perte, les voisins ayant tous déjà émis : 1 257 trames avec 1 voisin déclaré, 1 026 avec 10,
  1 011 avec 25 (1 000 en file, la part d'avance et la trame que le moteur diffère).
- **Lecture.** Au plus 1 024 trames sont lues par `step`. Si plus arrivent entre deux appels, elles
  s'accumulent dans la file du transport, commune aux voisins, et mx n'y peut rien. Avec un lien à
  session, les événements et les lectures qui ne rendent pas de trame, un message de poignée de main
  par exemple, sont de plus bornés à 4 par `step` : un pas à période fixe ne suffit pas à les lire,
  suivez `next_deadline`, qui demande un pas immédiat tant qu'il reste à lire.
- **Rythme. Suivez l'échéance annoncée par `next_deadline`, ou, sans lien à session, appelez
  `step` au moins toutes les 10 ms. Avec un lien à session, suivez l'échéance, et appelez en plus
  `step` à période courte si un crédit est posé (`link_credit`).** Aucun pas à période fixe ne
  remplace l'échéance sur un lien à session (« Lecture » ci-dessus). Sans cette règle, un voisin
  prend du retard, puis perd des trames, même sous sa part. Au plus 128 trames vont au moteur à tour
  de rôle par `step`, et 128 de plus quand une file pleine en jetterait. Un pas qui valide le
  journal dure au moins le temps de cette écriture : l'écart réel `P` entre deux pas ne descend pas
  sous lui, quelle que soit la cadence de l'hôte. À un pas fixe de `P` secondes, deux bornes
  s'appliquent à chaque voisin, et la plus basse l'emporte :
  - le tour de rôle, `128 / (n × P)` trames par seconde, `n` étant le nombre de voisins **qui
    émettent** (25 qui émettent à 50 ms : 102 par seconde) ;
  - la part d'avance, `256 / d` vérifications par pas, `d` étant le nombre de voisins
    **déclarés**, qu'ils émettent ou non (25 déclarés dont un seul parle, à 50 ms : environ 200
    par seconde).

  À 10 ms ou moins, aucune des deux ne passe sous la part d'un voisin. Au-delà, elles baissent en
  proportion : avec 10 voisins qui émettent et des validations de 100 ms à chaque pas, 128 trames
  par seconde et par voisin (calculé). Sur SSD, une validation a une médiane de 5 à 12 ms et
  dépasse parfois 100 ms (`docs/RESULTATS.md`, `#544`) ; carte SD non mesurée.
- **Retard.** Une trame, donnée ou de contrôle (réconciliation, demande), attend derrière celles
  du même voisin : 1 000 trames demandent au moins huit pas, environ 75 ms s'il parle seul et que
  rien ne valide le journal ; chaque pas qui valide ajoute la durée de son écriture (8 × 5 à 12 ms
  sur SSD, 0,8 s à 100 ms ; calculé). Pour un voisin discret pendant que les autres inondent, les
  pires cas essayés sont dans `docs/RESULTATS.md` (`#572`). Une alerte `Flash` écrite ici part à la
  fin du pas, et non plus dès son écriture ; sans `state` ni `_mx` en attente, elle est publiée à
  l'hôte dès son écriture. Retards des alertes sous charge : `docs/RESULTATS.md` (`#544`).
- **Arrêt.** `shutdown` jette les trames en file.

À chaque démarrage, le premier `step` signale aussi deux cas tirés du journal relu (le premier
`shutdown` les rend s'il est appelé avant tout `step`) :

- `PromotedKeyOpIgnored` : ancien enrôlement, ancien droit ou ancien retrait de droit d'une clé
  devenue clé d'administration.
- `RevocationIneffective` : clé visée par une révocation du journal qui ne compte pas, car le
  registre rebâti ne la révoque pas. Causes : signataire hors de l'ancre ; signataires de l'ancre
  trop peu nombreux pour un horizon profond (plus de 24 h) ou pour une clé d'administration ; quota
  de révocations en solo dépassé. Une clé **ajoutée** à l'ancre peut suffire : dès 3 clés
  d'administration, le seuil par défaut passe de 1 à 2 signatures. Une révocation qui n'a jamais
  réuni assez de signatures est signalée à chaque démarrage, et la clé peut n'avoir jamais été
  révoquée. Si la révocation est voulue, faites-la signer par assez de clés d'administration.

Une clé encore révoquée n'est pas signalée, même à un horizon plus tardif qu'avant. Les autres
opérations signées hors de l'ancre sont écartées sans signal. Toute opération de registre de
l'ancre refusée, hors le premier cas, empêche le démarrage (`BuildError::Registry`, qui nomme
l'opération). Si le premier `step` échoue sur le stockage, ces signalements sont dans les `notices`
de l'erreur.

`shutdown` fait les écritures que l'adaptateur a en attente puis refuse tout appel. Il ne garantit
pas leur arrivée : une écriture `Routine` reste dans la file d'émission. Si le stockage échoue
pendant ces écritures, `shutdown` rend `NodeError::Storage` et les suivantes restent chez l'hôte.

**Panne du stockage** (disque plein, support mort) : `step` ou `shutdown` rend `NodeError::Storage`,
qui porte la cause (`error`) et les notifications pas encore rendues (`notices`). Y figurent en
`WriteRejected` : l'écriture locale sur laquelle le stockage a échoué, et les écritures acceptées
dans le même tour à partir du premier `state` (`_mx` compris) de l'hôte pas encore validé, qui ne
sont ni émises ni publiées. Chacune a pu être enregistrée, en tout ou partie. Une écriture déjà
publiée n'y figure pas, même si la validation échoue. Aucun avis ne nomme donc une `obs` déjà
publiée que le journal ne garde pas, qu'elle soit de ce tour ou d'un tour précédent pas encore
validé. Ses trames peuvent en outre avoir été jetées : elle est alors publiée mais pas émise. Le
nœud est alors arrêté : il n'écrit, n'émet et ne publie plus rien, `obs` comprises, même si le
stockage répond de nouveau. Tout appel suivant rend la même cause, avec `notices` vide, et
`next_deadline` rend `None`. Une écriture refusée pour un droit ou une taille reste un simple
`WriteRejected`.

- Aucun `state` que le journal n'a pas validé n'est émis ni publié. Une `obs` a pu l'être avant la
  validation, et n'est pas reprise. Les retraits pas encore rendus figurent dans `notices`.
- Ne concluez pas que rien n'est enregistré : une écriture peut donner plusieurs opérations, dont
  les premières sont déjà dans le journal.

**Mode B, la boucle de mx** (fonctionnalité `zenoh`). **Pas encore livré** : `Node::run` n'existe
pas, l'extrait suivant ne compile pas.

```text
node.run().await?; // jusqu'à node.shutdown()
```

### Le lien est revenu : `link_restored`

Après une coupure, les nœuds ne se rattrapent qu'à l'échange périodique, jusqu'à `sync_period`
(30 s, sans clé TOML) plus tard. **mx ne lit pas l'état du lien.** Sur un voisin déclaré en
`LinkKind::Ip`, il relance seul l'échange à la réception (voir plus bas) ; partout ailleurs, et sur
un lien muet, c'est à vous de le faire, par l'état de la radio ou du Wi-Fi, ou par la première trame
reçue d'un voisin après un silence. Dites-le alors au nœud :

```text
node.link_restored(voisin)?;   // puis `step`, que `next_deadline` demande tout de suite
```

- **Un seul côté suffit** pour les `obs` et les `state` quand les deux nœuds s'étaient déjà parlé.
  **Le délai de rattrapage croît avec ce qui s'est accumulé.** Mesuré avec la façade, sur un lien
  sans perte à latence nulle, des `obs` `Routine` d'un octet écrites de chaque côté pendant la
  coupure, un seul appel :

  | `obs` par côté | tout arrivé des deux côtés après |
  |---|---|
  | 10 | 0,06 s |
  | 60 | 0,35 s |
  | 100 | 1,4 s |
  | 150 | 2,0 s |
  | 300 | 4,7 s |

  La latence du lien multiplie ce délai, elle ne s'y ajoute pas. Mesuré en simulation avec la
  façade, un seul appel, sans perte, selon le temps d'un aller :

  | `obs` par côté | aller nul | aller de 50 ms | aller de 200 ms |
  |---|---|---|---|
  | 100 | 1,3 s | 13 s | 47 s |
  | 300 | 4,5 s | 45 s | 162 à 180 s |

  Le débit du lien s'y ajoute encore. Ces deux tableaux viennent d'essais jetables, non gardés
  dans le dépôt. Sous pertes, l'échange relancé peut se perdre aussi : l'échange périodique reste
  le filet.
- **Rien de ce qui attend de partir n'est jeté**, et aucun quota n'est rendu au voisin.
- **Appelez au retour, et non en boucle.** La borne d'une relance par voisin et par seconde monotone
  empêche un flot, pas un surcoût : chaque relance rouvre l'échange, y compris pendant que le
  rattrapage précédent est encore en cours. Avec 300 `obs` par côté, un appel chaque seconde fait
  passer les octets émis, les deux sens réunis, de 186 à 333 Ko, et le rattrapage de 4,7 à 7,0 s.
  Une demande arrivée trop tôt n'est pas perdue : elle est faite à la fin de la seconde, plusieurs
  n'en faisant qu'une. **Quand l'aller du lien dépasse la seconde et que les deux côtés répètent
  l'appel, le rattrapage peut ne jamais aboutir** : chaque appel remplace la requête partie avant
  que sa réponse arrive. Mesuré en simulation, aller de 5 s, les deux côtés appelant chaque
  seconde : rien n'aboutit en 400 s, contre 30 s avec un appel de chaque côté. Un seul côté qui
  répète ralentit sans bloquer.
- **Relance seule sur un lien IP** (`neighbor_over(voisin, LinkKind::Ip)`, D-260, D-269, D-271). Une
  opération que le nœud ne refuse pas, reçue de ce voisin après un silence d'au moins 3 s et d'au
  moins deux fois le plus grand de ses deux derniers écarts d'une seconde ou plus, fait ce que fait
  l'appel, sauf qu'une requête restée sans réponse est renvoyée (quatre fois au plus) et non
  remplacée. Quand la borne d'une relance par seconde a fait attendre celle-ci, une requête partie
  après la réception qui l'a demandée, dans une session à laquelle le voisin a déjà répondu, n'est
  pas renvoyée : son échéance seule la renvoie. Dans les deux cas, si une alerte `Flash` a été
  écrite ou reçue depuis que la requête a été faite, une session neuve la remplace (D-271), et n'est
  pas remplacée à son tour. Un lien radio ou non déclaré n'a pas cette relance.
  Une trame qui ne peut pas encore être vérifiée, faute d'une référence (nom, parent) ou de son
  auteur, ne compte pas comme entendue.
  **Ce n'est pas toujours mieux que rien**, sur des essais simulés jetables :
  - le gain est plus faible sous pertes ;
  - pour une seconde coupure proche de la première, la référence est encore l'écart de la
    première : la médiane du délai de reprise est plus longue que sans relance dans 10 cas sur 48
    (exemple : 6,0 s sans, 18,1 s avec, pour un maximum plus bas) ;
  - une alerte `Flash` peut encore attendre l'échange périodique : voisin muet ou lien radio (pas
    de relance), alerte écrite alors que la requête est encore en file (si elle part ensuite,
    la relance suivante la remplace), seconde alerte perdue pendant que la session ouverte pour la
    première attend sa réponse, alerte perdue hors coupure ;
  - un voisin qui écrit toutes les 30 s en profite peu ;
  - pour une coupure unique, dans 4 cas sur 144, à 10 % de pertes, le délai médian de reprise est
    plus long que sans relance (chiffres dans `docs/RESULTATS.md`, `#670`) ;
  - qui rejoue une opération valide obtient au plus une relance par seconde, et 720 par heure ;
    en régime établi une toutes les 5 s, davantage à l'ouverture du lien (à 3, 6 puis 11 s).
- Un voisin non déclaré rend `NodeError::UnknownNeighbor` ; un nœud arrêté, son erreur d'arrêt.
- **Les révocations**, après une coupure des deux sens, partent au retour sur un seul appel, celui
  du côté qui a écrit. Mesuré sur deux moteurs, sans perte à latence nulle, une clé révoquée
  pendant une coupure de 5 s commencée à 40 ou 100 s arrive chez le voisin à l'instant de l'appel
  (D-267 ; `cargo test -p mx-engine --test engine a_revocation_written`).
- **Ce que l'appel n'accélère pas** :
  - un second écart de registre proche du premier : mx n'envoie `_mx` qu'une fois par lien et par
    `sync_period` (§4), et l'envoi attend. Mesuré de même, période de 30 s, deux coupures de 5 s
    commencées à 40 puis 62 s : 8 s après le retour avec un seul appel, 30 s, soit une période
    entière, si les deux côtés appellent (essai jetable) ;
  - une coupure d'un seul sens, de A vers B : A reçoit encore les `05` de B, envoie `_mx` dans le
    vide, et l'espacement de ses envois s'allonge (D-200). L'appel ne le raccourcit pas : une
    révocation écrite chez A peut attendre bien plus d'une période, jusqu'à `sync_period_max`.
    Mesuré en simulation : 30 s après 45 s de coupure, 390 s après 10 min ;
  - un voisin avec qui le premier échange n'est pas terminé peut attendre jusqu'à la prochaine
    annonce du voisin ou la fin des relances (9 s par défaut après le dernier retour pris en
    compte) ;
  - les demandes de parents et les réémissions de garde gardent leurs propres échéances.

### Horloge de l'hôte et `Action::ClockFault` (D-182, D-185, D-187)

Chaque événement daté (`LocalWrite`, `FrameReceived`, `LinkUp`, `LinkRestored`, `LinkReady`,
`Tick`) porte un `HostTime` : le temps Unix et le temps monotone, lus ensemble au même instant. Le
moteur compare l'un à l'autre à chaque événement, avant de dater quoi que ce soit.

Le temps monotone doit **continuer pendant la veille** : sous Linux `CLOCK_BOOTTIME`, pas
`CLOCK_MONOTONIC`. Sinon une veille d'une heure ressemble à un saut d'une heure de l'horloge
murale, et le nœud reste en *holdover* avec une heure de retard.

Un défaut n'arrête rien et ne rejette rien : le nœud reste disponible. Pendant un *holdover*, il
date ses opérations de l'heure dérivée du temps monotone, pas de l'horloge murale. Si l'événement
qui constate le défaut échoue (`Err` de `Engine::handle`), le défaut n'est pas perdu : il sort en
tête des actions de la prochaine réussite, une seule fois ; le moteur en retient 4 au plus
(`MAX_PENDING_CLOCK_FAULTS`), les plus anciens étant oubliés.

**`next_deadline` et l'horloge murale.** `Engine::next_deadline` rend un instant dans l'horloge
murale brute de l'hôte, telle qu'il l'a lue au dernier événement daté (`LinkDown` ne l'est pas),
même pendant un *holdover* : `wait_until(node.next_deadline())` reste juste, sans boucle de `Tick`
après un saut en avant ni retard égal au saut après un saut en arrière. Un instant immédiat reste
échu. La valeur ne vaut que jusqu'au prochain événement : si l'horloge murale saute ou dérive
pendant l'attente, l'hôte se réveille à une heure fausse, et le `Tick` qu'il envoie alors constate
le saut et refait le calcul. Un hôte qui peut être prévenu d'un changement d'heure (sous Linux
`timerfd` avec `TFD_TIMER_CANCEL_ON_SET`) doit envoyer un `Tick` à ce moment.

**Échéances déjà armées.** `Engine::confirm_wall_clock` et la sortie du *holdover* par lui-même
déplacent le temps physique d'un coup. Le moteur recale alors, de l'écart (nouveau temps physique
moins ancien, lus au même temps monotone), toute échéance armée avant : relances de parents et de
références, réémissions de garde, réponses et trames différées, amorçage des liens, prochaine
réconciliation, inactivité des noms. Après une correction de 3 h dans un sens ou l'autre, elles
sont servies au même temps monotone que sans correction ; `next_deadline` en rend l'instant dans
l'horloge corrigée. L'entrée en *holdover* ne recale rien : le temps physique y est continu. Les
HLC ne sont jamais déplacés ni reculés, ni les délais. Un instant immédiat reste immédiat.

| `Action::ClockFault` | Sens | Quoi faire |
|---|---|---|
| `BelowFloor` | au premier événement daté, l'horloge murale est sous le plancher (date de construction, ou HLC de la dernière opération signée par ce nœud) : RTC remis à zéro | corriger l'heure (NTP, GPS), puis `confirm_wall_clock` |
| `Jump` | l'horloge murale a sauté, en avant ou en arrière, de plus de `jump_tolerance` (1 s par défaut) plus un millième du temps écoulé | si c'était transitoire, rien : le nœud sort seul du *holdover* quand l'horloge murale revient au temps dérivé pendant `holdover_exit_ticks` `Tick` consécutifs ; si l'hôte l'a corrigée, `confirm_wall_clock` |
| `LocalLate`, `LocalEarly` | au moins deux pairs autorisés et concordants datent leurs opérations (ou leurs accusés de garde) très loin de l'heure locale : l'horloge locale retarde ou avance d'environ `offset_ms` | corriger l'heure de l'hôte ; pas de *holdover*, le diagnostic se réarme après `confirm_wall_clock` ou à l'expiration des preuves |

**Quand appeler `Engine::confirm_wall_clock(HostTime)`** : après une correction NTP ou GPS de plus
de `jump_tolerance`, ou pour sortir d'un *holdover* de démarrage, une fois l'heure murale jugée
fiable. Sans cet appel, un nœud dont l'horloge a été corrigée ne sort plus seul du *holdover*, parce
qu'elle ne suit plus le temps dérivé. Lisez le temps Unix et le temps monotone en même temps. La
confirmation vaut dans les deux sens, y compris une heure antérieure à l'HLC local : l'HLC reste
monotone, seul le temps physique est corrigé. Elle efface aussi les preuves de pairs retenues.

### Compteurs : pourquoi une donnée manque (`Node::metrics`)

`node.metrics()` rend un `matrix::Snapshot` : des nombres, sans clé, contenu ni nom
d'entité. La lecture ne change rien au nœud, et reste possible après `shutdown` ou une panne du
stockage. Les compteurs sont en mémoire : ils repartent de zéro avec un nœud neuf. Il n'y a pas
encore d'export JSON.

**Ils disent combien, jamais laquelle** : ni l'opération, ni l'entité, ni l'auteur, et hors de
`links`, ni le voisin. Comparez deux instantanés pris autour du problème : un compteur qui monte
indique une cause possible, pas que la donnée cherchée est concernée.

| Lecture | Ce qu'elle dit | Ce qu'elle ne dit pas |
|---|---|---|
| `rejected(Frame)` | trames ou opérations reçues illisibles, non canoniques ou trop grandes | l'émetteur |
| `rejected(Signature)` | signature ou clé refusée sur une trame en forme **canonique** seulement (voir sous le tableau) | laquelle |
| `rejected(Resolution)` | trame en forme **compressée**, la forme courante entre deux nœuds, refusée : aucun candidat ne donne une signature valide (une **signature fausse** compte donc ici), opération reconstruite invalide, ou plafond de résolution dépassé | laquelle de ces causes, ni l'auteur |
| `rejected(Authorization)` | auteur non autorisé, ou sans droit d'écriture sur l'entité (§9) | ni l'auteur ni l'entité |
| `rejected(Clock)` | heure de l'opération refusée par le garde-fou d'horloge (§7) | quelle horloge a tort |
| `rejected(Registry)` | opération de registre refusée | laquelle |
| `rejected(Class)`, `(Parents)`, `(Heads)`, `(Mutation)` | classe non traitée ; parent d'une autre entité ; trop de versions concurrentes d'un auteur (§4) ; modification refusée | l'entité |
| `custody_retransmits` | opérations remises en file faute d'accusé de garde. **Toujours 0 par la façade**, qui assemble le moteur sans garde (`k = 0`) | |
| `parent_retries` | demandes de parents ou de références renvoyées faute de réponse | qu'une réponse viendra |
| `levels().awaiting_parents`, `awaiting_references`, `deferred_frames` | **en attente à cet instant** : opérations sans leurs parents, trames dont une référence ou l'auteur est inconnu, trames différées faute de part de vérifications | depuis quand ; une attente n'est pas une perte |
| `levels().abandoned` | attentes abandonnées après toutes les relances | ce qui manquait |
| `levels().evicted` | entrées chassées d'un tampon d'attente plein | lesquelles |
| `levels().flash_repeats_capped` | alertes, comptées par lien, sans renvoi faute de place (plus de 32 en attente) : elles sont parties une fois et comptent sur la réconciliation | lesquelles, ni qu'elles sont perdues |
| `levels().answers_dropped` | réponses à des demandes de parents d'un voisin écartées : c'est **lui** qui peut manquer une donnée | quel voisin |
| `levels().cached_states`, `awaiting_recalc`, `deactivated` | états en mémoire, états à recalculer, noms d'entité devenus inactifs : pas des pertes | |
| `energy()` | octets et trames émis, signatures faites, et `verify_strict` : les vérifications de signature, **celles des opérations reçues comprises** (une par forme compressée, même si plusieurs candidats sont essayés) | rien sur les octets et trames reçus |
| `node()`, `links()`, `link(LinkKey(n))` | les mêmes trames par catégorie, en tout et par lien ; `n` est le rang de déclaration du voisin, à partir de 0 | qu'elles soient arrivées |

**Panne de signature** : regardez `rejected(Resolution)` autant que `rejected(Signature)`. Une forme
compressée dont une référence (nom, auteur, parent) n'a **aucun** candidat n'est pas un rejet : elle
attend dans `levels().awaiting_references`.

**Émis veut dire remis par le moteur, pas parti** : une trame est comptée avant d'aller au
transport. Elle l'est aussi quand le transport la refuse (`Notice::SendFailed`), et quand la
validation du journal échoue : le nœud s'arrête et les trames qu'elle retenait ne sont jamais
remises au transport.

Avant le premier `step`, aucun lien n'est ouvert : `links()` est vide et `link(LinkKey(0))` rend
`None`.

`abandoned`, `evicted`, `answers_dropped`, `flash_repeats_capped`, `deactivated`, les rejets et les
relances se cumulent ; les autres `levels()` montent et descendent. Un rejet compte une réception :
la même opération reçue deux fois compte deux fois.

**Ce qui ne bouge aucun compteur**, et qu'il faut chercher ailleurs :

- une écriture de l'hôte refusée : `Notice::WriteRejected` la nomme, elle n'est pas un rejet
  (`ed25519_signs` peut tout de même monter) ;
- une trame d'un émetteur non déclaré (`Notice::UnknownPeer`) ;
- une trame reçue jetée par la file de la façade, pleine : rien ne la signale (voir `step`) ;
- une écriture de l'hôte acceptée qui attend encore dans la file d'émission : aucun compteur ne dit
  qu'elle attend (`ed25519_signs` a pu monter à son acceptation) ;
- une trame perdue sur le lien. Un instantané ne montre que ce nœud : lisez aussi celui de
  l'émetteur.

## 8. Noms et contenus

- Un nom d'entité a exactement 5 segments : `/theatre/cell/class/type/id`, chacun en
  `[a-z0-9_-]{1,64}`, par exemple `/t1/c42/state/track/7f3a` (D-015). Le nom entier, `/` compris,
  fait **40 octets au plus** (D-092), et le théâtre **8 au plus** (le registre le refuse au-delà).
- La **classe** se lit dans le nom :

  | Classe | À utiliser pour | Comportement |
  |---|---|---|
  | `obs` | des mesures qui se remplacent (position, capteur) | seule la dernière valeur compte ; une perte est acceptable |
  | `state` | des données qui ne doivent jamais être perdues | fusion CRDT, garde et réémission jusqu'à acquittement |
  | `order` | rien | refusée (D-011) |

- **Contenu `obs`** : vos octets, transmis tels quels. Un encodage déterministe (CBOR) est
  recommandé.
- **Contenu `state`** : une mutation CBOR canonique (`docs/FORMAT.md` §9), refusée si elle est
  mal formée. Le plus simple, pour un type de nom sans préfixe `set-`, `map-` ni `mapset-` : le
  tableau `[0, octets]`, « poser la valeur ». Vos octets sont libres ; c'est eux que les nœuds
  publient :

  ```rust
  use matrix::mx_core::Value;

  let payload = Value::Array(vec![Value::Unsigned(0), Value::Bytes(b"pret".to_vec())]).encode()?;
  ```
- Gardez les contenus petits : une opération courante doit tenir dans une trame, et
  son enveloppe ne doit pas dépasser 196 octets (budget de trame de 200 o moins 4 o
  d'étiquette de trame, D-046, D-047 ; l'en-tête du transport vient en plus). L'en-tête
  d'opération et la signature en occupent déjà environ 142 pour une `obs` et 179 pour un
  `state` à un parent (estimation, mesurée à la tranche 1 ; voir le risque R-1 dans
  PLAN.md). La cellule `_mx` est réservée au registre : une écriture de l'hôte sous `_mx`
  est signée par la clé du nœud, et refusée sauf si cette clé est une clé d'administration de
  l'ancre ; ce nœud ne peut alors rien écrire d'ordinaire, et c'est déconseillé (§11).

### Atomicité des données en v1 (D-154)

`mx` garantit l'ordre causal et la convergence **à l'intérieur d'une seule entité**
(`/theatre/cell/state/type/id`). Toute référence à un parent d'une autre entité est rejetée
(`ForeignParent`) : il n'existe pas de transaction atomique multi-entités en v1.

- **Portée de l'atomicité** : l'atomicité porte sur la **visibilité d'une opération** sur une
  entité donnée (une écriture locale est signée, stockée, admise et publiée en bloc, ou rejetée).
- **Lectures déchirées (*torn reads*) entre entités distinctes** : séparer des données liées sur
  deux entités expose un lecteur à observer l'une sans l'autre, par différence de priorité
  (`Flash` vs `Routine`, D-013) ou par réplication partielle (`AccessPolicy` en tranche 5b, mode
  `leaf` classe 0).
- **Mise en garde sur la concurrence** : même au sein d'une seule entité composite (comme une
  future `OR-map`, ticket `#237`), deux écritures concurrentes fusionnées clé par clé peuvent
  produire une combinaison de champs qu'aucun auteur n'a écrite ; l'atomicité d'une opération ne
  garantit pas un invariant métier inter-clés sous partition.

### Choisir entre `obs` et `state` (L-25)

- **Ce qui change souvent et dont seule la dernière valeur compte s'écrit en `obs`** : position,
  vitesse, batterie. Le journal ne garde que la dernière `obs` d'une entité ; après une coupure, un
  nœud ne reçoit qu'elle.
- **Ce qui se modifie pas à pas s'écrit en `state`** : statut, consigne, repère. Chaque écriture
  cite la précédente et tout l'historique est transféré.
- **Un objet, une entité `state`.** Ne range pas une carte entière dans une seule entité : après une
  coupure, 2 000 écritures sur une entité mettent environ une heure à arriver à 9,6 kbit/s sans
  perte, contre dix minutes réparties sur 10 entités (`docs/LIMITES.md` L-25).

## 9. Identité et sécurité

- Chaque nœud a sa propre clé Ed25519 : un fichier de **32 octets bruts** tirés au hasard,
  générés une fois et lisibles par le seul utilisateur du service, par exemple sous Unix
  `(umask 077 && head -c 32 /dev/urandom > /etc/mx/node.key)`. mx ne crée jamais de clé : une
  nouvelle clé est un nouveau nœud. **Pas encore livré** : `matrix` n'a pas de fonction pour
  générer la clé ni pour lire sa clé publique ; en Rust,
  `Ed25519Signer::from_seed(octets).public_key()` la donne (§5).
- Ne copiez jamais une clé d'un nœud à l'autre.
- Toute opération reçue est vérifiée (signature stricte) avant d'être stockée, fusionnée ou
  relayée. L'émetteur annoncé par le transport n'est pas une preuve d'identité.
- **En partie tranché (Q-1)** : l'exclusion de la clé d'un nœud perdu ou capturé passe par
  le registre de clés (enrôlement et révocation signés par une clé d'administration de
  l'ancre de confiance, horizon de révocation ; D-026 à D-029). Le registre est écrit à la
  tranche 1 et branché dans le moteur aux tranches 3 à 5. Depuis la tranche 4, le moteur ne
  renvoie plus une écriture qu'un horizon connu invalide (réponses aux demandes de parents et de
  noms, D-138). Exception : une écriture `state` retirée est redonnée, sur demande seulement, à
  un voisin de même registre, si une écriture servie en descend, et jamais par une feuille
  (D-234). Une entité `obs` dont la dernière valeur est retirée **n'a plus de valeur**
  jusqu'à la prochaine `obs` admise, et l'hôte reçoit ce changement (D-028, D-138). Depuis la
  tranche 5b, le contrôle d'accès par préfixe (`AccessPolicy`) est branché en mode *fail-closed*
  (voir « Contrôle d'accès par préfixe » ci-dessous, D-174) : une clé enrôlée ne peut plus
  écrire que sous les préfixes qui lui sont octroyés.
- **Expiration d'enrôlement (`expires_at`, D-176)** : un enrôlement `_mx` peut porter une
  expiration HLC (`{0: 0, 2: cible, 3: expires_at}`, `docs/FORMAT.md` §9) ; au-delà, cet
  enrôlement n'autorise plus la clé, et un nouvel enrôlement la renouvelle. **Limite anti-vol
  assumée** : l'HLC d'une opération étant choisi par son auteur, une clé volée peut antidater ses
  écritures sous `expires_at`. L'expiration ne couvre qu'un nœud honnête oublié hors ligne,
  jamais un vol de clé ; une clé volée se retire par la révocation à horizon (D-028), qui
  l'emporte toujours sur un enrôlement non expiré.

### Contrôle d'accès par préfixe (`AccessPolicy`, D-174)

Par défaut, `Engine` applique le registre en mode *fail-closed* : sans octroi ACL valide,
aucune écriture d'opération (`obs` ou `state` hors `_mx`) n'est admise. Une politique explicite
peut être injectée à la construction (`Engine::with_access(..., AllowAll)` ou
`StaticAccessPolicy`, ou toute implémentation de `AccessPolicy`) ; `AllowAll` autorise tout
hors `_mx` et `order`.

- **Opérations `_mx`** : un octroi `{0: 2, 2: cible, 3: préfixe}` et un retrait à horizon
  `{0: 3, 1: horizon, 2: cible, 3: préfixe}` s'écrivent sur
  `/{théâtre}/_mx/state/acl/{empreinte}` (priorité `Flash`, parents ignorés, signés par une clé
  de l'ancre ; `docs/FORMAT.md` §9). Le préfixe est relatif au théâtre, par segments complets,
  sans joker, jamais sous `_mx` ni `order`. La clé cible doit être enrôlée et disposer d'un
  octroi valide ; la cible d'un octroi ou d'un retrait ne peut pas être une clé
  d'administration.
- **Horizon de retrait** : un retrait du couple `(cible, préfixe)` coupe l'octroi pour les HLC
  strictement supérieurs à son horizon (0 = coupure totale ; sur plusieurs retraits du même
  couple, le plus petit horizon l'emporte). Un octroi ou un retrait dont l'auteur est révoqué à
  l'HLC de l'opération ne compte pas.
- **Portée** : `AccessPolicy` contrôle l'écriture locale, la réception, le filtre de relais
  (D-138) et le recalcul CRDT (D-162). Un retrait ACL reçu déclenche le recalcul ciblé des
  entités de la clé cible (immédiat hors classe 0, étalé par `max_recalc_per_tick` en classe 0),
  avec `Action::Retract` sur une `obs` sans valeur restante. Un gardien n'a pas besoin de droit
  d'écriture sur une entité pour en émettre l'accusé de garde (`is_authorized` suffit), ni un
  relais pour relayer une écriture encore autorisée pour son auteur.
- **Limites** : contrôle d'écriture seule, sans confidentialité ni filtrage de lecture ; l'ancre
  détient les octrois et retraits. Un nœud qui attend l'état ACL sous partition reste
  *fail-closed* (aucune écriture) jusqu'à réception de l'octroi.

### Seuil d'administration (`k_admin`, D-135, D-175)

La configuration du registre (`mx_registry::RegistryConfig`, passée par `Registry::with_config`,
ou par défaut `RegistryConfig::for_anchor(|ancre|)`) fixe le seuil `k_admin` : 2 dès 3 clés
d'ancre, 1 pour 1 ou 2 clés, borné à `1..=ancre.len()` (`RegistryError::InvalidAdminThreshold`
sinon). Une révocation de clé d'administration exige `k_admin` administrateurs distincts ; son
horizon effectif est le `k_admin`-ième plus petit, et toute révocation signée par une clé de
l'ancre compte pour atteindre ce seuil (deux groupes qui se révoquent mutuellement tombent tous
deux). Une fois un administrateur révoqué à `t_vol`, ses enrôlements, révocations, octrois et
retraits ACL visant des nœuds terrain sont invalidés pour `hlc > t_vol` (ou tous si `t_vol == 0`).

Deux verrous convergents s'appliquent aux révocations de nœuds terrain et aux retraits ACL : un
horizon profond (`horizon == 0` ou `op_hlc - horizon > Δ`, défaut `Δ = 24 h`) et un quota
anti-rafale (`R_max = 3` cibles terrain distinctes par administrateur et tranche HLC fixe de
`1 h`, les cibles étant triées par `(hlc_op, cible)`) exigent `k_admin` administrateurs valides
distincts. Le moteur recalcule les entités affectées (immédiat hors classe 0, étalé par
`max_recalc_per_tick` en classe 0), met à jour la garde (`Action::Unsecured` si un gardien perd
son autorisation) et son filtre de relais dès que le seuil est franchi.

### Chiffrement par lien : à choisir par l'hôte (`mx-crypto-link`, D-089, D-134, D-240)

Le format d'enveloppe v1 **ne chiffre pas** le contenu ni les en-têtes. Sur un lien nu, un
observateur lit en clair l'identifiant court (ou le nom complet), la priorité (`Flash`), l'HLC
et l'empreinte d'auteur de 4 o : une **analyse de trafic** reste possible (`docs/SECURITE.md`
M-1).

- **Attention au piège « payload chiffré seul »** : chiffrer uniquement le contenu côté
  application hôte sur un lien nu **ne protège pas** contre M-1 (les en-têtes `mx` restent
  lisibles). Seul un chiffrement de **lien** (radio MANET AES-256, WireGuard, IPsec, TLS/QUIC,
  ou `mx-crypto-link`) masque les métadonnées sur le fil.
- **Aucun mode par défaut (D-240, D-256)** : `mx` ne chiffre un lien que si l'hôte enveloppe
  lui-même son `Transport` dans un décorateur de `mx-crypto-link` avant de le donner au moteur ou à
  la façade. Un hôte qui branche `UdpTransport` seul **émet en clair, sans aucun avertissement**.
- **Livré, à clé partagée** : `AeadPskLink` (AES-256-GCM, 25 o ajoutés par trame) ou
  `XChaChaPskLink` (XChaCha20-Poly1305, 41 o, pour un nœud sans stockage fiable), avec des clés de
  32 o que l'hôte fournit, vers un seul voisin (la diffusion est refusée). Les deux ne se lisent
  pas entre eux. Le moteur doit recevoir `link.budget()`, qui retire déjà le surcoût
  (`Engine::set_link_frame_budget` ; avec la façade, `frame_budget(voisin, …)`, ou à défaut
  `transport.frame_bytes`, au plus égal à ce budget).
- **Rotation de la clé partagée (D-227)** : elle est dans la bibliothèque, sur `AeadPskLink` comme
  sur `XChaChaPskLink`, qui gardent trois clés actives au plus. L'hôte ajoute la neuve sur chaque
  nœud (`add_key`), puis retire l'ancienne (`remove_key`) quand tous l'ont reçue, sans rouvrir le
  lien. Le programme `mx-node` ne la propose pas : il charge une seule clé, `link.key`. Une PSK
  retirée ne se remet jamais. Un numéro ne se redonne qu'une fois l'ancienne PSK retirée de tous les
  nœuds, sinon un sens du lien peut rester muet, même avec une clé commune : le voisin, qui lit nos
  trames, n'en essaie pas d'autre.
- **Clé différente aux deux bouts** : aucune erreur, le lien reste muet. `send` n'échoue pas pour
  autant, et les trames reçues sont écartées en silence ; à identifiant de clé égal, seul
  `LinkStats::unauthenticated` monte. La façade prend le transport et ne le rend pas : pour lire
  `stats()`, donnez-lui un type à vous qui implémente `Transport` en déléguant à un lien à clé
  partagée (`Rc<RefCell<…>>`, ou `Arc<Mutex<…>>` entre fils d'exécution), et gardez-en un accès.
- **Livré, protection assurée ailleurs** : `ExternalLink` laisse passer les trames telles quelles
  et exige une raison non vide (radio ou VPN qui chiffre déjà). La protection annoncée n'est pas
  vérifiée, et la bibliothèque ne journalise ni ne compte la raison ; le programme `mx-node`
  l'écrit sur la sortie d'erreur à chaque ouverture du lien.
- **Livré** : le mode `noise`, avec un voisin. `NoiseLink` ajoute 25 o exactement par trame de
  données et s'emploie selon la règle ci-dessous ; l'hôte le branche lui-même. Il est essayé en
  simulation et sur des sockets UDP locales, **ni sur radio ni sur petite carte** : il n'est donc
  pas choisi par défaut (D-256). Une révocation ne ferme pas non plus un lien `noise` (`#473`). La
  section `[transport.encryption]` n'existe pas dans `NodeConfig`, qui la refuse comme clé
  inconnue.
- **Limites du mode à clé partagée** :
  - la révocation d'un voisin ne ferme pas son lien (`#473`) ;
  - après un redémarrage du récepteur, qui oublie les trames déjà vues, une ancienne trame peut
    être acceptée une seconde fois ;
  - en AES-256-GCM, l'hôte garde l'époque sur disque (`EpochStore`) : elle ne doit jamais se
    répéter sous la même clé, sinon la confidentialité est perdue. Après la restauration d'une
    sauvegarde, changer de clé avant de rouvrir un lien. `mx-node` en fournit un, gardé dans un
    fichier (mode d'emploi dans `crates/mx-node/README.md`) ;
  - en XChaCha20-Poly1305, l'hôte fournit un aléa (`Entropy`) qui ne se répète jamais, redémarrage
    compris, sinon la confidentialité est perdue. Au-delà de 68 ouvertures du voisin sous une même
    clé, des trames enregistrées peuvent être acceptées de nouveau : changer de clé avant.
- Le chiffrement de bout en bout de groupe (face à un relais compromis) est reporté à la
  tranche 15 (enveloppe v2, D-108).

#### Mode `noise` : règle d'emploi (`NoiseLink`, D-226, D-228)

**Deux manquements peuvent bloquer le lien sans erreur** : plus rien ne part, `send` peut rendre
`Ok`, aucun événement ne le signale.

1. **Relayer TOUT remplacement de session de lien (`Replaced`) au moteur en `LinkDown` puis
   `LinkUp`.** Au retrait d'un tel événement (`NoiseLink::poll_event`), les octets mx remis avant ne
   sont plus rendus par `release` : le moteur ne retrouve son crédit qu'au `LinkUp`. Un
   renouvellement (`Renewed`) fait exception, voir le tableau plus bas.
2. **Le lien interne compte aussi ce qu'il perd** dans `released`
   (`PacedTransport::released` : « toute trame remise à `send` doit finir par être comptée »).

**Avec la façade `matrix`**, donnez le lien à `NodeBuilder::session_transport`. Le nœud le mène à
chaque `step` et relaie lui-même à son moteur les événements du tableau plus bas : les quatre points
de la boucle qui suit ne sont alors pas à votre charge. Le lien d'un voisin n'est ouvert dans le
moteur que quand sa session de lien l'est ; ce qui est écrit avant part à l'ouverture.

- **Une révocation ne ferme pas encore le lien** : la session de lien du voisin révoqué reste
  ouverte (`#473`).
- **Un lien à session donné à `NodeBuilder::transport` n'est jamais mené** : il ne s'ouvre pas, et
  le moteur, qui le croit ouvert, se voit refuser ses envois (`Notice::SendFailed`).
- **Réveils** : tant qu'un voisin n'est pas ouvert, `next_deadline` demande un `step` au plus
  500 ms après le dernier, soit deux réveils par seconde tant qu'un voisin est absent. Lien ouvert,
  elle ne demande rien pour la poignée de main : le renvoi d'une demande de renouvellement perdue
  peut attendre la période de réconciliation (30 s), l'ancienne session servant encore. Comme
  toujours, appelez aussi `step` à l'arrivée d'une trame.
- Si le lien ne peut pas mener ses sessions, faute d'aléa par exemple, le nœud continue et le
  signale par `Notice::SessionPollFailed`.
- **Budget** : le lien porte moins que son lien interne ; déclarez `frame_budget(voisin,
  FrameBudget(link.budget().0))` avant de donner le lien au constructeur.
- **Plusieurs voisins derrière un seul transport** : avec plusieurs liens à session, une file et
  une borne de lecture par voisin, car la borne de lecture du nœud est commune à tous.
- **Compteurs** : le nœud prend le lien. Pour lire `LinkStats` ensuite, donnez-lui une enveloppe à
  vous qui le partage (`Rc<RefCell<NoiseLink<…>>>`) et implémente `SessionTransport`, dont vous
  gardez une poignée. Elle transmet toutes les méthodes de `Transport`, `poll_released` comprise, et
  de `SessionTransport` (le `poll_event` du port, et non celui de `NoiseLink`).
- `mx-node` offre le mode `noise` (`mode = "noise"`) ; voir son mode d'emploi.

À chaque tour de boucle :

1. **au plus N lectures** (appels de `poll_recv`), les événements retirés au fur et à mesure ;
   s'arrêter plus tôt quand rien ne vient et que `more_to_read` est faux ;
2. puis `poll`, le tour du moteur (`Tick`) et, en dernier, `release`, dont les octets vont au
   moteur en `LinkReady` : les trames que `send` a refusées pendant le tour sont ainsi rendues dans
   le même tour. Le faire **même si `more_to_read` reste vrai** : la lecture reprend au tour
   suivant. Sans borne, un afflux de messages peut empêcher le tour de finir.

Ce que l'hôte fait à chaque événement :

| Événement | Ce que l'hôte donne au moteur |
|---|---|
| `Opened` | `LinkUp` |
| `Replaced` : le voisin a probablement redémarré | `LinkDown`, puis `LinkUp` |
| `Renewed` : la session a été renouvelée | `LinkRestored`, **ni `LinkDown` ni `LinkUp`** |
| `Closed` | `LinkDown` |

**Renouvellement (D-268).** Le nœud au plus petit `NodeId` demande une nouvelle session quand la
sienne a 24 h (`HandshakeTiming::renew_after`, ramené entre 1 h et 7 jours), l'autre 30 min plus
tard s'il ne s'est rien passé. Sans réponse, la session en place continue de servir et la demande
repart 1 h après chaque abandon. **Donnez la même durée aux deux nœuds** : au-delà de 10 min
d'écart, celui à la plus longue peut prendre pour un redémarrage les renouvellements de l'autre,
avec un `LinkDown` à chacun.
`Renewed` est rendu quand la session remplacée a au moins cette durée moins 10 min.

L'ancienne session reste lisible 10 s (`previous_after_data`) après la première trame de données
reçue sous la nouvelle, et 5 min au plus (`previous_kept`). Rien n'est émis sous elle.

**Appelez `poll` régulièrement, même sans trafic** : l'effacement des clés en dépend. Celles d'une
session remplacée sont effacées au plus tard au premier `poll` qui suit sa durée de garde ; un hôte
qui n'appelle plus le lien sans le détruire les garde.

**Le port donne à l'hôte le moyen de fermer le lien d'un voisin** (`SessionTransport::close`, puis
`reopen`, D-276) : l'hôte remet alors lui-même `LinkDown` à son moteur, aucun événement ne le
disant. Lien fermé, gardez la même boucle bornée à chaque tour, avec au moins un appel de
`poll_recv` : ce qui attend dans le lien interne et n'est pas encore jeté est lu après `reopen`. La
fermeture ne survit pas à un redémarrage : fermez de nouveau le lien avant son premier `poll`.

**Limites** :

- un voisin redémarré après 23 h 50 de session est annoncé `Renewed`, sans `LinkDown`. C'est
  `LinkRestored` qui relance l'échange : sans lui, avec `reconcile = true` (défaut), rien n'est
  perdu mais ce qui a été écrit pendant l'arrêt peut attendre une période de synchronisation
  (`sync_period`) ;
- un `Replaced`, donc un `LinkDown`, peut rarement suivre de près un renouvellement ;
- sur un lien lent avec pertes, cette relance peut retarder une révocation d'une période ;
- une trame de l'ancienne session arrivée plus de 10 s après la première de la nouvelle est
  perdue ; la réconciliation la rattrape, si elle est active ;
- tant que le voisin ne répond pas, la clé sert sans limite de durée.

```rust
fn relay(event: LinkEvent) {
    match event {
        LinkEvent::Opened(_) => { /* LinkUp */ }
        LinkEvent::Replaced { .. } => { /* LinkDown, puis LinkUp */ }
        LinkEvent::Renewed { .. } => { /* LinkRestored */ }
        LinkEvent::Closed(_) => { /* LinkDown */ }
        _ => {}
    }
}

for _ in 0..READS_PER_TURN {
    while let Some(event) = link.poll_event() {
        relay(event);
    }
    if let Some((peer, frame)) = link.poll_recv() {
        // FrameReceived
    } else if let Some(event) = link.poll_event() {
        relay(event);
    } else if !link.more_to_read() {
        break;
    }
}
while let Some(event) = link.poll_event() {
    relay(event);
}
link.poll(now)?;
// Tick du moteur, puis les octets de `link.release(now)` en LinkReady.
```

- **Choix de N** : quelques dizaines, 32 dans les essais du dépôt. Un appel rend au plus une trame
  `mx` et traite au plus un message de poignée de main : N doit dépasser ce que le lien apporte en
  un tour. Un appel fait au plus 64 ouvertures, donc un tour au plus 64 × N (2 048 pour 32) et N
  messages de poignée de main. Leur coût sur la cible n'est pas mesuré.
- **Lire avant `poll`, sauf au premier tour**, avant lequel rien n'est lu : sinon une preuve déjà
  reçue peut arriver après l'abandon de la session qu'elle prouvait. La borne laisse ce cas
  possible sous un afflux : une preuve encore dans la file arrive après l'abandon, et la session se
  ferme.
- **Réponses de poignée de main** : elles ne sont pas bornées et peuvent retarder le trafic d'un
  lien lent. Surveiller `LinkStats::answered_requests`, qui monte aussi à une ouverture normale, et
  garder de la marge (`docs/LIMITES.md` L-39).
- **Remplacement pendant une grosse file** : il coûte du temps. Pour 100 écritures de 900 o,
  délai jusqu'à la dernière : 86,5 s sans remplacement ; avec un, médiane 96,6 s et maximum 97,6 s
  (SIMULÉ, mesuré au commit `01b4f31` : deux moteurs de classe 0, environ 10 kbit/s sans perte,
  12 graines ; le voisin repart avec un lien neuf entre 2 et 69 s après les écritures).
- **Surcoût** : 25 o par trame de données (type, compteur de 8 o, sceau de 16 o) ;
  `NoiseLink::budget` le déduit.
- **Heure** : `poll` reçoit un temps monotone ; les trames lues ensuite sont datées de ce dernier
  appel.
- **Aléa** : `Entropy` ne doit jamais se répéter, redémarrage compris.
- **Réconciliation** : garder `reconcile = true`. Sans elle, `LinkDown` perd la file d'envoi à
  chaque remplacement (`docs/LIMITES.md` L-38).

### Stockage au repos (D-157)

`mx` ne chiffre pas au repos en v1 : le journal persistant (`redb`) est stocké en clair sur disque,
et un nœud capturé expose son journal ainsi que son état local (`docs/SECURITE.md` M-2,
`docs/LIMITES.md` L-17).

- **Prérequis d'intégration** : chiffrement du support assuré par l'hôte ou le système
  d'exploitation (système de fichiers chiffré, FBE, LUKS, FileVault, trousseau OS).
- **Exigence applicative spécifique** : si un intégrateur exige le chiffrement au repos côté
  bibliothèque, il branche une variante dédiée de `Store` via `NodeBuilder::store(...)` (par
  exemple un futur `mx-store-redb-encrypted`), sans modifier le store par défaut.

### Intégrité du support local (D-157, D-179)

`mx` suppose le `Store` local non hostile. Au démarrage, `mx-store-redb` contrôle un CRC-32 par
opération et ne revérifie que les signatures Ed25519 des opérations `_mx` (D-217). La somme détecte
une ligne abîmée par le matériel, pas la main d'un attaquant qui écrit sur le support : une fausse
valeur hors `_mx`, une suppression ou une ancienne copie du fichier ne sont pas détectées
(`docs/SECURITE.md` M-2).

- **Prérequis d'intégration** : l'hôte garantit que le support n'est modifiable que par le
  processus du nœud (zone protégée, droits du système de fichiers, trousseau ou mémoire sécurisée
  du système).
- **Journal modifié sans la clé du nœud** : un pair distant re-vérifie les signatures à la
  réception, y compris sur ce que le nœud relaie. Une opération falsifiée ne se propage donc pas.
- **Clé lue, ou journal ramené en arrière ou supprimé** : le nœud peut alors signer des opérations
  que ses pairs acceptent, à partir d'un état faux (révocation oubliée, horodatages HLC
  réutilisés). Révoquer ce nœud en limite l'effet sans l'annuler : ses opérations datées d'avant
  l'horizon restent valides (`docs/SECURITE.md` M-10, `docs/LIMITES.md` L-3). La clé (`identity`)
  demande donc au moins la même protection que le journal.

### Point d'extension HYDRIS (adaptateur optionnel `T9b`/`T14`, D-061, D-132)

L'audit de `projectqai/hydris@cf304aa` (D-132) confirme que `engine/world.go:728-731` et
`884-887` (`reconcile`) rejettent en `CodePermissionDenied` tout `Push` où
`!isFederation && e.Controller.Node != s.nodeID` (*only federation may set Controller.Node to a
foreign value*). Pour qu'un plugin natif `mx-adapter-hydris` puisse réinjecter des entités en
préservant la propriété multi-nœuds native d'HYDRIS, le point d'extension à demander à Project Q
est d'autoriser une identité de plugin accréditée par politique CEL (`authz.policy`) à écrire un
`Controller.Node` étranger (au même titre que `builtin/federation`, dont les liens découverts
restent `enabled: false` par défaut).

## 10. Cycle de vie

- **Démarrage** : `build()` relit le journal et rend au registre ses opérations `_mx`, sauf celles
  que le §7 dit écartées ou ignorées. Au premier contact avec un voisin, mx réconcilie les
  journaux.
- **Réaffichage** : rien n'est publié avant le premier `step`, qui rend à l'adaptateur toutes les
  valeurs du journal (§6, « Au redémarrage, tout est republié »). Traitez `publish` comme
  idempotent, et ne gardez pas d'un arrêt à l'autre un affichage que ce premier `step` ne confirme
  pas : une valeur écartée entre-temps n'y est pas, sans `Retract`.
- **La garde est perdue** (D-223) : l'état « sécurisé » obtenu avant l'arrêt (`is_secured`) n'est
  pas conservé. Les opérations restent au journal et se propagent par la réconciliation. Le nœud
  de `matrix::Node` ne demande aucune garde (§5).
- **Erreurs de démarrage** : le nœud ne démarre pas, et aucune n'est réparée d'office.
  `RedbStore::open` échoue sur un journal déjà ouvert, d'un autre théâtre ou nœud, d'une version
  inconnue, abîmé (voir ci-dessous) ou que le support ne laisse pas lire ou écrire ;
  `error.is_damaged()` dit si la remise à zéro s'applique. Les échecs de `build()` sont au §5.
- **Disque plein** : en marche, le nœud s'arrête (§7, « Panne du stockage »). Au démarrage,
  l'ouverture peut échouer par `RedbOpenError::Io` ou `Redb`, `is_damaged()` faux : rendez de la
  place, puis recommencez. Ne remettez pas le journal à zéro pour cela.
- **À surveiller, avant que la mémoire ou le disque manque** : rien ne borne le journal, et la
  brique n'avertit pas, ne refuse rien et ne purge rien (D-221, `docs/LIMITES.md` L-35). Lisez
  périodiquement :
  - le nombre d'opérations, `node.store().len()` (`RedbStore` comme `MemStore`) ;
  - la taille du fichier, `node.store().file_size()` (`RedbStore` seulement) : `redb` la fait
    grandir par paliers, et elle ne baisse pas forcément après un retrait ;
  - la mémoire du processus : tout le journal y est aussi (D-214) ;
  - la place libre sur le support.

  Vos seuils se déduisent des chiffres par opération de `docs/RESULTATS.md` (`#546`, `state` de
  100 o). Pour la taille du fichier d'un nœud en marche, comptez 600 o par opération et non une
  moyenne : il faisait 35,7 Mo à 60 000 opérations, 71,3 Mo à 120 000 et 142,6 Mo à 240 000. La
  taille lue après un arrêt est parfois bien plus petite : à 251 000 opérations, 74,6 Mo fermé, puis
  149,2 Mo à la première validation après réouverture. Sur `ext4`, les blocs occupés étaient
  d'environ 300 o par opération à toutes les tailles relevées, le reste du fichier étant des trous
  que rien ne réserve. Un palier pouvant doubler le fichier d'un coup, gardez libre au moins la
  taille actuelle du fichier. En mémoire, comptez 1,0 à 1,3 Ko par opération (1,4 Ko sur un journal
  de 11 000), et jusqu'à 1,5 Ko au pic de l'ouverture.

  Le programme `mx-node` fait cette surveillance pour lui-même, sous Linux, au démarrage puis toutes
  les 10 s, et écrit un avis sur sa sortie d'erreur sans rien refuser ni effacer : place libre sous
  le plus grand de 64 Mio et de la taille du journal ; mémoire disponible sous le plus grand de 128
  Mio et d'un dixième du total ; 1,5 Ko par opération au-delà de la moitié de la mémoire totale
  (risque au redémarrage). Seuils **supposés**, à vérifier sur carte. L'avis ne voit ni une limite
  de conteneur ou de service (cgroup), ni des inodes épuisés, ni une carte SD en fin de vie, ni une
  montée plus rapide que 10 s (`crates/mx-node/README.md`, « Avant d'être plein »).
- **Arrêt** : `node.shutdown()` termine les écritures en cours. Avec `redb`, un arrêt
  propre ne perd rien de ce qui a été écrit dans le journal ; avec `memory`, tout est perdu.
- **Arrêt sur panne du stockage** (§7) : réparez le support, puis construisez un nouveau nœud.
  `build()` ne publie rien : une valeur entrée au journal sans avoir été publiée est republiée
  par le premier événement réussi (avec `matrix::Node`, le premier `step`), aux exceptions du
  §6 près (« Au redémarrage, tout est republié »).
- **Journal abîmé** : `RedbStore::open` échoue, laisse le fichier à l'octet près et
  `error.is_damaged()` rend vrai. Faux pour un journal déjà ouvert, une erreur d'accès, un autre
  théâtre ou nœud, une version inconnue, ou une base `redb` qui n'est pas un journal.
  `is_damaged()` vrai désigne le seul cas que la remise à zéro accepte. Un fichier dont la marque
  `redb` est détruite ne se distingue pas d'un fichier étranger : compté abîmé.
  Un fichier présent mais de 0 octet est abîmé aussi (`RedbOpenError::Empty`) : ne créez pas
  d'avance un fichier vide à la place du journal.
  `open` ne remet jamais à zéro de lui-même.
- **Remise à zéro, sur ordre de l'opérateur** : `RedbStore::reset(path, theatre, node)` garde
  l'ancien fichier sous `<path>.damaged-N`, rend un journal neuf avec les seules opérations `_mx`
  de `theatre` à la signature valide, et un `ResetReport`. Elle juge le fichier comme `open` : un
  journal abîmé est accepté, quel que soit le nœud ou le théâtre qu'on croit y lire ; un journal
  sain est refusé (`RedbOpenError::NotDamaged`) sans être touché, comme un fichier sain qui n'est
  pas à ce nœud. Ne l'appelez pas automatiquement après un échec d'`open`. Ne compilez pas avec
  `panic = "abort"` : `redb` peut paniquer en lisant le fichier abîmé, et la remise à zéro retient
  cette panique. Une panique retenue passe quand même par le crochet de panique de l'hôte : avec
  le crochet par défaut, son message s'affiche sur `stderr`. Le support doit porter des liens
  physiques : sur FAT ou exFAT, la remise à zéro échoue sans rien remplacer. Il doit aussi offrir
  des verrous de fichier : si le système ne sait pas prendre celui de `path.lock`, `open` et
  `reset` rendent `RedbOpenError::Io` sans lire le journal. Chez un hôte qui compile `redb` avec
  ses assertions de débogage, la remise à zéro peut reprendre moins d'opérations sur des pages
  abîmées. Dans nos essais, simulés sur PC sous Linux (12 journaux de 1 à 300 insertions, copies où
  des zones de 64 octets à 64 Kio sont mises à zéro), parmi les copies refusées d'un journal qui
  contenait des opérations `_mx`, la remise à zéro n'en a repris aucune pour 2 212 copies sur 2 212
  (processus tué) et pour 1 457 sur 2 503 (journal fermé proprement).
- **Erreur de lecture du support** : `open` et `reset` échouent par `RedbOpenError::Io`,
  `is_damaged()` faux. Tant que c'est le journal en place qui se lit mal, rien n'est remplacé. Si
  l'endroit reste illisible, chaque essai échoue de même. Dans l'ordre :
  1. copiez le fichier sur un support sain, puis recommencez sur la copie ;
  2. si la copie échoue aussi, une copie de secours qui met des zéros à la place des endroits
     illisibles donne un fichier qu'`open` juge abîmé, donc que `reset` accepte, ou qu'il ouvre si
     les zéros ne touchent rien qu'il lise. Des révocations peuvent manquer après la remise à zéro,
     voire toutes (voir « Remise à zéro » ci-dessus). Aucun outil de copie n'a été essayé ;
  3. en dernier recours, gardez l'ancien support et repartez d'un journal neuf : les révocations
     reçues sont oubliées (`docs/LIMITES.md` L-33), joignez un voisin avant d'écrire.

  Aucune de ces étapes ne garantit de récupérer le journal.
- **Avertissement après une remise à zéro** : **à chaque démarrage**, lisez la trace avant de
  donner le journal au nœud, transmettez-la à l'opérateur (**joindre un voisin avant d'écrire**),
  puis confirmez. La remise à zéro n'ajoute aucune interdiction, mais les opérations `_mx` non
  reprises sont oubliées jusqu'au rattrapage : révocations, enrôlements et droits, y compris ceux de
  ce nœud. Deux cas :
  - l'application donne au `registry` de `NodeBuilder` l'enrôlement et les droits du nœud : il écrit
    aussitôt, sauf si a été reprise sa propre révocation, ou celle de l'administrateur qui a signé
    son enrôlement ou ses droits, à un horizon antérieur à cette signature. Un retrait d'un de ses
    droits, s'il a été repris, s'applique aussi : il n'écrit pas ce que seul ce droit couvrait. Mais
    si l'application met aussi au `registry` ceux d'une clé révoquée depuis, et que cette révocation
    n'a pas été reprise, cette clé est de nouveau acceptée jusqu'au rattrapage (`docs/LIMITES.md`
    L-33) ;
  - sinon, et si la remise à zéro ne les a pas repris, chaque écriture hors `_mx` est refusée
    (`WriteRejected`, `AccessDenied`) jusqu'au rattrapage.

  Dans les deux cas, le rattrapage demande un voisin qui a ces opérations dans son journal : il ne
  transmet pas ce que son application a seulement mis dans son `registry`. Une valeur déjà donnée à
  l'hôte, perdue avec le journal et non rattrapée, ne produit aucun `Retract` si son auteur est
  révoqué ensuite.

  Tant que la confirmation n'est pas faite, l'avertissement revient : il peut être vu deux fois, il
  n'est pas perdu. Une seconde remise à zéro avant la confirmation remplace l'avertissement par le
  sien ; les deux anciens fichiers restent.

  ```rust,ignore
  use mx_store_redb::RedbStore;

  let mut journal = RedbStore::open(path, theatre, node)?;
  if let Some(report) = journal.pending_reset() {
      operator.warn(&report.to_string())?; // votre canal vers l'opérateur
      journal.acknowledge_reset()?;
  }
  let node = builder.store(journal).build()?;
  ```

- **Fichiers du journal** : `path`, `path.lock` (verrou) et, le temps d'une création ou d'une
  remise à zéro, `path.new`. Le dossier doit être ouvrable en lecture. Un fichier absent donne un
  journal neuf, sans erreur : ne supprimez pas le journal pour « réparer ». Une base `redb` sans
  aucune table est remplie par `open` de la même façon.
- **Droits des fichiers du journal**, sous Unix : un journal neuf et `path.lock` sont créés en 0600
  (moins si l'`umask` en retire au propriétaire). Un journal existant garde ses droits : s'il est
  plus ouvert, faites `chmod 600` sur lui et sur les `path.damaged-N`. Un `path.lock` existant est
  ramené à 0600, sauf s'il est un lien symbolique, s'il a un autre nom ou si le système le refuse ;
  ce retour ferme un journal partagé par un groupe au second compte. Un `path.lock` qui n'est pas un
  fichier ordinaire rend `RedbOpenError::LockNotAFile`.
- **Coût** (PC, SSD, 100 000 opérations, fichier de 36 Mo) : chaque validation du journal (`commit`)
  en fait deux sur le disque, quel que soit le nombre de lignes : une ligne seule, médiane 5,0 à
  5,4 ms contre 2,6 à 2,9 ms avec une seule. `matrix::Node` valide au plus une fois par pas, et
  aucune fois quand seules des `obs` non `Flash` attendent depuis moins de 30 s : 40 Ko écrits pour
  une ligne, 85 Ko pour 200 (`docs/RESULTATS.md`, `#544`). Le cache de `redb` est borné à 16 Mio.
  Tout le journal est aussi en mémoire (D-214) : 1,0 à 1,3 Ko par opération de 51 000 à 401 000,
  jusqu'à 1,5 Ko au pic de l'ouverture, et une réouverture de 0,8 s en médiane, 1,3 s au pire, à
  100 000 `state` de 100 o (`docs/RESULTATS.md`, `#546`). Non mesuré sur carte SD ni sur Raspberry
  Pi.
- **Coupure de courant** : avec `redb`, aucun `state` ni `_mx` déjà envoyé ou accusé n'est perdu ;
  jusqu'à 30 s d'`obs` peuvent l'être, hors temps de veille de la machine (D-225). Sans `state` ni
  `_mx` en attente, une alerte `obs` `Flash` écrite ici est publiée à l'hôte avant que sa trame
  parte et avant la validation (D-259) : coupé entre les deux, le nœud ne l'a ni au journal ni
  envoyée, et aucun voisin ne la reçoit, alors que l'hôte l'a vue. De même, après une validation en
  panne, « aucune trame ne part » n'est vrai que dans un tour où un `state` ou un `_mx` attend :
  sinon les `obs` sont émises avant la validation.
  **Aucune vraie coupure de courant n'a été essayée.** Ce qui l'a été (`#545`) : un support simulé
  qui perd les écritures non forcées (`mx-store-redb`), un processus tué pendant qu'il écrit sur un
  vrai disque, ce qui laisse intact le cache du système (`mx-store-redb`), et un nœud détruit sans
  `shutdown` par la façade (`matrix`). Le support simulé ne couvre pas l'entrée du dossier
  (création et renommage du fichier). Au-delà, la garantie vient du contrat de `redb` et de ce que
  votre système et votre support font d'une écriture forcée.
- **Coupure d'un lien** : rien à faire. Les écritures continuent localement et sont rattrapées au
  retour du lien, `Flash` d'abord.

## 11. Révoquer un nœud

Pour un nœud perdu ou capturé. La révocation est une opération `_mx` qui vise sa clé publique, avec
un **horizon** : ses écritures datées (HLC) jusqu'à l'horizon restent valides, les suivantes sont
rejetées, même déjà reçues (D-028).

### Qui signe

Une **clé d'administration de l'ancre de confiance**, jamais celle d'un nœud. Une seule suffit pour
un nœud dont l'horizon est récent. Il en faut `k_admin` distinctes (2 dès 3 clés d'ancre, §9),
chacune signant sa propre opération, pour :

- un horizon **0** (coupure totale) ou antérieur de plus de 24 h à la date de la révocation ;
- plus de 3 clés révoquées par un même administrateur dans la même tranche d'une heure ;
- la révocation d'une clé d'administration.

Trop peu de signatures : la clé n'est **pas** révoquée, et un nœud le signale au démarrage
(`Notice::RevocationIneffective`, §7).

```rust
use std::error::Error;

use matrix::mx_core::{Envelope, Hlc, Operation, Priority, PublicKey};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry;
use matrix::ports::{Signer, Store};

/// Sur le poste d'administration. `last_trusted_ms` : dernier instant où le nœud était sûr,
/// en millisecondes Unix ; `now_ms` : maintenant.
pub fn revocation_bytes(
    admin: &Ed25519Signer,
    target: &PublicKey,
    last_trusted_ms: u64,
    now_ms: u64,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let horizon = Hlc::from_raw((last_trusted_ms << 16) | 0xffff);
    let (entity, payload) = mx_registry::revocation("t1", target, horizon)?;
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(now_ms << 16),
        admin.public_key(),
        Priority::Flash,
        payload,
    )?;
    Ok(seal(&op, admin)?.encode())
}

/// Sur un nœud arrêté : range l'opération dans son journal, avant `NodeBuilder::store`.
pub fn load_revocation(journal: &mut impl Store, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    journal.insert(open(Envelope::decode(bytes)?)?)?;
    Ok(())
}
```

### Comment elle arrive aux autres nœuds

Un nœud en marche **reçoit** bien une révocation envoyée par un voisin : il l'applique, la range à
son journal et la transmet. **Fonction absente** : l'hôte ne peut pas lui remettre une opération
signée ailleurs, `matrix::Node` n'a pas de méthode pour la recevoir. Il ne peut révoquer en marche,
par une écriture sous `_mx` en priorité `Flash`, que si la clé du nœud est elle-même une clé
d'administration de l'ancre. Il signe alors seul : cette unique signature ne suffit que dans les
cas de « Qui signe ». Un tel nœud ne peut pas être enrôlé
(`RegistryError::AdministrationKey`) et ses écritures ordinaires, hors `_mx`, sont refusées
(`AccessDenied`). **C'est déconseillé** : un nœud volé est alors une clé d'administration volée.
Pour faire entrer dans le réseau une opération signée ailleurs :

1. arrêtez un nœud (`shutdown`), puis détruisez-le (`drop(node)`, ou fin du processus) : arrêté, il
   tient encore le journal, et `RedbStore::open` rendrait `RedbOpenError::AlreadyOpen` ;
2. rangez l'opération dans son journal (`load_revocation` ci-dessus) ; il faut un journal qui
   survit au processus, donc un nœud assemblé avec `mx-store-redb` (§10), qu'on rouvre par
   `RedbStore::open(chemin, "t1", cle_publique_du_noeud)` ;
3. assemblez-le de nouveau avec `.store(journal)` : `build()` la rejoue dans le registre ;
4. il la transmet à ses voisins, à l'ouverture des liens ou à la comparaison de registres suivante
   (toutes les 30 s), et elle avance de voisin en voisin (§4, « Propagation du registre »).

Donner l'opération au seul `registry` de `NodeBuilder` la fait appliquer par ce nœud, sans la
transmettre. **La révocation ne voyage qu'avec la connectivité** : de l'autre côté d'une coupure,
la clé révoquée reste acceptée jusqu'au retour du lien (`docs/LIMITES.md` L-3).

**Vérifier qu'elle a pris effet** sur un nœud : aucun avis ne l'annonce en marche ; après `shutdown`
et `drop(node)`, rouvrez son journal, vérifiez que `get` y trouve l'opération (`get` vient du trait
`Store` : `use matrix::ports::Store;` ; identifiant : `open(Envelope::decode(&octets)?)?.id()`),
puis assemblez-le de nouveau avec ce même journal (`.store`) : le premier `step` ne doit pas rendre
`Notice::RevocationIneffective` pour cette clé. L'absence de cet avis prouve qu'une révocation de la
clé compte, pas que le nouvel horizon s'applique (§7). `Node` ne rend pas son registre :
`revocation_horizon(&cle)` le dit sur un `Registry` reconstruit comme le fait `build()`, soit celui
donné à `NodeBuilder` plus les opérations `_mx` du journal signées par l'ancre (`Store::sync_keys`,
`get`, puis `admit`), lues avant `.store`.

### Écriture à refaire : `Action::WriteBlocked` (D-234, D-252)

Après une révocation, une écriture honnête placée derrière plus de 12 écritures retirées, ou qui
descend d'une écriture bloquée, est bloquée : le nœud ne la cite plus et ne la met plus en file
d'envoi ; ce qui y était déjà peut partir. Le moteur rend `Action::WriteBlocked { entity, op,
author }`, et la façade `matrix` le remet dans `Notice::Action`. L'avis revient une fois après
chaque redémarrage, même si l'écriture a déjà été refaite : vous pouvez le recevoir plusieurs fois.
Ignorez celui d'un `op` que vous avez déjà traité.

Quoi faire : si `author` est votre nœud, relisez la valeur de `entity`, registre (`lww`), ensemble
ou dictionnaire. La valeur encore visible chez vous n'est pas forcément arrivée ailleurs : refaites
l'écriture, sauf si elle a été remplacée ou supprimée depuis. Le nœud ne la refait pas lui-même.
Le programme `mx-node` n'écrit pas encore cet avis dans son journal ; `run --json` le sort en ligne
`blocked`.

### Ce qu'elle ne fait pas

- **Elle ne coupe pas la lecture.** Le contrôle d'accès porte sur l'écriture seule (D-174) : un
  nœud révoqué qui est encore un voisin déclaré continue de recevoir les données.
- **Elle ne ferme pas son lien** et ne lui reprend pas la clé de lien partagée (`#473`). Pour
  l'écarter : assemblez ses voisins sans lui (`neighbor`), et changez la clé partagée sur tous les
  nœuds qui la gardent (§9). Sans ce changement, il la détient toujours.
- **Elle ne protège pas contre l'antidatage.** L'HLC est choisi par l'auteur : une écriture datée
  sous l'horizon reste valide, même signée après la capture (D-028). Un horizon 0 la refuse, avec
  tout l'historique du nœud, et demande `k_admin` signatures.
- **Elle n'efface rien ailleurs** : ce que le nœud révoqué a reçu reste chez lui, et un objet déjà
  publié vers TAK y reste jusqu'à son `stale` (§6).
- Elle peut laisser une écriture honnête, posée sur une écriture retirée, hors d'atteinte d'un nœud
  qui était coupé (`docs/LIMITES.md` L-32, `#521`), et en mode feuille des écritures faites après
  la révocation (L-44). Elle peut aussi ne plus compter après un
  changement d'ancre ou une remise à zéro du journal (L-33).
