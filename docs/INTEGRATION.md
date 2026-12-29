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
> part, que l'hôte assemble. Le mode B et les fonctionnalités Cargo du §2 ne sont pas encore livrés.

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

`NodeConfig::from_file` lit et **valide** le fichier (`NodeConfig::from_toml` fait de même depuis un
texte) : une clé inconnue, une valeur hors bornes ou une fonctionnalité Cargo manquante (par
exemple `backend = "redb"` sans la fonctionnalité `redb`) est une erreur au démarrage, jamais une
valeur ignorée.

**Lues aujourd'hui** : `node.identity` (obligatoire : fichier de 32 octets bruts, la graine Ed25519)
et `transport.frame_bytes` (facultative). Toute autre clé de l'exemple ci-dessous est la cible et
est refusée. La section `[store]` arrive avec la tranche 9a ; d'ici là, le journal se choisit par
`NodeBuilder::store(...)`. Les droits du fichier d'identité ne sont pas encore contrôlés : c'est à
l'intégrateur de les poser.

```toml
# mx.toml

[node]
theatre = "t1"                     # 1er segment des noms écrits par ce nœud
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
| `node.theatre`, `node.cell` | aucun : obligatoires | `[a-z0-9_-]{1,64}` (D-015) |
| `node.identity` | aucun : obligatoire | fichier lisible par le seul utilisateur du service |
| `node.max_clock_drift_ms` | 600000 (`obs` seulement, D-137) | 0 à 3 600 000 |
| `node.max_clock_pull_ms` | 5000 (D-137) | 0 à 3 600 000 |
| `store.backend` | `memory` | `memory`, `redb` |
| `transport.frame_bytes` | 200 | 200 à 65 535 |
| `transport.rate_bps` | aucun : obligatoire | > 0 |
| `scheduler.routine_reserve_percent` | 5 | 0 à 50 |
| `custody.retransmit_after_ms` | 5000 | > 0 |
| `custody.max_backoff_ms` | 300 000 | ≥ `retransmit_after_ms` |
| `sync.interval_ms` | 60 000 | > 0 |

Les valeurs par défaut et les bornes sont provisoires ; elles seront ajustées par les
mesures des tranches 5 et 6.

### Profil de classe 0 (`EngineConfig::class_0()`)

Réglages du moteur, pas encore des clés TOML : un intégrateur de microcontrôleur construit
`EngineConfig::class_0()` (D-131, D-142). Les valeurs sont provisoires ; la mesure de classe 0
sur l'hôte (`docs/RESULTATS.md`, section « Tranche 4 : profil de classe 0 sur l'hôte et
compilation croisée no_std », #241, D-160) ne change aucune valeur : le cache de 8 entités garde le
moteur à 20 Ko hors journal, mais rend le recalcul de révocation 12 fois plus long, d'où le
recalcul étalé (`max_recalc_per_tick`, #275, D-162, ci-dessous). La mesure sur cible MCU réelle
les confirmera ou les corrigera.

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
| `max_heads_per_author` | 16 | 8 |
| `sync_period` | 30 s | 120 s |
| `sync_period_max` | 1 h | 1 h |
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
  place). Un transport sans `LinkReady` règle `link_credit_frames = None`.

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
  feuille. Chaque lien ouvert porte aussi une empreinte de registre `05` par
  `sync_period`, au `Tick` ou en réponse à celle du voisin ; `next_deadline` ne l'annonce pas,
  donc l'hôte doit envoyer un `Tick` au moins une fois par `sync_period`. Une empreinte différente
  fait renvoyer les opérations `_mx` stockées : trois fois à une période d'écart, puis en doublant
  l'attente jusqu'à `sync_period_max` (D-195, D-200 ; `docs/LIMITES.md` L-31). Aucun renvoi ne
  part tant que le précédent attend dans la file du lien : sur un lien lent ou bloqué, acquittez
  par `LinkReady`. Une `sync_period` nulle coupe l'empreinte périodique. Coûts et délais mesurés :
  `docs/RESULTATS.md` (`#453`). Ni le relais ni l'empreinte ne dépendent de `reconcile`. Un
  lien dont le budget ne porte pas la trame est passé sans erreur.
