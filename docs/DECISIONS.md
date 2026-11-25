# Journal des décisions

Format : contexte, décision, alternative écartée, conséquences.
Statuts : **proposée** (en attente de validation), **acceptée**, **remplacée par D-xxx**.

---

## D-001 : préfixe des crates `mx-`, pas `lattice-`

- **Statut** : proposée
- **Contexte** : le dossier s'appelle « Lattice Mesh ». C'est aussi le nom d'un produit
  commercial d'Anduril (Lattice, Lattice Mesh), dans le même domaine. Pour un projet
  publié sous Apache 2.0, le risque de confusion et de conflit de marque est réel.
- **Décision** : nom de travail neutre. Les crates sont préfixées `mx-` (pour « matrix »,
  le nom de la façade imposée), la façade s'appelle `matrix`. Le nom public du projet
  reste à choisir.
- **Alternative écartée** : `lattice-*`, risque de marque.
- **Conséquences** : un renommage plus tard ne touche que les noms de paquets.

## D-002 : cœur sans entrées-sorties (sans-IO), synchrone

- **Statut** : proposée
- **Contexte** : le cœur ne doit dépendre ni de Zenoh, ni d'HYDRIS, ni d'un stockage. On
  veut aussi une simulation déterministe des réseaux dégradés.
- **Décision** : le cœur est une machine à états synchrone (événements en entrée, actions
  en sortie), sans `async` ni runtime. Les adaptateurs (Zenoh avec tokio, HYDRIS)
  pilotent la boucle.
- **Alternative écartée** : traits `async` dans le cœur. Cela lie le cœur à un runtime,
  rend la simulation non déterministe et complique l'intégration sous un hôte qui a sa
  propre boucle.
- **Conséquences** : un `Store` persistant lent bloque le pas de calcul. Acceptable à
  l'échelle visée ; sinon on bufferise côté adaptateur.

## D-003 : ports regroupés dans `mx-ports`, implémentations dans des crates séparées

- **Statut** : proposée
- **Contexte** : architecture hexagonale, une crate par responsabilité.
- **Décision** : `mx-model` contient les types, `mx-ports` tous les traits, et chaque
  implémentation vit dans sa propre crate.
- **Alternative écartée** : chaque trait dans la crate de son implémentation principale.
  Les adaptateurs dépendraient alors d'implémentations concrètes.
- **Conséquences** : `mx-ports` change rarement ; c'est le contrat stable.

## D-004 : en-tête d'opération en tableau CBOR positionnel

- **Statut** : proposée
- **Contexte** : il faut un CBOR déterministe (RFC 8949 §4.2). Les maps imposent le tri
  des clés selon leur encodage. `ciborium`/`serde` ne garantissent pas ce tri.