- **Relais `Flash`** : `Engine::set_link_flash_relay(link, true)` fait partir sur `link`, dès sa
  réception, une opération `Flash` hors `_mx` venue d'un autre lien, admise et nouvelle dans le
  journal. Coupé par défaut, lien par lien ; le réglage survit à `LinkDown`. `Immediate` et
  `Routine` ne sont jamais relayées, et un nœud feuille ne relaie rien.
  - **Façade `matrix`** (§5) : le `Transport` ne dit pas la nature d'un lien, c'est à vous de la
    déclarer. `neighbor_over(id, LinkKind::Ip)` allume le relais vers ce voisin,
    `neighbor_over(id, LinkKind::Radio)` et `neighbor(id)` le laissent éteint.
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
  - **Ce qu'il ne garantit pas** : une copie relayée n'est ni acquittée ni réémise ; une opération
    que le budget du lien ne porte pas est passée sans erreur. Seule la réconciliation les
    rattrape. Une opération `state` dont le voisin n'a pas les parents y attend qu'il les
    obtienne. La file d'un lien n'est pas refiltrée : ce qui y attend (amorçage, crédit épuisé)
    avant une révocation part ensuite, et le voisin le refuse ou le retire quand il applique la
    révocation.
  - Coûts et délais mesurés : `docs/RESULTATS.md` (`#454`).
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
  `next_deadline` annonce (délai mesuré, 2 s à 120 s, quatre renvois au plus, D-190).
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
  (réponse à une demande de parents ou de noms, relais d'opérations des autres, y compris l'envoi
  de `_mx` à l'amorçage ou sur écart d'empreinte) pour les opérations des autres. Il continue
  d'émettre ses propres écritures locales et son empreinte de registre, et de recevoir et
  fusionner les opérations des autres. Le mode
  est actif par défaut en classe 0 (`EngineConfig::class_0().leaf == true`), désactivable en
  classe 0 et activable dans toute classe par `EngineConfig::leaf` (D-131, D-165). Un gardien
  déclaré en mode feuille (`Guardian::leaf`) ne compte pas dans la vérification de `k` à
  l'assemblage et ne reçoit pas de réémission de garde.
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
  le budget de 8). Aucune écriture révoquée n'est relayée ni répondue pendant ce temps. Un hôte qui
  ne peut pas tolérer cette fenêtre fixe un budget plus grand, au prix d'un `Tick` plus long
  (0,8 ms sur l'hôte pour 8 entités de 20 opérations).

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
`Refusal::TooManyHeads`. Cette limite est un compromis anti-DoS assumé contre la convergence
des branches excédentaires d'un auteur fautif : voir **L-21** dans `docs/LIMITES.md`.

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
    .registry(registry)                               // théâtre, ancre, enrôlements et octrois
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
| `neighbor_over(NodeId, LinkKind)` | non | même déclaration, avec la nature du lien : `Ip` allume le relais `Flash`, `Radio` non |
| `flash_relay(NodeId, bool)` | non | impose le relais `Flash` vers un voisin déclaré, avant ou après sa déclaration ; le dernier appel l'emporte |
| `store(impl Store)` | non | journal (défaut : en mémoire) ; ses `_mx` sont rejouées dans le registre, sauf exceptions (§7) |
| `build()` | oui | vérifie et rend un `Node`, sans rien émettre |

Le contrôle d'accès est celui du registre, *fail-closed* (§9) : sans octroi, aucune écriture. Le
nœud ne demande aucune garde des écritures.
`build()` échoue, sans rien démarrer, si : l'adaptateur, le transport, le registre ou
`node.identity` manque ; le fichier d'identité est illisible ou ne fait pas 32 octets ; un voisin
est déclaré deux fois ; `flash_relay` vise un voisin jamais déclaré ; le journal ne se lit pas (un
journal sur disque abîmé est refusé avant, par `RedbStore::open`, §10) ; une opération `_mx` signée
par une clé de l'ancre
est refusée par le registre (par exemple : autre théâtre), sauf l'ancien enrôlement et les anciens
droits d'une clé devenue clé d'administration (§7).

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
`remove_obs`, sans corps par défaut : sans lui, la compilation échoue. Si le retrait échoue, les
événements suivants rendent l'erreur du journal, sans rien traiter, tant qu'il échoue ; de même au
démarrage tant que le journal ne se lit pas ou que le retrait à achever échoue. Avec `Engine`, un
`LinkDown` ainsi rejeté est à renvoyer. `matrix::Node` reste arrêté même si le support guérit :
assemblez-en un neuf. Après un arrêt entre la révocation et le retrait, le premier événement
l'achève, après avoir parcouru toutes les entités des clés révoquées. Aucun effacement des octets
sur le support n'est promis.

**Redémarrage après une révocation** : limite acceptée (utilisateur, 2026-12-27), suivie par
#591. La relecture du journal reprend l'observation d'un auteur dont le droit d'écriture est retiré,
ou d'un auteur révoqué si le nœud s'est arrêté avant de l'enlever, et l'hôte ne reçoit aucun
`Retract` pour elle : l'objet peut repartir vers le serveur jusqu'à son `stale`.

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
exigent avant d'envoyer quoi que ce soit, et la **publication** vers le serveur se règlent :

```rust
use mx_adapter_cot::{ConnectionId, CotAdapter, CotClient, CotClientConfig, CotLimits, EntityArea};

let area = EntityArea::new("t1", "c42")?;
let adapter = CotAdapter::new(area, unix_clock, CotLimits::default(), &store)?;
let (input, output) = (adapter.input(), adapter.output()); // avant de le confier au nœud
let config = CotClientConfig::new(
    "tak.exemple:8089",
    "tak.exemple",                // nom porté par le certificat du serveur
    &authorities_pem,
    None,                         // ou le certificat client, pour mTLS
    ConnectionId::new("tak")?,    // désigne le serveur, le même sur tous ses nœuds
)?
.with_presentation("mx-poste-1")?
.with_publication(output.clone())?; // exige la présentation
let client = CotClient::start(config, input)?;
```

L'`adapter` se donne ensuite à `NodeBuilder` (§5) et le nœud se pilote comme au §7. Arrêtez le
client avant `node.shutdown`, et passez chaque `Retract` à `output` (ci-dessus). La rustdoc du
crate détaille le client, la réception et la publication ; les limites connues de la publication
sont dans `docs/LIMITES.md` (« Publication vers TAK : doublons et position plus ancienne »).

## 7. Piloter le nœud

**Mode A, votre boucle** :

```rust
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

Le premier `step` ouvre un lien par voisin ; chaque `step` fait au plus 64 écritures et lit au plus
1 024 trames, et `next_deadline` demande alors un appel immédiat. `Notice` rend les actions autres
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
- **Lecture.** Au plus 1 024 trames sont lues par `step`. Si plus arrivent entre deux appels,
  elles s'accumulent dans la file du transport, commune aux voisins, et mx n'y peut rien.
- **Rythme. Suivez l'échéance annoncée par `next_deadline`, ou appelez `step` au moins toutes les
  10 ms.** Sinon un voisin prend du retard, puis perd des trames, même sous sa part. Au plus 128
  trames vont au moteur à tour de rôle par `step`, et 128 de plus quand une file pleine en
  jetterait. À un pas fixe de `P` secondes, deux bornes s'appliquent à chaque voisin, et la plus
  basse l'emporte :
  - le tour de rôle, `128 / (n × P)` trames par seconde, `n` étant le nombre de voisins **qui
    émettent** (25 qui émettent à 50 ms : 102 par seconde) ;
  - la part d'avance, `256 / d` vérifications par pas, `d` étant le nombre de voisins
    **déclarés**, qu'ils émettent ou non (25 déclarés dont un seul parle, à 50 ms : environ 200
    par seconde).

  À 10 ms ou moins, aucune des deux ne passe sous la part d'un voisin.
- **Retard.** Une trame, donnée ou de contrôle (réconciliation, demande), attend derrière celles
  du même voisin : environ 75 ms derrière 1 000 trames s'il parle seul. Pour un voisin discret
  pendant que les autres inondent, les pires cas essayés sont dans `docs/RESULTATS.md` (`#572`).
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

**Panne du stockage** (disque plein, support mort) : `step` ou `shutdown` rend
`NodeError::Storage`, qui porte la cause (`error`) et les notifications pas encore rendues
(`notices`). Une écriture locale en échec y figure en `WriteRejected`. Le nœud est alors arrêté :
il n'écrit, n'émet et ne publie plus rien, `obs` comprises, même si le stockage répond de nouveau.
Tout appel suivant rend la même cause, avec `notices` vide, et `next_deadline` rend `None`. Une
écriture refusée pour un droit ou une taille reste un simple `WriteRejected`.

- Rien de ce qui a échoué n'est émis ni publié. Ne concluez pas que rien n'est enregistré : une
  écriture peut donner plusieurs opérations, dont les premières sont déjà dans le journal.
- Ce qui a été émis ou publié plus tôt dans le même appel l'était.

**Mode B, la boucle de mx** (fonctionnalité `zenoh`) :

```rust
node.run().await?; // jusqu'à node.shutdown()
```

### Horloge de l'hôte et `Action::ClockFault` (D-182, D-185, D-187)

Chaque événement daté (`LocalWrite`, `FrameReceived`, `LinkUp`, `LinkReady`, `Tick`) porte un
`HostTime` : le temps Unix et le temps monotone, lus ensemble au même instant. Le moteur compare
l'un à l'autre à chaque événement, avant de dater quoi que ce soit.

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
- **Contenu `state`** : une mutation CBOR canonique (`docs/FORMAT.md` §9), refusée si elle est
  mal formée.
- Gardez les contenus petits : une opération courante doit tenir dans une trame, et
  son enveloppe ne doit pas dépasser 196 octets (budget de trame de 200 o moins 4 o
  d'étiquette de trame, D-046, D-047 ; l'en-tête du transport vient en plus). L'en-tête
  d'opération et la signature en occupent déjà environ 142 pour une `obs` et 179 pour un
  `state` à un parent (estimation, mesurée à la tranche 1 ; voir le risque R-1 dans
  PLAN.md). La cellule `_mx` est réservée au registre : une écriture de l'hôte sous `_mx`
  est refusée.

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

- Chaque nœud a sa propre clé Ed25519, générée une fois avec
  `matrix::identity::generate("/etc/mx/node.key")`, lisible par le seul utilisateur du
  service. mx ne crée jamais de clé en silence : une nouvelle clé est un nouveau nœud.
- Ne copiez jamais une clé d'un nœud à l'autre.
- Toute opération reçue est vérifiée (signature stricte) avant d'être stockée, fusionnée ou
  relayée. L'émetteur annoncé par le transport n'est pas une preuve d'identité.
- **En partie tranché (Q-1)** : l'exclusion de la clé d'un nœud perdu ou capturé passe par
  le registre de clés (enrôlement et révocation signés par une clé d'administration de
  l'ancre de confiance, horizon de révocation ; D-026 à D-029). Le registre est écrit à la
  tranche 1 et branché dans le moteur aux tranches 3 à 5. Depuis la tranche 4, le moteur ne
  renvoie plus une écriture qu'un horizon connu invalide (réponses aux demandes de parents et de
  noms, D-138). Une entité `obs` dont la dernière valeur est retirée **n'a plus de valeur**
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
  (`Engine::set_link_frame_budget` ; avec la façade, `transport.frame_bytes` au plus égal à ce
  budget).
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

1. **Relayer TOUT remplacement de session de lien au moteur en `LinkDown` puis `LinkUp`.** Au
   retrait d'un événement (`NoiseLink::poll_event`), les octets mx remis avant ne sont plus rendus
   par `release` : le moteur ne retrouve son crédit qu'au `LinkUp`.
2. **Le lien interne compte aussi ce qu'il perd** dans `released`
   (`PacedTransport::released` : « toute trame remise à `send` doit finir par être comptée »).

**Avec la façade `matrix`**, `LinkUp` part au premier `step`, avant toute session de lien, et un
remplacement ne se relaie pas au moteur, que `Node` n'expose pas : la règle 1 n'y est pas
applicable, et l'emploi de `noise` par la façade est suivi par `#676`. L'hôte peut tout de même
appeler `poll` et `poll_event` en confiant au nœud un type à lui qui partage le lien
(`Rc<RefCell<…>>`), et il doit retirer les événements, sinon le lien ne lit plus rien. Cela ne
règle ni le `LinkUp` anticipé ni les remplacements.

À chaque tour de boucle :

1. **au plus N lectures** (appels de `poll_recv`), les événements retirés au fur et à mesure ;
   s'arrêter plus tôt quand rien ne vient et que `more_to_read` est faux ;
2. puis `poll`, le tour du moteur (`Tick`) et, en dernier, `release`, dont les octets vont au
   moteur en `LinkReady` : les trames que `send` a refusées pendant le tour sont ainsi rendues dans
   le même tour. Le faire **même si `more_to_read` reste vrai** : la lecture reprend au tour
   suivant. Sans borne, un afflux de messages peut empêcher le tour de finir.

`Opened` se relaie en `LinkUp`, `Closed` en `LinkDown`.

```rust
fn relay(event: LinkEvent) {
    match event {
        LinkEvent::Opened(_) => { /* LinkUp */ }
        LinkEvent::Replaced { .. } => { /* LinkDown, puis LinkUp */ }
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
  que le §7 dit écartées ou ignorées. L'état de garde n'est pas conservé (D-223). Au premier
  contact avec un voisin, mx réconcilie les journaux.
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
- **Coût** (PC, SSD, 100 000 opérations, fichier de 36 Mo) : ouverture 0,55 à 0,65 s au lieu de
  0,51 à 0,53 s ; deux validations par écriture, médiane 2,6 à 2,9 ms avant, 5,0 à 5,4 ms après.
  Non mesuré sur carte SD.
- **Coupure de courant** : avec `redb`, aucun `state` ni `_mx` déjà envoyé ou accusé n'est perdu ;
  jusqu'à 30 s d'`obs` peuvent l'être (D-225). Aujourd'hui, chaque opération insérée au journal est
  validée sur disque avant que l'insertion rende la main ; la validation groupée de D-225 n'est pas
  en place (`#544`). L'épreuve de coupure de courant n'est pas faite (`#545`) : la garantie vient du
  contrat de `redb`.
- **Coupure d'un lien** : rien à faire. Les écritures continuent localement et sont rattrapées au
  retour du lien, `Flash` d'abord.