- **Décision** : l'opération est un tableau CBOR à positions fixes, encodé à la main avec
  `minicbor` (forme préférée la plus courte, longueurs définies, pas de flottant dans
  l'en-tête). Au décodage, on ré-encode et on compare : tout écart est rejeté. Le
  `payload` est une octet-chaîne dont le contenu suit la même règle.
- **Alternative écartée** : une map CBOR avec clés triées via `serde` + `ciborium`.
  Elle est plus verbeuse sur le fil et ne garantit pas le déterminisme.
- **Conséquences** : le changement de format passe par le champ `version`.

## D-005 : `id` = nom d'entité ; identifiant d'opération = BLAKE3 séparé par domaine

- **Statut** : proposée
- **Contexte** : le brief liste `id` parmi les champs et indique « clé Zenoh =
  identifiant d'entité ».
- **Décision** : le champ `id` porte le nom d'entité. L'identité d'une opération est
  `BLAKE3::derive_key("mx/v1/op-id", cbor(op))`. On ne la stocke pas dans l'opération,
  elle est toujours recalculée.
- **Alternative écartée** : un identifiant d'opération aléatoire transporté dans l'op. Il
  n'est pas lié au contenu, donc falsifiable.
- **Conséquences** : deux opérations identiques octet pour octet n'en font qu'une
  (idempotence gratuite).

## D-006 : DAG par entité, pas DAG global

- **Statut** : proposée
- **Contexte** : si `parents` référence les têtes globales du nœud, une opération `Flash`
  dépend causalement d'opérations `Routine` sans rapport. Elle ne peut alors être
  appliquée qu'après elles : c'est une inversion de priorité structurelle, aggravée sur
  un lien lent.
- **Décision** : `parents` ne référence que les têtes de la même entité. Les CRDT sont
  définis par entité, ils n'ont pas besoin de causalité inter-entités.
- **Alternative écartée** : un DAG global (style Automerge/Git). Causalité complète,
  mais blocage des priorités et réconciliation plus coûteuse.
- **Conséquences** : pas de garantie « A vu avant B » entre deux entités. Si un besoin
  apparaît, il passera par une référence explicite dans le `payload`.

## D-007 : `obs` hors du DAG causal

- **Statut** : proposée
- **Contexte** : `obs` tolère la perte. Si une observation avait des parents, perdre une
  observation obligerait à la récupérer pour appliquer les suivantes, ce qui contredit
  la sémantique de dernière valeur.
- **Décision** : `obs` a `parents = []`. Seule la dernière observation par entité
  (ordre `(hlc, author)`) est conservée et relayée ; le scheduler coalesce.
- **Alternative écartée** : toutes les classes dans le DAG, avec élagage. Cela fait des
  retransmissions inutiles.
- **Conséquences** : l'historique des `obs` n'est pas conservé par le cœur.

## D-008 : HLC maison sur 64 bits (48 ms + 16 compteur)

- **Statut** : proposée
- **Contexte** : `uhlc` (utilisé par Zenoh) porte un identifiant de 16 octets maximum dans
  l'horodatage. Notre auteur est une clé de 32 octets déjà présente dans l'opération.
- **Décision** : HLC de Kulkarni et al., 48 bits de millisecondes Unix (jusqu'en 10889)
  + 16 bits de compteur, avec un plafond de dérive configurable. Les égalités se
  départagent par `author` puis `OpId`. Ce n'est pas de la cryptographie : le brief
  l'autorise.
- **Alternative écartée** : `uhlc`. Il ferait doublon avec `author`, ajouterait 16 octets
  et une dépendance à l'écosystème Zenoh dans le cœur.
- **Conséquences** : environ 80 lignes à tester (proptest sur la monotonie).

## D-009 : signature par opération par défaut, lot Merkle si le lot voyage entier

- **Statut** : proposée
- **Contexte** : une preuve d'inclusion Merkle coûte 32 × ⌈log₂ n⌉ octets par opération.
  Dès 4 opérations, elle dépasse les 64 octets d'une signature Ed25519. Signer en Ed25519
  coûte environ 20 µs sur un processeur courant.
- **Décision** : signature individuelle par défaut. Le mode lot (racine Merkle signée,
  domaine séparé feuille/nœud façon RFC 6962) sert quand le lot est transmis d'un bloc :
  le récepteur recalcule la racine, aucune preuve ne circule. On l'utilise aussi pour les
  nœuds très contraints en CPU.
- **Alternative écartée** : lot Merkle systématique avec preuve par opération. On
  perdrait de la bande passante, la ressource la plus rare.
- **Conséquences** : deux formes d'enveloppe sur le fil ; à mesurer à la tranche 2.

## D-010 : segments de classe en anglais (`obs`, `state`, `order`)

- **Statut** : proposée
- **Contexte** : le brief nomme les classes `obs`, `etat`, `ordre` et impose des
  identifiants en anglais.
- **Décision** : `obs`, `state` et `order` dans les noms et le code. La documentation
  peut dire « état » et « ordre ».
- **Alternative écartée** : `etat` et `ordre` sur le fil. Ce serait un mélange de
  langues dans les identifiants.

## D-011 : classe `order` réservée et rejetée par défaut

- **Statut** : proposée
- **Contexte** : le brief impose que `ordre` reste une interface vide, sans aucune
  logique de contrôle ou d'engagement.
- **Décision** : le code de classe existe (réservé dans le format). Le trait
  `OrderHandler` est vide, sans aucune implémentation. Toute opération `order` reçue est
  rejetée à l'ingestion (`UnsupportedClass`) : ni stockage, ni relais.
- **Alternative écartée** : transporter les `order` de façon opaque. Ce serait de fait
  un canal de commandes sans politique.

## D-012 : choix des crates

- **Statut** : proposée
- **Décision** :
  - `minicbor` : encodeur bas niveau, contrôle total du format (D-004) ;
  - `blake3` (officielle) ;
  - `ed25519-dalek` 2.x avec `verify_strict` et vérification par lot ;
  - `proptest` pour les propriétés, `criterion` pour les mesures ;
  - plus tard : `redb` (stockage pur Rust, format stable depuis 1.0) et `zenoh`.
- **Alternatives écartées** : `ciborium` (pas de déterminisme garanti) ; `ring` (pas
  d'Ed25519 par lot, compilation C/asm plus lourde) ; `sled` (bêta prolongée,
  maintenance incertaine).

## D-013 : ordonnancement strict, héritage de priorité, réserve `Routine`

- **Statut** : proposée
- **Décision** : priorité stricte `Flash` > `Immediate` > `Routine`. Une opération qui
  attend des parents leur transmet sa priorité. `Routine` dispose d'une réserve minimale
  de débit (5 % par défaut, configurable, 0 possible) pour ne pas être affamée
  indéfiniment.
- **Alternative écartée** : la priorité stricte pure, qui affame `Routine`, ou une
  répartition pondérée, qui retarde `Flash`.
- **Point à valider** : la réserve est-elle acceptable pour l'usage visé ?

## D-014 : toolchain Rust stable, cible MSVC sous Windows

- **Statut** : proposée
- **Décision** : `rust-toolchain.toml` sur `stable`, avec `clippy` et `rustfmt`. Édition
  2021 et lints dans le `Cargo.toml` du workspace (`unsafe_code = "forbid"`).
- **Alternative écartée** : la cible GNU sous Windows, moins standard et fragile avec les
  crates contenant du C ou de l'assembleur.

## D-015 : grammaire des noms et correspondance Zenoh

- **Statut** : proposée
- **Décision** : 5 segments `[a-z0-9_-]{1,64}`. La clé Zenoh est le nom sans `/` initial
  (Zenoh interdit `/` en tête, les segments vides et `* $ ? #`). La conversion est
  bijective et testée.
- **Alternative écartée** : accepter l'Unicode ou les majuscules dans les segments.
  Risque d'ambiguïté et de normalisation, octets en plus.

## D-016 : crate `mx-sim` pour la simulation déterministe, distincte de `mx-transport-sim`

- **Statut** : acceptée
- **Contexte** : la tranche 6 doit mesurer la convergence après partition et sous 10, 30
  et 50 % de perte (ARCHITECTURE §6, PLAN tranche 6). Il faut pour cela faire tourner
  plusieurs nœuds complets sur une topologie décrite, avec coupures et charge par classe,
  et pouvoir rejouer à l'identique un cas qui casse. Le cœur sans-IO (D-002) rend ce
  déterminisme possible : le temps et le hasard viennent de l'extérieur. Le tableau §4.1
  ne prévoyait que `mx-transport-sim`, c'est-à-dire une implémentation du port
  `Transport` (D-003), sans endroit pour décrire, exécuter et mesurer une expérience
  multi-nœuds.
- **Décision** :
  - un crate dédié `mx-sim` porte la simulation déterministe : le format des scénarios,
    l'exécuteur et la collecte des mesures ;
  - les scénarios vivent dans `crates/mx-sim/scenarios/*.toml` et sont rejouables par
    graine : même scénario et même graine donnent la même trace et les mêmes mesures ;
  - `mx-transport-sim` reste une simple implémentation du trait `Transport` (perte,
    latence, partitions, débit), sans notion de scénario ;
  - `mx-sim` n'est pas réexporté par la façade `matrix`.
- **Alternatives écartées** :
  - des scénarios dans les `tests/` de `mx-transport-sim` : ce crate devrait alors
    connaître tout le cœur (journal, CRDT, ordonnanceur, garde, réconciliation) pour
    monter des nœuds complets, ce qui mêle deux responsabilités (un adaptateur de
    transport et l'orchestration d'une expérience). De plus, des `tests/` ne sont pas
    réutilisables : ni l'agent de mesures ni un humain ne peuvent relancer un scénario
    avec d'autres graines et en extraire des chiffres hors de `cargo test` ;
  - un dossier `sim/` à la racine du dépôt : il sort de la convention « un crate par
    responsabilité sous `crates/` » (D-003), sépare les scénarios de l'exécuteur qui
    définit leur format (les deux dérivent sans contrôle) et échappe au tableau §4.1, donc
    à la règle de dépendance vérifiée par la CI.
- **Conséquences** :
  - `mx-sim` ne fait pas partie du cœur. Dépendances autorisées : `mx-model`,
    `mx-ports`, les crates du cœur qu'il assemble (`mx-dag`, `mx-crdt`, `mx-sched`,
    `mx-custody`, `mx-sync`), les adaptateurs déterministes (`mx-codec-cbor`,
    `mx-crypto`, `mx-store-mem`, `mx-transport-sim`), plus `serde` et `toml` pour lire
    les scénarios et un générateur pseudo-aléatoire à graine (`rand_chacha` proposé).
    Interdites : `matrix`, `mx-transport-zenoh`, `mx-store-redb`, `mx-adapter-hydris`,
    tout runtime asynchrone (`tokio`), et toute source non déterministe (horloge murale,
    fils d'exécution, aléa du système, itération de `HashMap` à graine aléatoire). La
    règle de dépendance (test `xtask` ou `cargo deny`) est étendue à `mx-sim`.
  - `serde` n'est utilisé que pour lire les fichiers de scénario, jamais pour le format
    sur le fil : pas de conflit avec D-004. Les crates externes ajoutées (`serde`,
    `toml`, `rand_chacha`) complètent la liste de D-012.
  - L'exécuteur possède le temps virtuel et l'unique graine. `mx-transport-sim` ne tire
    pas son propre aléa : il reçoit du code appelant son générateur (ou une graine
    dérivée) et l'instant courant.
  - `mx-sim` apparaît à la tranche 6, avec `mx-sync` et `mx-transport-sim`. Il doit être
    ajouté au tableau §4.1 d'ARCHITECTURE.md (et au schéma du §4) et au livrable de la
    tranche 6 dans PLAN.md. La ligne `matrix` du tableau §4.1 passe de « toutes » à
    « toutes sauf `mx-sim` ».
  - Avant la tranche 9, `matrix` n'existe pas : `mx-sim` assemble lui-même ses nœuds.
    Risque de doublon avec l'assemblage de la façade, à traiter à la revue
    d'architecture de la tranche 9.
  - Les mesures de convergence de la tranche 6 et des suivantes sont produites par des
    scénarios `mx-sim` rejoués sur plusieurs graines ; tout bug trouvé est rapporté avec
    sa graine.
