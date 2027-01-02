# Journal des décisions

Format : contexte, décision, alternative écartée, conséquences.
Statuts : **proposée** (en attente de validation), **acceptée**, **remplacée par D-xxx**.

---

## D-001 : préfixe des crates `mx-`, pas `lattice-`

- **Statut** : acceptée (questions/01, Q2 : l'utilisateur retient `mx-core`, pas `matrix-*`)
- **Contexte** : le dossier s'appelle « Lattice Mesh ». C'est aussi le nom d'un produit
  commercial d'Anduril (Lattice, Lattice Mesh), dans le même domaine. Pour un projet
  publié sous Apache 2.0, le risque de confusion et de conflit de marque est réel.
- **Décision** : nom de travail neutre. Les crates sont préfixées `mx-` (pour « matrix »,
  le nom de la façade imposée), la façade s'appelle `matrix`. Le nom public du projet
  reste à choisir.
- **Alternative écartée** : `lattice-*`, risque de marque.
- **Conséquences** : un renommage plus tard ne touche que les noms de paquets.

## D-002 : cœur sans entrées-sorties (sans-IO), synchrone

- **Statut** : acceptée (validation a posteriori, 2026-12-08) ; complétée par D-129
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

- **Statut** : acceptée (validation a posteriori, 2026-12-08)
- **Contexte** : architecture hexagonale, une crate par responsabilité.
- **Décision** : `mx-model` contient les types, `mx-ports` tous les traits, et chaque
  implémentation vit dans sa propre crate.
- **Alternative écartée** : chaque trait dans la crate de son implémentation principale.
  Les adaptateurs dépendraient alors d'implémentations concrètes.
- **Conséquences** : `mx-ports` change rarement ; c'est le contrat stable.
- **Amendée par D-017** : les types et le codec sont réunis dans `mx-core` ; le codec n'est
  plus un port.

## D-004 : en-tête d'opération en tableau CBOR positionnel

- **Statut** : acceptée (questions/01, Q7)
- **Contexte** : il faut un CBOR déterministe (RFC 8949 §4.2). Les maps imposent le tri
  des clés selon leur encodage. `ciborium`/`serde` ne garantissent pas ce tri.
- **Décision** : l'opération est un tableau CBOR à positions fixes, encodé à la main avec
  `minicbor` (forme préférée la plus courte, longueurs définies, pas de flottant dans
  l'en-tête). Au décodage, on ré-encode et on compare : tout écart est rejeté. Le
  `payload` est une octet-chaîne, ce qui suffit à rendre l'opération canonique quel que
  soit son contenu. Le contenu défini par mx (opérations de registre, deltas CRDT) est
  lui-même en forme canonique (D-021) ; le contenu d'une `obs` écrite par l'hôte est opaque
  (`INTEGRATION.md` §8). *Correction du 2026-11-25 : la version précédente imposait la
  forme canonique à tout contenu, ce qui contredisait `INTEGRATION.md`.*
- **Alternative écartée** : une map CBOR avec clés triées via `serde` + `ciborium`.
  Elle est plus verbeuse sur le fil et ne garantit pas le déterminisme.
- **Conséquences** : le changement de format passe par le champ `version`.

## D-005 : `id` = nom d'entité ; identifiant d'opération = BLAKE3 séparé par domaine

- **Statut** : acceptée (questions/01, Q7) ; amendée par D-087 (SHA-256)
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

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08, D-114)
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

- **Statut** : acceptée (validation a posteriori, 2026-12-08) ; coalescence des `obs` faite en
  tranche 3 (#191)
- **Contexte** : `obs` tolère la perte. Si une observation avait des parents, perdre une
  observation obligerait à la récupérer pour appliquer les suivantes, ce qui contredit
  la sémantique de dernière valeur.
- **Décision** : `obs` a `parents = []`. Seule la dernière observation par entité
  (ordre `(hlc, author)`) est conservée et relayée ; le scheduler coalesce.
- **Alternative écartée** : toutes les classes dans le DAG, avec élagage. Cela fait des
  retransmissions inutiles.
- **Conséquences** : l'historique des `obs` n'est pas conservé par le cœur.

## D-008 : HLC maison sur 64 bits (48 ms + 16 compteur)

- **Statut** : acceptée (questions/01, Q7) ; précisée par D-022 (temps Unix en paramètre) ;
  amendée par D-137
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

- **Statut** : acceptée telle qu'amendée par D-018 (questions/01, Q3 et Q7) : une troisième
  forme, le lot avec preuve, s'ajoute ; la signature unitaire reste la forme par défaut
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

- **Statut** : acceptée (validation a posteriori, 2026-12-08)
- **Contexte** : le brief nomme les classes `obs`, `etat`, `ordre` et impose des
  identifiants en anglais.
- **Décision** : `obs`, `state` et `order` dans les noms et le code. La documentation
  peut dire « état » et « ordre ».
- **Alternative écartée** : `etat` et `ordre` sur le fil. Ce serait un mélange de
  langues dans les identifiants.

## D-011 : classe `order` réservée et rejetée par défaut

- **Statut** : acceptée (validation a posteriori, 2026-12-08) ; rejet de la classe `order` à
  l'ingestion à faire en tranche 3
- **Contexte** : le brief impose que `ordre` reste une interface vide, sans aucune
  logique de contrôle ou d'engagement.
- **Décision** : le code de classe existe (réservé dans le format). Le trait
  `OrderHandler` est vide, sans aucune implémentation. Toute opération `order` reçue est
  rejetée à l'ingestion (`UnsupportedClass`) : ni stockage, ni relais.
- **Alternative écartée** : transporter les `order` de façon opaque. Ce serait de fait
  un canal de commandes sans politique.

## D-012 : choix des crates

- **Statut** : acceptée (questions/01, Q7), corrigée par D-030 (`ed25519-dalek` 3.x au lieu
  de 2.x) ; amendée par D-087 (SHA-256) ; complétée par D-129
- **Décision** :
  - `minicbor` : encodeur bas niveau, contrôle total du format (D-004) ;
  - `blake3` (officielle) ;
  - `ed25519-dalek` 3.x (D-030) avec `verify_strict`, signature par signature (D-079) ;
  - `proptest` pour les propriétés, `criterion` pour les mesures ;
  - plus tard : `redb` (stockage pur Rust, format stable depuis 1.0) et `zenoh`.
- **Alternatives écartées** : `ciborium` (pas de déterminisme garanti) ; `ring` (pas
  d'Ed25519 par lot, compilation C/asm plus lourde) ; `sled` (bêta prolongée,
  maintenance incertaine).

## D-013 : ordonnancement strict, héritage de priorité, réserve `Routine`

- **Statut** : acceptée (questions/04, Q3 : priorité stricte retenue contre le DRR avec
  vieillissement du brief) ; complétée par D-152 ; précisée par D-163 et D-169
- **Décision** : priorité stricte `Flash` > `Immediate` > `Routine`. Une opération qui
  attend des parents leur transmet sa priorité. `Routine` dispose d'une réserve minimale
  de débit (5 % par défaut, configurable, 0 possible) pour ne pas être affamée
  indéfiniment.
- **Alternative écartée** : la priorité stricte pure, qui affame `Routine`, ou une
  répartition pondérée, qui retarde `Flash`. Écarté aussi (questions/04, Q3) : un Deficit
  Round Robin par priorité avec vieillissement, demandé par le brief. Sur un lien de
  1 kbit/s, une trame de 200 o occupe 1,6 s : un tour de quantum ajouté devant un `Flash`
  se compte en secondes, et le vieillissement peut faire passer une vieille `Routine`
  devant un `Immediate`.
- **Conséquences** : la réserve se mesure en tranche 5. Si la mesure montre une famine de
  `Routine`, un vieillissement de `Routine` seule, sans jamais passer devant `Flash`, reste
  possible par une nouvelle décision.

## D-014 : toolchain Rust stable, cible MSVC sous Windows

- **Statut** : acceptée (validation a posteriori, 2026-12-08) ; amendée par D-207
- **Décision** : `rust-toolchain.toml` sur `stable`, avec `clippy` et `rustfmt`. Édition
  2021 et lints dans le `Cargo.toml` du workspace (`unsafe_code = "forbid"`).
- **Alternative écartée** : la cible GNU sous Windows, moins standard et fragile avec les
  crates contenant du C ou de l'assembleur.
- **Précisée par D-076** : une toolchain nightly sert au fuzzing seulement, hors CI.

## D-015 : grammaire des noms et correspondance Zenoh

- **Statut** : acceptée (questions/01, Q7) ; la cellule `_mx` est réservée (D-029)
- **Décision** : 5 segments `[a-z0-9_-]{1,64}`. La clé Zenoh est le nom sans `/` initial
  (Zenoh interdit `/` en tête, les segments vides et `* $ ? #`). La conversion est
  bijective et testée.
- **Alternative écartée** : accepter l'Unicode ou les majuscules dans les segments.
  Risque d'ambiguïté et de normalisation, octets en plus.
- **Précisée par D-049** : la clé Zenoh d'une entité ne sert pas à publier les trames ; le
  transport Zenoh publie sous une expression de clé par destination.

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
- **Amendée par D-017** : dans les dépendances autorisées de `mx-sim`, `mx-model` et
  `mx-codec-cbor` sont remplacés par `mx-core`.
- **Précisée par D-055, D-057 et D-065** : `mx-transport-sim` gère plusieurs liens par
  paire et des fenêtres de disponibilité, trois scénarios de référence sont commités dès la
  tranche 6 (D-055) ; `mx-sim` lit ses compteurs dans `mx-metrics` (D-057) ; il assemble ses
  nœuds avec `mx-engine`, ce qui lève le risque de doublon avec la façade (D-065).

---

## D-017 : `mx-core` réunit les types du domaine et leur codec ; le codec n'est plus un port

- **Statut** : acceptée (questions/01, Q2, option C ; recommandation de l'architecte non
  suivie) ; maintenue à la revue post-T3 (D-129)
- **Contexte** : la demande nomme « matrix-core » le crate des types et du CBOR canonique.
  Le découpage de la tranche 0 séparait `mx-model` (types, sans dépendance) et
  `mx-codec-cbor` (implémentation du port `Codec` avec `minicbor`). L'utilisateur choisit
  de les fusionner. Le préfixe `mx-` est conservé (D-001) et les noms de types aussi
  (`EntityName`, `DataClass`, `Operation`, `Hlc`, `Priority`, plus `Envelope`).
- **Décision** :
  - le crate `mx-core` remplace `mx-model` et `mx-codec-cbor` : types du domaine,
    validation (noms, HLC), encodage et décodage canoniques de l'`Operation` et de
    l'`Envelope` (D-004, D-019), encodeur canonique de valeurs génériques (D-021), erreurs
    de décodage (`CodecError` quitte `mx-ports`) ;
  - le trait `Codec` est retiré de `mx-ports`. Un port implémenté par `mx-core` créerait un
    cycle (`mx-ports` dépend de `mx-core`), et sa seule raison d'être, isoler `minicbor` du
    cœur, disparaît. Il n'y avait de toute façon qu'une implémentation légitime par
    réseau, puisque le format définit l'`OpId` (D-005). L'encodage devient des fonctions de
    `mx-core` ;
  - dépendances externes admises dans `mx-core` : `minicbor` et `thiserror`, rien d'autre.
- **Alternative écartée** : garder `mx-model` sans dépendance et `mx-codec-cbor` à part
  (recommandation de l'architecte). Elle évitait que chaque crate du cœur tire `minicbor`,
  mais l'utilisateur préfère un seul crate pour le modèle et son format.
- **Conséquences** :
  - tout crate qui dépend des types tire `minicbor`. La règle de dépendance (ARCHITECTURE
    §4.1, test `xtask` ou `cargo deny`) l'admet explicitement : `minicbor` est sans
    entrées-sorties et ne lie le cœur ni à Zenoh, ni à HYDRIS, ni à un stockage, ni à un
    runtime. La règle passe d'une liste de crates internes autorisés à une liste blanche de
    crates externes par crate du cœur ;
  - le workspace garde 18 crates : `mx-model` et `mx-codec-cbor` disparaissent, `mx-core` et
    `mx-registry` (D-026) apparaissent ;
  - le moteur n'est plus générique sur un `Codec` : il appelle `mx-core` directement ;
  - `mx-core` porte deux sujets proches (les types et leur forme sur le fil). Si le crate
    grossit au point de mélanger d'autres responsabilités (par exemple des formats de
    deltas CRDT), la revue d'architecture de la tranche 3 réexaminera son découpage.
- **Amendée par D-035** : la règle de dépendance est vérifiée par un crate `xtask` à la
  racine, outil de développement hors du cœur et hors de l'architecture. Le workspace
  compte 19 crates : les 18 crates de l'architecture (sous `crates/`) et `xtask`. La liste
  blanche exacte est celle de D-035.

## D-018 : trois formes de signature ; l'unitaire par défaut ; la preuve sert au relais

- **Statut** : acceptée (questions/01, Q3) ; complétée par D-147
- **Contexte** : D-009 prévoyait la signature unitaire et le lot entier. La demande ajoute
  une preuve d'inclusion par opération. Estimation pour une `obs` (la mesure fera foi) :
  ≈ 142 o de surcoût en unitaire ; en lot avec preuve ≈ 275 o au pire pour N = 10 et
  ≈ 340 o pour N = 50 ; en lot entier ≈ 80 o pour N = 10, mais 10 opérations remplissent
  environ 6 trames de 200 o. Le risque R-2 (relayer seule une opération reçue en lot) était
  ouvert.
- **Décision** :
  - trois formes d'enveloppe (D-019) : **signature unitaire** (Ed25519 sur le contexte de
    l'opération et son `OpId`), **lot entier** (les N opérations et la signature de leur
    racine de Merkle ; le récepteur recalcule la racine), **lot avec preuve** (une opération,
    sa preuve d'inclusion, sa position, N et la signature de la racine) ;
  - la forme par défaut sur le fil reste l'unitaire, tant qu'une mesure ne justifie pas
    autre chose ;
  - un nœud qui reçoit un lot entier calcule lui-même la preuve de chaque opération et la
    conserve : il peut ensuite relayer chaque opération seule, en forme lot avec preuve,
    sans re-signer. R-2 est résolu ainsi ;
  - les trois formes sont mesurées côte à côte (D-033).
- **Alternative écartée** : le lot avec preuve comme forme par défaut. Il coûte environ
  deux fois plus d'octets par opération pour N ≥ 10, sur des liens où l'octet est la
  ressource la plus rare. Écartée aussi : D-009 seule, sans preuve, qui laissait R-2 ouvert.
- **Conséquences** : l'opération vérifiée conserve sa forme d'attestation (signature
  unitaire, ou preuve et signature de racine) pour pouvoir être relayée ; le `Store`
  (tranche 3) la stocke. Une opération reçue en lot entier peut donc être stockée et
  relayée seule. Types exacts : D-041 ; disposition sur le fil : D-040.

## D-019 : enveloppe versionnée, distincte de la version de l'opération

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/01, tranché sans question
  ; répond à la demande d'une « Envelope versionnée »)
- **Contexte** : il faut une unité sur le fil qui porte l'opération (ou le lot) et son
  attestation, sous trois formes (D-018), et qui puisse évoluer.
- **Décision** :
  - l'`Envelope` est un tableau CBOR canonique `[version d'enveloppe, forme, …]`, la suite
    dépendant de la forme ; version 1 au départ ;
  - la version d'enveloppe est distincte de `Operation.version`. Celle de l'opération entre
    dans l'`OpId` et change avec le contenu de l'opération ou le hachage (R-9) ; celle de
    l'enveloppe change avec la forme ou l'algorithme de signature ;
  - toutes les opérations d'un lot ont le même auteur, qui est le signataire de la racine ;
    un lot mêlant plusieurs auteurs est rejeté ;
  - les messages signés sont séparés par domaine : un contexte pour la signature unitaire,
    un autre pour la racine de lot (D-020). Les contextes portent la version (`mx/v1/…`).
- **Alternative écartée** : une seule version, celle de l'opération. Changer la forme de
  signature changerait alors l'`OpId` de toutes les opérations, sans raison.
- **Conséquences** : 1 octet de plus par enveloppe. L'enveloppe n'est pas hachée : une
  altération de sa version ou de sa forme fait échouer le décodage ou la vérification.

## D-020 : arbre de Merkle écrit par nous, structure RFC 9162, avec preuves

- **Statut** : acceptée (questions/01, Q3 ; P-4 acceptée, étendue aux preuves) ; amendée par D-087
  (SHA-256)
- **Contexte** : le lot entier et le lot avec preuve (D-018) demandent une racine et des
  preuves d'inclusion. La séparation de domaine et la règle du nœud impair font partie du
  format.
- **Décision** :
  - arbre de la RFC 9162 (§2.1) : un sous-arbre de n feuilles se découpe à la plus grande
    puissance de 2 strictement inférieure à n ; aucun nœud n'est dupliqué ;
  - feuille = BLAKE3 de l'`OpId` sous un contexte « feuille » ; nœud = BLAKE3 de la
    concaténation des deux fils sous un contexte « nœud » (`derive_key`, contextes
    distincts de celui de l'`OpId`) ;
  - la preuve d'inclusion suit la RFC 9162 (§2.1.3) : position de la feuille, N, et les
    hachages frères ; sa longueur est au plus ⌈log₂ N⌉ ;
  - la signature de la racine couvre le contexte de racine, N et la racine ;
  - environ 100 lignes dans `mx-crypto`, testées par vecteurs de référence et proptest
    (toute preuve produite se vérifie ; toute preuve altérée échoue).
- **Alternative écartée** : `rs_merkle`. Une dépendance pour une structure qui fait partie
  du format ; la règle du nœud impair et la séparation de domaine doivent rester dans notre
  code. Écartée aussi : la duplication du nœud impair, ambiguë (deux lots différents, même
  racine : CVE-2012-2459).
- **Conséquences** : la taille d'une preuve dépend de la position dans le lot ; les mesures
  en rapportent la médiane et le maximum.

## D-021 : forme canonique des valeurs génériques, dans `mx-core`

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/01, tranché sans question
  ; répond à « même valeur, mêmes octets quel que soit l'ordre d'insertion ») ; complétée par D-050
- **Contexte** : l'en-tête est un tableau positionnel (D-004) ; l'ordre d'insertion ne
  concerne que les maps des contenus définis par mx (registre maintenant, deltas CRDT à la
  tranche 4).
- **Décision** :
  - `mx-core` fournit un type de valeur CBOR et son encodage canonique : entiers, octets,
    texte, tableaux, maps, booléens, `null` ; ni flottants ni étiquettes ;
  - les clés de map sont triées selon l'ordre lexicographique de leur encodage (RFC 8949
    §4.2.1) ; clés en double rejetées ; au décodage, toute entrée qui ne se ré-encode pas à
    l'identique est rejetée ;
  - proptest : une même map construite dans n'importe quel ordre d'insertion donne les
    mêmes octets ; aller-retour ; rejet du non canonique ;
  - le contenu d'une `obs` écrite par l'hôte reste opaque (D-004 corrigée).
- **Alternative écartée** : `ciborium` avec des `BTreeMap`. L'ordre de `BTreeMap` (ordre
  des valeurs Rust) n'est pas l'ordre des encodages exigé par la RFC, et le décodeur accepte
  le non canonique.
- **Conséquences** : pas de flottant dans les contenus définis par mx ; une grandeur
  physique s'y écrit en entier à l'échelle fixée (par exemple des millimètres).

## D-022 : l'HLC reçoit le temps Unix en paramètre

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/01, tranché sans question
  ; précise D-008) ; amendée par D-137
- **Contexte** : le cœur ne lit aucune horloge (D-002). L'HLC a besoin du temps physique
  (millisecondes Unix), alors que `Millis` est un temps local monotone qui ne circule pas.
- **Décision** : un type distinct, `UnixMillis`, porte le temps physique ; les fonctions de
  l'HLC (écriture locale, réception) le reçoivent en paramètre. Le plafond de dérive est un
  paramètre (5 000 ms par défaut, `INTEGRATION.md` §4) : un HLC reçu au-delà de
  `maintenant + dérive` est rejeté (R-7). Proptest : monotonie stricte des HLC produits,
  y compris quand le temps physique recule.
- **Alternative écartée** : réutiliser `Millis` pour les deux temps. On confondrait un
  temps qui voyage et s'ordonne entre nœuds avec un temps local d'échéance.
- **Conséquences** : le pilote (façade, `mx-sim`) fournit deux temps ; dans `mx-sim`, tous
  deux sont virtuels.

## D-023 : codes sur le fil des classes et des priorités

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/01, tranché sans question)
- **Décision** : classes `obs` = 0, `state` = 1, `order` = 2 ; priorités `Routine` = 0,
  `Immediate` = 1, `Flash` = 2. Tout code inconnu est rejeté au décodage. La classe de
  l'opération doit être égale au segment de classe de son nom, sinon l'opération est
  rejetée.
- **Alternative écartée** : déduire la classe du seul nom et retirer le champ (1 octet
  gagné). C'est un levier de la tranche 2 (D-034), pas un changement de cette tranche.

## D-024 : vérification groupée, avec les contrôles de la vérification stricte

- **Statut** : remplacée par D-079 (questions/01, tranché sans question ; parade de R-4).
- **Contexte** : `verify_batch` d'`ed25519-dalek` est plus rapide mais n'applique pas les
  contrôles de `verify_strict` (clés et points `R` d'ordre faible).
- **Décision** : clés faibles refusées (à l'enrôlement, D-026, et à la vérification) ;
  points `R` d'ordre faible refusés avant la vérification groupée ; si le groupe échoue,
  repli en `verify_strict` signature par signature pour isoler la fautive. Un test vérifie
  qu'aucune signature refusée par `verify_strict` n'est acceptée par la vérification
  groupée.
- **Alternative écartée** : `ed25519-zebra` (règles ZIP-215). Gardée en solution de repli
  si la parade ne suffit pas.
- **Conséquences** : la vérification groupée et la signature par lots (D-018) sont deux
  choses distinctes : la première vérifie ensemble plusieurs signatures unitaires, la
  seconde signe une seule racine pour plusieurs opérations.
  Reste en vigueur : clés faibles refusées, à l'enrôlement (D-026) et à la vérification.

## D-025 : `VerifiedOp` construit par un constructeur explicite et surveillé

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/01, tranché sans
  question) ; complétée par D-217
- **Contexte** : seul `VerifiedOp` entre dans le `Store` (P-6). `mx-core` ne peut pas
  dépendre de `mx-crypto` (cycle) : il ne peut pas réserver la construction à la
  vérification par la visibilité Rust.
- **Décision** : le constructeur public s'appelle `VerifiedOp::assume_verified` et sa
  documentation dit l'engagement pris. Le test de règle de dépendance vérifie qu'il n'est
  appelé que par `mx-crypto` et par du code de test. Ce contrôle est fait par `xtask`
  (D-035).
- **Alternative écartée** : définir `VerifiedOp` dans `mx-crypto`. `mx-ports` dépendrait
  alors d'une bibliothèque cryptographique.
- **Conséquences** : à la tranche 7, un `Store` persistant qui relit son propre journal
  devra soit revérifier, soit être ajouté à la liste des appelants autorisés : à décider à
  ce moment.

## D-026 : registre de clés, bibliothèque pure dans le crate `mx-registry`

- **Statut** : acceptée (questions/01, Q1 ; crate tranché sans question) ; complétée par D-153,
  D-174 et D-176
- **Contexte** : il faut pouvoir exclure la clé d'un nœud perdu ou capturé (R-8, Q-1). Le
  rejet effectif à la réception demande le journal (tranche 3) et le recalcul des CRDT
  (tranche 4).
- **Décision** :
  - un crate du cœur, `mx-registry`, sans entrées-sorties, dépendant de `mx-core` et de
    `mx-crypto` ; `mx-crypto` reste limité aux primitives ;
  - le registre est l'ensemble des enrôlements et des révocations valides. Il ne fait que
    croître, et sa fusion est une union : commutative, associative, idempotente (proptest :
    même état final quel que soit l'ordre de réception) ;
  - **révocation définitive** : une clé révoquée ne peut pas être réenrôlée, il faut une
    nouvelle clé ;
  - une seule requête dans cette tranche : « la clé K est-elle autorisée pour une opération
    d'HLC h ? ». Réponse oui si et seulement si les deux conditions suivantes tiennent :
    K a au moins un enrôlement valide (D-027) ; K n'a aucune révocation valide, ou h est
    inférieur ou égal à son horizon de révocation (D-028). Une clé d'administration n'est
    autorisée que pour les opérations de registre (D-027, D-029) ;
  - enrôlement binaire, par théâtre ; les droits par préfixe relèvent de la politique
    d'accès (port `AccessPolicy`, tranche 5) ;
  - clés faibles refusées à l'enrôlement (D-024) ;
  - les clés d'administration sont passées en paramètre ; leur lecture dans la
    configuration arrive avec la façade (tranche 9) ;
  - le registre ne contient aucune logique de commandement ; la classe `order` reste vide
    (D-011).
- **Alternatives écartées** : le registre dans `mx-crypto` (deux responsabilités dans un
  crate) ; tout reporter en tranche 5 (R-8 reste ouvert, et le format de la révocation non
  testé).
- **Conséquences** : le branchement dans le moteur (rejet à la réception, retrait de la
  fusion) se fait aux tranches 3 à 5 ; d'ici là, la requête n'a que des tests unitaires et
  des propriétés.

## D-027 : ancre de confiance : clés d'administration listées dans la configuration

- **Statut** : acceptée (questions/01, Q4) ; amendée par D-135 ; complétée par D-175
- **Contexte** : il faut des clés dont les opérations de registre font foi, dans un réseau
  partitionné pendant des jours où un nœud peut être capturé.
- **Décision** :
  - l'ancre de confiance est une liste de clés d'administration, fixée par la
    configuration de chaque nœud. Chacune suffit seule pour enrôler et pour révoquer ;
  - les clés d'administration sont distinctes des clés de nœud et tenues hors des nœuds
    exposés. Elles ne signent que des opérations de registre ;
  - une révocation signée par une clé d'administration de l'ancre compte toujours, même si
    son auteur est lui-même révoqué : les révocations ne dépendent de rien, ce qui évite
    toute évaluation circulaire. Deux clés d'administration qui se révoquent
    mutuellement sont donc toutes deux révoquées ;
  - un enrôlement ne compte que si son auteur n'est pas révoqué à son HLC (même règle
    d'horizon que pour les autres opérations, D-028) ;
  - ajouter une clé d'administration demande de reconfigurer les nœuds.
- **Alternatives écartées** : une clé racine unique (point unique de perte et de capture) ;
  un seuil k sur n (réunir k signatures à travers une partition empêche une révocation
  urgente ; peut venir plus tard par une nouvelle version) ; pas d'ancre (un seul nœud
  capturé peut enrôler des clés fantômes ou révoquer tout le monde).
- **Conséquences** : une clé d'administration capturée peut révoquer toutes les autres ;
  l'échec est fermé (le réseau refuse plus, il n'accepte pas plus). La révocation d'une
  clé d'administration invalide les enrôlements qu'elle a signés au-delà de son horizon : les
  nœuds concernés perdent leur autorisation s'ils n'ont pas d'autre enrôlement valide.

## D-028 : horizon de révocation

- **Statut** : acceptée (questions/01, Q5) ; précisée par D-138 ; complétée par D-153, D-164,
  D-174 et D-175 ; amendée par D-234
- **Contexte** : une clé capturée peut signer des opérations antidatées : l'HLC n'est pas
  une preuve de date. La règle doit donner le même résultat sur tous les nœuds, quel que soit
  l'ordre de réception.
- **Décision** :
  - une révocation porte un **horizon de révocation**, un HLC choisi par l'administrateur.
    Les opérations de la clé d'HLC inférieur ou égal à l'horizon restent valides ; toutes
    les autres sont rejetées partout, y compris celles déjà reçues ;
  - horizon 0 = **coupure totale** ;
  - si une clé reçoit plusieurs révocations, l'horizon retenu est le plus petit : la règle
    reste commutative et idempotente.
- **Alternatives écartées** : la coupure totale sans choix (perte des données légitimes
  écrites avant la capture ; reste possible avec l'horizon 0) ; l'ordre de réception local
  (non convergent) ; la coupure causale (ne couvre pas les `obs`, plus complexe ; pourra
  compléter l'horizon si l'antidatage sous l'horizon pose problème).
- **Conséquences** :
  - l'antidatage reste possible sous l'horizon : l'administrateur le choisit prudent
    (dernier contact sûr avec le nœud) ;
  - une opération `state` déjà fusionnée peut devoir être retirée : les CRDT (tranche 4)
    doivent pouvoir être recalculés depuis le journal en excluant les opérations d'un
    auteur au-delà de son horizon. Les opérations exclues restent dans le journal pour
    l'intégrité du DAG, sans entrer dans la fusion ;
  - une opération d'une clé révoquée au-delà de l'horizon n'est pas relayée.
- **Précisée par D-074** : l'horizon 0 coupe aussi une opération d'HLC 0.

## D-029 : nommage des opérations de registre, cellule réservée `_mx`

- **Statut** : acceptée (questions/01, Q6) ; amendée par D-129 ; complétée par D-174
- **Contexte** : une opération de registre est une opération : il lui faut un nom d'entité
  (D-015), une classe et une priorité. Elle ne doit jamais être perdue et doit circuler en
  premier.
- **Décision** :
  - nom : `/{theatre}/_mx/state/key/{clé publique en hexadécimal minuscule, 64
    caractères}`, une entité par clé ; l'enrôlement et la révocation de cette clé sont des
    opérations de cette entité ;
  - classe `state` (DAG, garde et réconciliation sans code spécifique), priorité `Flash` ;
  - contenu en forme canonique (D-021) : l'enrôlement, ou la révocation avec son horizon ;
    disposition exacte fixée par D-043 et par les vecteurs de référence de la tranche ;
  - la cellule `_mx` est réservée : une écriture de l'hôte sous `_mx` est refusée, comme
    `order` ; seule une clé d'administration de l'ancre peut être auteur d'une opération
    sous `_mx`.
- **Alternatives écartées** : une seule entité de registre par théâtre (toutes les écritures
  concurrentes de registre dans un DAG) ; une nouvelle classe système (une quatrième classe
  dans D-010 et un cas particulier dans chaque composant).
- **Amendée par D-098** : le nom porte l'empreinte de la clé sur 64 bits, plus la clé
  complète, pour tenir dans les 40 o de D-092.
- **Conséquences** : un nom d'environ 83 octets, acceptable pour des opérations rares. Le
  registre est propre à un théâtre ; un registre commun à plusieurs théâtres est hors
  périmètre.

## D-030 : `ed25519-dalek` 3.x (P-5)

- **Statut** : acceptée (questions/01, Q7)
- **Contexte** : D-012 retenait la 2.x ; la 3.0.0 est publiée (vérifié le 2026-11-25).
- **Décision** : `ed25519-dalek` 3.x, fonctionnalité `zeroize` (la fonctionnalité `batch`
  n'est pas utilisée, D-079).
- **Alternative écartée** : la 2.x, qui imposerait une migration.
- **Conséquences** : exige Rust 1.85 au moins (D-032). Le comportement de `verify_batch`
  décrit par D-024 a été vérifié dans le source de la 3.0.0 ; D-079 en tire la conséquence
  (vérification stricte une à une).

## D-031 : ports affinés (P-6), sans le port `Codec`

- **Statut** : acceptée (questions/01, Q7), avec le retrait de `Codec` (D-017) ; amendée par
  D-129
- **Décision** : les ports de `mx-ports` suivent `docs/ARCHITECTURE.md` §4.2 : temps passé
  en paramètre, budgets d'octets explicites, `Store` qui reçoit et rend des `VerifiedOp`,
  `Scheduler::promote`, `CustodyPolicy` avec `now: Millis`, `Reconciler` qui reçoit le
  `Store` et le budget, `Adapter::poll_write`. Le port `Codec` et `CodecError` quittent
  `mx-ports` (D-017).
- **Alternative écartée** : l'esquisse initiale des ports (horloge lue dans le cœur, pas de
  budget, `Store` sans invariant de vérification).
- **Conséquences** : `mx-ports` est figé à la fin de la tranche 1 ; `Signer` y reste,
  implémenté par `mx-crypto`.
- **Précisée par D-036 et D-045** : `Signer::node_id` devient `Signer::public_key() ->
  PublicKey` (D-036). « Figé » veut dire (D-045) : `Display` et `std::error::Error`
  (`thiserror`) sur les erreurs ; documentation alignée (`Signer::sign` signe aussi la
  racine d'un lot, `Outgoing.bytes` est une enveloppe encodée, `OpMeta.encoded_len` compte
  l'enveloppe entière) ; tout changement ultérieur des ports passe par une décision D-NNN.
- **Précisée par D-046** : le budget reçu (`budget_bytes`) et la borne de `Frame` sont le
  budget de trame, en-têtes de transport non compris ; aucune signature ne change, seule la
  documentation de `Frame` et de `TransportError::FrameTooLarge` est alignée.
- **Précisée par D-051** : le gel est maintenu malgré les ajouts du brief v2 ; chaque ajout
  aux ports passe par une décision dans la tranche qui en a besoin.

## D-032 : `rust-version` 1.90, édition 2021 (P-8)

- **Statut** : acceptée (questions/01, Q7)
- **Décision** : `rust-version = "1.90"` dans le workspace ; édition 2021 conservée
  (D-014).
- **Alternative écartée** : l'édition 2024, sans bénéfice pour cette tranche ; la migration
  reste mécanique (`cargo fix --edition`).
- **Conséquences** : 1.90 est imposé par `redb` 5 (tranche 7) ; `ed25519-dalek` 3 demande
  1.85.

## D-033 : format v1 provisoire ; mesure du surcoût par opération

- **Statut** : acceptée (questions/01, Q8) ; complétée par D-037
- **Contexte** : estimation en signature unitaire : ≈ 142 o de surcoût pour une `obs` sans
  parent, ≈ 179 o pour un `state` à un parent (auteur 34 o, signature 66 o, nom 23 à 26 o,
  HLC 9 o, 34 o par parent). Une `obs` de 64 o (≈ 206 o) ou un `state` de 32 o (≈ 211 o) ne
  tiennent pas dans une trame de 200 o.
- **Décision** :
  - cette tranche mesure et rapporte, sans toucher au format, marqué « v1 provisoire » ;
  - la mesure est jugée mauvaise si une `obs` dont le contenu fait 64 o ne tient pas dans
    une trame de 200 o en signature unitaire ;
  - protocole : deux opérations de référence, une `obs` sans parent
    (`/t1/c42/obs/track/7f3a`) et un `state` à un parent (`/t1/c42/state/track/7f3a`), HLC
    d'une date de 2026 ; contenus de 32, 64 et 256 o ; signature unitaire, lot entier et lot
    avec preuve pour N = 1, 10, 50. Surcoût = octets de l'enveloppe moins octets du
    contenu ; pour le lot entier, part de l'enveloppe ramenée à une opération ; pour la
    preuve, médiane et maximum sur les positions. Chaque ligne indique si l'opération tient
    dans 200 o. En complément : µs par opération en signature et en vérification
    (unitaire, groupée, par lot) ;
  - résultats dans `docs/RESULTATS.md`, créé par l'agent de mesures.
- **Alternatives écartées** : traiter les leviers dans cette tranche (déjà la plus grosse du
  plan) ; relever l'hypothèse de trame sans mesure ; reporter les leviers à la tranche 6
  (trois tranches bâties sur un format qui ne tient pas dans une trame).
- **Conséquences** : tant que le format est « v1 provisoire », il peut changer sans
  compatibilité ; il est figé à la fin de la tranche des leviers (D-034).
- **Complétée par D-037** : ligne de base, statistiques et emplacement du code de mesure.
- **Amendée par D-046 et D-047** : les « 200 o » sont le budget de trame, en-têtes de
  transport non compris (D-046) ; « tenir dans une trame » veut dire enveloppe d'au plus
  196 o (D-047). Le seuil devient : la mesure est mauvaise si l'enveloppe d'une `obs` de
  64 o en signature unitaire dépasse 196 o ; chaque ligne indique si l'enveloppe tient au
  sens de D-047.
- **Amendée par D-080** : la cible de la tranche 2 ajoute un `state` à 2 parents de 32 o.

## D-034 : découpage : tranche 1 = modèle, codec, crypto et registre ; tranche 2 = leviers de surcoût

- **Statut** : acceptée (questions/01, Q1, Q8 et tranché sans question)
- **Contexte** : la demande couvre les tranches 1 et 2 du plan, plus le cœur du registre
  prévu en tranche 5. Q8 insère une tranche consacrée au surcoût avant le journal
  (tranche 3). Des décisions et des risques citent les numéros de tranche actuels.
- **Décision** :
  - la **tranche 1** livre `mx-core` (types, validation, HLC, codec, forme canonique),
    `mx-crypto` (`OpId`, signature unitaire, vérification stricte et groupée, lots et
    preuves) et `mx-registry`, avec la mesure de D-033 ;
  - la **tranche 2** devient « leviers de surcoût » : à partir des chiffres de la
    tranche 1, choix et mise en œuvre des leviers (index court d'auteur attribué par le
    registre, théâtre et cellule implicites, auteur mis en facteur dans un lot, champ de
    classe redondant…), puis gel du format v1 ;
  - aucune autre tranche n'est renumérotée ; la politique d'accès par préfixe reste en
    tranche 5 ; les revues d'architecture restent après les tranches 3, 6 et 9.
- **Alternative écartée** : renuméroter toutes les tranches ; les références existantes
  (D-016, R-1 à R-13) deviendraient fausses.
- **Conséquences** : `docs/PLAN.md` (tableau §1, R-1, R-2, R-8) et `docs/ARCHITECTURE.md`
  (§3.2, §4, §4.1, §4.2) sont à mettre à jour (fait aux commits 5550ff9 et 5d98e86 ; restes
  relevés en passe pré-PRD, questions/02).
- **Précisée par D-045** : critères de fin de la tranche 1.
- **Précisée par D-048** : la tranche 2 comprend un essai jetable de mesure de l'en-tête
  Zenoh, qui bloque l'issue de gel du format.
- **Amendée par D-085, D-086 et D-094** : l'index d'auteur devient une empreinte de clé ;
  théâtre et cellule implicites et auteur mis en facteur dans un lot sont abandonnés.
- **Amendée par D-052** : tranches 11, 13, 14 et 15 ajoutées, tranche 7 élargie, numéro 12
  inutilisé ; l'ordre d'exécution ne suit plus les numéros, et les revues d'architecture se
  comptent en tranches réalisées, plus après les tranches 3, 6 et 9.

---

## D-035 : règle de dépendance vérifiée par un crate `xtask`, liste blanche et liste noire

- **Statut** : acceptée (questions/02, Q1) ; amendée par D-121 ; complétée par D-129 et D-183
- **Contexte** : D-017 fait de la règle de dépendance une liste blanche de crates externes
  par crate du cœur ; D-025 demande de contrôler les appelants de
  `VerifiedOp::assume_verified`. `cargo deny` ne sait pas faire ce second contrôle et
  demande un outil installé sur chaque poste. La liste blanche d'ARCHITECTURE §4.1 était
  incomplète (`thiserror`, dépendances de test) et ne disait pas si elle portait sur les
  dépendances directes ou sur tout l'arbre.
- **Décision** :
  - un crate `xtask`, à la racine du dépôt (`xtask/`, hors de `crates/`), non publié,
    **outil de développement** : il n'appartient ni au cœur ni à l'architecture et n'est
    dépendance d'aucun crate. `scripts/ci.sh` et `scripts/ci.ps1` l'appellent
    (`cargo run -p xtask -- check-deps`) ;
  - à partir de `cargo metadata`, il vérifie :
    1. les dépendances **directes normales** de chaque crate du cœur contre la liste
       blanche ci-dessous ;
    2. les dépendances **de test** contre la liste blanche de test ;
    3. l'**arbre complet** de chaque crate du cœur contre une liste noire : `tokio`,
       `async-std`, `zenoh*`, `redb`, `sled`, `rocksdb`, tout crate HYDRIS, `getrandom` ;
    4. les appels à `assume_verified` hors de `crates/mx-crypto/src` et hors du code de
       test (`tests/`, `benches/`, modules `#[cfg(test)]`) ;
  - liste blanche de la tranche 1 (dépendances directes normales) :

    | Crate | Internes | Externes |
    |---|---|---|
    | `mx-core` | — | `minicbor`, `thiserror` |
    | `mx-ports` | `mx-core` | `thiserror` |
    | `mx-crypto` | `mx-core`, `mx-ports` | `blake3`, `ed25519-dalek` (`fast`, `zeroize`), `thiserror` |
    | `mx-registry` | `mx-core`, `mx-crypto` | `thiserror` |

  - dépendances de test : `proptest` partout ; `criterion` dans `mx-crypto` seulement.
  - *Amendement du 2026-11-26 (relecture de la PR #20, choix de l'utilisateur)* :
    - **features** : quand la liste blanche nomme des features entre parenthèses,
      `default-features = false` est obligatoire et seules les features listées une à une
      sont permises ; toute autre feature, explicite ou par défaut, est refusée ;
    - **`fast`** est autorisée pour `ed25519-dalek` : elle active les tables précalculées
      de `curve25519-dalek`, sans lesquelles génération de clé et signature sont nettement
      plus lentes et la mesure D-037 serait pessimiste. C'est du calcul pur (ni
      entrée-sortie, ni `getrandom`) ; son coût est de quelques dizaines de Kio de tables
      statiques. `docs/RESULTATS.md` indiquera les features utilisées pour la mesure
      D-037 ;
    - **`build-dependencies`** : celles des crates du cœur sont soumises à la même liste
      blanche que les dépendances directes normales (choix validé en relecture).
- **Alternatives écartées** : `cargo deny` plus un script pour D-025 (outil externe, règle
  en deux langages) ; un test d'intégration dans `mx-core` (responsabilité étrangère au
  crate).
- **Conséquences** :
  - le workspace compte 19 crates, dont 18 d'architecture (D-017 amendée) ; `members`
    du `Cargo.toml` racine ajoute `xtask` ;
  - `xtask` peut dépendre de crates externes de lecture (`cargo metadata`, JSON) sans
    toucher au cœur ;
  - un crate des tranches suivantes ajoute sa ligne à la liste blanche quand il déclare sa
    première dépendance ; un crate externe nouveau dans le cœur demande une décision
    D-NNN ;
  - `getrandom` en liste noire : aucun aléa du système dans le cœur (D-002, D-044).
- **Précisée** (relectures des PR #25 à #27, issue #28) :
  - la liste noire porte sur l'arbre des dépendances **normales et de construction** ; les
    arêtes de test n'y entrent pas. `proptest` tire `getrandom` : c'est admis, puisque le
    code de test ne fait pas partie du cœur livré ;
  - dans un crate du cœur, `include!` et `#[path]` hors du code de test sont refusés : le
    contrôle des appelants de `assume_verified` ne lit pas un fichier inclus ou déplacé. Du
    code généré par un build script (`include!(concat!(env!("OUT_DIR"), …))`) est donc
    refusé aujourd'hui ; s'il devient nécessaire, il faudra un amendement de cette décision
    qui dise comment le contrôle le lit.

## D-036 : `PublicKey` pour l'auteur et le signataire, `NodeId` pour le voisin

- **Statut** : acceptée (questions/02, Q2)
- **Contexte** : `author` était typé `NodeId` et le glossaire disait « clé de nœud =
  `NodeId` ». D-027 rend les clés d'administration distinctes des clés de nœud ; ce sont
  elles qui signent les opérations de registre (D-029). Un même nom désignait donc deux
  choses. `mx-ports` est figé à la fin de la tranche 1 (D-031).
- **Décision** :
  - `mx-core` définit `PublicKey` (32 octets) : toute clé publique Ed25519, de nœud ou
    d'administration. `Operation.author`, le registre (clés enrôlées, révoquées, ancre)
    et la vérification utilisent `PublicKey` ;
  - `Signer::node_id()` devient `Signer::public_key() -> PublicKey` ;
  - `NodeId` désigne un **voisin** (un nœud vu du réseau) : émetteur de
    `Transport::poll_recv`, `Destination::Peer`, `CustodyPolicy`, `Reconciler`. Un nœud a
    pour identité `NodeId(sa PublicKey)`.
- **Alternatives écartées** : garder `NodeId` partout en élargissant sa définition (nom
  trompeur pour une clé d'administration) ; renommer `NodeId` en `PublicKey` partout (perd
  l'information « ceci est un voisin » dans les ports réseau).
- **Conséquences** : `OpMeta.author` passe aussi en `PublicKey`. L'index court d'auteur de
  la tranche 2 (D-034) ne change que l'encodage sur le fil, pas ce type en mémoire.

## D-037 : rapport de la mesure de la tranche 1

- **Statut** : acceptée (questions/02, Q3 ; complète D-033)
- **Contexte** : la règle générale de mesure demande « ligne de base vs méthode, plusieurs
  graines, médiane et p99 ». Les tailles sont déterministes ; seuls les temps varient. « Tient
  dans 200 o » n'avait pas de sens pour un lot entier.
- **Décision** :
  - **ligne de base** = signature unitaire (forme par défaut, D-018) ; méthodes comparées :
    lot entier et lot avec preuve ;
  - **tailles** : valeurs exactes, une seule exécution ; pour le lot avec preuve, médiane et
    maximum sur les positions (D-020) ;
  - **temps** : chaque opération chronométrée seule, 5 exécutions d'au moins 1 000
    opérations, médiane et p99 ; machine et commit notés ;
  - **« tient »** : l'enveloppe entière fait au plus 200 o ; pour un lot entier, on rapporte
    en plus le nombre de trames de 200 o qu'il occupe ;
  - **emplacement** : `crates/mx-crypto/examples/surcout.rs` produit le tableau des
    tailles ; `crates/mx-crypto/benches/` mesure les temps. Les deux opérations de
    référence et leurs contenus sont des constantes partagées, pour que la tranche 2
    rejoue la même mesure.
- **Alternatives écartées** : une ligne de base naïve (map CBOR via `serde`/`ciborium`),
  déjà écartée par D-004 et sans intérêt pour le choix des leviers ; graines et p99 sur des
  tailles déterministes.
- **Conséquences** : le verdict « bon / mauvais » de D-033 se lit directement dans
  `docs/RESULTATS.md`. Les graines n'interviennent qu'avec la simulation (tranche 6).
- **Amendée par D-047** : « tient » veut dire que l'enveloppe entière fait au plus 196 o
  (budget de trame de 200 o moins la réserve d'étiquette de trame de 4 o) ; pour un lot
  entier, le nombre de trames rapporté est ⌈octets de l'enveloppe / 196⌉.
- **Précisée par D-073 et D-075** : emplacement des données de référence (D-073) ;
  chronométrage par opération (D-075).

## D-038 : encodage exact de l'opération et règles de validité au décodage

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/02, T-1 et T-2, tranché
  sans question ; précise D-004) ; complétée par D-050
- **Décision** :
  - l'opération est un tableau CBOR de 8 éléments, dans cet ordre : `[version: uint, id:
    tstr, parents: [bstr(32)…], hlc: uint, author: bstr(32), class: uint, priority: uint,
    payload: bstr]` ; `id` est le nom d'entité complet, `/` initial compris ; version
    d'opération = 1 ;
  - au décodage, toute violation est une `CodecError`, jamais une panique : forme non
    canonique (D-004) ; nom non conforme (D-015) ; classe différente du segment de classe
    du nom, code de classe ou de priorité inconnu (D-023) ; `parents` non **triés par octets
    strictement croissants** ; `parents` non vide pour une `obs` (D-007) ;
  - une opération `order` se décode (le code 2 existe) ; elle est rejetée à l'ingestion
    (D-011, tranche 3).
- **Alternative écartée** : laisser l'ordre des parents libre. Une même opération aurait
  plusieurs encodages, donc plusieurs `OpId` (D-005).
- **Conséquences** : le moteur (tranche 3) trie les têtes avant d'écrire une opération.

## D-039 : contextes de séparation de domaine

- **Amendée par D-087** : SHA-256(contexte ‖ données) remplace `derive_key` de BLAKE3 ;
  contextes inchangés ; aucun contexte ne doit être préfixe d'un autre.
- **Amendée par D-098** : nouveau contexte `mx/v1/key-name`, empreinte de clé du nom de
  registre : 8 premiers octets de SHA-256(`"mx/v1/key-name"` ‖ clé publique).
- **Amendée par D-103** : nouveau contexte `mx/v1/name-id`, identifiant court de nom (D-086) :
  8 premiers octets de SHA-256(`"mx/v1/name-id"` ‖ nom complet). Le contexte `mx/v1/author-fp`
  (empreinte d'auteur, D-085) est fixé par le code de #78.
- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/02, T-3, tranché sans
  question ; précise D-005, D-019, D-020) ; amendée par D-087, D-098 et D-103
- **Décision** (chaînes ASCII exactes) :

  | Usage | Construction |
  |---|---|
  | `OpId` | `blake3::derive_key("mx/v1/op-id", encodage canonique de l'opération)` |
  | feuille de Merkle | `blake3::derive_key("mx/v1/merkle-leaf", OpId)` |
  | nœud de Merkle | `blake3::derive_key("mx/v1/merkle-node", gauche ‖ droite)` |
  | signature unitaire | Ed25519 sur `"mx/v1/sig-op" ‖ OpId` |
  | signature de racine | Ed25519 sur `"mx/v1/sig-batch-root" ‖ N (u32 gros-boutiste) ‖ racine` |

  Pour N = 1, la racine est la feuille et la preuve est vide.
- **Alternative écartée** : un hachage de la concaténation `contexte ‖ données`
  (notation d'ARCHITECTURE §3.2). `derive_key` est la séparation de domaine native de
  BLAKE3 et fixe sans ambiguïté les vecteurs de référence.
- **Conséquences** : changer une de ces chaînes change le format (version d'opération pour
  `OpId` et Merkle, version d'enveloppe pour les signatures, D-019).

## D-040 : disposition exacte de l'enveloppe

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/02, T-4, tranché sans
  question ; précise D-018, D-019)
- **Décision** :
  - version d'enveloppe = 1 ; codes de forme : 0 signature unitaire, 1 lot entier, 2 lot
    avec preuve ; l'opération est imbriquée comme tableau CBOR, pas en octet-chaîne ;
  - forme 0 : `[1, 0, opération, signature: bstr(64)]` ;
  - forme 1 : `[1, 1, [opération…], signature de racine: bstr(64)]`, 1 ≤ N ≤ 1 024 ;
  - forme 2 : `[1, 2, opération, position: uint, N: uint, [frère: bstr(32)…], signature de
    racine: bstr(64)]`, position < N ≤ 1 024, nombre de frères égal à la longueur du chemin
    RFC 9162 pour (position, N) ;
  - rejets : lot à plusieurs auteurs (D-019) ; même `OpId` deux fois dans un lot ; version
    ou forme inconnue.
- **Alternative écartée** : l'opération en octet-chaîne dans l'enveloppe. Le hachage se
  ferait sur les octets reçus sans ré-encodage, mais au prix de 1 à 2 octets par opération,
  alors que la canonicité est vérifiée de toute façon.
- **Conséquences** : une preuve fait au plus 10 frères (N ≤ 1 024).

## D-041 : `Attestation` ; `VerifiedOp` porte l'opération et son attestation ; `SignedOp` disparaît

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/02, T-5, tranché sans
  question ; suite de D-018)
- **Décision** :
  - `mx-core` définit `Attestation` : `Unit(signature)` ou `BatchProof { position, N,
    frères, signature de racine }` ;
  - `VerifiedOp` = `{ id: OpId, op: Operation, attestation: Attestation }` ;
  - `mx-core` définit `Envelope` (les trois formes de D-040) et la décode ; `mx-crypto`
    transforme une `Envelope` en une ou N `VerifiedOp`, ou en erreur ;
  - une opération reçue en lot entier est conservée avec la preuve que le récepteur a
    calculée (`BatchProof`) : elle peut être relayée seule, en forme 2, sans re-signer ;
  - `SignedOp` est supprimé, remplacé par `Envelope` et `Attestation`.
- **Alternative écartée** : garder `SignedOp { op, signature }`. Il ne représente que la
  signature unitaire et ne permet pas de relayer une opération reçue en lot.
- **Conséquences** : le `Store` (tranche 3) stocke l'attestation avec l'opération.

## D-042 : HLC : saturation du compteur et bornes

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/02, T-6, tranché sans
  question ; précise D-008, D-022)
- **Décision** : quand le compteur atteint 65 535 dans la même milliseconde, la partie
  milliseconde avance de 1 et le compteur repart à 0 ; un temps physique ≥ 2⁴⁸ ms est une
  erreur ; la fonction de réception de `mx-core` rejette un HLC au-delà de `maintenant +
  dérive` (dérive en paramètre, 5 000 ms par défaut).
- **Alternative écartée** : refuser d'écrire quand le compteur sature. Cela bloquerait une
  écriture `Flash` à cause d'une rafale.
- **Conséquences** : la monotonie stricte est garantie dans tous les cas ; l'avance prise
  sur le temps physique reste d'une milliseconde par tranche de 65 536 écritures.
- **Précisée** (relectures des PR #25 à #27, issue #28) :
  - quand aucun HLC n'est supérieur au dernier HLC (64 bits épuisés), l'écriture locale et
    la réception rendent l'erreur `Exhausted`, jamais une panique ;
  - un HLC reçu exactement au plafond (`maintenant + dérive`) avec un compteur à 65 535 est
    accepté, et l'HLC local suivant vaut plafond + 1 ms, compteur 0. Un pair qui a la même
    heure refuse cet HLC tant que son horloge n'a pas avancé d'1 ms, donc au plus 1 ms :
    effet borné, accepté.

## D-043 : registre : entrée, contenu, évaluation et requête

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/02, T-7, tranché sans
  question ; précise D-026 à D-029) ; amendée par D-129
- **Décision** :
  - construction : théâtre et liste des clés d'administration de l'ancre, en paramètres ;
  - entrée : une `VerifiedOp` (signature déjà vérifiée par `mx-crypto`). Le registre
    contrôle : nom `/{théâtre}/_mx/state/key/{64 hexadécimaux minuscules}` de son théâtre ;
    classe `state` ; priorité `Flash` ; auteur dans l'ancre ; contenu valide ; clé visée non
    faible (D-024) ; clé visée qui n'est pas une clé d'administration (D-027). Toute
    violation est une erreur et rien n'est retenu ;
  - contenu, en forme canonique (D-021), map à clés entières : enrôlement `{0: 0}` ;
    révocation `{0: 1, 1: horizon}` (HLC brut, uint). Clé ou valeur inconnue : rejet ;
  - **amendée par D-098** : nom `/{théâtre}/_mx/state/key/{16 hexadécimaux}` ; le contenu
    porte la clé visée complète (`2: clé`) dans l'enrôlement et dans la révocation ;
  - le registre conserve toutes les opérations de registre bien formées et évalue la
    validité à la requête : un enrôlement compte si son auteur n'est pas révoqué à son HLC ;
    une révocation compte toujours ; plusieurs révocations : plus petit horizon ;
    révocation définitive ;
  - requête : « la clé K est-elle autorisée pour une opération d'HLC h ? ». Pas de borne
    inférieure liée à l'HLC de l'enrôlement. Pour une clé d'administration, la réponse est
    non : ses opérations de registre passent par l'entrée, pas par la requête ;
  - les `parents` des opérations de registre sont ignorés par le registre (ils servent au
    DAG, tranche 3).
- **Alternatives écartées** : un registre qui vérifie lui-même les signatures (doublon de
  `mx-crypto`) ; une borne inférieure à l'HLC d'enrôlement (un nœud écrit souvent avant
  d'apprendre son enrôlement, à travers une partition) ; un contenu en tableau (moins
  extensible, et la map exerce le codec de D-021).
- **Conséquences** : l'évaluation à la requête rend la fusion triviale (union) et
  indépendante de l'ordre de réception ; le proptest de convergence porte sur la réponse à la
  requête.
- **Précisée par D-074** : le contrôle « clé visée qui n'est pas une clé d'administration »
  ne vaut que pour l'enrôlement ; une révocation peut viser une clé d'administration.

## D-044 : clés construites à partir d'une graine ; aucun aléa dans le cœur

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; questions/02, T-8, tranché sans
  question)
- **Décision** : `mx-crypto` construit un signataire à partir d'une graine de 32 octets ; le
  cœur ne génère aucune clé et ne lit aucun aléa du système. La génération de clé arrive avec
  la façade (`matrix::identity::generate`, tranche 9). Les tests dérivent leurs clés de
  graines fixes ; les vecteurs de clés faibles viennent des points d'ordre faible
  d'Ed25519.
- **Alternative écartée** : une génération de clé dans `mx-crypto` via `getrandom`. Ce
  serait une entrée-sortie dans le cœur (D-002) et un test non déterministe.
- **Conséquences** : `getrandom` est en liste noire (D-035).

## D-045 : critères de fin de la tranche 1 et gel de `mx-ports`

- **Statut** : acceptée pour le gel de `mx-ports` (questions/04, Q1, voir D-051) ; les
  autres critères restent proposés (questions/02, T-10 et T-11, tranché sans question)
- **Décision** : en plus des critères communs (PLAN §1), la tranche 1 est finie quand :
  - les vecteurs de référence sont commités : opération, enveloppe des trois formes, `OpId`,
    racine et preuves pour N = 1, 2, 3, 5, 8, 10, 50, opérations de registre ;
  - les proptest sont verts : aller-retour, rejet du non canonique, indépendance à l'ordre
    d'insertion des maps, monotonie de l'HLC (temps physique qui recule compris), toute
    preuve produite se vérifie et toute preuve altérée échoue, aucune signature refusée par
    `verify_strict` n'est acceptée par la vérification groupée, convergence du registre
    quel que soit l'ordre de réception ;
  - le contrôle `xtask` est vert (D-035) ;
  - `mx-ports` est figé au sens de D-031 précisée ;
  - `docs/RESULTATS.md` est rempli selon D-033 et D-037, avec le verdict « bon / mauvais ».
- **Alternative écartée** : laisser le planificateur déduire ces critères des décisions
  dispersées.
- **Conséquences** : chaque critère est couvert par au moins une issue du PRD de la
  tranche 1.

---

## D-046 : budget de trame : 200 o pour mx, en-têtes de transport non compris

- **Statut** : acceptée (questions/03, Q1 ; T-2 et T-4 acceptés tels quels) ; amendée par D-130 ;
  complétée par D-180 et D-198
- **Contexte** : ARCHITECTURE §2 parlait de « trame utile ≥ 200 octets » et le glossaire du
  « budget d'octets du lien », sans dire si les 200 o comprennent l'en-tête de transport
  (Zenoh, transport de l'intégrateur). Le port figé (`Transport::send`, D-031, D-045) et la
  configuration (`transport.frame_bytes`) penchaient déjà pour la place de mx seule. Le
  format v1 est gelé à la fin de la tranche 2 (D-034) ; l'en-tête de Zenoh n'est mesuré qu'à
  la tranche 8 (R-6).
- **Décision** :
  - le **budget de trame** est la taille maximale de la trame que mx remet au transport,
    en-têtes de transport non compris : 200 o dans l'hypothèse de dimensionnement. Chaque
    transport ajoute son en-tête par-dessus ;
  - un lien **entre dans l'hypothèse** si une trame de lien porte une trame de 200 o plus
    l'en-tête de transport, sans fragmentation ;
  - le format v1 est gelé contre ce budget de 200 o, quel que soit le transport ; le chiffre
    reste une hypothèse du projet, imposée ni par HYDRIS ni par une radio précise ;
  - le budget est annoncé par la configuration, `transport.frame_bytes` (au moins 200 o,
    borne inchangée), sans nouveau port ni nouvelle méthode sur `Transport` ;
  - l'ordonnanceur (`Scheduler::next_frame`) et la réconciliation (`Reconciler`) reçoivent
    ce budget en `budget_bytes` : aucun changement de signature ;
  - l'adaptateur Zenoh vérifie à la construction du nœud qu'une trame de `frame_bytes` plus
    son en-tête passe sans fragmentation sur le lien configuré, et refuse de démarrer sinon
    (règle à écrire dans une issue de la tranche 8). Un transport écrit par l'intégrateur
    porte la même exigence, documentée dans INTEGRATION ;
  - la documentation du port figé est alignée, sans changement de signature : `Frame` est
    le bloc remis au transport, borné par le budget de trame ; `FrameTooLarge` signale une
    trame que le transport ne peut pas émettre sans fragmentation.
- **Alternatives écartées** :
  - 200 o pour la trame de lien entière, en-têtes compris : la place de mx dépendrait du
    transport, et chaque nouveau transport ou réglage de Zenoh rouvrirait le format (donc
    `OpId`, vecteurs de référence, preuves) ;
  - deux chiffres, une radio de référence et le budget qui s'en déduit : le projet n'a pas
    de radio de référence ;
  - une méthode `Transport::frame_budget()` : changement d'un port figé, sans besoin, la
    configuration suffit.
- **Conséquences** :
  - l'exigence sur les liens devient « trame de lien d'au moins 200 o plus l'en-tête de
    transport » ; ce complément est d'abord mesuré par l'essai de la tranche 2 (D-048), puis
    sur l'adaptateur réel en tranche 8 ;
  - amende D-033 (le seuil porte sur le budget de trame, voir aussi D-047) ; précise D-031 ;
  - ARCHITECTURE §2, INTEGRATION §4 et §8, PLAN R-1 et R-6 sont à mettre à jour.

## D-047 : réserve de 4 o pour l'étiquette de trame ; « tient » = enveloppe d'au plus 196 o

- **Statut** : acceptée (questions/03, Q3 ; T-3 accepté tel quel) ; amendée par D-130
- **Contexte** : une trame porte des enveloppes, des messages de réconciliation, des
  acquittements ou des demandes de parents ; le récepteur doit savoir ce qu'il lit, donc mx
  place une étiquette de trame en tête, dont le format n'est fixé qu'aux tranches 3 et 5.
  D-033 et D-037 comparaient l'enveloppe seule à 200 o : une enveloppe de 199 o aurait
  « tenu » sans pouvoir partir.
- **Décision** :
  - 4 o du budget de trame sont réservés à l'**étiquette de trame** ;
  - une enveloppe **tient** si elle peut partir seule dans une trame : taille au plus le
    budget de trame moins 4 o, soit **196 o** pour le budget de 200 o ;
  - le format de trame des tranches 3 et 5 s'engage à consommer au plus 4 o hors enveloppe
    pour une trame qui porte une seule enveloppe. S'il consomme moins, la différence revient
    au contenu ; le seuil de jugement reste 196 o ;
  - seuil de D-033 : la mesure est mauvaise si l'enveloppe d'une `obs` de 64 o en
    signature unitaire dépasse 196 o ;
  - colonne « tient » de D-037 : enveloppe ≤ 196 o ; pour un lot entier, nombre de trames
    rapporté = ⌈octets de l'enveloppe / 196⌉. Ce nombre est un indicateur : le découpage
    d'une enveloppe sur plusieurs trames n'est pas décidé ;
  - l'étiquette de trame et l'en-tête de transport ne comptent pas dans le surcoût par
    opération, qui reste défini sur l'enveloppe (D-033).
- **Alternatives écartées** :
  - aucune réserve, chaque élément d'une trame se reconnaissant par son premier octet :
    contraint la numérotation des versions d'enveloppe et les formats des tranches 3 à 6 ;
  - reporter à la tranche 3 : une enveloppe gelée en tranche 2 pourrait ne plus partir seule
    dans une trame.
- **Conséquences** :
  - 2 % du budget ; sur les estimations actuelles (≈ 206 o pour une `obs` de 64 o avant
    leviers), le verdict de la tranche 1 reste « mauvais » ; la cible des leviers de la
    tranche 2 baisse de 4 o ;
  - amende D-033 (seuil) et D-037 (« tient », nombre de trames) ;
  - le test d'acceptation de l'issue de mesure de la tranche 1 et la colonne « tient » de
    `docs/RESULTATS.md` reprennent ce seuil ;
  - contrainte écrite pour les PRD des tranches 3 et 5 (format de trame).

## D-048 : essai jetable de mesure de l'en-tête Zenoh en tranche 2, bloquant pour le gel

- **Statut** : acceptée (questions/03, Q2)
- **Contexte** : le gel du format (fin de tranche 2) est la seule étape irréversible du
  plan ; l'en-tête de Zenoh n'était mesuré qu'en tranche 8 (R-6). Plusieurs inconnues
  restent à vérifier : octets d'en-tête par message en mode « au mieux » ; expression de clé
  envoyée en texte ou déclarée, et tenue de la déclaration sur un lien qui perd des
  messages ; horodatage ajouté par Zenoh ; seuil de fragmentation par défaut.
- **Décision** :
  - une issue de la tranche 2 mène un **essai jetable** ; elle bloque (relation « blocked
    by ») l'issue de gel du format ;
  - l'essai est un petit programme **hors du workspace Cargo du dépôt** et non commité :
    aucun crate n'en dépend, Zenoh n'entre ni dans le cœur, ni dans le `Cargo.lock` du dépôt,
    ni dans la liste blanche de `xtask` (D-035) ;
  - protocole : deux sessions Zenoh en mode pair, en boucle locale (sans réseau), qui
    publient des trames de 200 o en mode « au mieux » ; octets réellement émis comptés,
    expression de clé déclarée puis en texte, avec et sans horodatage de Zenoh ;
  - `docs/RESULTATS.md` reçoit : version et configuration de Zenoh, méthode de comptage,
    octets d'en-tête de transport par message pour chaque variante, taille de trame de lien
    nécessaire pour une trame de 200 o, fragmentation ou non ;
  - avec D-046, c'est un **contrôle** : le gel se fait sur 200 o quel que soit le résultat ;
    la taille de trame de lien nécessaire est reportée dans ARCHITECTURE §2 et R-6 ;
  - l'orchestrateur remonte le résultat à l'utilisateur **avant** le gel si l'en-tête se
    révèle bien plus gros qu'attendu, en particulier si l'expression de clé part en texte
    dans chaque message sans moyen de l'éviter, ou si Zenoh fragmente une trame de 200 o
    dans sa configuration par défaut ;
  - la tranche 8 refait la mesure sur l'adaptateur réel.
- **Alternatives écartées** : attendre la tranche 8 (le risque R-6 reste une estimation au
  moment du gel) ; une réserve forfaitaire sans mesure (sans objet depuis D-046).
- **Conséquences** :
  - le livrable de la tranche 2 (PLAN §1) gagne l'issue d'essai ; R-6 passe aux tranches
    « 2, 8 » ;
  - le code jeté rend l'essai non rejouable tel quel : `docs/RESULTATS.md` doit suffire à le
    refaire (version, configuration, protocole).

## D-049 : le transport Zenoh publie sous une expression de clé par destination

- **Statut** : acceptée (questions/03, T-1, tranché sans question et accepté tel quel)
- **Contexte** : `Transport::send(to, frame)` ne reçoit qu'une `Destination` et une trame
  opaque (port figé, D-031, D-045) ; une trame peut porter des enveloppes de plusieurs
  entités. D-015 définit une « clé Zenoh » pour chaque nom d'entité, ce qui laissait croire
  que le nom d'entité partirait dans l'en-tête de chaque trame.
- **Décision** :
  - le transport Zenoh publie chaque trame sous une **expression de clé par destination**
    (`Destination::Broadcast`, ou un voisin `Destination::Peer`), dont la forme est fixée
    en tranche 8 ;
  - le nom d'entité n'entre pas dans l'en-tête de transport ;
  - la clé Zenoh de D-015 reste la correspondance à utiliser si des entités sont un jour
    exposées sur Zenoh hors du protocole de mx (tranche 8 ou 9).
- **Alternative écartée** : une publication Zenoh par entité. Il faudrait changer le port
  figé, et la longueur du nom s'ajouterait à chaque envoi.
- **Conséquences** : la longueur de l'expression de clé d'une destination compte dans
  l'en-tête de transport si elle part en texte (un voisin s'écrit en 64 caractères
  hexadécimaux) : l'essai de D-048 mesure les deux variantes ; précise D-015.

## D-050 : profondeur maximale d'une valeur générique : 32, au décodage et à l'encodage

- **Statut** : acceptée (tranché par l'utilisateur, revue de la PR #31, issue #5 ; complète
  D-021 et D-038)
- **Contexte** : une valeur générique (D-021) peut imbriquer tableaux et maps sans limite.
  Un décodeur récursif exposé à une entrée hostile (par exemple des milliers de `0x81`
  consécutifs) peut déborder la pile. Si un nœud accepte une profondeur qu'un autre refuse,
  la même opération est valide chez l'un et invalide chez l'autre : la convergence casse.
  Et si l'encodage accepte ce que le décodage refuse, l'aller-retour de D-021 n'est plus
  garanti.
- **Décision** :
  - **comptage** : une valeur scalaire (entier, octets, texte, booléen, `null`) est à la
    profondeur 0 ; un tableau ou une map a la profondeur 1 + la plus grande profondeur de
    ses éléments (clés et valeurs pour une map), et 1 s'il est vide. Ainsi `5` a la
    profondeur 0, `[]` et `{}` la profondeur 1, `[[5]]` la profondeur 2 ;
  - **borne** : `MAX_DEPTH = 32`. Une valeur de profondeur ≤ 32 est valide ; au-delà, elle
    est invalide ;
  - **décodage** : une valeur de profondeur > 32 est une `CodecError`, sans panique ni
    débordement de pile ; le décodeur s'arrête dès qu'il ouvre le 33ᵉ conteneur imbriqué,
    sans lire la suite ;
  - **encodage** : `encode` rend un `Result` et échoue pour une valeur de profondeur > 32 ;
  - la borne fait partie du format sur le fil (version d'opération 1, D-019, D-038) : tous
    les nœuds appliquent la même ; la changer change le format.
- **Alternatives écartées** : pas de borne (débordement de pile sur entrée hostile) ; une
  borne au décodage seulement, avec un `encode` infaillible (une valeur encodée pourrait ne
  pas se décoder, l'aller-retour serait conditionnel) ; une borne configurable par nœud
  (divergence entre nœuds).
- **Conséquences** :
  - toute valeur qui s'encode se décode : l'aller-retour de D-021 est garanti sans
    condition ; le proptest d'aller-retour porte sur les valeurs que `encode` accepte, et un
    test couvre les profondeurs 32 (accepté) et 33 (refusé) dans les deux sens ;
  - la récursion est bornée à 32 niveaux : la pile utilisée est bornée et connue ;
  - les appelants de `encode` (registre, D-043 ; plus tard les deltas CRDT) traitent le
    `Result` ; leurs contenus, peu profonds, ne l'atteignent pas ;
  - `CodecError` suit la convention des erreurs du cœur : dérive `thiserror::Error`, avec
    `Display` et `std::error::Error`.

---

## D-051 : gel de `mx-ports` maintenu ; identifiant de lien dans le moteur dès la tranche 3

- **Statut** : acceptée (questions/04, Q1 et T-3) ; complétée par D-153, D-164, D-167, D-168,
  D-170, D-172, D-174, D-180, D-181, D-184, D-188, D-193, D-225, D-254, D-265 et D-272
- **Contexte** : le brief v2, retrouvé après le plan de la tranche 0, réintroduit des
  éléments qui toucheront les ports : multi-liens (`Transport`), garde par réplication
  (`CustodyPolicy`), purge (`Store`). Le gel de `mx-ports` a lieu à la fin de la tranche 1
  (D-031, D-045).
- **Décision** :
  - `mx-ports` est figé à la fin de la tranche 1, comme prévu ;
  - chaque ajout à un port passe par une décision D-NNN, dans la tranche qui en a besoin
    (par exemple : requête « l'opération est-elle sécurisée ? » de `CustodyPolicy` en
    tranche 5, D-054 ; suppression dans `Store` en tranche 7, D-054) ;
  - le port `Transport` ne change pas pour les multi-liens : la façade et `mx-sim` tiennent
    **une instance de `Transport` par lien** ;
  - règle anticipée pour la tranche 3 : les événements du moteur (`LinkUp`, `LinkDown`,
    `FrameReceived`) et l'action `Send` portent un **identifiant de lien** dès le départ,
    même avec un seul lien.
- **Alternatives écartées** : retarder le gel jusqu'à la conception des multi-liens et de la
  garde (les tranches 2 et 3 bâtiraient sur des ports mouvants) ; ajouter dès maintenant
  des méthodes « au cas où » (`Store::purge`, `CustodyPolicy::is_secured`, identifiant de
  lien dans `Transport`), dessinées avant que leur besoin soit conçu.
- **Conséquences** : la tranche 1 peut se terminer ; contrainte écrite pour le PRD de la
  tranche 3 (identifiant de lien) ; les ajouts aux ports sont additifs et coûtent une
  décision chacun. Précise D-031 et D-045.

## D-052 : tranches 11, 13, 14 et 15 ajoutées ; tranche 7 élargie ; ordre d'exécution

- **Statut** : acceptée (questions/04, Q2, option A' proposée par l'orchestrateur) ; amendée par
  D-133 ; complétée par D-147
- **Contexte** : plusieurs éléments du brief v2 ne tiennent dans aucune tranche existante
  sans la doubler. D-034 interdit de renuméroter. L'utilisateur demande des tranches de
  taille raisonnable et de n'en créer que si l'intégration aux tranches existantes est
  impossible.
- **Décision** :
  - quatre tranches nouvelles :

    | # | Tranche | Contenu | Mesures |
    |---|---|---|---|
    | 11 | Liens | supervision des liens (`mx-link`), choix du lien par classe, contre-pression, sondes indirectes (D-053) | temps de détection d'une coupure ; délai `Flash` p50/p99 sur 5 nœuds à liens hétérogènes (chiffre clé n° 3) |
    | 13 | Banc réel | `bench/`, profils `tc netem`, comparaison avec `mx-sim` (D-059) | écarts sim / banc |
    | 14 | Mesure HYDRIS | 2 puis 3 instances, coupure de 10 min (D-061) | chiffre clé n° 4 |
    | 15 | Finition | synthèse des résultats, revue de sécurité, intégration en moins d'une heure, exemples (D-064) | — |

  - la tranche 7 devient **« Stockage persistant, quotas et purge »** : `mx-store-redb`,
    plus le score des gardiens, les quotas et la purge (D-054) ;
  - le numéro **12 reste inutilisé** : les références de questions/04 à une « tranche 12 »
    se lisent « tranche 7 » ;
  - dépendances : 11 après 6 ; 7 et 8 après 11, indépendantes l'une de l'autre ; 9 après 7
    et 8 ; 13 après 8, 9 et 11 ; 14 après 9 et 13 ; 15 après toutes les autres ; 10,
    conditionnelle (D-067), après 11 ;
  - ordre d'exécution : 1 → 2 → 3 → 4 → 5 → 6 → 11 → (7 ∥ 8) → 9 → 13 → 14 → 15 ;
  - les revues d'architecture (« toutes les 3 tranches ») se comptent en **tranches
    réalisées**, pas en numéros : après les tranches 3, 6, puis après la fin de 7 et 8, puis
    après la 14 (calendrier décalé d'une tranche si la tranche 10 a lieu) ;
  - jalons GitHub `Tranche 11`, `Tranche 13`, `Tranche 14`, `Tranche 15`.
- **Alternatives écartées** : tout faire entrer dans les tranches 0 à 10 (les tranches 6 et
  9 deviendraient les plus grosses du plan) ; des sous-numéros (6b, 8b), contraires à
  l'esprit de D-034 et aux jalons `Tranche N` ; une tranche 12 « Garde par réplication »
  distincte, dont le contenu tient dans la tranche 7 puisqu'il dépend du stockage
  persistant.
- **Ordre des tranches 9 et 13** : validé par l'utilisateur (questions/04, P4-1). La ligne
  d'ordre de Q2 plaçait la tranche 13 avant la 9 ; or le nœud de banc est construit sur
  `matrix`, livré en tranche 9 (D-059). L'ordre retenu est donc 9 puis 13.
- **Conséquences** : PLAN §1 (tableau, ligne « Dépendances », rythme des revues) et
  CLAUDE.md (« Toutes les 3 tranches ») sont à mettre à jour ; amende D-034 (revues
  « après les tranches 3, 6 et 9 »).

## D-053 : supervision des liens (`mx-link`), choix du lien et contre-pression en tranche 11

- **Statut** : acceptée (questions/04, Q4, avec les points 1 à 4 comme recommandés) ; complétée
  par D-144, D-152, D-154, D-193 et D-260
- **Contexte** : le brief demande `matrix-link` (signes de vie adaptatifs, phi accrual,
  pertes, RTT, débit estimé, ETX, classification lien coupé / nœud perdu / partition par
  sondes indirectes, état des liens publié) et, dans l'ordonnanceur, un choix du lien par
  classe et une contre-pression. Le dépôt n'a qu'un `Scheduler` par lien et rien qui
  choisisse entre liens.
- **Décision** :
  - nouveau crate du cœur **`mx-link`**, sans entrées-sorties : il reçoit « trame reçue de
    tel voisin sur tel lien à tel instant » et « trame émise », et rend l'état de chaque
    lien (suspicion phi accrual, pertes, RTT, débit estimé, ETX) et la classification ;
  - le **choix du lien** est une fonction pure de `mx-sched` (classe, priorité, état des
    liens → liens retenus), appelée par le moteur, qui met l'opération dans la file du ou
    des liens retenus. Un `Flash` peut être doublé sur deux liens ; l'idempotence par
    `OpId` (D-005) absorbe le doublon. Aucun nouveau port ;
  - **contre-pression** : le moteur n'appelle `next_frame` sur un lien que si son débit
    estimé le permet ;
  - points tranchés :
    1. l'**état des liens** est publié en `obs`, pas en `state` (dernière valeur, perte sans
       conséquence ; en `state`, chaque mise à jour entrerait dans un DAG sous garde et
       ferait grossir le journal sans fin). Nom hors de `_mx` (D-029), par exemple
       `/{theatre}/{cell}/obs/link/{clé du nœud}`, fixé au PRD ;
    2. **signes de vie adaptatifs** : toute trame reçue compte comme signe de vie ; un signe
       de vie explicite n'est émis que si le lien est muet, à intervalle adaptatif, et ses
       octets comptent dans le budget du lien ;
    3. les signes de vie et les sondes **ne sont pas authentifiés en v1** : un nœud hostile
       peut masquer la perte d'un voisin. Risque accepté, inscrit dans la liste des menaces
       (D-064) ; signer chaque signe de vie coûterait 64 o ;
    4. les **sondes indirectes** ajoutent un type de message (relais d'une sonde) au format
       de trame, en tranche 11, dans la réserve d'étiquette de trame de D-047 ;
  - mesures : temps de détection d'une coupure ; délai `Flash` p50/p99 sous charge sur la
    topologie à 5 nœuds hétérogènes, plusieurs graines (chiffre clé n° 3).
- **Alternatives écartées** : répartir dans les tranches 5 et 6 (la tranche 5 n'a pas de
  simulateur pour tester le choix du lien, la tranche 6 grossit) ; écarter (un seul lien
  par voisin, choix laissé au système hôte), contraire au chiffre clé n° 3 et à la
  topologie à plusieurs interfaces par nœud ; état des liens en `state`, comme le brief.
- **Conséquences** :
  - ARCHITECTURE §4.1 gagne `mx-link` (crate du cœur, tranche 11) et sa ligne de règle de
    dépendance ; le PRD de la tranche 11 fixe où vit le type « état des liens » partagé par
    `mx-link` et `mx-sched` (dépendance de `mx-sched` vers `mx-link`, ou type dans
    `mx-core`) ;
  - un risque nouveau dans PLAN : signes de vie et sondes non authentifiés ;
  - `mx-link` lit le temps en paramètre (D-002) ; l'estimation phi accrual est
    déterministe sous `mx-sim`.

## D-054 : garde par réplication k, en trois temps (tranches 5, 6 et 7)

- **Statut** : acceptée (questions/04, Q5, avec les points 1 à 3 comme recommandés ; la part
  prévue en « tranche 12 » va en tranche 7, D-052) ; amendée par D-133 (`ScoredPolicy` en T11) ;
  complétée par D-152, D-159 et D-164 ; amendée par D-221
- **Contexte** : le brief demande un facteur k par classe, un score des gardiens, des
  accusés de garde, l'état « sécurisé », des quotas et une purge, et le test « perte
  définitive d'un nœud terrain après écriture → aucun `state` perdu ». Le dépôt n'a qu'une
  garde de proche en proche : si le nœud qui écrit est perdu avant que l'opération ait
  atteint un autre nœud qui la garde, l'opération est perdue.
- **Décision** :
  - **tranche 5** : la garde est conçue d'emblée pour k. `StaticPolicy` : k fixe par classe,
    gardiens déclarés par configuration ; **accusé de garde** distinct de l'acquittement de
    proche en proche ; une opération est **sécurisée** quand k gardiens l'ont confirmée.
    La requête « l'opération est-elle sécurisée ? » s'ajoute à `CustodyPolicy` par décision
    (D-051) ;
  - **tranche 6** : test « perte définitive d'un nœud terrain » dans `mx-sim` ; mesure du
    coût en octets selon k (k = 1, 2, 3) ;
  - **tranche 7** : `ScoredPolicy` (score à partir de l'état des liens de `mx-link`, de la
    centralité, du stockage et du rôle déclaré), quotas et purge. La suppression dans
    `Store` s'ajoute au port par décision (D-051). Ordre de purge : `obs` périmées, puis
    `Routine` ancienne ; **jamais un `state` non sécurisé** ;
  - points tranchés :
    1. l'accusé de garde est **signé par le gardien** et **groupé** : un accusé couvre
       plusieurs opérations (liste d'`OpId` ou racine de lot, D-020), pour tenir dans le
       budget de trame. Un accusé forgé ferait purger un `state` gardé nulle part ;
    2. le PRD de la tranche 7 définit un **horizon de purge**, que la réconciliation
       respecte : une opération purgée n'est pas redemandée à chaque réconciliation ;
    3. k par défaut : `state` k = 2 ; `obs` k = 0 (pas de garde, ARCHITECTURE §3.3) ;
       opérations de registre k = 2.
- **Alternatives écartées** : tout en une tranche tardive (le port `CustodyPolicy` et le
  format des acquittements changeraient deux fois) ; écarter (la garde de proche en proche
  perd les `state` non relayés d'un nœud perdu, contraire à « `state` jamais perdu ») ;
  accusé non signé (purge sur accusé forgé).
- **Points ouverts, pour le PRD de la tranche 5** : l'auteur compte-t-il parmi les k
  gardiens ; quelles clés peuvent signer un accusé de garde (clé de nœud autorisée par le
  registre, D-026) ; contexte de séparation de domaine de la signature d'accusé (à ajouter
  à la liste de D-039, par exemple `mx/v1/sig-custody`).
- **Conséquences** : le format de trame de la tranche 5 porte les accusés de garde ; deux
  décisions de port à venir (`CustodyPolicy` en tranche 5, `Store` en tranche 7) ; le
  scénario de perte d'un nœud entre dans les scénarios de la tranche 6.

## D-055 : `mx-sim` multi-liens, fenêtres de disponibilité et scénarios de référence en tranche 6

- **Statut** : acceptée (questions/04, Q6) ; précisée par D-182
- **Contexte** : le brief demande plusieurs liens par paire de nœuds, chacun avec débit,
  latence, perte et fenêtres de disponibilité ; des scénarios en fichiers ; le test de
  référence « 3 nœuds, partition de 10 min, écritures des deux côtés, réunion → états
  identiques » ; une topologie à 5 nœuds hétérogènes. `mx-transport-sim` ne prévoyait qu'un
  lien par paire, sans fenêtres.
- **Décision** :
  - en tranche 6, `mx-transport-sim` gère **plusieurs liens par paire** (une instance de
    `Transport` par lien, D-051) et des **fenêtres de disponibilité** ; le format des
    scénarios (D-016) les décrit ;
  - trois scénarios commités : test de référence à 3 nœuds (test d'acceptation de la
    tranche 6), station sol / relais / nœuds terrain, 5 nœuds hétérogènes ;
  - en tranche 6, le moteur n'utilise qu'un lien par voisin ; l'usage de plusieurs liens
    arrive en tranche 11 (D-053).
- **Alternatives écartées** : plusieurs liens et topologie à 5 nœuds en tranche 11 (le
  format des scénarios changerait alors) ; pas de fenêtres de disponibilité (les liens
  prévisibles, satellite défilant ou créneaux radio, ne seraient pas modélisés).
- **Conséquences** : le format des scénarios est fixé une fois ; la tranche 11 n'ajoute que
  du comportement. Précise D-016.

## D-056 : ligne de base `NaiveHeads` et mesure Naive vs Range (chiffre clé n° 2)

- **Statut** : acceptée (questions/04, Q7) ; précisée par D-181 et D-188
- **Contexte** : le brief demande une synchronisation naïve comme ligne de base et la
  mesure des octets et allers-retours, naïve vs par plages, sur des journaux de 10k, 100k
  et 1M opérations avec 0,1, 1 et 10 % de différence.
- **Décision** :
  - `NaiveHeads` (diffusion de chaque opération, échange des têtes à la reconnexion) est une
    seconde implémentation de `Reconciler` dans `mx-sync` : même responsabilité, aucun port
    nouveau ;
  - mesure en deux parties : la grille complète 10k / 100k / 1M × 0,1 / 1 / 10 % en
    **réconciliation directe** entre deux `Store` en mémoire, sans réseau simulé ; puis,
    dans `mx-sim`, 10k opérations avec perte, pour les octets réels et la reconvergence ;
  - la **ligne de base** de la tranche 6 est `NaiveHeads`.
- **Alternatives écartées** : ligne de base hors de `mx-sync`, dans `mx-sim` seulement (elle
  ne passerait pas par le même port) ; `negentropy` comme comparaison (ce n'est pas une
  ligne de base naïve, le chiffre clé n° 2 disparaîtrait).
- **Conséquences** : la ligne « chiffre clé n° 2 » de `docs/RESULTATS.md` ; deux
  implémentations de `Reconciler` dans `mx-sync`.

## D-057 : métriques : crate du cœur `mx-metrics`, export JSON et Prometheus dans `matrix`

- **Statut** : acceptée (questions/04, Q8) ; complétée par D-152 ; amendée par D-242
- **Contexte** : le brief demande des compteurs et un export JSON, Prometheus en option.
  `mx-sim` doit collecter ses mesures dès la tranche 6.
- **Décision** :
  - crate du cœur **`mx-metrics`**, sans dépendance externe, dès la tranche 6 : types de
    compteurs et instantané rendus par le moteur (octets émis par classe et par lien,
    réémissions, opérations rejetées par motif, file d'attente…) ;
  - l'export JSON, et Prometheus derrière la fonctionnalité Cargo `prometheus`, vivent dans
    `matrix`, tranche 9 ; ni `serde_json` ni un client Prometheus n'entrent dans le cœur.
- **Alternatives écartées** : tout dans `matrix` en tranche 9 (`mx-sim` inventerait ses
  propres compteurs, puis la façade les referait) ; JSON seul, sans Prometheus.
- **Conséquences** : les mêmes compteurs servent au simulateur, au banc réel et à
  l'intégrateur ; ARCHITECTURE §4.1 gagne `mx-metrics` ; les crates externes d'export
  entrent dans la liste de `matrix` (D-035, crate externe nouveau = décision au PRD de la
  tranche 9).

## D-058 : Zenoh : fiabilité, contrôle de congestion, priorités et liens

- **Statut** : acceptée (questions/04, Q9 ; donne une décision à R-6) ;
  amendée par D-199 ; complétée par D-232
- **Contexte** : le brief demande la correspondance classes et priorités vers les priorités
  et le contrôle de congestion de Zenoh (`drop` pour `obs`, `block` pour `state`), le test
  de TCP, UDP et QUIC, et l'option multilink. R-6 avait tranché la fiabilité (mode « au
  mieux ») sans décision D-NNN, et rien sur la congestion ni les priorités.
- **Décision**, pour la tranche 8 :
  1. **UDP par défaut** ; TCP et QUIC testés en boucle locale, en-tête mesuré pour chacun
     (comme D-048). TCP, et QUIC selon son mode (à vérifier), réémettent sous mx et bloquent
     en tête de file : documentés comme possibles, déconseillés sur liens dégradés ;
  2. **une session ou un point d'accès Zenoh par lien**, pour que le choix du lien reste à
     mx (D-053) ; le multilink de Zenoh est évalué (fonctionnement à vérifier), désactivé
     par défaut, conclusion dans une décision ;
  3. contrôle de congestion **`drop` pour toutes les trames** : une trame mêle des classes,
     `block` bloquerait la boucle de la façade, et la garde de mx protège les `state` ;
  4. priorité Zenoh d'une trame = la **priorité la plus haute qu'elle contient** (`Flash`,
     `Immediate`, `Routine` vers trois niveaux Zenoh, correspondance fixée au PRD) ;
  5. **mode « au mieux »** (R-6) : chaque message émis une fois, sans réémission par Zenoh ;
     la garde de mx assure les réémissions.
- **Alternatives écartées** : `drop` / `block` par classe, comme le brief (il faudrait des
  trames d'une seule classe, donc moins remplies, là où l'octet est rare) ; reporter QUIC et
  multilink après le banc réel.
- **Conséquences** : le PRD de la tranche 8 porte ces règles ; une décision à venir sur le
  multilink de Zenoh ; R-6 renvoie à cette décision.

## D-059 : banc réel `bench/` en tranche 13

- **Statut** : acceptée (questions/04, Q10)
- **Contexte** : le brief demande un Docker Compose de 5 nœuds à plusieurs interfaces, des
  profils `tc netem` (nominal ; dégradé 20 kbit/s, 300 ms, 5 % ; coupure de 10 min ; liens
  qui battent), des scripts qui rejouent les scénarios du simulateur et la comparaison sim /
  banc.
- **Décision** :
  - tranche 13, après les tranches 8 (Zenoh), 9 (façade) et 11 (multi-liens) ;
  - `bench/` à la racine : Compose, profils, scripts ; ce n'est pas un crate et il ne
    contient pas de code Rust, ce qui ne contredit pas D-016 ;
  - un binaire de **nœud de banc**, construit sur `matrix` et `mx-transport-zenoh`, lit un
    scénario au format de `mx-sim` (D-055) ; mêmes scénarios, mêmes mesures, écarts
    expliqués dans `docs/RESULTATS.md` ;
  - à vérifier au PRD : `tc netem` sous Docker Desktop / WSL2 (capacité `NET_ADMIN`, module
    `sch_netem` du noyau WSL) ; à défaut, exécution sur un runner Linux de la CI.
- **Alternatives écartées** : dans la tranche 8 (ni multi-liens ni façade, nœud assemblé à
  la main) ; écarter (`mx-sim` jamais confronté à un réseau réel).
- **Point ouvert, pour le PRD de la tranche 13** : le binaire du nœud de banc est du code
  Rust, donc hors de `bench/` : crate sous `crates/` (soumis à la règle de dépendance) ou
  exemple de `matrix`. S'il lit le format des scénarios, il dépend de `mx-sim` (permis :
  D-016 n'interdit que l'inverse).
- **Conséquences** : le périmètre « banc netem » de l'agent `mesures` est défini ; la
  tranche 14 mesure sur ce banc (D-061).

## D-060 : mesures du brief : tranches d'accueil

- **Statut** : acceptée (questions/04, Q11) ; complétée par D-140 et D-151
- **Décision** :

  | Mesure du brief | Tranche et forme |
  |---|---|
  | ops/s d'insertion et de vérification, avec et sans vérification groupée | tranche 3 : ops/s d'insertion **vérification comprise**, unitaire et groupée |
  | taille d'un delta / état complet, 1 000 entités | tranche 4, protocole du brief (1 000 entités, rapport delta / état complet) |
  | CRDT : OR-map + OR-set (LWW pour `obs`) | tranche 4 : OR-map dont les valeurs sont des registres LWW ou des OR-set, plus OR-set ; les **compteurs sont reportés** |
  | octets économisés par la fusion des `obs` | tranche 5 (coalescence) |
  | délai `Flash` p50/p99 sous charge, liens hétérogènes (chiffre clé n° 3) | tranche 5 garde sa mesure sur un lien ; le chiffre clé n° 3 en tranche 11 (5 nœuds hétérogènes) |
  | temps de détection d'une coupure | tranche 11 |
  | débit utile et délai à 5, 10, 20 % de pertes, avec et sans FEC | grille 5, 10, 20, 30, 50 % : sans FEC en tranche 6 (alimente le critère de D-067), avec FEC en tranche 10 ; débit utile et délai ajoutés aux octets |
  | les « quatre chiffres qui comptent » | listés en tête de `docs/RESULTATS.md` et de PLAN §1 |

  Les quatre chiffres clés : n° 1 surcoût par opération (tranches 1 et 2) ; n° 2 octets de
  rattrapage, par plages vs `NaiveHeads` (tranche 6, D-056) ; n° 3 délai `Flash` sous
  charge sur liens hétérogènes (tranche 11, D-053) ; n° 4 pertes et reconvergence, HYDRIS
  seul vs avec mx (tranche 14, D-061).
- **Alternatives écartées** : écarter certaines mesures ; garder les mesures du plan seules
  (le chiffre clé n° 3 et la mesure FEC à faibles pertes manqueraient).
- **Conséquences** : la colonne « Mesures » de PLAN §1 ; les PRD des tranches 3 à 6, 10 et
  11 ; un registre LWW à valeur opaque est prévu en tranche 4 (D-061).

## D-061 : HYDRIS : trois points d'intégration en tranche 9, mesure du chiffre clé n° 4 en tranche 14

- **Statut** : acceptée (questions/04, Q12) ; amendée par D-132 ; précisée par D-139 ; complétée
  par D-154
- **Contexte** : le brief demande la mesure 2 puis 3 instances HYDRIS avec coupure de
  10 min, fédération HYDRIS seule vs avec mx ; de désactiver ou d'encadrer la fédération
  intégrée (pas de double synchronisation) ; de documenter le point d'extension à demander
  à Project Q (seul le builtin federation peut écrire un `Controller.Node` étranger) ; de
  signer les octets protobuf tels qu'émis. Tout travail HYDRIS passe par
  `integrateur-hydris`, qui vérifie d'abord Q-2b.
- **Décision** :
  - **tranche 9** : les trois points (fédération intégrée, point d'extension, signature des
    octets protobuf) et le « modèle plugins/ros2 » du brief s'ajoutent aux hypothèses que
    `integrateur-hydris` vérifie (Q-2b). Signature des octets protobuf : compatible sans
    changement de format (le contenu est une octet-chaîne, l'opération reste canonique,
    D-004) ; pour une `obs`, le contenu est le protobuf tel qu'émis ; pour un `state`, une
    valeur opaque dans un registre LWW du CRDT (à prévoir en tranche 4). Le point
    d'extension à demander est écrit dans `INTEGRATION.md` ;
  - **tranche 14** : la mesure, sur le banc réel (D-059), 2 puis 3 instances, coupure de
    10 min, fédération seule vs mx, plusieurs graines.
- **Alternatives écartées** : la mesure en tranche 9 sans banc réel (moins représentative,
  tranche 9 plus grosse) ; pas de mesure (le brief en fait le chiffre destiné à Project Q).
- **Conséquences** : liste de vérification de `integrateur-hydris` ; contrainte pour le PRD
  de la tranche 4 (valeur opaque dans un registre LWW).

## D-062 : évaluations Rateless IBLT et RLNC en tranche 6

- **Statut** : acceptée (questions/04, Q13) ; amendée par D-133 (RLNC sorti du chemin critique T6) ;
  amendée par D-201 (Rateless IBLT reporté)
- **Décision** :
  - **Rateless IBLT** (réconciliation) : évaluation écrite en tranche 6, comparée sur la
    grille de D-056 (octets, allers-retours), plus un prototype jetable si elle est
    prometteuse ; implémentation seulement si le gain est net ;
  - **RLNC** (diffusion) : évaluation écrite à la fin de la tranche 6, avec celle du critère
    de D-067, que la tranche 10 ait lieu ou non ; prototype jetable si prometteuse ;
  - chaque conclusion est une décision D-NNN.
- **Alternatives écartées** : évaluation écrite seule, sans prototype ; écarter les deux.
- **Conséquences** : deux issues d'évaluation en tranche 6. Repères à vérifier : un symbole
  Rateless IBLT porte au moins la taille d'un élément (environ 40 o), et la réconciliation
  « `Flash` d'abord » demande un ensemble par priorité ; maturité des crates RLNC et
  brevets inconnus.

## D-063 : adaptateur Cursor-on-Target `mx-adapter-cot` en tranche 9

- **Statut** : acceptée (questions/04, Q14) ; complétée par D-125 et D-213
- **Contexte** : le brief demande un adaptateur XML CoT → opérations `obs`, avec jeux de
  test. Un événement CoT fait souvent plusieurs centaines d'octets, son `uid` admet des
  caractères hors de `[a-z0-9_-]`, et sa péremption (`stale`) donne une date de fin.
- **Décision** :
  - crate **`mx-adapter-cot`** (nom aligné sur `mx-adapter-hydris`, D-001), tranche 9,
    dépendant de `matrix` ; analyseur XML hors du cœur ;
  - l'adaptateur tire un contenu compact (uid, type, temps, péremption, position en
    entiers, D-021) qui tient dans une trame ; une correspondance de l'`uid` vers le segment
    `id` du nom d'entité (D-015) est fixée au PRD ;
  - la péremption CoT sert à la purge des `obs` (D-054) ;
  - il ne dépend pas de Q-2b et n'est pas réservé à `integrateur-hydris` ; parallélisable
    avec l'adaptateur HYDRIS (crates différents).
- **Alternatives écartées** : en tranche 15, comme le brief ; écarter (HYDRIS seul hôte).
- **Conséquences** : premier adaptateur qui valide le port `Adapter` et `INTEGRATION.md`
  même si HYDRIS tarde ; ARCHITECTURE §4.1 gagne `mx-adapter-cot`.

## D-064 : tranche 15 « Finition » ; liste des menaces tenue à chaque revue d'architecture

- **Statut** : acceptée (questions/04, Q15, option A avec l'ajout de B ; rédaction de la
  liste précisée par P4-3) ; complétée par D-089 et D-108 (chiffrement d'en-tête en tranche 15)
- **Décision** :
  - tranche 15, en dernier : synthèse de `docs/RESULTATS.md` (les quatre chiffres clés en
    tête, D-060) ; revue de sécurité écrite (`docs/SECURITE.md` : menaces traitées et non
    traitées, dont la gestion des clés en conditions réelles, les métadonnées, le nœud
    capturé) ; `INTEGRATION.md` validé par un essai (un agent qui ne connaît pas le dépôt
    intègre la brique en suivant le document seul, chaque blocage devient une correction) ;
    exemples dans `crates/matrix/examples/` (convention Cargo), pas dans un `examples/` à la
    racine ; rustdoc complète ;
  - **chaque revue d'architecture met à jour la liste des menaces**, pour que la tranche 15
    n'ait qu'à la relire. Premières entrées : R-4, R-7, R-8, signes de vie et sondes non
    authentifiés (D-053) ;
  - l'architecte **rend la liste des menaces dans son rapport** de revue d'architecture ;
    l'**orchestrateur l'écrit** dans `docs/SECURITE.md` (questions/04, P4-3). Le périmètre
    d'écriture de l'architecte ne change pas.
- **Alternatives écartées** : tout répartir entre les revues et la tranche 9 ; écarter la
  revue de sécurité, demandée par le brief.
- **Conséquences** : un point permanent des revues d'architecture : chaque rapport de revue
  contient la liste des menaces à jour, que l'orchestrateur reporte dans `docs/SECURITE.md`.

## D-065 : `mx-engine` (machine à états) et `matrix` (façade), au lieu de `matrix-node` (P-1)

- **Statut** : acceptée (questions/04, Q16 ; était la proposition P-1 de PLAN §2)
- **Décision** : nouveau crate du cœur `mx-engine` : la machine à états du nœud, sans
  entrées-sorties, générique sur les ports. `matrix` (façade) et `mx-sim` le pilotent tous
  deux. Il apparaît en tranche 3 et chaque tranche l'enrichit.
- **Alternative écartée** : un crate `matrix-node` qui assemble le nœud, comme le brief ;
  l'assemblage serait écrit deux fois (`mx-sim` puis `matrix`), risque noté par D-016.
- **Conséquences** : chaque tranche se teste de bout en bout dès la tranche 3 ; `mx-sim`
  dépend de `mx-engine`.

## D-066 : réconciliation par plages écrite par nous ; `negentropy` en oracle de test (P-2)

- **Statut** : acceptée (questions/04, Q16 ; était la proposition P-2 de PLAN §2) ; précisée par
  D-181 ; complétée par D-183
- **Contexte** : `negentropy` 0.5.3 refuse toute limite de trame inférieure à 4 096 o ; le
  budget de trame est de 200 o (D-046).
- **Décision** : `mx-sync` implémente une réconciliation par plages à messages bornés par le
  budget de trame ; `negentropy` reste une dépendance de test, comme oracle.
- **Alternative écartée** : la crate `negentropy` : un message serait découpé en 20 morceaux
  et la perte d'un seul le ferait perdre en entier.
- **Conséquences** : `mx-sync`, tranche 6 ; la comparaison de référence est `NaiveHeads`
  (D-056), pas `negentropy`.

## D-067 : FEC en décorateur de `Transport`, conditionnelle, redondance selon la perte mesurée (P-3)

- **Statut** : acceptée (questions/04, Q16, avec deux ajouts ; était la proposition P-3 de
  PLAN §2) ; seuils de déclenchement acceptés (questions/04, P4-2) ;
  complétée par D-201
- **Décision** :
  - FEC dans `mx-fec`, décorateur de `Transport`, sans nouveau port ;
  - **conditionnelle** : la tranche 10 n'a lieu que si, dans `mx-sim` à 30 % de perte, les
    réémissions dépassent 50 % des octets utiles, ou si la convergence à 50 % de perte
    n'est pas atteinte. Ces seuils sont acceptés (P4-2) et révisables, par décision, après
    la mesure de la tranche 6 ;
  - ajout 1 : le critère est évalué sur la grille 5, 10, 20, 30, 50 % de D-060 ;
  - ajout 2 : si la tranche 10 a lieu, le taux de redondance suit la perte mesurée par
    `mx-link` (D-053), comme le demande le brief ; la tranche 10 passe donc après la 11.
- **Alternatives écartées** : une FEC systématique derrière une fonctionnalité Cargo (CPU
  et octets à chaque trame sans mesure qui la justifie) ; un taux de redondance fixe.
- **Conséquences** : dépendance 11 → 10 dans PLAN §1 (D-052) ; le critère est évalué à la
  fin de la tranche 6, avec l'évaluation RLNC (D-062).

## D-068 : configuration TOML et `NodeBuilder` dans `matrix` (P-7)

- **Statut** : acceptée (questions/04, Q16 ; était la proposition P-7 de PLAN §2)
- **Décision** : `matrix` porte `NodeConfig` (TOML) et `NodeBuilder`, point d'entrée unique
  de l'intégrateur ; `serde` et `toml` y sont admis pour la configuration seulement.
- **Alternative écartée** : configuration dans un crate du cœur (une dépendance de lecture
  de fichiers dans le cœur).
- **Conséquences** : étend la règle de D-016 : `serde` sert à lire la configuration et les
  scénarios, jamais au format sur le fil (D-004) ; tranche 9.

## D-069 : points d'extension hors périmètre

- **Statut** : acceptée (questions/04, Q17)
- **Contexte** : le brief demande de laisser des points d'extension propres pour des sujets
  hors du prototype ; ARCHITECTURE §1 ne cite que l'exclusion définitive (contrôle d'armes,
  engagement) et la classe `order`.
- **Décision** : aucun code ; les points d'accroche sont :

  | Extension | Point d'accroche | Contrainte connue |
  |---|---|---|
  | chiffrement de bout en bout (HPKE, MLS) | contenu chiffré, opaque ; version d'enveloppe (D-019) | un relais stocke et relaie sans lire, mais ne peut plus fusionner le CRDT ; surcoût dans 196 o |
  | Bundle Protocol, mules de données | un `Transport` de plus ; la mule est un gardien (D-054) | aucune |
  | valeur de l'information | fonction d'ordre de `mx-sched`, priorité sur le fil inchangée | à concilier avec D-013 |
  | cryptographie post-quantique hybride | nouvelle forme de signature, version d'enveloppe | une signature ML-DSA-44 fait 2 420 o (FIPS 204) : hors budget de trame ; seul un lot entier de grande taille l'amortit |
  | classe `order` | `OrderHandler` vide (D-011) | aucune logique de commandement, jamais |
  | WebAssembly | cœur sans entrées-sorties, sans `getrandom` (D-035, D-044) | compilation `wasm32` du cœur à vérifier |
  | homologation | champ `version` (R-9), règle de dépendance | référentiel (FIPS, ANSSI) inconnu |

- **Alternatives écartées** : mention dans ARCHITECTURE seulement, sans décision ; le brief
  comme seule trace.
- **Conséquences** : ARCHITECTURE §1 gagne une section « Hors périmètre, phases suivantes »
  reprenant ce tableau ; la contrainte post-quantique sur le budget de trame est écrite
  avant le gel du format.

## D-070 : résumé de fin de tranche en 5 lignes, avec « reste »

- **Statut** : acceptée (questions/04, Q18)
- **Décision** : le résumé de fin de tranche compte 5 lignes, dans l'ordre du brief :
  **fait / reste / chiffres mesurés / risques / décision à valider**. « Reste » = ce que la
  tranche n'a pas fait de son PRD, et ce qui en découle pour la suite.
- **Alternative écartée** : 4 lignes, « reste » implicite dans le plan.
- **Conséquences** : CLAUDE.md (cycle, étape 9) et PLAN §1 sont à mettre à jour ; s'applique
  dès la fin de la tranche 1.

## D-071 : `RedbStore` en tranche 7, pas avec le journal

- **Statut** : acceptée (questions/04, T-1, tranché sans question)
- **Contexte** : le brief place `RedbStore` avec le journal (étape 3).
- **Décision** : le journal se conçoit et se teste sur `MemStore` (tranche 3) ; le stockage
  persistant (`mx-store-redb`) reste en tranche 7.
- **Alternative écartée** : `RedbStore` en tranche 3 : les risques propres du stockage
  persistant (R-11, reprise après crash) s'ajouteraient à ceux du journal.
- **Conséquences** : aucune ; séquencement déjà inscrit au plan.

## D-072 : adaptateurs sous `crates/`, pas sous `integrations/`

- **Statut** : acceptée (questions/04, T-2, tranché sans question)
- **Décision** : les adaptateurs de systèmes hôtes vivent sous `crates/`, nommés
  `mx-adapter-hydris` et `mx-adapter-cot` (D-001, D-063).
- **Alternative écartée** : un dossier `integrations/`, comme le brief : même raison que
  pour `sim/` (D-016), un crate par responsabilité sous `crates/`, couvert par la règle de
  dépendance de `xtask`.
- **Conséquences** : aucune.

---

## D-073 : données de référence de la mesure dans un fichier de l'exemple, hors de l'API publique

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; reprise de la tranche 1, tranché
  sans question ; précise D-033 et D-037)
- **Contexte** : D-037 veut des opérations de référence « constantes partagées » pour que la
  tranche 2 rejoue la même mesure. Trois consommateurs : les vecteurs de référence (#9),
  l'exemple de mesure et les bancs (#15). Un module public de `mx-crypto` ajouterait des
  données de mesure à l'API d'un crate du cœur. `xtask` refuse `#[path]` hors du code de
  test (D-035) mais l'admet dans `tests/` et `benches/`.
- **Décision** :
  - les données de référence vivent dans un seul fichier,
    `crates/mx-crypto/examples/surcout/reference.rs`, module de l'exemple
    `examples/surcout/main.rs` ; les tests et les bancs le reprennent par `#[path]` ;
  - contenu : les deux opérations de référence de D-033 (`/t1/c42/obs/track/7f3a` sans
    parent, `/t1/c42/state/track/7f3a` à un parent fixe de 32 octets), HLC
    2026-01-01T00:00:00Z, soit 1 767 225 600 000 ms, compteur 0 ; la graine de l'auteur ;
    les tailles de contenu 32, 64 et 256 o et leur motif d'octets ; N = 1, 10, 50 ;
  - constantes de trame de la mesure : budget de trame 200 o et réserve d'étiquette de
    trame 4 o ; le seuil « tient » est **calculé** (budget − réserve = 196 o), jamais écrit
    comme une troisième constante ; une fonction `tient(octets de l'enveloppe)` porte le
    critère de D-047 ;
  - ces valeurs ne changent plus après la fusion de #9, sauf par décision : les vecteurs de
    référence en dépendent.
- **Alternatives écartées** : un module public `mx_crypto::reference` (données de test dans
  l'API d'un crate du cœur) ; un crate de mesure à part (un 20ᵉ crate pour quelques
  constantes) ; des opérations définies deux fois, dans les tests et dans l'exemple (elles
  dériveraient).
- **Conséquences** : la tranche 2 rejoue `cargo run -p mx-crypto --example surcout` sur le
  même fichier ; la tranche 3 fixe les vraies constantes de trame dans le code de
  production, et ce fichier les reprendra alors.

## D-074 : registre : horizon 0 sans exception ; une révocation peut viser une clé d'administration

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; reprise de la tranche 1, tranché
  sans question ; précise D-028 et D-043, sans changer leur intention)
- **Contexte** : deux incohérences relevées en reprenant les issues du registre.
  1. D-028 : « HLC inférieur ou égal à l'horizon : valide » et « horizon 0 = coupure
     totale ». Un HLC 0 se décode (`Hlc::from_raw(0)`) : une clé capturée qui signe une
     opération d'HLC 0 la garderait valide après une coupure totale.
  2. D-043 refuse à l'entrée toute opération de registre dont la clé visée est une clé
     d'administration, alors que D-027 prévoit la révocation d'une clé d'administration
     (révocation mutuelle, enrôlements invalidés au-delà de l'horizon).
- **Décision** :
  - une révocation d'horizon 0 retire toute autorisation à la clé, opération d'HLC 0
    comprise ; pour un horizon h > 0, la règle « HLC ≤ h : valide » est inchangée ;
  - le contrôle d'entrée « clé visée qui n'est pas une clé d'administration » s'applique à
    l'**enrôlement** seulement ; une **révocation** peut viser une clé d'administration de
    l'ancre, et elle sert alors à évaluer « auteur révoqué à son HLC » pour les
    enrôlements que cette clé a signés (D-027). La requête d'autorisation répond toujours
    non pour une clé d'administration.
- **Alternatives écartées** : rejeter tout HLC 0 au décodage (change le format pour un cas
  que seule la révocation rend dangereux) ; la règle « HLC < horizon » (change le sens de
  tous les horizons de D-028) ; garder le refus pour les deux opérations (rend la révocation
  d'une clé d'administration impossible, contraire à D-027).
- **Conséquences** : l'issue #14 teste l'HLC 0 sous l'horizon 0 et la révocation mutuelle de
  deux clés d'administration ; l'issue #13 garde le contrôle pour l'enrôlement.

## D-075 : mesure des temps : chaque opération chronométrée seule, hors `criterion`

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; reprise de la tranche 1, tranché
  sans question ; précise D-037)
- **Contexte** : D-037 demande des temps par opération, chacune chronométrée seule, en
  médiane et p99, et place les temps dans `benches/` avec `criterion`. `criterion` mesure des
  itérations groupées et rend une moyenne et une médiane avec intervalle : pas de p99 par
  opération.
- **Décision** :
  - un banc `harness = false` dans `crates/mx-crypto/benches/` chronomètre chaque opération
    seule (`std::time::Instant`, permis dans un banc, code de test) : signature unitaire,
    ouverture d'une forme 0 ;
  - pour ce qui ne se chronomètre que par groupe (vérification groupée, scellement et
    ouverture d'un lot entier, N = 10 et 50), une mesure est le temps du groupe divisé par
    N ; médiane et p99 portent sur ces mesures ;
  - 5 exécutions d'au moins 1 000 mesures chacune ; machine, commit et features
    d'`ed25519-dalek` notés ;
  - `criterion` reste admis en dépendance de test de `mx-crypto` (D-035) pour des
    comparaisons ponctuelles ; il ne fournit pas les chiffres de `docs/RESULTATS.md`.
- **Alternative écartée** : `criterion` seul (pas de p99) ; un exemple au lieu d'un banc
  (code hors test : `Instant` y serait du code de production d'un crate du cœur).
- **Conséquences** : critère de l'issue #15 ; même protocole rejoué en tranche 2.

## D-076 : toolchain nightly réservée au fuzzing, hors CI

- **Statut** : acceptée (validation a posteriori, 2026-12-08 ; reprise de la tranche 1, tranché
  sans question ; précise D-014)
- **Contexte** : `docs/agents/rust.md` §5 demande une cible `cargo-fuzz` par décodeur
  d'octets reçus ; `cargo-fuzz` exige une toolchain nightly. D-014 fixe la stable.
- **Décision** :
  - `rust-toolchain.toml` reste sur la stable ; la CI (`scripts/ci.sh`, `scripts/ci.ps1`)
    n'utilise que la stable ;
  - le fuzzing s'appelle explicitement `cargo +nightly fuzz …`, par la commande de
    `scripts/` créée par #37 ; `fuzz/` est hors du workspace Cargo et n'est pas un crate du
    cœur (`xtask` ne le contrôle pas) ;
  - la nightly n'est pas épinglée : une campagne qui casse sur une nightly récente est
    signalée, pas bloquante pour la CI ;
  - cibles obligatoires (une par décodeur d'octets reçus) : valeurs génériques,
    opération, enveloppe (les trois formes), contenu des opérations de registre. Critère :
    aucune panique après 60 s, et tout décodage réussi se ré-encode à l'identique.
- **Alternatives écartées** : passer toute la CI en nightly (contraire à D-014) ; épingler
  une nightly datée (entretien sans bénéfice pour une campagne locale) ; reporter le fuzzing
  à la fin de la tranche (les décodeurs seraient fusionnés sans le critère de rust.md §5).
- **Conséquences** : chaque issue qui ajoute un décodeur d'octets reçus dépend de #37
  (« blocked by ») et ajoute sa cible ; aucun report en issue de suivi.

## D-077 : `Operation` ne peut pas être invalide ; son encodage est infaillible

- **Statut** : acceptée (questions/05, Q1)
- **Contexte** : `Operation` (`mx-core`) a tous ses champs publics. Ses invariants (version
  1, classe égale au segment de classe du nom, `obs` sans parent, parents en octets
  strictement croissants) ne sont vérifiés qu'à `encode` et à `decode`. Une opération
  invalide peut donc exister en mémoire, et chaque appelant d'`encode` (calcul de l'`OpId`,
  scellement, mesure, registre, moteur) traite une erreur qui ne devrait pas exister.
  rust.md §3.1 demande des champs privés et un constructeur faillible. Les issues #9 à #14
  vont multiplier ces appelants.
- **Décision** :
  - champs privés, lus par des accesseurs ; plus de littéral de structure hors de
    `mx-core` ;
  - un seul constructeur public, faillible : `Operation::new(id, parents, hlc, author,
    priority, payload)`. Il ne prend ni version ni classe :
    - la version est fixe (1) ; elle n'est plus stockée en mémoire, elle reste le premier
      champ sur le fil ;
    - la classe est lue dans le nom d'entité ; elle n'est plus stockée en mémoire, elle
      reste un champ sur le fil, et l'accesseur de classe la rend depuis le nom ;
    - les parents sont triés en octets croissants et dédoublonnés par le constructeur, qui
      ne refuse donc ni désordre ni doublon ;
    - seule erreur : une `obs` à parents (après dédoublonnage, un seul parent suffit). Son
      type d'erreur est propre à la construction, distinct de `CodecError`, qui reste
      l'erreur de décodage ;
  - une opération de classe `order` reste constructible et décodable : son rejet est celui
    de l'ingestion et de l'écriture (D-011), pas un invariant du type. L'ensemble des
    valeurs constructibles est exactement celui des valeurs décodables ;
  - `encode` rend `Vec<u8>` sans erreur : la valeur générique qu'il produit a une
    profondeur de 2, toujours sous `MAX_DEPTH` (D-050), et le type garantit le reste ;
    aucun `expect` ni `unwrap` (rust.md §2) ;
  - `decode` ne change pas : il refuse toujours version inconnue, classe différente de
    celle du nom, `obs` à parents, parents non strictement croissants (doublons compris),
    avec les mêmes variantes de `CodecError`. Le décodage ne trie jamais : des parents
    désordonnés sur le fil ne sont pas canoniques (D-004) ;
  - format sur le fil et vecteurs de référence inchangés, octet pour octet ;
  - l'`OpId` devient une fonction totale d'une opération (D-005) : le calcul de l'`OpId`
    et le scellement n'ont plus de cas d'erreur venu de l'encodage.
  - Le refactor est une issue `mx-core` à part, prise avant #9 et après #35 (mêmes
    fichiers).
- **Alternative écartée** : garder les champs publics et `encode` faillible, rust.md §3.1
  ne valant que pour le code nouveau : le coût du refactor croît avec chaque issue qui
  construit ou encode une opération, et l'erreur fantôme se propage dans les signatures de
  `mx-crypto`, `mx-registry` et du moteur. Écartés aussi : refuser parents désordonnés ou
  doublons au constructeur (l'appelant, qui lit des têtes dans un ensemble, devrait trier
  lui-même) ; trier au décodage (deux encodages pour une même opération, contraire à D-004).
- **Conséquences** : #9 est bloquée par l'issue de refactor ; les tests de `mx-core` qui
  construisent des opérations invalides en mémoire pour éprouver `encode` passent par
  `decode` d'octets forgés ou par le constructeur ; les tests de vecteurs ne changent pas.
  Le texte de #9 à #14 ne mentionne plus d'erreur d'encodage et construit les opérations
  par `Operation::new`.

## D-078 : exceptions à rust.md §3 pour les ports figés : tailles en `usize`, `Backend(String)`

- **Statut** : acceptée (questions/05, Q2)
- **Contexte** : `mx-ports` est figé à la fin de la tranche 1 (D-031, D-045, D-051).
  rust.md §3.2 demande un newtype pour une taille qui a un sens propre, §3.3 interdit
  `String` dans une erreur de bibliothèque. Les ports contiennent `budget_bytes: usize`
  (`Scheduler::next_frame`, `Reconciler`), `limit: usize` (`Store::sync_keys`),
  `FrameTooLarge { len, max }` en `usize`, `OpMeta.encoded_len: usize`, et
  `StoreError::Backend(String)`, qui transporte l'erreur d'un stockage inconnu du port.
- **Décision** : signatures des ports inchangées ; deux exceptions à rust.md §3, limitées à
  `mx-ports` et aux types du cœur qu'ils exposent (`OpMeta`) :
  1. une taille ou une limite en octets ou en nombre d'éléments peut rester un `usize` nu
     si son nom porte l'unité (`_bytes`, `_len`) ou le sens (`limit`, `max`) sans
     ambiguïté. Un temps ou un identifiant n'en profite jamais : ils gardent leur newtype ;
  2. `StoreError::Backend(String)` est un texte de diagnostic produit par un adaptateur de
     stockage, pour les journaux. Aucun code ne décide sur son contenu (ni `match`, ni
     comparaison, ni analyse) ; une erreur sur laquelle le cœur doit décider reçoit sa
     propre variante, par décision.
  Toute autre exception à §3 dans un port passe par une nouvelle décision.
- **Alternative écartée** : un newtype de budget de trame (au moins 200 o, D-046) et une
  erreur de stockage typée par type associé `Store::Error` : le budget n'a qu'un sens et un
  seul producteur (la configuration), et le type associé alourdit tous les ports qui
  prennent `&dyn Store` (dont `Reconciler`) pour un gain de diagnostic seulement.
- **Conséquences** : le relevé de #35 et #36 sur `mx-ports` ne signale pas ces signatures ;
  le relecteur cite D-078 au lieu de les marquer ; aucun `#[expect]` à poser (aucun lint ne
  les vise). Le critère « `mx-ports` figé » de la tranche peut être coché sans les
  changer.

## D-079 : `open_all` vérifie en strict, signature par signature

- **Statut** : acceptée (arbitrage du propriétaire du dépôt lors de #10, 2026-11-30)
- **Contexte** : D-024 prévoyait de refuser clés et points `R` d'ordre faible avant
  `verify_batch`. Cela ne suffit pas : un `R = rB + T`, avec `T` de torsion d'ordre 2, n'est
  pas d'ordre faible, `verify_strict` le refuse, et `verify_batch` d'`ed25519-dalek` 3.0.0
  l'accepte pour certains groupes. Les coefficients de la combinaison linéaire sont
  déterministes (transcript merlin) et dépendent de tout le groupe et de son ordre ; le terme
  de torsion s'annule quand le coefficient de la signature est pair. Sur un harnais, la
  signature forgée seule est acceptée, et avec une signature valide elle l'est ou non selon la
  position et le contenu du groupe : l'attaquant qui maîtrise un message peut le faire
  varier jusqu'à être accepté. Le critère « aucune signature
  refusée par `verify_strict` n'est acceptée par la vérification groupée » est donc faux avec
  la recette de D-024.
- **Décision** : `open_all` garde son API (un résultat par enveloppe, dans l'ordre) et
  vérifie chaque signature avec `verify_strict`. `verify_batch` et la feature `batch`
  d'`ed25519-dalek` ne sont pas utilisés. Un test de régression nommé porte le cas
  `R = rB + T`.
- **Alternatives écartées** :
  - contrôle de torsion de `R` et de la clé via `curve25519-dalek` : aussi coûteux
    qu'une vérification complète, et une dépendance directe de plus ;
  - `ed25519-zebra` (règles ZIP-215) : gardée comme piste après les mesures de #15 ;
  - réviser le critère pour accepter l'écart : les nœuds divergeraient sur la validité
    d'une même signature.
- **Conséquences** : pas de gain de vitesse en tranche 1. Le sujet est à rouvrir avec les
  chiffres de #15.

## D-080 : cible de la tranche 2 : une `obs` de 64 o et un `state` à 2 parents de 32 o tiennent

- **Statut** : acceptée (cadrage de la tranche 2, passe 1, Q1, 2026-12-01)
- **Contexte** : mesure de la tranche 1 (`docs/RESULTATS.md`) : une `obs` de 64 o fait 206 o
  en signature unitaire, au-dessus de 196 o (D-047). Un `state` à 2 parents de 32 o fait
  ≈ 245 o ; c'est l'écriture qui fusionne deux têtes après une coupure (L-1). Place estimée
  pour le contenu d'un `state` à 2 parents : ≈ 23 o avec les leviers de D-034 seuls, ≈ 31 o
  avec un identifiant court de nom, davantage avec les parents tronqués sur le fil. Une
  piste compacte demande ≈ 25 à 40 o, un petit `state` ≈ 8 à 24 o.
- **Décision** : la tranche 2 réussit si, en signature unitaire, l'enveloppe d'une `obs`
  de 64 o **et** celle d'un `state` à 2 parents de 32 o tiennent (≤ 196 o). Les deux
  opérations de référence s'ajoutent au protocole de D-033 et sont mesurées en fin de
  tranche.
- **Alternatives écartées** : `obs` de 64 o seule (la fusion après coupure, cas normal, ne
  tiendrait pas) ; `state` à 2 parents de 16 o (atteignable sans identifiant de nom, mais ne
  porte qu'un compteur ou un très petit registre).
- **Conséquences** : les leviers de D-034 ne suffisent pas ; il faut au moins l'identifiant
  court de nom et un levier sur les parents. Amende D-033 (seuil de jugement).

## D-081 : compresser le fil, pas la forme signée, pour tout ce qui dépend d'un état

- **Statut** : acceptée (cadrage de la tranche 2, passe 1, Q2, 2026-12-01) ; complétée par D-123
  et D-129
- **Contexte** : l'`OpId` est le hachage de la forme canonique et la signature porte sur
  `"mx/v1/sig-op" ‖ OpId`. Plusieurs leviers (index d'auteur, identifiant court de nom,
  parents tronqués) remplacent une donnée par une référence qu'un récepteur résout avec son
  registre ou son dictionnaire.
- **Décision** :
  - un levier qui dépend d'un état externe (registre, dictionnaire, journal) ne change que
    la **forme compressée** sur le fil ; la signature et l'`OpId` restent calculés sur la
    forme canonique complète, que le récepteur reconstruit avant de vérifier ;
  - une référence que le récepteur ne sait pas résoudre est traitée comme un parent
    manquant (mise en attente bornée, demande ciblée) ; une résolution fausse ne produit
    qu'une signature invalide, donc un rejet ;
  - un levier autonome (sans état externe : code de classe redondant, encodage des champs,
    HLC compact) peut changer la forme canonique elle-même ; chacun est décidé à part.
- **Alternatives écartées** : forme signée compacte pour tous les leviers (l'`OpId` et
  l'auteur dépendraient du registre local : deux registres, deux auteurs ou deux `OpId` pour
  le même acte) ; fil seul y compris pour les leviers autonomes (garde les vecteurs actuels,
  mais laisse des octets sans raison dans la forme gelée).
- **Conséquences** : nouvel état de réception « opération en attente de résolution » dans
  le cœur ; proptest et scénarios `mx-sim` à dictionnaires désynchronisés.

## D-082 : périmètre du cadrage de la tranche 2 : L-1 à L-4, L-6, L-8, L-9

- **Statut** : acceptée (cadrage de la tranche 2, passe 1, Q3 et Q4, 2026-12-01)
- **Contexte** : `docs/LIMITES.md` recense L-1 à L-10 ; #62 demande de cadrer avant le gel
  celles qui touchent le format. #69 à #73 (outillage) sont au jalon Tranche 2 sans parent.
- **Décision** :
  - le cadrage traite L-1 à L-4, L-6, L-8 et L-9 : chacune finit en décision, en issue ou
    en justification dans `docs/LIMITES.md` ; L-5 (tranche 4), L-7 (tranche 6) et L-10
    (tranche 3) restent reportées ; #62 se ferme en fin de tranche ;
  - #69 à #73 deviennent des sous-issues du PRD de la tranche 2, faites en tête de tranche.
- **Alternatives écartées** : L-1 seule (geler sans avoir tranché FIPS ni l'exposition en
  clair) ; ajouter L-10 (hors format).
- **Conséquences** : PRD et tickets de la tranche 2 portent ces limites.

## D-083 : la vérification reste `verify_strict` ; la règle est écrite dans la spécification

- **Statut** : acceptée (cadrage de la tranche 2, passe 1, Q5, 2026-12-01)
- **Contexte** : L-8 : les implémentations d'Ed25519 divergent sur certaines signatures ; une
  autre implémentation de mx pourrait juger autrement la même opération.
- **Décision** : D-079 est confirmée (`verify_strict` d'`ed25519-dalek`, ni `verify_batch` ni
  `ed25519-zebra`). La règle de vérification est écrite dans la spécification du format v1
  (clés et `R` canoniques, refus des points d'ordre faible, équation sans cofacteur), et les
  vecteurs 100 à 111 de l'errata de la RFC 8032 entrent dans les tests de `mx-crypto`.
- **Alternatives écartées** : ZIP-215 (accepte des encodages non canoniques ; permettrait la
  vérification groupée, mais rouvre D-079) ; étude préalable (sans nouvel élément depuis
  D-079).
- **Conséquences** : une issue de la tranche 2 ; L-8 est close par cette décision.

## D-084 : parents abrégés à un préfixe de 16 o sur le fil

- **Statut** : acceptée (cadrage de la tranche 2, passe 2, Q6, 2026-12-01)
- **Contexte** : chaque parent coûte 34 o ; la cible D-080 ne tient pas avec des parents
  complets sans champs bruts ni HLC compact (écartés par D-088).
- **Décision** : dans la forme compressée, chaque parent est remplacé par les 16 premiers
  octets de son `OpId` (17 o avec l'en-tête CBOR). La forme canonique garde les `OpId`
  complets (D-081). Le récepteur résout le préfixe dans son journal ; aucun candidat :
  parent manquant ; plusieurs candidats : il essaie chacun et garde celui dont la signature
  est valide.
- **Alternatives écartées** : préfixe de 8 o (collision entre deux opérations quelconques
  fabriquée vers 2⁶⁴/2 = 2³² essais, ambiguïtés provoquées) ; parents complets (cible
  inatteignable).
- **Conséquences** : −17 o par parent. La demande ciblée d'un parent manquant se fait par
  préfixe (tranches 3 et 6).

## D-085 : l'auteur est désigné sur le fil par l'empreinte de sa clé, sur 4 o

- **Statut** : acceptée (cadrage de la tranche 2, passe 2, Q7, 2026-12-01) ; complétée par D-129
- **Contexte** : D-034 prévoyait un index court « attribué par le registre ». Plusieurs clés
  d'administration enrôlent de part et d'autre d'une partition (D-027) : un compteur donnerait
  le même index à deux clés.
- **Décision** : dans la forme compressée, la clé d'auteur est remplacée par les 4 premiers
  octets de l'empreinte de la clé publique (même fonction de hachage que l'`OpId`, D-087,
  avec son propre contexte de séparation de domaine). Le récepteur cherche les clés enrôlées
  qui ont cette empreinte et essaie chacune ; aucune : auteur inconnu, traité comme une donnée
  manquante (D-081).
- **Alternatives écartées** : index attribué par le registre (conflits sous partition, règle
  d'attribution à inventer) ; empreinte de 8 o (4 o de plus pour une collision qui ne coûte
  qu'une vérification).
- **Conséquences** : 34 o → 5 o. Une clé enrôlée peut viser l'empreinte d'une autre
  (≈ 2³² essais) : cela coûte une vérification de plus par opération, jamais une fausse
  attribution. Amende D-034 (« index court d'auteur attribué par le registre »).

## D-086 : identifiant court de nom de 8 o, empreinte du nom complet

- **Statut** : acceptée (cadrage de la tranche 2, passe 2, Q8, 2026-12-01) ; complétée par D-180
- **Contexte** : le nom complet (23 o pour l'`obs` de référence) est répété à chaque
  opération. Étude dans `docs/LIMITES.md` §L-1.
- **Décision** : dans la forme compressée, le nom peut être remplacé par l'**identifiant
  court de nom** : les 8 premiers octets de l'empreinte du nom complet (fonction de D-087,
  contexte de séparation de domaine propre). Chaque nœud tient un dictionnaire identifiant →
  nom complet. Identifiant inconnu : donnée manquante (D-081). Deux noms vus pour un même
  identifiant : repli sur le nom complet pour cette entité.
- **Alternatives écartées** : théâtre et cellule implicites (≈ −8 o, insuffisant pour D-080 ;
  les deux leviers ne se cumulent pas) ; identifiant de 6 o (collision fabriquée vers 2⁴⁸
  essais).
- **Conséquences** : 23 o → 9 o. Le levier « théâtre et cellule implicites » de D-034 est
  abandonné ; le code de classe reste dans la forme canonique tant que le nom n'est pas lisible
  sur le fil (voir D-088).

## D-087 : SHA-256 remplace BLAKE3 pour l'`OpId`, le Merkle et les empreintes

- **Statut** : acceptée (cadrage de la tranche 2, passe 2, Q9, 2026-12-01) ; complétée par D-183
- **Contexte** : L-9 : BLAKE3 ne figure dans aucun référentiel FIPS ; Ed25519 figure dans FIPS
  186-5. Changer de fonction après le gel changerait tous les `OpId` et demanderait une
  nouvelle version.
- **Décision** : avant le gel, l'`OpId`, l'arbre de Merkle des lots et les empreintes
  courtes (D-085, D-086) utilisent SHA-256, avec les contextes de séparation de domaine de
  D-039. La crate est ajoutée à la liste blanche de `xtask` (D-035).
- **Alternatives écartées** : garder BLAKE3 (voie FIPS fermée sans changement de version) ;
  SHA3-256 (moins répandu en accélération matérielle embarquée).
- **Conséquences** : tous les vecteurs de référence changent ; temps de hachage à remesurer
  (négligeable devant la vérification, estimation). Construction : SHA-256(contexte ‖
  données), contextes de D-039 inchangés, aucun n'étant préfixe d'un autre. Remplace le choix de
  BLAKE3 de `ARCHITECTURE.md` ; R-9 est à mettre à jour.

## D-088 : ni HLC compact ni champs bruts : la forme canonique reste en CBOR

- **Statut** : acceptée (cadrage de la tranche 2, passe 2, Q10, 2026-12-01)
- **Contexte** : avec D-084 à D-086, estimation : `obs` de 64 o ≈ 163 o, `state` à 2 parents
  de 32 o ≈ 165 o, soit ≈ 30 o de marge sur la cible D-080.
- **Décision** : le HLC reste un entier de 64 bits ; les champs restent en CBOR canonique
  (D-004). Les leviers « HLC compact » et « champs bruts de taille fixe » sont écartés pour v1.
- **Alternatives écartées** : champs bruts (≈ −10 o, écart au CBOR générique) ; HLC de 6 o
  (époque à fixer, précision réduite).
- **Conséquences** : la marge vient des seuls leviers de D-084 à D-086 ; la mesure de fin de
  tranche la confirme.

## D-089 : pas de chiffrement dans mx v1 ; un chiffrement par lien est un prérequis de déploiement

- **Statut** : acceptée (cadrage de la tranche 2, passe 2, Q11, 2026-12-01) ; amendée par D-134
- **Contexte** : L-2 : nom, priorité, HLC et auteur passent en clair ; un observateur suit un
  nœud et repère un `Flash`. Les identifiants courts (D-085, D-086) restent stables, donc
  traçables.
- **Décision** : mx v1 ne chiffre pas. Un chiffrement par lien (AEAD à tag court, à la façon
  d'OSCORE ou de Meshtastic, ≈ 9 à 17 o par trame, estimation) est un **prérequis de
  déploiement** au même titre que R-8, hors budget de trame de mx (ajouté par le transport).
  La menace et ce prérequis sont écrits dans `docs/SECURITE.md` et `docs/INTEGRATION.md`. Le
  chiffrement d'en-tête propre à mx est reporté à la tranche 15.
- **Alternatives écartées** : réserver ≈ 16 o du budget de trame pour un tag futur (réduit la
  place de mx sans besoin immédiat) ; simple inscription de la menace.
- **Conséquences** : L-2 close pour la tranche 2 ; une issue de documentation.

## D-090 : L-3 et L-4 hors format : issues pour les tranches 3 et 5, mesure en tranche 2

- **Statut** : acceptée (cadrage de la tranche 2, passe 2, Q12 et Q13, 2026-12-01)
- **Contexte** : ni la capture d'une clé d'administration (L-3) ni le plafond de dérive HLC
  (L-4) ne changent le format : une signature à seuil FROST reste une Ed25519 de 64 o.
- **Décision** :
  - L-3 : issue de la tranche 3 (quota de têtes par auteur et par entité, détection
    d'équivoque) et issue de la tranche 5 (seuil k sur n pour révoquer une clé
    d'administration) ; justification écrite dans `docs/LIMITES.md` ;
  - L-4 : la tranche 2 mesure le taux de faux rejets selon la durée de partition et la
    dérive des horloges, par une étude déterministe à graines sur l'API `Hlc` (N horloges à
    dérive tirée, partitions de 1 à 10 jours), hors `mx-sim`, qui n'existe qu'en tranche 6 ;
    résultats dans `docs/RESULTATS.md` ; la règle (plafond fonction du temps depuis la dernière
    synchronisation, borne d'avance imposée par un pair) est décidée en tranche 4 avec ces
    chiffres.
- **Alternatives écartées** : décider maintenant le seuil (amende D-027 sans mesure) ou le
  plafond adaptatif (sans chiffres) ; reporter la mesure de L-4 à la tranche 4.
- **Conséquences** : une étude HLC dans le PRD de la tranche 2 ; le scénario `mx-sim`
  complet de L-4 vient avec le simulateur (tranche 6). Correction du 2026-12-01 (to-spec) :
  la première rédaction plaçait la mesure dans `mx-sim`.

## D-091 : au plus 3 parents par opération ; fusion en cascade au-delà

- **Statut** : acceptée (cadrage de la tranche 2, passe 3, Q14, 2026-12-01)
- **Contexte** : le code ne borne pas le nombre de parents (L-1). Avec D-084 à D-086,
  estimation : `state` de 32 o à 3 parents ≈ 182 o (tient), à 4 parents ≈ 199 o (ne tient
  pas).
- **Décision** : une opération a au plus 3 parents ; `Operation::new` et le décodage refusent
  au-delà. Pour fusionner plus de 3 têtes, l'écrivain enchaîne des opérations de fusion d'au
  plus 3 parents chacune.
- **Alternatives écartées** : 2 parents (plus d'opérations de fusion pour un gain de marge
  inutile) ; pas de plafond fixe (règle dépendante du contenu, imprévisible pour un autre
  implémenteur).
- **Conséquences** : nouvelle règle de validité de la forme canonique ; L-3 n° 4 (bombe de
  branches) produit une cascade de fusions au lieu d'une opération trop grosse.

## D-092 : nom complet ou identifiant court au choix par opération ; nom d'au plus 40 o

- **Statut** : acceptée (cadrage de la tranche 2, passe 3, Q15, 2026-12-01)
- **Contexte** : un nom admet aujourd'hui 5 segments de 1 à 64 o (≈ 330 o) ; la première
  opération d'une entité doit porter le nom complet pour remplir les dictionnaires (D-086).
- **Décision** :
  - chaque opération en forme compressée porte soit le nom complet, soit l'identifiant
    court de nom ; l'émetteur envoie le nom complet à la première opération d'une entité et
    en réponse à une demande ;
  - le texte complet d'un nom d'entité fait au plus 40 o, pour qu'une `obs` de 64 o tienne
    même avec le nom complet (estimation : ≤ 196 o) ; la validation de `EntityName` l'impose.
- **Alternatives écartées** : message de définition séparé (un type de message de plus, avant
  les tranches 3 et 5 qui fixent le format de trame) ; pas de longueur maximale (la première
  opération d'un nom long ne tient pas).
- **Conséquences** : les noms de la cellule réservée `_mx` et les noms des tests doivent tenir
  dans 40 o.

## D-093 : le dictionnaire de noms ne garde que les noms utiles au nœud

- **Statut** : acceptée (cadrage de la tranche 2, passe 3, Q16, 2026-12-01) ; complétée par D-157
- **Contexte** : un nœud capturé qui garde tous les noms du théâtre livre la carte de
  l'organisation (`docs/LIMITES.md` §L-1, risque 5).
- **Décision** : le dictionnaire ne contient que les noms des entités que le nœud reçoit,
  relaie ou écrit ; il évince d'abord les entités inactives, et un nom oublié est redemandé
  comme une donnée manquante. Le risque de capture est inscrit dans `docs/SECURITE.md` ; le
  stockage chiffré est reporté.
- **Alternative écartée** : dictionnaire complet du théâtre (moins de demandes, carte complète
  livrée à la capture).
- **Conséquences** : borne mémoire et politique d'éviction à tester (proptest, `mx-sim`).

## D-094 : pas d'auteur mis en facteur dans un lot

- **Statut** : acceptée (cadrage de la tranche 2, passe 3, Q17, 2026-12-01)
- **Contexte** : D-034 citait l'auteur mis en facteur dans un lot (−34 o par opération après
  la première). Avec l'empreinte d'auteur (D-085), le gain tombe à ≈ 5 o.
- **Décision** : levier écarté ; chaque entrée d'un lot reste une opération en forme
  compressée complète.
- **Alternative écartée** : une forme de lot de plus à spécifier et tester avant le gel.
- **Conséquences** : amende D-034 (liste des leviers).

## D-095 : spécification normative `docs/FORMAT.md`, avec la voie post-quantique

- **Statut** : acceptée (cadrage de la tranche 2, passe 4, Q18 et Q19, 2026-12-01) ; complétée
  par D-154
- **Contexte** : le gel du format v1 (D-034) doit permettre une autre implémentation (L-8) ;
  aucune signature post-quantique ne tient dans 196 o (L-6).
- **Décision** : le gel livre `docs/FORMAT.md`, document normatif octet par octet : forme
  canonique, forme compressée et sa résolution (D-081, D-084 à D-086, D-091, D-092), contextes
  de séparation de domaine, fonction de hachage (D-087), règle de vérification (D-083), renvoi
  aux vecteurs de référence commités. Un paragraphe écrit la voie post-quantique : v1 n'y
  évolue pas par simple changement de version ; la voie envisagée est la signature des seules
  racines de lots, avec fragmentation. `ARCHITECTURE.md` y renvoie.
- **Alternatives écartées** : section d'`ARCHITECTURE.md` (mélange norme et architecture) ;
  rustdoc de `mx-core` (illisible hors Rust) ; octet d'algorithme réservé (la version
  d'enveloppe suffit, D-019) ; simple justification de L-6.
- **Conséquences** : L-6 et L-8 closes par la publication de `docs/FORMAT.md`.

## D-096 : mesure et ordre des travaux de la tranche 2

- **Statut** : acceptée (cadrage de la tranche 2, passe 4, Q20 et Q21, 2026-12-01)
- **Décision** :
  - la mesure de fin de tranche juge D-080 sur la forme compressée en régime établi
    (identifiant court de nom) ; elle rapporte aussi la forme avec nom complet, qui doit
    tenir pour l'`obs` de 64 o (D-092). Ligne de base : la tranche 1 ; temps sur plusieurs
    graines, médiane et p99 ;
  - ordre (« blocked by ») : outillage #69 à #73 ; puis SHA-256 (D-087), qui change les
    vecteurs ; puis les leviers (plafond de parents, longueur de nom, forme compressée et
    résolution) ; puis la mesure ; l'essai Zenoh (D-048), l'étude HLC de L-4
    (D-090), les vecteurs de l'errata (D-083) et la documentation de L-2 (D-089) vont en
    parallèle ; le gel est bloqué par la mesure, l'essai Zenoh et `docs/FORMAT.md`.
- **Alternative écartée** : leviers avant SHA-256 (vecteurs régénérés deux fois).

## D-097 : critère d'arrêt de la tranche 2 et réponses à l'audit de Heilmeier

- **Statut** : acceptée (cadrage de la tranche 2, passe 5, Q22 à Q25, 2026-12-01) ; amendée par
  D-130 ; complétée par D-144
- **Contexte** : l'audit de Heilmeier (`docs/LIMITES.md`) renvoie au cadrage de la tranche 2
  cinq questions sans réponse : besoin de Project Q, critère d'arrêt, chiffrement et FIPS,
  budget en temps, thèse de repli.
- **Décision** :
  - si la mesure de fin de tranche montre que la cible D-080 n'est pas atteinte, le format
    n'est pas gelé : l'orchestrateur s'arrête et soumet une décision formelle (rouvrir D-088,
    abaisser la cible ou pivoter) ;
  - Project Q (HYDRIS) n'a pas exprimé de besoin à ce jour : les tranches 9 et 14 restent au
    plan, à confirmer avant leur cadrage (Q-2b) ;
  - pas de date butoir : le critère d'arrêt est la mesure ; la durée réelle figure dans le
    résumé de fin de tranche ;
  - thèse de repli : mx devient une spécification ouverte de couche de confiance au-dessus
    d'un transport (Zenoh, Meshtastic, BPv7), avec mesures rejouables, et un budget de trame
    relevé et assumé ;
  - chiffrement et FIPS : réglés par D-087 et D-089 ;
  - le critère d'arrêt des autres chiffres clés (D-060) est fixé au cadrage de la tranche qui
    les mesure.
- **Alternatives écartées** : rouvrir D-088 sans décision ; geler au meilleur résultat ;
  date butoir ; contribuer à p2panda ou iroh-docs plutôt que poursuivre mx.

## D-098 : nom de registre par empreinte de clé sur 64 bits, clé complète dans le contenu

- **Statut** : acceptée (reprise du cadrage de la tranche 2, #77, 2026-12-05)
- **Contexte** : D-029 nomme l'entité de registre avec la clé publique en 64 hexadécimaux :
  `/t1/_mx/state/key/…` fait 82 o. D-092 borne tout nom d'entité à 40 o, texte complet, et
  ses conséquences exigent que les noms de `_mx` y tiennent. Aucun codage texte d'une clé de
  32 o ne tient dans 40 o.
- **Décision** :
  - nom : `/{théâtre}/_mx/state/key/{16 hexadécimaux minuscules}`, soit les 8 premiers
    octets de SHA-256(`"mx/v1/key-name"` ‖ clé publique de 32 o) (D-087) ; ce contexte
    s'ajoute à la liste de D-039 et reste distinct de celui de l'empreinte d'auteur
    (D-085) ;
  - l'empreinte est calculée par `mx-crypto` (fonction publique, constante de contexte à
    côté des autres) ; `mx-registry` l'appelle, sans nouvelle dépendance ;
  - contenu (amende D-043) : enrôlement `{0: 0, 2: clé}`, révocation
    `{0: 1, 1: horizon, 2: clé}`, clé = 32 o bruts. Chaque opération se vérifie seule, même
    une révocation reçue avant son enrôlement ;
  - le registre contrôle que l'empreinte de la clé du contenu égale le segment du nom ;
    sinon rejet. Une collision d'empreinte n'est donc jamais une fausse attribution ;
  - la borne de 40 o se mesure sur le texte complet, `/` compris ; la borne de 64 o par
    segment est conservée.
- **Alternatives écartées** : empreinte de 88 bits (théâtre limité à 2 o) ; exempter `_mx`
  de la borne de 40 o (validation de `EntityName` non uniforme, première opération de
  registre fragmentée) ; clé seulement dans l'enrôlement (la révocation attendrait son
  enrôlement) ; renommage dans #77 (deux crates dans une PR).
- **Conséquences** : un nom de théâtre fait au plus 8 o, pour que le nom de registre tienne
  dans 40 o (32 o + théâtre). Le renommage est une issue de `mx-registry` qui bloque #77 ;
  vecteurs de référence du registre régénérés ; GLOSSARY et ARCHITECTURE mis à jour.

## D-099 : niveau de risque, tampons et porte brouillon / prêt pour les pull requests

- **Statut** : acceptée, amendée par D-100 (cadrage outillage multi-agents, 2026-12-05)
- **Contexte** : plusieurs agents et plusieurs modèles (Claude, Gemini) ouvrent des PR. Rien
  ne vérifie mécaniquement que la CI locale a passé sur le commit poussé, ni que la relecture
  `code-review` a eu lieu, ni qu'un relecteur différent de l'auteur a relu les changements
  sensibles. `guard-hook` (PR #106) ne lit que le format d'appel de Gemini.
- **Décision** :
  - chaque branche reçoit un **niveau de risque** calculé par `xtask` depuis
    `git diff --numstat main...HEAD` et le diff non commité :
    - `high` : crate de `rules::CORE`, `Cargo.toml` racine, `.agents/hooks.json`,
      `.claude/settings.json`, `.github/workflows/`, `rust-toolchain*`, `clippy.toml`,
      `deny.toml`, `docs/DECISIONS.md`, `docs/ARCHITECTURE.md`, ou plus de 400 lignes
      (ajouts + suppressions, hors `Cargo.lock` et fichiers binaires) ;
    - `low` : uniquement des fichiers sous `docs/`, hors `DECISIONS.md` et
      `ARCHITECTURE.md` ;
    - `med` : tout le reste (crates `NON_CORE`, `xtask/`, `scripts/`, tests, CLAUDE.md,
      `.claude/agents/`, `fuzz/`, fichiers inconnus) ;
    - `xtask set-tier` peut monter le niveau, jamais le descendre sous le niveau calculé ;
  - deux **tampons** et l'état de niveau sont stockés dans `git rev-parse --git-dir` (un jeu
    par worktree, jamais commités), liés au SHA de HEAD et à un arbre de travail propre :
    `stamp-ci` (fin de `scripts/ci.ps1` / `ci.sh`, 8 étapes vertes) et `stamp-review`
    (après APPROUVÉ de `code-review`, par l'orchestrateur ; auteur, relecteur, niveau) ;
  - **porte** dans `guard-hook`, pour les formats Gemini et Claude Code (hook `PreToolUse`
    Bash / PowerShell dans `.claude/settings.json`) :
    - `gh pr create` exige le tampon CI à jour, `--draft` et `--label risk:<niveau requis>` ;
    - `gh pr ready` exige en plus le tampon de relecture à jour, d'un niveau au moins égal ;
      pour `med` et `high`, le modèle relecteur diffère du modèle auteur (identifiants
      normalisés : `sonnet` ≠ `opus` suffit) ; pour `low`, le même modèle est admis ;
  - `xtask status` (4 lignes) et `xtask review-pack` (diff seul, hors `Cargo.lock`)
    recommandent un gabarit de modèle (rapide / équilibré / fort ≠ auteur) ; la
    correspondance gabarit → modèle vit dans le skill `.claude/skills/orchestre`, pas dans
    le code ;
  - la règle de D-035 tient : Rust pur dans `xtask`, sans binaire externe hors `git` et
    `gh`, Windows et Linux.
- **Alternatives écartées** : porte de relecture sur `gh pr create` (inverse le cycle de
  CLAUDE.md, où la relecture suit la PR) ; tampons dans `--git-common-dir` (écritures
  concurrentes entre worktrees) ; fichier inconnu classé `low` (contournement par oubli) ou
  `high` (modèle fort pour des PR d'agents) ; éditeur différent exigé (worker Orca
  obligatoire) ; noms de modèles en dur dans `xtask`.
- **Conséquences** : une PR non relue reste un brouillon ; dev-tdd ouvre ses PR en
  `--draft` avec le label `risk:*` ; l'orchestrateur lance `stamp-review` puis
  `gh pr ready` ; labels `risk:low|med|high` créés sur GitHub et décrits dans
  `docs/agents/triage-labels.md` ; la section Contrôles de CLAUDE.md passe de « pas de
  hook » au hook `guard-hook`.

## D-100 : la porte de D-099 est optionnelle ; relecteurs inchangés

- **Statut** : acceptée (2026-12-07) ; amendée temporairement par D-173, puis amendée
  définitivement par D-178
- **Contexte** : la porte brouillon / prêt de D-099 et l'exigence d'un relecteur d'un autre modèle
  ralentissent l'avancée du projet ; dev-tdd et les relecteurs tournent sur sonnet, et des
  relecteurs opus ajouteraient de la latence.
- **Décision** :
  - la porte `gh pr create` / `gh pr ready` de `guard-hook` n'agit que si `XTASK_GATE=1` ; sinon,
    ces commandes passent ;
  - le niveau de risque, les tampons, `xtask status`, `review-pack` et le label `risk:*` restent, à
    titre d'information ;
  - la relecture `code-review` du cycle de CLAUDE.md reste, avec `relecteur-standards` et
    `relecteur-spec` sur sonnet ;
  - relecture croisée par un worker Gemini, optionnelle, à la demande de l'utilisateur ;
  - les interdits de `guard-hook` (fusion, push sur `main`, `docs/adr/`) restent toujours actifs.
- **Alternatives écartées** : relecteurs opus par gabarit (latence) ; retirer le code de la porte ;
  relecture `code-review` facultative.
- **Conséquences** : D-099 est amendée ; une PR n'est plus ouverte en brouillon d'office.

## D-102 : borne d'essais de résolution de la forme compressée

- **Statut** : acceptée (2026-12-07, relecture de #78)
- **Contexte** : D-084 et D-085 font essayer chaque candidat d'une empreinte d'auteur et de
  chaque préfixe de parent. Le nombre de combinaisons est le produit des nombres de
  candidats : sans borne, un journal ou un registre chargé de collisions fabriquées
  multiplie les vérifications de signature d'une seule unité.
- **Décision** : l'ouverture d'une forme compressée calcule d'abord le produit (saturé) des
  nombres de candidats de l'auteur et de chaque préfixe. Au-delà de
  `MAX_RESOLUTION_TRIES = 16`, elle rend `ResolveError::TooManyCandidates` sans vérifier
  aucune signature. Une clé candidate illisible ne vaut pas erreur : la combinaison est
  écartée et, si aucune ne vérifie, l'ouverture rend `InvalidSignature` (D-081).
- **Alternatives écartées** : borne par référence sans borne du produit (jusqu'à 16ⁿ
  vérifications) ; pas de borne ; constante non décidée.
- **Conséquences** : le coût d'ouverture est d'au plus 16 vérifications `verify_strict`.
  L'ordre des octets de la forme compressée n'est pas fixé ici : il l'est par
  `docs/FORMAT.md` (D-095, #86).

## D-103 : le dictionnaire de noms vit dans `mx-crypto`, sans implémenter le résolveur

- **Statut** : acceptée (2026-12-07, relecture de #79)
- **Contexte** : le PRD #75 place le dictionnaire de noms dans `mx-core`, comme
  implémentation du résolveur côté noms. Or l'identifiant court (D-086) est un SHA-256, que
  D-087 met dans `mx-crypto`. `mx-core` ne dépend pas de `sha2`.
- **Décision** :
  - `NameDictionary` (apprendre, résoudre, conflit collant, éviction D-093, `deactivate`) est
    dans `mx-crypto`, à côté du calcul de l'identifiant court ;
  - `ShortNameId`, `NameRef` et `Resolver::name_candidates` restent dans `mx-core` ;
  - le dictionnaire n'implémente pas `Resolver` : l'appelant compose dictionnaire, registre
    et journal dans son résolveur ;
  - le contexte de séparation de domaine est `mx/v1/name-id` (amende D-039).
- **Alternatives écartées** : dictionnaire dans `mx-core` avec l'identifiant injecté par
  `mx-crypto` (deux types pour une même notion) ; `sha2` dans `mx-core` (contredit D-087).
- **Conséquences** : écart au PRD #75 acté. Qui marque une entité inactive n'est pas décidé
  ici : le moteur, en tranche 3 (#125).

## D-104 : un lot compressé résout ses parents internes

- **Statut** : acceptée (2026-12-07, relecture de #81)
- **Contexte** : un nœud regroupe souvent une chaîne de ses propres écritures en un lot ; le
  parent d'une entrée est alors une entrée antérieure du même lot. Le lot canonique l'accepte.
  En forme compressée, le préfixe n'était cherché que dans le journal du récepteur, qui ne
  contient pas encore ces entrées : la chaîne restait non résolue et perdait la compression.
- **Décision** :
  - à l'ouverture d'un lot compressé, un préfixe de parent est résolu par le résolveur et
    aussi parmi les `OpId` des entrées **antérieures** du même lot, calculés dans la
    combinaison essayée ;
  - une entrée ne peut désigner ainsi qu'une entrée antérieure (ordre du fil) ;
  - la borne de D-102 (16) s'applique entrée après entrée au nombre de combinaisons en
    cours pour le lot, parents internes compris : la racine signée dépend de tous les
    `OpId`, les candidats se multiplient donc d'une entrée à l'autre ; au plus 16
    combinaisons complètes, soit 16 vérifications de signature ;
  - une référence résolue ni par le résolveur ni par le lot est listée comme manquante ;
  - le lot avec preuve, qui ne porte qu'une entrée, n'est pas concerné.
- **Alternatives écartées** : lot à parent interne hors de la forme compressée (une chaîne
  perd tout le gain) ; report après le gel du format (#88).
- **Conséquences** : précise D-084 et D-102 pour les lots. À écrire dans `docs/FORMAT.md`
  (#86).

## D-105 : préfixes de parents strictement croissants dans toutes les formes compressées

- **Statut** : acceptée (2026-12-07, relecture de #86)
- **Contexte** : `docs/FORMAT.md` (§6.4) relève un écart d'ordre des parents. Au décodage, les
  formes 3, 4 et 5 acceptent des préfixes non décroissants, doublons compris
  (`CompressedOp::from_fields`). Après résolution, la forme 3 écarte les combinaisons dont les
  `OpId` ne sont pas strictement croissants, tandis que les formes 4 et 5 les trient et les
  dédoublonnent en silence (`Operation::new`). Une même opération avait donc plusieurs
  encodages acceptés.
- **Décision** : les formes 3, 4 et 5 exigent des préfixes de parents strictement croissants ;
  le décodage refuse sinon, avec une erreur de forme, sans trier ni dédoublonner. Critère de
  l'utilisateur : le moins d'étapes et d'octets, sans faille.
- **Alternatives écartées** : tolérant partout (plusieurs encodages pour une opération,
  malléabilité) ; écrire la différence telle quelle (deux règles pour une même notion).
- **Conséquences** : aucun octet ne change pour un encodage valide (l'émetteur trie déjà) ; le
  récepteur vérifie l'ordre au lieu de trier. Correction dans #131, avec la clé publique
  canonique de D-083, que le code n'imposait pas.

## D-106 : conclusion de l'essai Zenoh (D-048) : contrôle passé, trame de lien de 242 o

- **Statut** : acceptée (2026-12-07, cadrage du gel, chantier A) ; complétée par D-199
- **Contexte** : D-048 demande à l'orchestrateur de conclure l'essai Zenoh avant le gel ; la
  conclusion n'était pas écrite (`docs/RESULTATS.md`, essai Zenoh). Mesure : 10 à 65 o ajoutés
  par Zenoh, contre « environ 5 o » attendus ; en-tête de transport complet de 38 à 93 o ; aucune
  fragmentation dans la configuration par défaut ; l'expression de clé ne part en texte que si
  le récepteur s'abonne par motif générique.
- **Décision** :
  - pas d'alerte au sens de D-048 : le format v1 est gelé sur le budget de trame de 200 o
    (D-046) ;
  - la trame de lien nécessaire pour le cas de référence, **242 o** (238 à 293 o selon la
    variante), est reportée dans `docs/ARCHITECTURE.md` §2 et R-6 ; « environ 5 o » est corrigé
    dans `docs/LIMITES.md` ;
  - l'adaptateur Zenoh de la tranche 8 s'abonne sur des expressions de clé exactes, jamais par
    motif générique sur le fil ; la tranche 8 refait la mesure sur l'adaptateur réel (D-048).
- **Alternatives écartées** : traiter 242 o comme un écart grave et rouvrir D-046 avant le gel ;
  reporter toute conclusion à la tranche 8.
- **Conséquences** : critère de l'issue de l'adaptateur Zenoh (tranche 8) ; mises à jour
  documentaires portées par #88.

## D-107 : L-3 ne bloque pas le gel ; un seuil k sur n passera par k révocations ordinaires

- **Statut** : acceptée (2026-12-07, cadrage du gel, chantier A) ; amendée par D-113
- **Contexte** : L-3 : une clé d'administration capturée peut révoquer toutes les autres
  (D-027). Pistes : seuil k sur n pour la révocation d'une clé d'administration (#90), quota de
  têtes par auteur et par entité (#89). Question : ces pistes changent-elles le fil, donc le gel ?
- **Décision** :
  - un futur seuil k sur n s'exprime par **k opérations de révocation ordinaires**, signées
    chacune par une clé d'administration distincte, que le registre compte ; pas de
    multi-signature sur le fil. Seule la sémantique du registre change ;
  - L-3 ne bloque donc pas #88 ; #89 relève de `mx-dag` (tranche 3), #90 de la tranche qui
    reprend le registre.
- **Alternatives écartées** : ne pas geler avant le cadrage complet de L-3 (une multi-signature
  changerait le fil) ; ne pas bloquer sans fixer la forme du seuil (risque d'une v2 forcée).
- **Conséquences** : amende la piste 1 de L-3 (`docs/LIMITES.md`) ; contrainte de forme pour le
  cadrage de #90.

## D-108 : un chiffrement d'en-tête propre à mx sera une version d'enveloppe v2

- **Statut** : acceptée (2026-12-07, cadrage du gel, chantier A) ; complétée par D-145
- **Contexte** : D-089 reporte à la tranche 15 le chiffrement d'en-tête propre à mx, donc après le
  gel du format v1. Le décodeur juge la version d'enveloppe en premier et refuse une version
  inconnue (`docs/FORMAT.md` §3, `CodecError::UnsupportedVersion`).
- **Décision** :
  - le chiffrement d'en-tête, s'il est fait, est une nouvelle **version d'enveloppe** (v2) ; le
    format v1 ne réserve aucune place pour lui (D-089 inchangée) ;
  - #88 vérifie qu'un test prouve qu'un décodeur v1 refuse une enveloppe de version inconnue
    avec une erreur typée, sans paniquer.
- **Alternatives écartées** : réserver dès v1 un champ ou des octets (écarté par D-089) ; ne rien
  prévoir avant la tranche 15.
- **Conséquences** : précise D-089 et le contenu de la tranche 15 (D-064) ; critère ajouté à #88.

## D-109 : le verdict de relecture est posté en commentaire de la pull request

- **Statut** : acceptée (2026-12-07, cadrage du processus, chantier C) ; amendée par D-122 et
  D-186 ; complétée par D-173 et D-178
- **Contexte** : 11 PR fusionnées (#102 à #106, #112 à #114, #121, #124, #129) n'ont aucune trace
  visible d'APPROUVÉ, alors que leurs commits « relecture » montrent que la relecture a eu lieu.
  Le tampon de relecture (D-099) est local et jamais commité, et la porte est optionnelle (D-100) :
  rien ne reste visible sur GitHub.
- **Décision** :
  - après chaque relecture `code-review`, l'orchestrateur poste le verdict en commentaire de la
    PR : « code-review : APPROUVÉ @<sha> » ou les remarques classées, pour les deux axes, avec les
    mineurs ; aucune PR n'est annoncée « prête à fusionner » sans ce commentaire sur son dernier
    commit relu ;
  - les 11 PR passées sont acceptées telles quelles, sans nouvelle relecture ; l'écart est noté
    dans le `/retro` de fin de tranche 2.
- **Alternatives écartées** : rendre de nouveau la porte obligatoire (revient sur D-100, relance
  l'outillage) ; statu quo ; relire à nouveau #124 et #129, ou les 11 PR.
- **Conséquences** : étape 5 de CLAUDE.md complétée ; aucun outil nouveau.

## D-110 : moratoire sur l'outillage jusqu'au gel ; un seul `/retro` pour les tranches 1 et 2

- **Statut** : acceptée (2026-12-07, cadrage du processus, chantier C)
- **Contexte** : 11 des 23 PR de #102 à #132 portent sur le processus ou l'outillage ; le PRD
  outillage #107 est ouvert et la séparation agentique (D-101 réservée) attend le gel #88. Le
  `/retro` de fin de tranche 1 n'a pas été fait (le `cargo mutants` complet l'a été, e07aa74, #67).
- **Décision** :
  - jusqu'au gel du format v1 (#88), aucun nouveau travail d'outillage ou de processus : #107 et
    la séparation agentique attendent ; seuls les bugs de `guard-hook` sont corrigés ;
  - le `/retro` de fin de tranche 2 couvre aussi la tranche 1.
- **Alternatives écartées** : outillage en parallèle de la tranche 2 ; clore #107 ; `/retro` de la
  tranche 1 tout de suite ; pas de rétrospective pour la tranche 1.
- **Conséquences** : la tranche 2 avance par #131, #87 puis #88.

## D-111 : une source unique par fait dans la documentation

- **Statut** : acceptée (2026-12-07, cadrage de la documentation, chantier B) ; complétée par D-146
- **Contexte** : audit de la documentation : les copies ont divergé des sources et des décisions.
  ARCHITECTURE §3.2 recopie FORMAT §2.3 (« trois formes » contre six, parents sans plafond) ;
  §4.2 recopie `mx-ports` ; INTEGRATION §6 recopie le trait `Adapter` ; le glossaire décrit
  comme existants `mx-link`, `mx-metrics` et `mx-adapter-cot`, prévus aux tranches 6, 9 et 11 ;
  PLAN, ARCHITECTURE et INTEGRATION portent des en-têtes de statut qui vieillissent à chaque
  tranche. #135 a ajouté des `README.md` de crate qui recopient la rustdoc, FORMAT et
  ARCHITECTURE §4.1 (carte des modules, invariants, dépendances). Chaque D-NNN devait être
  reportée à la main dans quatre ou cinq fichiers.
- **Décision** :
  - chaque fait vit dans **un seul** document, les autres y renvoient sans recopier :
    - le fil (champs, formes, tailles, règles de décodage) : `docs/FORMAT.md` ;
    - les ports et leurs traits : la rustdoc de `mx-ports` ;
    - la liste des crates et les règles de dépendance : `docs/ARCHITECTURE.md` §4.1, avec pour
      chaque crate « existe » ou « prévu, tranche N » ;
    - le vocabulaire : `GLOSSARY.md`, sans nom de crate ;
    - les choix : `docs/DECISIONS.md` ;
    - l'état des tranches : `UNDERSTANDING.md` seul (étape 9 de CLAUDE.md) ;
  - un `README.md` de crate est une **orientation courte** (une vingtaine de lignes) : rôle du
    crate, place dans l'hexagone, liens vers la rustdoc, FORMAT et ARCHITECTURE §4.1 ; ni carte des
    modules, ni liste de types, ni invariants ;
  - `docs/course/` est une **exception explicite** : la vulgarisation reformule, mais chaque
    chapitre renvoie à sa source et ne donne aucun chiffre de format sans lien ;
  - ARCHITECTURE §3.2 et INTEGRATION §6 deviennent des renvois (§4.2 l'est déjà depuis #135) ; les
    README de crate sont réduits ; la section « Crates »
    du glossaire est retirée ; PLAN, ARCHITECTURE et INTEGRATION perdent leur en-tête de statut ;
  - le ménage est un ticket de la tranche 2 qui bloque le gel (#88) ; le contrôle mécanique de
    dérive (`xtask`) est en attente (D-110).
- **Alternatives écartées** : garder les copies et les synchroniser (la dérive revient à chaque
  décision) ; ne retirer que la copie du format ; garder la section « Crates » marquée « prévu » ;
  en-têtes de statut mis à jour à chaque tranche ; README de crate source de sa carte de modules,
  ou gardés complets ; vulgarisation réduite à des renvois ; intégrer le ménage à #88 ou le faire
  après le gel.
- **Conséquences** : règle ajoutée à `docs/agents/domain.md` ; le ménage est un ticket qui
  bloque #88.

## D-112 : statut des décisions tenu à jour ; validation a posteriori des décisions proposées

- **Statut** : acceptée (2026-12-08, cadrage de la documentation, chantier D) ; complétée par D-238
- **Contexte** : audit de `docs/DECISIONS.md` : 23 décisions restées « proposées », dont 21
  appliquées dans le code (preuves vérifiées sur `main`) ; D-005, D-012, D-020 et D-039 ne
  disaient pas que D-087 les amende ; D-064 ne citait pas le chiffrement d'en-tête de D-089 et
  D-108 ; D-001 à D-078 n'ont pas de date.
- **Décision** :
  - une décision qui remplace ou amende une autre met à jour, **dans le même commit**, la seule
    ligne Statut de l'ancienne : « remplacée par D-xxx », « amendée par D-xxx » ou « complétée
    par D-xxx » ; le corps d'une ancienne décision n'est jamais réécrit ;
  - toute décision porte une date à partir de D-079 ; les plus anciennes restent sans date
    (`git log` la donne), aucune n'est inventée ;
  - passent à « acceptée (validation a posteriori, 2026-12-08) » : D-002, D-003, D-007, D-010,
    D-011, D-014, D-019, D-021 à D-023, D-025, D-038 à D-044, D-073 à D-076. Pour D-007
    (coalescence des `obs`) et D-011 (rejet de `order` à l'ingestion), le reste est à faire en
    tranche 3 ;
  - D-006 (DAG par entité) reste « proposée » jusqu'au cadrage de la tranche 3 ;
  - D-005, D-012, D-020 et D-039 : « amendée par D-087 » (D-039 aussi par D-098 et D-103) ;
    D-064 : « complétée par D-089 et D-108 ».
- **Alternatives écartées** : index par sujet en tête du fichier (deux endroits à tenir, contre
  D-111) ; dater les anciennes décisions depuis git ; revoir les décisions une par une ; laisser
  « proposée » et faire foi au code.
- **Conséquences** : règle ajoutée à `docs/agents/domain.md`.

## D-113 : la forme du seuil k sur n est choisie au cadrage de la tranche 5

- **Statut** : acceptée (2026-12-08, triage de #62 et #90) ; complétée par D-135
- **Contexte** : D-107 retient « k révocations ordinaires, sans multi-signature sur le fil »,
  en opposant cette forme à une multi-signature qui changerait le fil. Or FROST (RFC 9591,
  proposé dans #90) produit une signature Ed25519 standard de 64 o : il ne change pas le fil
  non plus. D-107 l'écartait donc sur une prémisse fausse.
- **Décision** :
  - L-3 ne bloque toujours pas le gel (D-107 inchangée sur ce point) ;
  - la forme du seuil k sur n pour la révocation d'une clé d'administration (k révocations
    ordinaires comptées par le registre, ou une révocation signée au seuil par FROST) est
    choisie au cadrage de la tranche 5 (#90) ; les deux formes laissent le format v1 intact.
- **Alternatives écartées** : garder k révocations sans réexamen ; choisir FROST dès maintenant.
- **Conséquences** : amende D-107 ; `docs/LIMITES.md` §L-3 et #90 sont mis à jour.

## D-114 : périmètre du moteur minimal de la tranche 3

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08)
- **Contexte** : PLAN §1 annonce `mx-dag`, `mx-store-mem` et un `mx-engine` minimal ;
  ARCHITECTURE §5 donne la forme visée des événements et des actions ; D-051 impose
  l'identifiant de lien dès la tranche 3 ; aucun `Resolver` de production n'existe.
- **Décision** :
  - événements : `LocalWrite`, `FrameReceived`, `Tick`, `LinkUp`, `LinkDown`, avec
    identifiant de lien ; actions : `Send` (avec identifiant de lien) et `Publish` ;
  - pas d'ordonnanceur : une action `Send` par opération et par lien, une enveloppe par
    trame ; le port `Scheduler` est branché en tranche 5. Fusion CRDT (tranche 4), garde
    (tranche 5) et réconciliation (tranche 6) ne sont pas branchées ;
  - réception : formes 0 à 5, avec un `Resolver` de production (dictionnaire de noms,
    registre, journal) ; émission : forme 3 quand elle s'applique, sinon forme 0 ; les lots
    (formes 1, 2, 4, 5) attendent l'ordonnanceur ;
  - `Publish` d'une entité `state` porte le contenu et le HLC de l'opération qui vient d'être
    insérée ; la tranche 4 y met l'état fusionné sans changer `EntityUpdate` ;
  - les opérations de registre reçues (FORMAT §9) sont vérifiées, insérées puis admises au
    registre (`Registry::admit`) ; le seuil k sur n reste à la tranche 5 (D-113) ;
  - `mx-store-mem` implémente tout le port `Store`, `sync_keys` compris.
- **Alternatives écartées** : une file FIFO derrière `Scheduler` dès la tranche 3 (le
  remplissage de `next_frame` est le travail de la tranche 5, il serait écrit deux fois) ;
  forme 0 seule à l'émission ; registre figé à la construction du moteur ; `Store` partiel.
- **Conséquences** : L-10 est déjà fermée par `check-deps` (`xtask/src/calls.rs`) :
  `docs/LIMITES.md` est mis à jour. Les tickets #137 et #145 (`mx-crypto`) font partie de la
  tranche, sans dépendre du moteur ; #137 précède la mesure (D-119).

## D-115 : couche trame de la tranche 3 : enveloppe et demande de parents

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08) ; amendée par D-123
- **Contexte** : le format v1 gelé (tag `format-v1`) ne définit que des enveloppes ; D-047
  réserve 4 o à l'étiquette de trame, dont le format est fixé aux tranches 3 et 5.
- **Décision** : la tranche 3 définit deux types de trame : la trame d'enveloppe et la
  **demande de parents**. L'acquittement vient en tranche 5 avec la garde. La couche trame
  est spécifiée dans une nouvelle section de `docs/FORMAT.md`, avec vecteurs ; elle ne
  modifie aucun octet de l'enveloppe v1 et respecte la réserve de 4 o (D-047).
- **Alternatives écartées** : enveloppe seule (un nœud qui a manqué une opération reste
  bloqué jusqu'à la tranche 6) ; acquittement défini dès maintenant (dessiné avant son
  besoin, contraire à D-051).
- **Conséquences** : la section « Trame » de FORMAT est complétée en tranche 5.

## D-116 : opérations en attente de parents : tampon borné, demande ciblée, relance

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08) ; amendée par D-123 ; complétée par
  D-126
- **Décision** : une opération valide dont un parent manque entre dans un tampon d'attente
  de capacité configurable ; plein, il évince la plus ancienne. Une demande de parents part
  vers le lien d'où l'opération est venue, puis est relancée sur `Tick` après un délai
  configurable tant que le parent manque. Un scénario `mx-sim` avec pertes le vérifie.
- **Alternatives écartées** : demande sans relance (une demande perdue bloque jusqu'à la
  tranche 6) ; tampon non borné (une clé capturée remplit la mémoire, L-3).

## D-117 : entité inactive : aucune opération depuis une durée configurable

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08, #125) ; complétée par D-128
- **Contexte** : le dictionnaire de noms évince d'abord les entités inactives (D-093), mais
  rien n'appelle `deactivate`.
- **Décision** : le seuil d'inactivité (voir « Entité inactive », GLOSSARY) est une durée
  configurable, mesurée sur le temps de `Tick` ; le moteur le vérifie à chaque `Tick` et
  appelle `deactivate`.
- **Alternatives écartées** : une durée par classe ; report en tranche 4.

## D-118 : équivoque : compteur dans le moteur, sans quota en tranche 3

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08, #89) ; complétée par D-177
- **Décision** : le moteur compte, par auteur, les équivoques (GLOSSARY) ; le compteur est
  interrogeable et un scénario `mx-sim` « clé capturée » le vérifie. Aucun quota de têtes et aucune
  action nouvelle en tranche 3 ; le quota et la preuve transmissible pour la révocation sont cadrés
  en
  tranche 5 avec #90.
- **Alternatives écartées** : quota strict en tranche 3 (refuserait des branches légitimes
  après une partition) ; action `Equivocation` relayée à l'hôte.
- **Conséquences** : piste pour la tranche 5, la preuve d'équivoque formée de deux opérations
  signées du même auteur sur les mêmes parents (`docs/recherche/t3-p2panda-willow.md`) ;
  ni p2panda ni Willow ne détectent l'équivoque.

## D-119 : protocole de la mesure d'insertion de la tranche 3

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08)
- **Décision** : la mesure de D-060 suit le chemin `FrameReceived` → insertion dans le store
  mémoire ; forme 0 comparée aux formes 1 et 2 ouvertes, N = 1, 10, 50 ; ligne de base :
  l'ouverture `mx-crypto` seule, pour isoler le surcoût du moteur ; plusieurs graines,
  médiane et p99 dans `docs/RESULTATS.md`.
- **Alternative écartée** : mesurer l'insertion dans `mx-dag` seule.

## D-120 : `mx-sim` minimal dès la tranche 3

- **Statut** : acceptée (cadrage de la tranche 3, 2026-12-08)
- **Contexte** : D-116 à D-118 demandent des scénarios à plusieurs nœuds ; PLAN §1 place
  `mx-sim` et `mx-transport-sim` en tranche 6, et les deux crates sont vides.
- **Décision** : la tranche 3 livre un `mx-sim` minimal (exécuteur à temps virtuel et graine
  unique, N moteurs, scénarios écrits en Rust) et un `mx-transport-sim` minimal (un lien par
  paire, perte et latence). La tranche 6 les étend (scénarios TOML, plusieurs liens par paire,
  fenêtres de disponibilité D-055, mesures `mx-metrics`) sans les réécrire.
- **Alternatives écartées** : un banc jetable dans les tests de `mx-engine` (écrit deux
  fois) ; aucun test à plusieurs nœuds avant la tranche 6.
- **Conséquences** : PLAN §1, lignes des tranches 3 et 6, et ARCHITECTURE §4.1, lignes
  `mx-sim` et `mx-transport-sim`, mis à jour.

## D-121 : listes blanches de `mx-dag` et `mx-engine` ; `mx-store-mem` en dépendance de test

- **Statut** : acceptée (2026-12-08, relecture de la PR #163, choix de l'utilisateur) ; amendée
  par D-149
- **Contexte** : D-035 donne une ligne de liste blanche par crate du cœur ; `mx-engine` déclare
  ses premières dépendances avec #154, `mx-dag` avec #155. Ses tests utilisaient un double écrit à
  la main du port `Store`, car la liste blanche de test n'admet que `proptest` (et `criterion` dans
  `mx-crypto`).
- **Décision** :
  - ligne de `mx-dag` (dépendances directes normales) : `mx-core`, `mx-ports`, `thiserror` ;
  - ligne de `mx-engine` : `mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-dag`,
    `thiserror` ;
  - dépendances de test de `mx-engine` et de `mx-dag` : `proptest` et `mx-store-mem`. Leurs tests
    tournent sur le store mémoire, déjà validé par la suite de contrat `Store` (#153).
- **Alternatives écartées** : garder le double (il peut s'écarter du port) ; un double qui passe
  lui aussi la suite de contrat (deux implémentations à maintenir pour un seul usage).
- **Conséquences** : amende D-035 ; `xtask` (`check-deps`) est aligné par #163 (`mx-engine`) et
  #155 (`mx-dag`). `mx-store-mem` n'appartient pas au cœur et reste hors des dépendances
  normales.

## D-122 : un statut de commit `code-review` vérifie le verdict de relecture

- **Statut** : acceptée (2026-12-08, retro des tranches 1 et 2, #147 et #165) ; complétée par D-186
- **Contexte** : D-109 fait poster le verdict en commentaire de la PR, sans rien qui le vérifie ;
  11 PR ont été fusionnées sans verdict visible.
- **Décision** : un job de CI pose un statut de commit `code-review` sur la tête de chaque PR. Il
  est vert seulement si un commentaire commence par « code-review : APPROUVÉ @<sha de la tête> »
  et vient d'un compte OWNER, MEMBER ou COLLABORATOR. Le job n'exécute jamais le code de la PR
  (il compile le `xtask` de la branche principale). Sans verdict, le job sort sans erreur et seul
  le statut porte l'échec (#165). L'utilisateur rend ce statut « required » sur la branche
  principale.
- **Alternatives écartées** : un check run portant le même nom que le statut (deux signaux
  contradictoires, relecture de #151) ; un job qui échoue sans verdict (croix rouge permanente,
  #165) ; tout auteur de commentaire admis.
- **Conséquences** : amende D-109. Un premier passage échoue tant que le `xtask` de la branche
  principale ne connaît pas `check-review` (amorçage, PR #151).

## D-123 : demande de parents par préfixe ; deux tampons d'attente ; relances bornées

- **Statut** : acceptée (2026-12-08, questions de l'utilisateur avant #156 et #157) ; complétée
  par D-127 ; amendée par D-204
- **Contexte** : en forme compressée, un parent n'est connu que par un préfixe de 16 o (D-084),
  un nom par un identifiant court (D-086, D-092) et un auteur par une empreinte de 4 o (D-085).
  Tant qu'une référence n'est pas résolue, le récepteur ne peut ni reconstruire la forme
  canonique ni vérifier la signature (D-081) : l'opération en attente n'est pas vérifiée et
  n'a pas d'`OpId`. Le PRD #152 décrivait une demande par `OpId` et D-116 des relances sans
  limite.
- **Décision** :
  - **demande** : la demande de parents désigne des opérations par préfixe (un champ de 16 o ;
    un `OpId` complet s'y ramène par ses 16 premiers octets) et des noms par identifiant court ;
  - **réponse** : le voisin renvoie des opérations ordinaires, sans nouveau type de trame,
    chacune sous la forme que permet son attestation : signée seule, en forme 3 (ou 0) ; issue
    d'un lot, en forme avec preuve (5, ou 2). Pour un préfixe, il renvoie les opérations dont
    l'`OpId` commence par lui, avec le nom complet si l'enveloppe tient, sinon avec
    l'identifiant court. Pour un identifiant de nom, il renvoie la plus petite opération de
    l'entité qui tient avec le nom complet ; en pratique la première, sans parents, qui a porté
    le nom à la création (D-092 : « en réponse à une demande »). Le voisin ne répond pas quand
    il n'a plus le nom, quand l'identifiant est en conflit (D-086), ou quand aucune forme ne
    tient dans le budget de trame (par exemple une forme avec preuve issue d'un grand lot) ;
    l'entrée du demandeur expire alors, et la réconciliation de la tranche 6 la récupère ;
  - **deux tampons** bornés et configurables, chacun évinçant sa plus ancienne entrée quand il
    est plein : l'un pour les opérations vérifiées dont un parent manque (formes canoniques 0,
    1 et 2), l'autre, plus petit, pour les trames non vérifiées (forme compressée dont une
    référence n'est pas résolue) ;
  - **entrée non vérifiée** : sa clé est le SHA-256 des octets de l'enveloppe reçue, ce qui
    écarte les doublons ; l'ingestion rend « en attente de références » avec les préfixes et
    identifiants de nom manquants. Une fois ses références résolues, elle est revérifiée en
    entier : signature invalide ou trop de candidats (D-102) donnent un refus et l'abandon de
    l'entrée ;
  - **auteur inconnu** (empreinte absente du registre) : la trame attend dans le tampon des
    non vérifiées sans demande, car un enrôlement ne se demande pas par empreinte ; elle se
    résout quand l'enrôlement arrive par le flux normal ; sinon elle expire au bout du délai
    total de N relances, ou plus tôt par éviction ;
  - **relances** : au plus N (configurable), délai doublé à chaque relance ; ensuite l'entrée
    est abandonnée et comptée. La réconciliation de la tranche 6 la récupère.
- **Alternatives écartées** : un troisième type de trame portant un nom seul (contraire au
  « pas de message de définition séparé » de D-092) ; renvoi de l'opération enfant en forme 0
  (souvent au-delà de 200 o) ; un seul tampon (un flot de trames non vérifiées évincerait les
  opérations vérifiées) ; refus immédiat d'une trame compressée non résolue ou d'un auteur
  inconnu (une simple perte ou un enrôlement en retard coûterait jusqu'à la tranche 6) ;
  relances sans limite.
- **Conséquences** : amende D-115 et D-116, complète D-081. #156 est bloqué par #157 (il lui
  faut la réception compressée) ; #157 refuse une référence non résolue jusqu'à #156.

## D-124 : positionnement civil du projet ; périmètre d'usage écrit une seule fois

- **Statut** : acceptée (2026-12-13, demande de l'utilisateur) ; amendée par D-136 et D-263
- **Contexte** : aucun document ne disait l'usage visé ; le périmètre « pas de logique de
  commande d'équipement » était répété en négatif dans le README, UNDERSTANDING, CLAUDE.md,
  ARCHITECTURE et la rustdoc de `mx-ports` ; `docs/LIMITES.md` L-9 décrivait la niche de mx
  par des marchés de défense. Le projet en donnait une image fausse.
- **Décision** :
  - l'usage visé est écrit en tête du README, d'UNDERSTANDING et d'ARCHITECTURE §1 : prototype
    de recherche sur la robustesse des réseaux maillés, pour des communications civiles (par
    exemple des flottes de drones de spectacle) ;
  - le périmètre d'usage a une source unique, ARCHITECTURE §1, formulée positivement ; les
    autres documents y renvoient. Le garde-fou reste entier : classe `order` réservée,
    rejetée à l'ingestion, `OrderHandler` sans implémentation (D-010, D-011, contrôle
    `check-hygiene`) ;
  - L-9 garde l'analyse des systèmes comparables, sans les références propres aux marchés de
    défense.
- **Alternatives écartées** : garder la phrase négative répétée (elle donne l'image d'un
  système d'armement) ; masquer les noms par un codage (illisible pour un lecteur humain, et
  ne change pas le contenu) ; réécrire le brief d'origine de l'utilisateur ou l'archive
  `docs/questions/` (textes d'origine, conservés tels quels).
- **Conséquences** : D-010 et D-011 restent inchangées sur le fond. Le nom public du projet
  (R-3) reste à décider.

## D-125 : adaptateur CoT direct, bidirectionnel sur TCP

- **Statut** : acceptée (2026-12-14, cadrage de l'adaptateur CoT de la tranche 9) ;
  amendée par D-231 ;
  complétée par D-211, D-213 et D-229
- **Contexte** : D-063 prévoit `mx-adapter-cot`, indépendant de Q-2b, pour convertir du CoT
  XML en `obs` compactes. HYDRIS documente maintenant sa propre interopérabilité CoT
  bidirectionnelle, mais le plugin natif mx ↔ HYDRIS reste à vérifier selon D-061 et Q-2b.
  Le projet veut pouvoir relier directement un système TAK/CoT sans HYDRIS.
- **Décision** :
  - `mx-adapter-cot` se connecte comme client TCP à un serveur CoT ; l'échange est
    bidirectionnel : les événements CoT pris en charge deviennent des opérations `obs`, et
    seules les observations des entités CoT suivies par cette connexion sont publiées en
    retour, jamais vers leur connexion d'origine (suppression des échos) ;
  - l'UID CoT est converti en un identifiant mx déterministe. L'UID original et l'identifiant
    configuré de la connexion sont conservés dans le contenu comme provenance, sans prétendre
    authentifier l'émetteur de l'événement. La clé mx signeuse est celle de l'adaptateur ;
  - les champs de départ sont l'UID, le type, les temps CoT, l'expiration `stale` et la
    position compacte prévus par D-063. Un événement expiré est refusé. Pour un même UID,
    un événement dont `time` est antérieur ou égal à la dernière version CoT connue est
    refusé (doublon à heure égale compris). Ce refus vaut pendant la vie du processus ;
    après un redémarrage, aucune garantie n'est annoncée tant que la reprise de cette
    référence n'est pas décidée (#181) ;
  - la connexion TCP utilise TLS avec validation du certificat serveur ; mTLS est facultatif
    lorsque le serveur le permet. Le chiffrement par lien reste un prérequis de déploiement
    (D-089) ;
  - le PRD #179 fixe l'algorithme et la longueur de l'identifiant dérivé et le traitement des
    collisions. Les détails XML arbitraires sont hors périmètre : seules les précisions `hae`,
    `ce` et `le` sont reprises. La reprise de la dernière heure CoT connue après redémarrage
    (persistée, restaurée depuis l'état mx ou remise à zéro) est une décision de
    l'utilisateur, à inscrire dans une D-NNN avant l'activation de l'ingress (#181).
- **Alternatives écartées** : passer uniquement par HYDRIS (ne permet pas l'intégration directe
  demandée et dépend de Q-2b) ; émettre toutes les `obs` mx (certaines n'ont pas de
  représentation CoT définie et cela crée des risques d'écho) ; ordonner les mises à jour
  CoT seulement par leur heure d'arrivée dans mx (une ancienne mise à jour retardée pourrait
  remplacer une plus récente).
- **Conséquences** : complète D-063. Le PRD de tranche 9 doit tester les deux directions,
  l'expiration, le rejet des événements anciens, la stabilité de l'identifiant, les collisions,
  l'absence de boucle d'écho et TLS. L'identifiant CoT et sa provenance ne changent pas le
  modèle d'auteur mx. La décision de reprise après redémarrage (#181) complétera celle-ci.

## D-126 : scénario « parents perdus » : toute opération qui a un descendant reçu finit par être reçue

- **Statut** : acceptée (2026-12-14, choix de l'utilisateur noté dans #172 le 2026-12-13,
  inscrit au journal à la mise à jour du PRD #152) ; complète D-116 ; complétée par D-141
- **Contexte** : le PRD #152 demandait que le scénario « parents perdus » converge à 30 % de
  perte sur 10 graines. En tranche 3, un nœud ne découvre une opération perdue que par un
  descendant qui la cite, et la demande alors (D-116, D-123). Rien ne signale la perte de la
  dernière opération d'une entité, et le moteur ne relaie pas (D-114). Une convergence
  complète n'est pas atteignable sans la réconciliation de la tranche 6.
- **Décision** : le critère du scénario « parents perdus » (30 % de perte, 10 graines) est :
  toute opération dont un descendant a été reçu finit par être reçue. La dernière opération
  d'une entité, perdue sans descendant, n'est pas exigée en tranche 3.
- **Alternative écartée** : la convergence complète en tranche 3 ; elle demande un moyen de
  découvrir une opération que rien ne cite, c'est-à-dire la réconciliation (tranche 6).
- **Conséquences** : le récit 29 et le critère du PRD #152 suivent cette formulation, ainsi
  que le critère de #172. La convergence complète sous perte est un critère de la tranche 6.

## D-127 : auteur inconnu : attente dans toutes les formes

- **Statut** : acceptée (2026-12-14, choix de l'utilisateur à la mise à jour du PRD #152) ;
  complète D-123
- **Contexte** : D-123 fait attendre une trame compressée dont l'auteur est inconnu, et écarte
  le refus immédiat, car un enrôlement en retard coûterait jusqu'à la tranche 6. #158 refuse
  en revanche une opération en forme canonique dont l'auteur est absent du registre. Sans
  relais (D-114), l'enrôlement peut arriver après la première opération de l'auteur : la
  forme canonique la perdrait jusqu'à la tranche 6, la forme compressée non.
- **Décision** :
  - une opération dont l'auteur est absent du registre attend, quelle que soit sa forme, sans
    demande, jusqu'à l'admission de son enrôlement ; sinon elle expire au bout du délai total
    des N relances, ou plus tôt par éviction (D-123) ;
  - une opération dont l'auteur est connu mais non autorisé à son HLC (révocation et
    horizon, D-028, D-074) reste refusée ;
  - le tampon d'attente borné et son éviction (D-123) limitent le coût d'un flot d'auteurs
    inconnus ; le choix du tampon pour la forme canonique est fait dans #172.
- **Alternatives écartées** : garder le refus en forme canonique (comportement différent selon
  la forme pour la même situation, et perte jusqu'à la tranche 6) ; modifier #158 pendant son
  développement (le refus y est déjà implémenté et testé).
- **Conséquences** : #158 livre le refus ; #172 étend l'attente aux formes canoniques et
  remplace le test `an_unknown_author_is_refused_then_accepted_once_its_enrolment_is_received`
  de #158 par un test d'attente. Le récit 11 et les critères du PRD #152 sont précisés.

## D-128 : l'inactivité ne change l'ordre d'éviction des noms que si l'horloge recule

- **Statut** : acceptée (2026-12-14, choix de l'utilisateur à la relecture de #199, #125) ;
  complète D-117
- **Contexte** : #125 implémente D-117. Le moteur rafraîchit le nom d'une entité dans le
  dictionnaire (D-093) et son échéance d'inactivité au même moment, à chaque opération écrite
  ou reçue, et la durée d'inactivité est la même pour toutes les entités. Tant que le temps
  fourni au moteur ne recule pas, l'entité la moins récemment utilisée est donc toujours la
  première devenue inactive : l'éviction par (actif, ancienneté) choisit la même victime que
  l'éviction par ancienneté seule. La démonstration est dans la PR #199.
- **Décision** :
  - D-117 reste en place : le moteur appelle `deactivate` sur `Tick` et compte les
    désactivations ;
  - la preuve que l'appel change l'ordre d'éviction passe par un test au seam du moteur avec un
    temps qui recule, et par les mutants ; le scénario `mx-sim` sous charge de noms prouve la
    désactivation sur `Tick`, sans distinguer à lui seul l'inactivité de l'ancienneté ;
  - le critère du PRD #152 « l'éviction du dictionnaire choisit d'abord les entités inactives,
    sous charge de noms » est reformulé en conséquence.
- **Alternatives écartées** : faire reculer l'horloge virtuelle de `mx-sim` (contraire à son
  temps monotone, D-120) ; changer la politique du dictionnaire de noms dans `mx-crypto` pour
  distinguer l'usage d'un nom et l'activité d'une entité (hors périmètre de #125, rouvre D-093).
- **Conséquences** : D-117 n'a d'effet observable qu'après un recul de l'horloge de l'hôte
  (par exemple une resynchronisation). À réexaminer quand l'usage d'un nom sera distinct de
  l'activité de son entité, ou quand la durée d'inactivité dépendra de l'entité.

## D-129 : 1ʳᵉ revue d'architecture post-T3 : maintien de D-017 et 6 approfondissements pré-T4

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture, D-052) ; maintient D-017, amende
  D-029, D-031, D-043, complète D-002, D-012, D-035, D-081 et D-085 ; précisée par
  D-214
- **Contexte** : à l'issue des 3 premières tranches réalisées (D-052), la revue d'architecture a
  examiné les 8 crates implémentés (`mx-core` à `mx-sim`), le découpage de `mx-core` (mandat
  D-017), les limites L-14 et L-15 et le recul de débit `state` en lot de 50 relevé en fin de
  tranche 3 (`docs/RESULTATS.md`).
- **Décision** :
  - **maintien de D-017 (`mx-core`)** : ne pas scinder `mx-core` (1 785 lignes propres, invariants
    `EntityName` et `Operation` encapsulés entre constructeurs et décodage canonique) ; les
    formats de deltas CRDT (tranche 4) vivent dans `mx-crdt` ;
  - **6 issues de refactor pré-T4 retenues** :
    1. **Indexation `mx-ports::Store`** (voie D-051) : ajouter `ops_by_prefix`, `entity_ops` et
       `entities_by_author` avec implémentation par défaut de repli sur `sync_keys`/`get`,
       surcharger en O(log N) dans `MemStore`, étendre la suite de contrat `Store` et supprimer
       `parents_by_prefix`, `entity_ops` et `scan_keys` de `mx-dag` (clôt L-15) ;
    2. **Couture unifiée des 6 formes d'enveloppe (`0..=5`)** : décodeur unique en une passe CBOR
       dans `mx-core` (supprime le double décodage CBOR sur 100 % des trames compressées),
       ouverture par valeur sans clonage de lot et scellement vérifié sans auto-vérification dans
       `mx-crypto`, suppression du `RefCell` d'`EngineResolver` (format v1 sur le fil inchangé) ;
    3. **Sémantique `_mx` et auteurs connus dans `mx-registry`** : émettre `_mx` avec
       `parents = []` (autorisé par `FORMAT §2.3`), inclure les clés d'ancre dans
       `author_candidates` tout en maintenant `is_authorized == false` hors `_mx`, ajouter
       `knows_author` en O(log N), la pré-validation sans clonage et des constructeurs `_mx`
       purs (clôt L-14 et ramène une révocation à ~174 o en forme 3) ;
    4. **Extraction de `mx-engine::pending`** : retirer `WaitingBuffer` de `mx-dag`, déplacer les
       tampons d'attente et relances dans un module interne `mx-engine::pending`, et unifier le
       cycle de vie d'inactivité du dictionnaire de noms ;
    5. **Unification de `mx_dag::insert`** : court-circuiter la détection d'équivoque pour `obs`
       et restituer la `VerifiedOp` uniquement sur `MissingParents` (zéro clone nominal, efface le
       recul PR #202) ; la levée du rejet dur HLC `+5 s` sur `state`/`_mx` (L-4, D-022) est
       gardée pour le cadrage de la tranche 4 ;
    6. **Cœur `#![no_std]` + `alloc`** : remplacer les 3 seuls `HashMap`/`HashSet` de `mx-crypto`
       par `alloc::collections::{BTreeMap, BTreeSet}` (sans `hashbrown`), passer `minicbor` et
       `thiserror` en `default-features = false`, poser `#![no_std]` sur les 6 crates du cœur et
       ajouter un contrôle CI `--no-default-features`.
- **Alternatives écartées** : scinder `mx-core` (casse l'encapsulation des invariants) ; garder
  les scans `mx-dag` avec des caches RAM ad hoc dans le moteur (coût RAM et scan disque au
  redémarrage en T7) ; reporter `#![no_std]` après T6 (coût de migration multiplié).
- **Conséquences** : six issues de refactor ouvertes avant le cadrage T4 ; les portes pré-T4
  (2A, 2C, B3, `no_std`) sont fermées mécaniquement ; `docs/LIMITES.md` et `docs/SECURITE.md`
  mis à jour.

## D-130 : gel de travail (`v1-rc`) jusqu'au palier MVP (`T9a`) et trois paliers de budget de trame

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture) ; amende D-046, D-047 et D-097 ;
  complétée par D-147, D-153, D-169, D-171, D-174, D-175, D-176 et D-275 ; amendée par D-179 et
  D-180
- **Contexte** : aucun déployeur externe n'utilise encore le format v1 ; les tailles réelles
  d'entités terrain (CoT/TAK Protobuf v2, deltas CRDT riches, entités HYDRIS 176–251 o) montrent
  qu'un plafond dur unique de 200 o crée des contorsions artificielles sur des liens capables de
  300 à 1 200 o, alors que 200 o reste un excellent objectif de compacité.
- **Décision** :
  - `200 o` reste l'objectif de compacité des opérations courantes et le minimum configuré de
    `transport.frame_bytes`, complété par **trois paliers** : **Palier 1 (`200 o`)** radio
    ultra-serrée, **Palier 2 (`256–400 o`)** palier terrain réaliste (deltas riches, CoT/TAK
    Protobuf v2, accusés de garde groupés), **Palier 3 (`1 200 o`)** IP sans fragmentation
    (trames composites d'opérations unitaires forme 3 pour le trafic mixte, lots Merkle réservés
    au backbone ≥ `1 000–1 200 o`) ;
  - le format v1 (`docs/FORMAT.md` §2–§6) reste intact par défaut mais est qualifié de **gel de
    travail (`v1-rc`)** jusqu'au palier MVP (`T9a`), autorisant des ajustements chirurgicaux par
    `D-NNN` avant le gel immuable `format-v1.0` (ex. §9 additif pour `AccessPolicy` en T5, §7
    `MAX_RESOLUTION_TRIES` abaissable localement sur MCU).
- **Alternatives écartées** : imposer 200 o comme plafond bloquant pour toute entité ; ajouter
  une fragmentation dans le cœur dès T4/T5 (double réémission R-6 et surface DoS mémoire avant
  vérification de signature).
- **Conséquences** : aucune fragmentation dans le cœur ; `docs/ARCHITECTURE.md` §2 et `docs/PLAN.md`
  reflètent les trois paliers.

## D-131 : quatre classes matérielles de nœuds et budgets moteurs bornés

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture, Spike 3) ; complétée par D-140 et
  D-158 ; amendée par D-202 ; précisée par D-142, D-165 et D-194 ; complétée par D-209
- **Contexte** : les mesures T1–T3 n'ont tourné que sur un PC x86_64 28 threads ; les bornes par
  défaut du moteur (`NameDictionary = 1 024`, `MAX_RESOLUTION_TRIES = 16`, aucun plafond de
  vérifications Ed25519 par `Tick`) bloqueraient un microcontrôleur (3–15 ms/vérif, 128–512 Ko
  RAM) ou exposeraient un nœud synchrone à un gel CPU.
- **Décision** :
  - définir **quatre classes matérielles** : **Classe 0 (MCU : ESP32/STM32, 128–512 Ko RAM)** en
    mode feuille (`leaf`, `custodian = false`, `relay = false`, ~60–90 Ko RAM moteur,
    `name_dictionary_capacity = 64`, `unverified = 16`, `parents_wait = 16`, `RetryLimit = 3`,
    `MAX_RESOLUTION_TRIES = 4`, `max_verifs_per_tick = 2–4`) ; **Classe 1 (embarqué/mobile :
    Pi/Android)** nœud complet sur `redb` (~6–15 Mo RAM, `unverified = 128`, `RetryLimit = 8`,
    `max_verifs_per_tick = 32–64`) ; **Classe 2 (passerelle/véhicule/PC)** gardien principal et
    lots Merkle (`max_verifs_per_tick = 256–512`) ; **Classe 3 (WASM)** client léger
    (`max_verifs_per_tick = 16–32`) ;
  - les réglages de profil (`leaf`, `max_verifs_per_tick`, cache CRDT borné, `MAX_RESOLUTION_TRIES`
    configurable localement) sont introduits progressivement aux tranches 4 et 5.
- **Alternatives écartées** : optimiser uniquement pour PC/passerelle ; imposer un profil unique
  figé pour tous les matériels.
- **Conséquences** : justifie `#![no_std]` + `alloc` (D-129), l'indexation disque `redb` (T7a)
  et l'ajout d'une cible contrainte dans les futurs benchmarks (`docs/RESULTATS.md`).
- **Précision (2026-12-27, choix de l'utilisateur, #487)** : chaque part du seau de vérifications
  peut en contenir au moins une d'avance. La rafale totale du nœud peut donc dépasser celle de sa
  classe : environ 11 en classe 0 avec 10 voisins (10 liens et la part des liens non ouverts).

## D-132 : audit `Q-2b` sur `projectqai/hydris@cf304aa` : HYDRIS optionnel (`T9b`/`T14`), CoT prioritaire (`T9a`)

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture, Spike 1) ; amende D-061
- **Contexte** : l'audit lecture seule de `projectqai/hydris@cf304aa` (2026-12-11) a vérifié les
  six hypothèses `Q-2b` :
  - **H1** : `HYDRIS_SERVER`/`HYDRIS_TOKEN` (`builtin/plugins/native.go:36-60`) et `proto/rust`
    (`prost 0.13`, `tonic 0.12`) existent, mais `plugins/ros2` est en Go (`sdk.Main`), déclaré
    via `package.json` (`hydris.native`) ;
  - **H2** : `WatchEntities` avec `WatchBehavior.diff = true` envoie les seuls composants
    modifiés (`engine/consumer.go:376-412`), et `EntityChangeReplaced = 6` au 1ᵉʳ envoi, aux
    keepalives et aux suppressions ;
  - **H3** : c'est `Controller.node` (champ 2) qui identifie le nœud propriétaire étranger, et
    `Controller.origin` (champ 3) qui désigne le lien/radio local (`proto/world.proto:104-110`) ;
  - **H4** : `engine/world.go:728-731, 884-887` rejette en `CodePermissionDenied` tout `Push` où
    `!isFederation && e.Controller.Node != s.nodeID` (confirmé par `plugins/ros2/main.go:13-14`) ;
  - **H5** : `Push` accepte un `pb.Entity` brut, mais sans point d'extension H4 il faut effacer
    `Controller.Node` ; en tailles Proto3 exactes, seul un diff minimal `obs` (`geo` en
    `latitude_e7`/`longitude_e7`, 55–89 o) tient dans le palier 200 o, tandis qu'une entité
    complète pèse 176 à 251 o (Palier 2 `256–400 o`) ;
  - **H6** : `builtin/federation` crée les liens découverts avec `enabled: false` par défaut
    (`builtin/federation/federation.go:234-238`).
- **Décision** :
  - **fermer `Q-2b`** sur ces faits vérifiés et documenter le point d'extension exact à demander
    à Project Q (`engine/world.go:728-731, 884-887`) dans `docs/INTEGRATION.md` ;
  - **`mx-adapter-cot` (TAK/CoT) + démo générique** deviennent la vitrine prioritaire du palier
    MVP (**T9a**), sans dépendance externe envers Project Q (D-097) ;
  - **`mx-adapter-hydris` et la mesure T14** passent en **adaptateur optionnel (`T9b` / `T14`)** ;
  - le **registre LWW à valeur opaque** reste en tranche 4 (`mx-crdt`), utile à HYDRIS comme à
    tout hôte générique.
- **Alternatives écartées** : maintenir HYDRIS sur le chemin critique v1 malgré le verrou H4 ;
  supprimer définitivement `mx-adapter-hydris` du plan.
- **Conséquences** : lève le risque R-12 et libère le palier MVP (T9a) de toute attente externe.

## D-133 : plan réordonné en deux paliers (MVP avant `mx-link` T11) et reconduction de l'esprit de D-110

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture) ; amende D-052 ; complétée par
  D-153 et D-196 ; amendée par D-242 et D-243
- **Contexte** : dans l'ordre D-052 (`1..6 → 11 → (7 ∥ 8) → 9`), `mx-link` (T11) bloquait le
  stockage persistant (`redb`), les transports réels et la façade `matrix` jusqu'à la 10ᵉ tranche.
  De plus, le moratoire outillage D-110 était échu au gel v1 (#88), avec 7 nouvelles issues
  d'outillage ouvertes en fin de tranche 3.
- **Décision** :
  - **Palier 1 — MVP déployable** : `T4 (mx-crdt + L-4) → T5 (mx-sched, mx-custody StaticPolicy,
    AccessPolicy, #90, #89) → T6 (mx-sync RBSR vs NaiveHeads + évaluation Rateless IBLT, mx-sim,
    mx-metrics, console #144 Phase 1 ; RLNC sorti du chemin critique T6) → (T7a mx-store-redb
    sans ScoredPolicy ∥ T8 mx-transport-udp + mx-crypto-link et mx-transport-zenoh) → T9a (matrix,
    mx-adapter-cot XML + TAK Protobuf v2, démo générique, banc Docker 5 nœuds #144 Phase 2)` ;
  - **Palier 2 — Avancé & recherche** : `T11 (mx-link + ScoredPolicy + chiffre clé n° 3) → T10
    (FEC RaptorQ / RLNC glissant, conditionnelle D-067) → T13 (banc bench/ complet et écarts
    mx-sim vs réel) → T14 (mesure HYDRIS optionnelle, D-132) → T15 (finition, revue sécurité,
    chiffrement E2E v2)` ;
  - **discipline outillage pendant T4–T6** : reconduire l'esprit du moratoire D-110 (seuls les
    correctifs retenus au tri `#205` et `#201`, plus le verrou CI `no_std` de D-129, sont
    exécutés ; `#204`, `#206` à `#210` et `#149` restent en backlog).
- **Alternatives écartées** : conserver T11 avant T7/T8/T9 (effet tunnel) ; traiter toutes les
  issues d'outillage avant T4.
- **Conséquences** : un vrai nœud persistant communicant sur UDP/AEAD + démo CoT/Docker tourne
  dès T9a ; `docs/PLAN.md` et `GLOSSARY.md` mis à jour.

## D-134 : chiffrement de lien fourni par `mx` (`mx-crypto-link`, 3 modes opt-out) en tranche 8

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture, Spike 2) ; amende D-089 ;
  complétée par D-145, D-147, D-153, D-197, D-198, D-212, D-226, D-227, D-228
  et D-240
- **Contexte** : D-089 laissait le chiffrement de lien à la charge exclusive de l'intégrateur
  (menace M-1). Or un intégrateur peut chiffrer son seul contenu applicatif tout en laissant le
  lien nu (métadonnées `mx` visibles), tandis qu'un lien déjà chiffré (MANET AES-256, WireGuard,
  VPN) doit éviter un double chiffrement coûteux.
- **Décision** :
  - ajouter en tranche 8 un décorateur de `Transport` (`mx-crypto-link`, `#![no_std] + alloc`,
    aucun changement de `mx-ports::Transport` ni du format v1), actif par défaut (*secure by
    default, opt-out*), proposant **3 modes** dans `[transport.encryption]` :
    1. **`noise` (défaut sur lien unicast)** : `Noise_XX` (1,5 RTT, +25 à +29 o/trame en régime
       établi) avec **clé X25519 dédiée au lien**, liée par une attestation de 96 o signée via
       `Signer::sign` (contexte `"mx/v1/link-x25519"`) — 100 % compatible HSM/TPM, conforme à la
       séparation des clés NIST/ANSSI, 0 octet ajouté dans `_mx` ;
    2. **`aead_psk` (0-RTT pour radio courte, broadcast, unidirectionnel, MCU)** : `key_id`
       rotatif (2–3 clés actives) + fenêtre anti-rejeu bitmap 64–128 bits + tag AEAD complet 128
       bits (`AES-256-GCM` par défaut, +24 à +28 o, compteur persisté par époque de redémarrage ;
       `XChaCha20-Poly1305` sur MCU sans stockage fiable, +42 o) ;
    3. **`external` (opt-out explicite)** : exige un champ `reason` non vide dans `mx.toml`
       (refus au démarrage sinon), tracé en `WARN` au démarrage, dans `mx-metrics` et dans la
       console ;
  - `NodeBuilder::build` refuse `noise` sur un transport déclaré broadcast ou unidirectionnel ;
  - `docs/INTEGRATION.md` §9 documente explicitement que chiffrer le seul contenu applicatif sur
    un lien nu ne protège pas contre M-1.
- **Alternatives écartées** : dérivation directe Ed25519 → X25519 pour `Noise_IK` seul
  (incompatible HSM/TPM derrière `Signer`) ; maintenir deux machines à états `Noise_XX` +
  `Noise_IK` dès T8 ; laisser le chiffrement entièrement hors de `mx`.
- **Conséquences** : couvre M-1 par défaut dès T8 sans casser le format v1 ; le chiffrement E2E
  de groupe face à un relais compromis reste reporté en T15 (D-108).

## D-135 : garde-fous anti-abus du seuil d'administration asymétrique (`#90`, tranche 5)

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture, Spike 2) ; complète D-113, amende
  D-027 ; précisée par D-175
- **Contexte** : D-113 laissait ouvert le choix entre *k* révocations ordinaires et FROST pour
  `#90`. Or FROST impose 2 tours synchrones incompatibles avec un réseau partitionné et ajoute
  une crate complexe dans le cœur. À l'inverse, un seuil asymétrique sans garde-fou laisse une
  seule clé d'administration volée révoquer en rafale tous les nœuds terrain à l'horizon 0.
- **Décision** :
  - retenir pour le cadrage T5 de `#90` le modèle asymétrique sans FROST dans le cœur (format v1
    inchangé) : **1 clé d'administration** pour une révocation urgente de nœud terrain, ***k*
    révocations ordinaires asynchrones** comptées par `mx-registry` pour révoquer une clé
    d'administration (horizon effectif = le *k*-ième plus petit pour rester monotone et
    convergent) ;
  - adjoindre **trois verrous anti-abus** :
    1. toute révocation à **horizon rétroactif profond** (`horizon == 0` ou `< hlc - Δ`) exige
       le seuil *k* (1 admin seul ne peut révoquer qu'à horizon récent) ;
    2. **quota anti-rafale `R_max`** de révocations de nœuds terrain par admin seul et par
       fenêtre HLC (au-delà, la confirmation d'un second admin au seuil *k* est requise) ;
    3. **récupération convergente** (amende l'échec fermé absolu de D-027) : lorsque *k* admins
       sains révoquent un admin compromis à un horizon `t_vol`, les opérations `_mx`
       (enrôlements et révocations) signées par cet admin à `hlc ≥ t_vol` sont invalidées lors du
       recalcul du registre.
- **Alternatives écartées** : FROST dans le cœur (bloqué en partition) ; échec fermé absolu sans
  récupération après révocation d'un admin au seuil *k* (laisse un DoS irréversible par rafale) ;
  seuil *k* même pour une révocation urgente de nœud terrain.
- **Conséquences** : précise le cahier des charges T5 de `#90` et la parade de M-3 dans
  `docs/SECURITE.md`.

## D-136 : scénarios pilotes civils (`D-124`) et alignement de la console d'observation (`#144`)

- **Statut** : acceptée (2026-12-14, 1ʳᵉ revue d'architecture, Spike 4) ; amende D-124 ;
  complétée par D-144, D-146 et D-148 ; amendée par D-242 ; complétée par D-258
- **Contexte** : l'exemple « flottes de drones de spectacle » (D-124) ne justifiait ni le débit
  1 kbit/s, ni les coupures multi-jours, ni la perte physique ou le vol d'un terminal ; de plus,
  `ARCHITECTURE.md` §1 liait la brique en tête à HYDRIS seul. Par ailleurs, la console
  d'observation `#144` (proposition ex-`D-106`, numéro déjà pris) restait planifiée en T13 pour
  Docker alors que le MVP T9a tourne déjà sur 5 nœuds réels et que R-15 bloque `tc netem` sous
  Windows/WSL2.
- **Décision** :
  - actualiser la formulation civile de D-124 (`ARCHITECTURE.md` §1, `UNDERSTANDING.md`,
    `README.md`) autour de **trois scénarios pilotes civils** qui guident aussi les scénarios
    `mx-sim` et benchmarks : (1) **sécurité civile et secours hors couverture** (ATAK/CoT,
    vitrine principale T6/T9a), (2) **robotique et drones d'inspection longue endurance**
    (liens hétérogènes, ROS 2/MAVLink), (3) **maritime, expéditions et capteurs isolés**
    (coupures multi-jours L-4, MCU mode feuille, RTT 2–5 s). La classe `order` reste vide et
    rejetée (D-011) ;
  - acter la **console d'observation** hors cœur dans un workspace séparé `tools/mx-console/`
    (`#144`, zéro Node/npm, écoute `127.0.0.1`, trace d'observation NDJSON unique versionnée,
    export TOML rejouable de chaque clic, 4 vues + bascule Démo/Ingénierie + export Markdown
    `RESULTATS.md`), avec **Phase 1 en T6** (`mx-sim --trace`) et **Phase 2 Docker avancée de
    T13 à T9a** (5 conteneurs `mx-node`) dotée d'un **proxy chaos UDP *userspace*** de repli
    automatique sous Windows/WSL2 exposant la même API HTTP/JSON que `tc netem` (parade R-15).
- **Alternatives écartées** : conserver « drones de spectacle » ; attendre T13 pour une démo
  visuelle Docker ; dépendre uniquement de `tc netem` Linux.
- **Conséquences** : ajoute `Console d'observation` et `Trace d'observation` à `GLOSSARY.md` ;
  lève le blocage développeur Windows de R-15.

## D-137 : règle HLC de la tranche 4 : plus de plafond de dérive sur `state` et `_mx`, plafond de tirage, fenêtre `obs` de 10 min

- **Statut** : acceptée (2026-12-16, cadrage de la tranche 4) ; amende D-008 et D-022, applique
  D-090 ; complétée par D-151
- **Contexte** : le plafond de dérive de 5 000 ms s'applique à toute opération reçue. L'étude HLC
  (`docs/RESULTATS.md`, D-090) mesure, à ±20 ppm, 13,33 % de paires rejetées à 3 jours de
  partition et 37,08 % à 10 jours. Le rejet dépend de l'heure du récepteur : deux nœuds honnêtes
  n'admettent pas le même ensemble d'opérations, et l'état `state` ne converge pas ; une
  révocation venant d'un administrateur en avance peut être rejetée ; les descendants d'un parent
  rejeté restent bloqués. Un HLC admis tire en outre l'horloge locale (contagion mesurée).
  L'étude `docs/recherche/etude-faisabilite-t4/` (P02, N5) confirme ces points sur le code.
- **Décision** :
  - aucun plafond de dérive pour `state` et `_mx` : leur admission ne dépend plus du temps local ;
    l'ordre causal du DAG prime, l'HLC ne départage que des têtes concurrentes ;
  - `obs` garde un plafond de dérive, configurable, par défaut **10 minutes** (environ 70 jours
    sans synchronisation à ±50 ppm) ;
  - **plafond de tirage** séparé (`max_clock_pull`, défaut 5 000 ms, configurable) : un HLC reçu
    plus avancé est admis, mais l'horloge locale ne monte pas au-delà de `maintenant + plafond` ;
    chaque dépassement incrémente un compteur d'anomalie par auteur, exposé aux métriques ;
  - le format v1 ne change pas.
- **Alternatives écartées** : garder 5 s pour toutes les classes (faux rejets et révocations
  perdues) ; lever aussi le plafond des `obs` (une clé volée épingle une valeur à un HLC
  lointain) ; aucun tirage au-delà de `maintenant` (les `obs` d'un nœud lent perdent toujours) ;
  plafond adaptatif selon le temps depuis la dernière synchronisation (notion à définir et à
  mesurer) ; abandon de l'HLC pour un modèle causal pur (HLC signé dans l'`OpId`, `SyncKey`,
  D-028 ; nouvelle enveloppe).
- **Conséquences** : `GLOSSARY.md` redéfinit « Plafond de dérive » et ajoute « Plafond de
  tirage » ; `INTEGRATION.md` §4 et `PLAN.md` (R-7, L-4) à aligner ; risque résiduel accepté :
  un nœud compromis non révoqué peut avancer son HLC pour gagner un départage strictement
  concurrent sur `state`, ou une `obs` dans la fenêtre de 10 min.

## D-138 : révocation à horizon en tranche 4 : `obs` sans valeur après retrait, aucun relais d'écriture révoquée

- **Statut** : acceptée (2026-12-16, cadrage de la tranche 4) ; précise D-028 ; complétée par
  D-151 et D-160 ; amendée par D-162 et D-234
- **Contexte** : le recalcul après révocation (D-028) arrive en tranche 4. Le store mémoire ne
  garde que la dernière `obs` par entité (D-007, #191) : si son auteur est révoqué au-delà de son
  horizon, l'`obs` honnête précédente n'existe plus. Par ailleurs, `answer` renvoie des
  opérations stockées sans consulter le registre (`engine.rs:484-532`), alors que D-028 veut une
  écriture révoquée « ni appliquée ni relayée ».
- **Décision** :
  - après le retrait de la dernière `obs` d'une entité, l'entité n'a plus de valeur jusqu'à la
    prochaine `obs` admise ; comportement documenté et testé ;
  - en tranche 4, toute émission d'une opération déjà stockée (`answer` et suivantes) saute les
    opérations qu'un horizon connu invalide.
  - le recalcul est immédiat et ciblé (entités de l'auteur révoqué), dans l'événement qui abaisse
    l'horizon ; si la mesure de classe 0 (D-142) montre un gel, un ticket l'étale sur plusieurs
    `Tick` avec un budget.
- **Alternatives écartées** : un historique borné d'`obs` par entité (mémoire, rouvre #191) ; ne
  pas retirer les `obs` (contraire à D-028) ; reporter le filtre de relais en tranche 5.
- **Conséquences** : un hôte peut voir disparaître la valeur d'une entité `obs` à la réception
  d'une révocation ; `INTEGRATION.md` le signale.

## D-139 : ensembles et maps `state` : l'ajout gagne

- **Statut** : acceptée (2026-12-16, cadrage de la tranche 4) ; précise D-061 ; amendée par D-252
- **Contexte** : un ajout et une suppression concurrents du même élément se rencontrent à la
  reconnexion. Dans l'architecture hybride (opérations pures adossées au DAG), le DAG est le
  contexte causal : aucune métadonnée de causalité ne voyage en plus.
- **Décision** : OR-set et OR-map suivent la règle de l'**ajout gagnant** : une suppression
  n'efface que les ajouts qui sont ses ancêtres dans le DAG ; un ajout concurrent survit.
- **Alternative écartée** : suppression gagnante (un ajout honnête fait pendant la coupure
  disparaît).
- **Conséquences** : `mx-crdt` répond à « cet ajout est-il ancêtre de cette suppression ? » par
  le DAG ; le coût de cette question (parcours ou index) se mesure en tranche 4 (D-140) ;
  `GLOSSARY.md` ajoute « Ajout gagnant ».

## D-140 : preuves et mesures de la tranche 4

- **Statut** : acceptée (2026-12-16, cadrage de la tranche 4) ; complète D-060 et D-131 ; complétée
  par D-151 ; amendée par D-221
- **Contexte** : le plan de la tranche 4 ne mesure que la taille d'un delta comparée à l'état
  complet (1 000 entités) et le profil cible contraint. R-10 et L-5 (croissance de `state`)
  sont « à traiter en tranche 4 ». `MemStore::heads` parcourt tout l'historique d'une entité à
  chaque insertion (×5,1 à 10 000 opérations d'une entité, `docs/RESULTATS.md`) ; l'issue
  annoncée n'existe pas.
- **Décision** :
  - un ticket de la tranche 4 maintient incrémentalement les têtes par entité dans
    `mx-store-mem`, avant les mesures ;
  - deux tests de propriété avec critère d'arrêt : **convergence** (toute permutation causale
    valide d'un ensemble d'opérations donne le même état) et **révocation** (état recalculé égal à
    l'état construit depuis l'ensemble filtré a priori) ; une divergence arrête la tranche et
    devient une issue avec sa graine ;
  - une **courbe de croissance** (état matérialisé et journal, rapportés aux éléments vivants et
    aux opérations), 30 graines, charge répartie sur plusieurs entités, livraison complète par
    injection dans `mx-sim` ; aucune borne n'est fixée a priori ;
  - les mesures du plan (D-060, D-131) restent.
  - le temps se teste au niveau du moteur, avec un temps Unix injecté par nœud (plafond de
    dérive des `obs`, plafond de tirage, admission indépendante de l'heure) ; l'horloge par
    nœud de `mx-sim` reste en tranche 6 (D-090, D-133).
- **Alternatives écartées** : tests seuls, sans courbe (croissance inconnue jusqu'en T6 ou T7a) ;
  plan seul ; laisser `heads` en l'état (mesures faussées).
- **Conséquences** : `docs/RESULTATS.md` reçoit la courbe ; `PLAN.md` (ligne T4) à aligner. La
  tranche 4 ne compacte rien : la déclaration d'un nœud mort (L-5) et l'horizon de purge qui borne
  la rétroactivité de D-028 se tranchent au cadrage de la tranche 7a, avec la courbe ; piste
  candidate : une révocation à horizon vaut déclaration de mort pour la stabilité causale.

## D-141 : relances de demande de parents : 8 par défaut, attente exponentielle avec aléa, par classe

- **Statut** : acceptée (2026-12-16, cadrage de la tranche 4) ; complète D-126 ; complétée par
  D-204
- **Contexte** : #211 relève que le scénario à 30 % de perte (`mx-sim/tests/lost_parents.rs`)
  fixe `RetryLimit(8)` alors que le défaut vaut 3 (`engine.rs:62`). À 30 % de perte, un
  aller-retour échoue 51 % du temps : l'échec par parent est de 13,3 % avec 3 relances et de
  0,46 % avec 8 (`docs/recherche/reflexion-post-t3.md` §B2).
- **Décision** : 8 relances par défaut, attente exponentielle avec aléa ; valeur configurable
  par classe matérielle (3 en classe 0, D-131). #211 se ferme par le scénario à 30 % de perte
  joué avec la configuration par défaut.
- **Alternative écartée** : garder 3 et documenter la limite (chaînes de parents fragiles
  jusqu'à la garde, T5, et la réconciliation, T6).
- **Conséquences** : une chaîne de parents perdue coûte plus de trafic de demande avant
  l'abandon ; l'aléa évite les relances synchrones de plusieurs nœuds.

## D-142 : profil de classe 0 en tranche 4 : réglages du CRDT et de l'admission, mesure sur l'hôte

- **Statut** : acceptée (2026-12-16, cadrage de la tranche 4) ; précise D-131 ;
  précisée par D-160 et D-163
- **Contexte** : D-131 introduit les réglages de profil aux tranches 4 et 5 ; le plan de la
  tranche 4 annonce une mesure « profil cible contrainte ». Le cœur est en `#![no_std]` + `alloc`
  depuis #218.
- **Décision** : la tranche 4 introduit les seuls réglages qui touchent `mx-crdt` et
  l'admission : cache d'état matérialisé borné, `max_verifs_per_tick`, `MAX_RESOLUTION_TRIES`
  configurable localement. La mesure se fait sur l'hôte avec la configuration de classe 0
  (mémoire comptée par un allocateur de mesure dans un exemple, hors cœur), plus une compilation
  croisée `no_std` vérifiée. La mesure sur carte réelle vient plus tard.
  Cache plein : l'état de l'entité la moins récemment utilisée est évincé, puis reconstruit
  depuis le journal à la prochaine lecture ou admission ; le résultat ne dépend pas de la taille
  du cache, et le test de convergence (D-140) se joue aussi avec un cache minimal. Le tampon
  `unverified` devient configurable par classe, avec éviction par pair
  (`docs/recherche/reflexion-post-t3.md` §B1).
- **Alternatives écartées** : carte réelle dès la tranche 4 (matériel et chaîne d'outils) ; tout
  le profil en tranche 5 ; refuser les entités au-delà du cache (nœud sourd) ; aucun `state` en
  classe 0 ; recalcul étalé dès la tranche 4.
- **Conséquences** : les chiffres de classe 0 de la tranche 4 sont des chiffres d'hôte, à
  distinguer dans `docs/RESULTATS.md` ; le reste du profil (`leaf`…) suit en tranche 5, comme
  la synchronisation de `_mx` d'abord au `LinkUp` et la trame `NameHint` (§B1), qui dépendent de
  l'ordonnanceur.

## D-143 : preuve du besoin menée en parallèle des tranches 4 et 5, avant le cadrage de la tranche 6

- **Statut** : acceptée (2026-12-16, cadrage de la tranche 4) ; complétée par D-161 et D-179 ;
  amendée par D-166 et D-263
- **Contexte** : l'étude `docs/recherche/etude-faisabilite-t4/` (P19, note N1) trouve un
  substitut ouvert au pilote 1 (Meshtastic avec son TAKPacket-SDK sous GPL-3.0, CoT compressé
  sous un plafond de 225 o) ;
  aucun intégrateur n'a exprimé de besoin (D-097, D-132). La valeur distinctive de mx
  (convergence, révocation à horizon, garde) arrive en tranches 4 à 6.
- **Décision** : pendant les tranches 4 et 5, mener la session Business Model
  (`docs/recherche/todo-avant-tranche-4.md` 4.1) et 3 à 5 entretiens d'opérateurs (secours,
  maritime, robotique), avec les cinq critères de preuve de la note N1 : incident ou trace de
  perte documenté, contraintes chiffrées, gestion des clés, critère d'acceptation chiffré,
  engagement concret. Le résultat est versé au cadrage de la tranche 6 (positionnement face à
  Meshtastic, vitrine T9a). La tranche 4 n'est pas bloquée.
- **Alternatives écartées** : suspendre le code jusqu'à une preuve de besoin ; reporter après
  la tranche 6.
- **Conséquences** : travail hors code, conduit par l'utilisateur ; sans preuve au cadrage de la
  tranche 6, les tranches suivantes restent justifiées par la recherche seule, et ce fait est
  écrit.

## D-144 : positionnement : mx est une couche de confiance et de convergence au-dessus des transports, et ne route pas

- **Statut** : acceptée (2026-12-16, suites de l'étude de faisabilité) ; complète D-053, D-097 et
  D-136 ; complétée par D-148 et D-154 ;
  précisée par D-195 ; complétée par D-205
- **Contexte** : une synthèse externe proposait une pile `mx-mesh` de routage multi-sauts propre
  à mx. L'étude `docs/recherche/etude-faisabilite-t4/` montre que MeshCore et Reticulum couvrent
  déjà le maillage. Pour le pilote 1 (secours ATAK/CoT), Meshtastic et son TAKPacket-SDK
  transportent du CoT sur LoRa sans état partagé. La valeur distinctive de mx est ailleurs : la
  convergence après partition, la révocation à horizon et la garde. D-097 citait déjà, en repli,
  une « couche de confiance au-dessus d'un transport ».
- **Décision** :
  - mx se positionne comme **couche de confiance et de convergence au-dessus d'un transport
    existant** (Meshtastic, MeshCore, Zenoh, BPv7, UDP) : le repli de D-097 devient le cap ;
  - « mx ne route pas » est maintenu (D-053) : le multi-sauts passe par un transport existant
    branché comme `Transport` (D-069) ; la prise en compte de la priorité et de la causalité reste
    dans l'ordonnanceur et la garde ; pas de crate `mx-mesh` (le nom reste celui du dépôt) ;
  - la vitrine T9a garde CoT sur TCP et IP (D-125) ; sa démonstration compare explicitement,
    après une coupure, CoT sans état et CoT avec mx ; un adaptateur hors IP s'étudie ensuite.
- **Alternatives écartées** : transporter le CoT sur LoRa en concurrent de Meshtastic (exige un
  routage) ; changer de vitrine (rouvre D-132 et D-136) ; attendre D-143 ; une pile `mx-mesh`
  propre (rouvre D-053, redondante avec MeshCore et Reticulum).
- **Conséquences** : la preuve du besoin (D-143) se mène sous ce positionnement ; le PRD T9a
  (#179) inclut le scénario comparatif ; `README.md` et `UNDERSTANDING.md` reprennent la formule.

## D-145 : chiffrement de bout en bout : tranche 15, précédé d'un prototype de coût complet après la tranche 6

- **Statut** : acceptée (2026-12-16, suites de l'étude de faisabilité) ; complète D-108 et D-134
- **Contexte** : la synthèse externe voulait un E2E de groupe (DCGKA ou BeeKEM) dès la v1, accepté
  si son coût restait sous 30 o par opération. La note N3 de l'étude montre que ce seuil ignore le
  plan de contrôle (environ 1,6 Ko par événement de groupe à 20 membres, estimation), le conflit
  entre confidentialité persistante et nœuds hors ligne plusieurs jours, et la perte de la fusion
  CRDT par les relais.
- **Décision** : l'E2E reste en tranche 15, en enveloppe v2 (D-108). Après la tranche 6, un
  prototype jetable hors dépôt (`p2panda-encryption` ou BeeKEM) mesure le coût complet : octets de
  données et de contrôle par événement de groupe, pour n de 5 à 50, stockage des clés d'époque,
  récupération après partition. Le critère « moins de 30 o par opération » est écarté.
- **Alternatives écartées** : tranche 15 sans prototype ; E2E dans la v1 (enveloppe v2 avant le
  gel `format-v1.0`, relais qui ne fusionnent plus, palier 1 dépassé avec le chiffrement de lien).
- **Conséquences** : le prototype est un travail de recherche, sans code dans le cœur.

## D-146 : page « Why mx » : seulement le livré et mesuré, mise à jour à chaque tranche

- **Statut** : acceptée (2026-12-16, suites de l'étude de faisabilité) ; complète D-111 et D-136 ;
  complétée par D-246
- **Contexte** : la synthèse externe proposait une page « Why mx » listant sept différenciateurs
  et l'affirmation « la seule bibliothèque… ». Une partie n'est pas livrée (CRDT, priorité,
  garde, recalcul de révocation). Les comparatifs de la synthèse ne sont pas sourcés, et p2panda
  0.6 annonce un routage maillé BLE/LoRa.
- **Décision** : une page courte qui ne cite que le livré et le mesuré, avec renvoi à
  `docs/RESULTATS.md` ; chaque tranche y ajoute ce qu'elle livre. Aucune affirmation d'unicité :
  un constat de veille daté, critère par critère, comme L-9.
- **Alternatives écartées** : les sept différenciateurs marqués « prévu (Tn) » (annonce du
  non-livré) ; attendre la tranche 6.
- **Conséquences** : la page relève de la mise à jour de la vulgarisation de fin de tranche.

## D-147 : calendrier des suites techniques de l'étude : lots en T6, contrôles du lien en T8, crates après T6, vecteurs en T9a

- **Statut** : acceptée (2026-12-16, suites de l'étude de faisabilité) ; complète D-018, D-130,
  D-134 et D-052 ; complétée par D-153, D-163, D-179, D-197, D-198 et D-242 ;
  amendée par D-201
- **Contexte** : l'étude `docs/recherche/etude-faisabilite-t4/` (P03, P06, P09, note N3) laisse
  quatre choix de calendrier sans réponse.
  - Les formes de lot du format v1 ne sont jamais émises. Mesure : 36 o par opération pour un lot
    de 10 `obs`, contre 97 o en unitaire, sur un lien d'au moins 1 000 o.
  - Le chiffrement de lien de D-134 présente trois angles morts : le mode XChaCha dépasse le
    palier 1 avec une `obs` de 161 o ; aucune session Noise n'est coupée à la révocation de sa clé
    attestante ; une rotation PSK pendant une partition longue peut empêcher la reconnexion.
  - Fusionner des crates pour en avoir 12 au plus : gain non mesuré.
  - Contrôler les vecteurs de format contre le tag `format-v1`.
- **Décision** :
  - les lots deviennent une politique d'émission de la tranche 6, réservée au rattrapage en
    masse sur le palier 3, mesurée en octets par opération livrée entre 5 et 50 % de perte ; un
    `Flash` n'attend jamais un lot ; aucun format v2 ;
  - le cadrage de la tranche 8 tranche les trois contrôles du lien : taille par mode et par
    palier, avec interdiction de XChaCha au palier 1 ou réserve de marge ; coupure des sessions
    à la révocation de la clé attestante ; durée de partition tolérée par la rotation PSK, testée
    dans `mx-sim` ;
  - les fusions de crates s'examinent à la revue d'architecture qui suit la tranche 6, sur des
    crates implémentés ; l'objectif de 12 crates est abandonné ; les deux stores ne fusionnent pas
    (R-13) ;
  - le contrôle des vecteurs se fait contre le tag immuable `format-v1.0`, posé en tranche 9a.
- **Alternatives écartées** : lots en tranche 5, ou jamais émis ; interdire XChaCha au palier 1
  dès maintenant ; garder l'objectif de 12 crates ; contrôler les vecteurs dès maintenant (contraire
  à D-133) ou jamais.
- **Conséquences** : `docs/PLAN.md` (lignes T6, T8 et T9a) reprend ces points.

## D-148 : suites de recherche de l'étude : prototype MeshCore et expérience stochastique après la tranche 6, scénarios après D-143

- **Statut** : acceptée (2026-12-16, suites de l'étude de faisabilité) ; complète D-144 et D-136 ;
  amendée par D-205 et D-263
- **Contexte** : l'étude `docs/recherche/etude-faisabilite-t4/` laisse ouvertes quatre
  propositions : P12 (adaptateur de transport), P13 (routage probabiliste), P16 (scénarios
  industrie et zones isolées) et le statut du document externe. La vérification du 2026-12-16
  établit les licences : MeshCore est sous MIT ; Reticulum a une licence à restrictions d'usage ;
  `reticulum-rs` est sous EPL-2.0 ou GPL-2.0+.
- **Décision** :
  - après la tranche 6, un prototype jetable hors dépôt d'adaptateur MeshCore mesure l'en-tête
    ajouté, la fragmentation et le taux de livraison d'une trame mx de 161 à 196 o ; il nourrit
    les cadrages T8 et suivants ; Reticulum est écarté pour sa licence ;
  - l'expérience de la note N2 compare, dans le harnais `mx-sim` et sur les mêmes graines, une
    référence déterministe et une politique stochastique (envoyer maintenant ou attendre un
    meilleur contact, choix des gardiens). Elle est proposée à la revue d'architecture qui suit la
    tranche 6, sans toucher au cœur. L'estimation en ligne se rattache à la tranche 11
    (`mx-link`). Les chiffres de coût de la synthèse sont écartés faute de source ;
  - les trois pilotes de D-136 restent ; l'industrie et les zones isolées n'entrent que si les
    entretiens de D-143 apportent un besoin chiffré, au cadrage de la tranche 6 ;
  - le document externe reste archivé dans le dossier de l'étude comme matériau de challenge,
    sans autorité ; seuls les points vérifiés passent dans `docs/LIMITES.md` (veille datée et
    sourcée, D-111).
- **Alternatives écartées** : prototype dès maintenant (dispersion pendant le palier MVP, D-133) ;
  prototype après T9a ; abandon de l'étude stochastique ; ajout immédiat d'un pilote industrie ;
  retrait du document source.
- **Conséquences** : aucun code pendant les tranches 4 à 6 au titre de ces pistes.

## D-149 : `mx-crdt` dans la liste blanche de `mx-engine`

- **Statut** : acceptée (2026-12-17, PR #246, choix de l'utilisateur ; découle du PRD #229, où
  l'admission du moteur appelle `mx-crdt`) ; amende D-121
- **Contexte** : le PRD de la tranche 4 (#229) fait appeler `mx-crdt` par le moteur à l'admission
  d'une opération, pour publier l'état fusionné. `mx-crdt` déclare ses premières dépendances avec
  #235 ; la ligne de `mx-engine` de D-121 ne le contient pas.
- **Décision** :
  - ligne de `mx-engine` : celle de D-121 plus `mx-crdt` ;
  - ligne de `mx-crdt` : `mx-core`, `thiserror` (D-035) ;
  - `mx-sim` (hors du cœur) prend `mx-crdt` en dépendance de test pour écrire des mutations
    valides.
- **Alternatives écartées** : fusionner le code dans `mx-engine` (contraire au module profond
  `mx-crdt` du PRD #229, qui se teste seul par son API publique).
- **Conséquences** : amende D-121 (sa ligne de statut le dit, D-112) ; `xtask` (`check-deps`) est
  aligné par #235.

## D-150 : le type CRDT d'une entité `state` est fixé par le préfixe du type de son nom

- **Statut** : acceptée (2026-12-17, cadrage du ticket #236, choix de l'utilisateur) ; précise
  D-061 et D-139 ; précisée par D-155
- **Contexte** : une entité `state` peut être un registre LWW, un OR-set ou une OR-map. La fusion
  doit connaître le type avant toute opération, et le même sur tous les réplicas, sans quoi deux
  premières mutations concurrentes de types différents n'ont pas de départage.
- **Décision** : le 4e segment (`type`) du nom d'entité porte un préfixe réservé :
  - `set-…` : OR-set (étiquettes de mutation 1 « ajouter » et 2 « retirer ») ;
  - `map-…` : OR-map (ticket #237, types de valeur précisés par D-155) ;
  - tout autre type : registre LWW (étiquette 0 « poser »).

  `EntityState::new(nom)` choisit l'état ; `validate_payload(nom, contenu)` refuse (par
  `MutationError::WrongType`) une mutation dont l'étiquette n'appartient pas au type du nom. Un
  contenu vide (fusion de têtes) reste admis partout. Les règles de forme du nom (FORMAT §2.2) ne
  changent pas ; seule l'interprétation du segment s'ajoute. Un type applicatif ne commence plus
  par `set-` ni `map-` pour autre chose.
- **Alternatives écartées** : type fixé par la première mutation (départage de premières mutations
  concurrentes, validation dépendante de l'état) ; déclaration dans `_mx` (dépendance causale,
  trop lourd pour la tranche 4).
- **Conséquences** : `GLOSSARY.md` (« Nom d'entité », « Ensemble OR »), `docs/FORMAT.md` §2.2 et
  §9 ; le format v1 ne change pas d'un octet (le contenu d'une `state` est déjà opaque à
  l'enveloppe) ; une entité `state` existante dont le type commence par `set-` ou `map-` change
  d'interprétation (aucune n'existe en production).

## D-151 : protocole de scénarios DDIL (`mx-sim`) et garde-fou d'horloge locale reportés en tranche 6

- **Statut** : acceptée (2026-12-17, suites de la veille
  `docs/recherche/veille-axes-innovation-2026-12-17/`, arbitrages A1 et A2 revus après relecture) ;
  complète D-060, D-137, D-138 et D-140 ; précisée par D-182
- **Contexte** : l'audit des mesures (`notes/N1` et `notes/N3`) identifie deux manques utiles :
  - le coût de révocation rétroactive D-028 (différenciateur central) et le délai de reconvergence
    `t_converge` manquent encore aux mesures publiées, sans jeu TOML de référence ouvert ;
  - le compteur d'anomalie HLC de D-137 (livré en #232, fermé) ne détecte qu'un pair en avance et
    ne protège pas contre une panne d'horloge physique locale sautée loin dans le futur (ex. 2099),
    qui figerait durablement l'HLC monotone local. En revanche, un seuil court de 5 s sur les
    opérations en retard déclencherait à chaque livraison tardive normale en réseau intermittent.
- **Décision** :
  - **aucun ajout de périmètre en tranche 4** (le PRD #229 et #232 restent inchangés) ;
  - **en tranche 6, protocole ouvert de scénarios `mx-sim` (sans nouveau crate)** :
    - mesurer dans `docs/RESULTATS.md` le coût de recalcul DAG/CRDT après révocation D-028
      (`T_recalc` p50/p99 sur 1k, 10k et 100k opérations, mesuré sur l'hôte en profil nominal et
      en profil classe 0 simulé selon D-142) et la taille filaire réelle `_mx` ;
    - mesurer `t_converge` (p50/p99) et le ratio octets utiles / transmis (`eta_wire`, décomposé
      dans `mx-metrics`) sur quatre scénarios TOML reproductibles (`S1-partition-10m-1kbps`,
      `S2-perte-30pct-burst`, `S3-compromission-revocation`, `S4-perte-noeud-garde`, 30 graines) ;
  - **en tranche 6, garde-fou d'horloge physique locale** : spécifier au cadrage T6 un diagnostic
    à **seuil long** (ordre d'heures ou de jours, jamais 5 s), corrélé sur **plusieurs auteurs**
    pour distinguer un pair isolé d'une panne RTC locale (`1970` ou `2099`), accompagné d'un
    contrôle de cohérence de l'horloge physique locale avant de figer l'HLC ou un horizon D-028 ;
  - **en tranche 9a, jeu comparatif CoT** : mesurer l'encodeur `mx-adapter-cot` sur un jeu CoT
    reproductible compatible avec la licence Apache 2.0 (tout essai contre les fixtures du
    TAKPacket-SDK, sous GPL-3.0, reste strictement hors dépôt, conforme D-146 et D-148).
- **Alternatives écartées** : rouvrir le périmètre de la tranche 4 hors PRD #229 ; déclencher une
  anomalie `behind` au seuil de 5 s par auteur ; copier des fixtures GPL-3.0 dans le dépôt ;
  créer un crate dédié pour les benchmarks.
- **Conséquences** : aucun impact sur T4 ni sur le format `v1-rc` ; `docs/PLAN.md` (lignes T6 et
  T9a) et `docs/LIMITES.md` (L-4) sont alignés.

## D-152 : efficacité énergétique locale : proxy 4 compteurs (T6), `PowerClass` hors `_mx` (T11) et question *duty-cycle* au cadrage T5

- **Statut** : acceptée (2026-12-17, suites de la veille
  `docs/recherche/veille-axes-innovation-2026-12-17/`, arbitrage A3 revu après relecture) ;
  complète D-013, D-053, D-054 et D-057 ; précisée par D-163 ; complétée
  par D-205
- **Contexte** : l'audit physique (`notes/N2`) montre que sur LoRa EU868 (1 % = 36 s/h), une trame
  mx de 162 à 200 o consomme 261 à 318 ms en SF7 et 1 518 à 1 845 ms en SF10 brut (17× à 615× une
  vérification Ed25519 en classe 0). Toutefois, un budget *duty-cycle* par lien se heurte à cinq
  objections : la limite ETSI porte sur la radio/sous-bande et non sur un lien ; bloquer `Routine`
  contredit la réserve de 5 % de D-013 ; bloquer `ParentsRequest` peut affamer un `Flash` ; le port
  `Scheduler::next_frame` ne reçoit ni temps ni temps d'antenne (D-051) ; aucun transport LoRa
  n'existe au palier MVP (D-133, D-148). En outre, T11 vient après le gel immuable `format-v1.0`
  de T9a (D-130), ce qui interdit d'ajouter un rôle d'alimentation dans `_mx` en T11.
- **Décision** :
  - **au cadrage T5 (question ouverte, non figée)** : examiner l'opportunité d'un mécanisme de
    *duty-cycle* en portant explicitement les cinq objections ci-dessus (granularité par radio,
    réserve `Routine` de D-013, `ParentsRequest` de `Flash`, signature `Scheduler` D-051, absence
    de LoRa en MVP) ; le refus de garde en mode `leaf` reste porté par D-131 (`custodian = false`) ;
  - **en tranche 6 (`mx-sim` et `mx-metrics`)** : instrumenter un **proxy énergétique déterministe
    à 4 compteurs bruts** par nœud (`bytes_tx`, `frames_tx`, appels effectifs à `verify_strict`,
    `ed25519_signs`), publiés en médiane et p99 sans modélisation matérielle en mWh ;
  - **en tranche 11 (`mx-custody` / `ScoredPolicy`)** : introduire `PowerClass` (`Mains`,
    `BatteryHigh`, `BatteryLow`, `EnergyHarvest`) avec refus local de garde sur `BatteryLow` et
    **interdiction absolue** de lire la classe d'alimentation d'un pair depuis les signes de vie non
    authentifiés de `mx-link` (R-14, M-7) ; la source des pairs est strictement limitée à la
    **configuration locale** et à l'**`obs` signée d'état de lien de D-053** (jamais `_mx`), avec
    un poids borné ne dominant jamais l'ETX local ni la réputation de garde.
- **Alternatives écartées** : imposer un `DutyCycleBucket` par lien dès aujourd'hui sans résoudre
  les objections D-013/D-051/ETSI ; ajouter un champ d'alimentation dans `_mx` en T11 après le gel
  `format-v1.0` ; optimiser l'énergie de façon centralisée (type MISSION) ; simuler des mWh.
- **Conséquences** : aucun changement du format `v1-rc` ni des ports figés ; `docs/PLAN.md`
  (lignes T5, T6 et T11) est aligné.

## D-153 : questions ouvertes aux cadrages T5 (`expires_at`), T7a–T9a (purge et Conflict Inbox) et T8 (`turmoil`)

- **Statut** : acceptée (2026-12-17, suites de la veille
  `docs/recherche/veille-axes-innovation-2026-12-17/`, arbitrages A4, A5 et A6 revus après
  relecture) ; complète D-026, D-028, D-051, D-130, D-133, D-134 et D-147 ; précisée par D-176
  et D-196 ; amendée par D-221 et D-242
- **Contexte** : trois pistes techniques issues de la veille (`notes/N1`, `notes/N3`, `notes/N4`)
  doivent nourrir les cadrages T5, T7a–T9a et T8 sans figer prématurément de signatures de ports
  (D-051) ni introduire de régression de convergence ou de vocabulaire (`GLOSSARY.md`).
- **Décision** :
  - **au cadrage T5 (A4)** : ouvrir la question d'un champ optionnel `expires_at: Option<Hlc>` à
    TTL long (semaines/mois, +10 o CBOR si présent → 172–178 o en forme 3, 0 o si absent) dans les
    enrôlements `_mx` avant le gel `format-v1.0` (T9a). Limite assumée : l'HLC étant choisi par
    l'auteur, une clé volée peut antidater sous `expires_at` ; l'expiration ne couvre donc qu'un
    nœud honnête oublié hors ligne, jamais un vol. Le cadrage T5 devra fixer une règle de fusion
    commutative et idempotente pour plusieurs enrôlements d'une même clé ;
  - **au cadrage T7a–T9a (A5)** : ouvrir les questions de conception de la **purge** T7a (terme du
    `GLOSSARY.md`, éviter « compaction ») dans `mx-store-redb` sans anticiper de types de ports
    (D-051) : (1) garantir la **convergence** face à une opération tardive d'un nœud déclaré mort
    qui revient (une purge locale couplée à un refus local réintroduirait une admission dépendante
    du nœud, contraire à l'esprit de D-137), (2) évaluer la croissance et la recherche par préfixes
    de 16 o (D-084) d'un éventuel index des identifiants purgés, (3) définir un signal d'audit
    d'horizon entaché sans collision avec le terme `Snapshot` du `GLOSSARY.md`, et (4) articuler la
    purge avec `k` gardiens (D-054), rétention D-028 et nœud mort (L-5). Inscrire aussi l'option
    **Conflict Inbox / registre multi-valué** (exposer les têtes concurrentes `heads.len() > 1` à
    0 o sur `v1-rc`) au cadrage T7a–T9a ;
  - **au cadrage T8 (A6)** : évaluer **`turmoil` en `dev-dependency` de `matrix`** (hors cœur et
    hors `mx-sim`, via un `Transport` de test dédié sur `turmoil::net::UdpSocket` pour couvrir
    réellement le réseau simulé `turmoil`) afin d'éprouver la boucle async, la coupure `Noise_XX` à
    la révocation (D-147) et la rotation PSK ; en parallèle et indépendamment, prévoir un double de
    test synchrone dans `mx-transport-udp` pour conserver ce dernier sans `tokio`.
- **Alternatives écartées** : figer des variantes `Refusal`, tables ou méthodes `Adapter` avant
  le cadrage T7a (contraire à D-051) ; présenter `expires_at` comme une défense contre le vol de
  clé ; convertir `mx-transport-udp` vers `tokio` ; mélanger un double synchrone avec `turmoil`.
- **Conséquences** : aucun code ajouté en T4 ; `docs/PLAN.md` (lignes T5, T7a, T8 et T9a) et
  `docs/LIMITES.md` (L-5) sont alignés.

## D-154 : périmètre négatif de la veille 2026-12-17, vérification PQC et règle d'atomicité v1

- **Statut** : acceptée (2026-12-17, suites de la veille
  `docs/recherche/veille-axes-innovation-2026-12-17/`, arbitrage A7 revu après relecture) ;
  complète D-053, D-061, D-095 et D-144 ; amendée par D-263
- **Contexte** : la veille du 2026-12-17 (`notes/N0` à `notes/N4`) recense des pistes incompatibles
  avec le cœur sans-IO, l'intégrité bit-exacte (D-081), le non-routage (D-144) ou le budget de
  200 o, et comporte deux erreurs de tailles PQC corrigées contre les normes NIST. Par ailleurs,
  `mx-dag` cloisonne le DAG par entité (`ForeignParent`), ce qui doit être explicité dans
  `docs/INTEGRATION.md` sur la seule base du livré actuel (avant fusion de #237).
- **Décision** :
  - écarter formellement du périmètre v1 : apprentissage par renforcement et apprentissage fédéré,
    communication sémantique neuronale (auto-encodeurs / JSCC), accusations locales MANET entre
    nœuds terrain (vecteur de déni de service), signatures post-quantiques à état (HSS-LMS / XMSS),
    invariants par coordination sélective (LoRe) et pré-allocation escrow, transactions atomiques
    multi-entités sur le fil, **compression générique dynamique de contenu et dictionnaires de
    compression négociés** (distincts de `NameDictionary` et `NameHint`, D-086 et D-142), IETF OMP
    (`draft-patel-omp-proximity-mesh-00`) et Matter ;
  - acter la vérification NIST pour L-6 : `ML-KEM-768` = 1 184 o de clé publique et 1 088 o de
    chiffré (1 568 o est `ML-KEM-1024`), l'hybridation `X25519 + ML-KEM-768` n'étant envisageable
    qu'en T15 sur le palier 3 (≥ 1 200 o) ; les tailles `ML-DSA-44` et `FN-DSA-512` restent à leur
    source unique dans `docs/FORMAT.md` §8 (D-111) ;
  - documenter dans `docs/INTEGRATION.md` (§8), sur le seul livré actuel, que `mx` ne fournit
    aucune transaction multi-entités en v1 (`ForeignParent`), que l'atomicité porte uniquement sur
    la **visibilité d'une opération sur une entité**, avec mise en garde sur les lectures déchirées
    entre entités (priorités D-013, réplication partielle `AccessPolicy` T5 / `leaf`) et sur la
    concurrence (la fusion clé par clé d'une future `OR-map` ne garantit pas un invariant
    inter-clés) ;
  - conserver `docs/recherche/veille-axes-innovation-2026-12-17/` comme archive de veille sans
    autorité propre au-delà des décisions `D-NNN`.
- **Alternatives écartées** : laisser ces pistes ouvertes sans rejet explicite (dispersion MVP,
  D-133) ; documenter `OR-map` dans `INTEGRATION.md` avant la livraison de #237 ; dupliquer les
  tailles de `FORMAT.md` §8 dans `LIMITES.md`.
- **Conséquences** : `docs/LIMITES.md` et `docs/INTEGRATION.md` sont mis à jour.

## D-155 : le type de valeur d'une OR-map est fixé par le nom de l'entité

- **Statut** : acceptée (2026-12-17, cadrage du ticket #237, choix de l'utilisateur) ; précise
  D-150
- **Contexte** : D-061 et D-132 disent que les valeurs d'une OR-map sont des registres LWW ou des
  OR-set, sans dire comment le type d'une valeur est connu. La fusion doit le connaître avant toute
  opération et le même sur tous les réplicas.
- **Décision** : le préfixe du 4e segment choisit le type de toutes les valeurs de la map :
  - `map-…` : valeurs registres LWW ; mutations « poser (clé, valeur) » (étiquette 3) et
    « retirer (clé) » (étiquette 6) ;
  - `mapset-…` : valeurs OR-set ; mutations « ajouter (clé, élément) » (étiquette 4),
    « ôter (clé, élément) » (étiquette 5) et « retirer (clé) » (étiquette 6).

  Chaque mutation ne porte que la clé touchée. « Retirer (clé) » efface ce que le retrait a vu,
  c'est-à-dire les poses ou ajouts de cette clé dont il descend dans le DAG ; une pose ou un ajout
  concurrent gagne (D-139). `validate_payload` refuse (`MutationError::WrongType`) une étiquette
  étrangère au type du nom. `mapset-` ne commence pas par `map-` : les deux préfixes sont
  disjoints. Une clé de `mapset-` sans élément vivant n'est pas publiée.
- **Alternative écartée** : type choisi par la première mutation de chaque clé : deux premières
  mutations concurrentes de types différents n'ont pas de départage et la validation dépendrait de
  l'état (même raison que D-150).
- **Conséquences** : `docs/FORMAT.md` §2.2 et §9, `GLOSSARY.md` (« Nom d'entité », « Carte OR »,
  « Mutation ») ; le format v1 ne change pas d'un octet (le contenu d'une `state` est opaque à
  l'enveloppe) ; une entité `state` existante dont le type commence par `mapset-` change
  d'interprétation (aucune n'existe en production).

## D-156 : l'hôte apprend l'absence de valeur d'une entité par `Action::Retract`

- **Statut** : acceptée (utilisateur, 2026-12-17) ; précise D-138 ; amendée par D-235
- **Contexte** : après une révocation à horizon, une entité `obs` peut n'avoir plus de valeur
  (D-138). `EntityUpdate` porte toujours une valeur, et le trait `Adapter` est gelé (D-051).
- **Décision** : le moteur signale l'absence de valeur par `Action::Retract(nom)`. `Adapter` reste
  inchangé ; l'appelant de `Engine::handle` traite l'action. Une `obs` révoquée encore présente
  dans le journal (le port `Store` ne sait pas supprimer) ne compte plus : la prochaine `obs`
  admise remplace l'absence de valeur, quel que soit son HLC.
- **Alternatives écartées** : une méthode `Adapter::retract` (ajout à un port gelé) ; une valeur
  optionnelle dans `EntityUpdate` (casse tous les consommateurs).
- **Conséquences** : `mx-sim` trace `Retracted` ; `docs/INTEGRATION.md` le signale ; l'`obs`
  admise sous une `obs` révoquée est appliquée et publiée sans être dans le journal : elle rend
  `Ingestion::AppliedNotStored`, pas `Inserted` (L-16).

## D-157 : chiffrement au repos : responsabilité de l'hôte, risque accepté en v1

- **Statut** : acceptée (2026-12-18, choix de l'utilisateur, `#273`) ; complète D-093 ; complétée
  par D-179 et D-217
- **Contexte** : le modèle de menaces inclut explicitement la capture physique de nœuds
  (`docs/ARCHITECTURE.md` §2, `docs/SECURITE.md` M-2, M-3 et M-10, `docs/LIMITES.md` §L-3, D-026,
  D-027 et D-093). Aucune décision ne couvrait le chiffrement au repos du journal `redb` : D-093
  et `M-2` ne portaient que sur le dictionnaire de noms. Ni le chiffrement de lien
  (`mx-crypto-link`, D-134, transit) ni l'E2E (D-145, T15 : un nœud autorisé détient les clés des
  données reçues) ne protègent l'état local au repos. Enfin, `mx` est sans-IO (D-002) et ne gère
  pas le système d'exploitation ni ses trousseaux de clés.
- **Décision** :
  - `mx` ne gère pas le chiffrement au repos en v1 : le journal persistant (`redb`) est stocké en
    clair sur disque, et un nœud capturé expose son journal ainsi que son état local (CRDT et
    dictionnaire de noms en mémoire) ;
  - ce risque est accepté en v1 côté `mx` ; le chiffrement du support relève de l'intégrateur
    (système de fichiers chiffré, FBE, LUKS, FileVault, trousseau OS) ;
  - un intégrateur qui exige un chiffrement au repos côté bibliothèque passe par une variante
    optionnelle de `Store` (`NodeBuilder::store`, ex. un futur `mx-store-redb-encrypted`), sans
    alourdir le store par défaut.
- **Alternatives écartées** : chiffrer `mx-store-redb` par défaut dès T7a (sort du périmètre
  sans-IO et impose la gestion des clés OS à chaque intégrateur) ; reporter silencieusement en T15
  sans prérequis d'intégration explicite.
- **Conséquences** : `docs/INTEGRATION.md` (§9), `docs/SECURITE.md` (M-2 étendu au journal `redb`
  et à l'état local) et `docs/LIMITES.md` (L-17) sont mis à jour ; la future page « Why mx »
  (D-146) mentionnera explicitement que `mx` ne chiffre pas au repos ; l'issue `#273` est close à
  la fusion.

## D-158 : classe 0 : prérequis `alloc` explicite, *bare metal* sans *heap* hors périmètre v1

- **Statut** : acceptée (2026-12-18, choix de l'utilisateur, `#274`) ; complète D-131 ;
  complétée par D-161 et D-179 ; précisée par D-194
- **Contexte** : D-131 calibre déjà la classe 0 sur des microcontrôleurs de 128 à 512 Ko de RAM
  (ESP32, STM32) et justifie `#![no_std]` + `alloc` (D-129), livré sur les 6 crates du cœur et
  `mx-crdt` (D-149). Toutefois, aucun document d'intégration n'indiquait explicitement qu'un
  allocateur global est requis et que le *bare metal* sans *heap* (Cortex-M0, RTOS statique sans
  allocation dynamique) est hors périmètre v1. Par ailleurs, aucune mesure de `docs/RESULTATS.md`
  n'est obtenue sur un microcontrôleur physique : le profil de classe 0 se mesure sur l'hôte, avec
  une compilation croisée `no_std` (`#241`), et le facteur hôte/MCU n'est pas mesuré.
- **Décision** :
  - la classe 0 (D-131) est confirmée comme **`no_std + alloc` uniquement** : un allocateur global
    (`alloc` / *heap*) est un prérequis d'intégration ;
  - le *bare metal* sans *heap* (Cortex-M0, RTOS statique sans `malloc`) est explicitement hors
    périmètre v1 (critère d'arrêt d'intégration dès les entretiens de preuve du besoin D-143) ;
  - un profil minimal `obs`-only sans `alloc` (émission signée, sans DAG ni CRDT) reste envisageable
    en v2 si un intégrateur le demande, pas en v1 ;
  - la revendication « mesuré sur classe 0 » reste conditionnée à une mesure sur matériel MCU réel
    (Cortex-M4, ESP32 ou nRF52), au-delà de la mesure sur l'hôte et de la compilation croisée
    `no_std` (`#241`) ; d'ici là, toute communication externe (D-146) porte la mention « mesure sur
    hôte uniquement, mesure MCU en attente ».
- **Alternatives écartées** : réécrire le cœur en `no_std` sans `alloc` (refonte lourde incompatible
  avec le calendrier MVP D-133) ; maintenir deux modes dès la v1.
- **Conséquences** : `docs/INTEGRATION.md` (§4, profil de classe 0) et `docs/LIMITES.md` (L-18) sont
  mis à jour ; l'issue `#274` est close à la fusion.

## D-159 : garde `k` : auteur hors `k` et orientation d'accusés groupés par préfixes 16 o (T5)

- **Statut** : acceptée (2026-12-18, choix de l'utilisateur) ; complète D-054 ; précisée par D-164
- **Contexte** : D-054 fixe `k = 2` par défaut pour `state` et `_mx` (`k = 0` pour `obs`) avec des
  accusés de garde signés et groupés, mais laissait ouvert le point « l'auteur compte-t-il parmi
  les `k` gardiens ? » ainsi que le budget exact d'un accusé au palier 1 (196 o utiles, D-047).
  Dans D-054 et `mx-ports` (`CustodyPolicy::on_ack`), chaque gardien signe son propre accusé (1
  signature Ed25519 = 64 o) : le plafond de 196 o borne le nombre d'opérations groupées par
  accusé, pas `k`. Si l'auteur comptait dans `k = 2`, un seul autre nœud garderait l'opération et
  la garantie disparaîtrait dès la perte de l'auteur et d'un seul gardien.
- **Décision** :
  - pour la garde `k` (D-054), **`k` compte uniquement des gardiens distincts de l'auteur** de
    l'opération gardée : `k = 2` (maintenu, non rouvert) signifie 2 gardiens autres que l'auteur
    (il faut donc les accusés de deux nœuds autres que l'auteur, coût amorti par le groupage) ;
  - **orientation pour le cadrage T5** : l'accusé de garde cible des **préfixes `OpId` de 16 o**
    (D-084) et une empreinte gardien de 4 o (D-085), permettant 4 à 6 opérations par accusé au
    palier 1 (196 o), 16 à 17 au palier 2 (396 o) et 60 à 62 au palier 3 (1 196 o), détail dans
    `docs/recherche/note-k-gardiens-budget.md` ;
  - le format filaire exact de l'accusé (préfixes 16 o vs `OpId` 32 o, nombre maximal d'entrées,
    clés autorisées et contexte `mx/v1/sig-custody` de D-039) reste confirmé au cadrage T5 avant
    tout code `mx-custody`.
- **Alternatives écartées** : compter l'auteur dans `k` (réduit `k = 2` à un seul gardien externe) ;
  figer le format filaire binaire avant le PRD T5 ; augmenter le budget du palier 1 au-delà de
  196 o.
- **Conséquences** : un réseau de moins de 3 nœuds (auteur + 2 gardiens) ne peut pas satisfaire
  `k = 2` (la garde et la propagation de révocation y redeviennent *best-effort*, inscrit dans
  `docs/LIMITES.md` §L-3) ; la révocation à horizon livrée en T4 (D-028, D-138, D-156) reste
  indépendante de `mx-custody` et conserve une propagation *best-effort* jusqu'à T5/T6 (`L-3`).

## D-160 : le cache de classe 0 reste à 8 ; l'étalement du recalcul de révocation passe en tranche 5

- **Statut** : acceptée (2026-12-18, choix de l'utilisateur) ; précise D-142 ; complète D-138 ;
  complétée par D-161 ; précisée par D-162 et D-168
- **Contexte** : la mesure de classe 0 sur l'hôte (#241, `docs/RESULTATS.md`) invalide une
  hypothèse de D-142 : le cache d'états borné ne change pas le résultat, mais il rend `T_recalc`
  12 fois plus long (64 entités de 20 opérations : 7,1 ms contre 0,57 ms ; 1 000 : 126 ms contre
  10,5 ms). Le pic de tas transitoire du recalcul (`M_transitoire`, environ 2,2 Ko par entité de
  l'auteur révoqué) ne dépend pas du cache. D-142 écartait l'étalement du recalcul en tranche 4.
- **Décision** :
  - le cache d'états de classe 0 reste à **8** entités. Un cache de 64 supprimerait le facteur 12
    sur `T_recalc` pour 76 Ko de plus, sans régler le pic de tas ;
  - l'étalement du recalcul sur plusieurs `Tick` (#275, D-138) devient **obligatoire avant toute
    revendication « classe 0 »** (D-158), et il est planifié en **tranche 5** ;
  - le protocole et les noms des grandeurs de #241 (`T_recalc`, `T_adm`, `T_tick`, `D_adm`,
    `M_pic`, `M_moteur`, `M_transitoire`) sont ceux que la tranche 6 réutilise (D-151).
- **Alternatives écartées** : un cache de 64 (plus de mémoire, pic inchangé) ; étaler en tranche 4
  (hors du périmètre fixé par D-142).
- **Conséquences** : `docs/RESULTATS.md` et `docs/INTEGRATION.md` renvoient à D-160 ; #275 reçoit
  le jalon de la tranche 5 ; les valeurs de `EngineConfig::class_0()` ne changent pas.

## D-161 : tranche 5 recentrée sur la classe 0, l'ordonnanceur et la garde ; l'accès et l'administration passent en tranche 5b

- **Statut** : acceptée (2026-12-19, cadrage de la tranche 5, choix de l'utilisateur) ; amende la
  ligne 5 de `docs/PLAN.md` ; complète D-143, D-158 et D-160 ; complétée par D-174 et D-177
- **Contexte** : la ligne 5 du plan réunit trois blocs : la classe 0 tenable (#275, `leaf`, `_mx`
  au `LinkUp`, `NameHint`), `mx-sched` avec `mx-custody`, et l'accès et l'administration
  (`AccessPolicy`, #90 et D-135, #89, `expires_at` de D-153). Le premier dépend de l'ordonnanceur
  (D-142) ; le troisième vit surtout dans `mx-registry` et peut avancer à part. La preuve du besoin
  (D-143) est lancée en parallèle (`docs/recherche/p19-kit-2026-12-19/`), sans entretien tenu à ce
  jour : l'utilisateur assume de démarrer la tranche 5 sans elle.
- **Décision** :
  - **tranche 5** : étalement du recalcul (#275, D-162), mesure sur microcontrôleur réel (#283),
    `mx-sched` (D-163), `mx-custody` (D-164), mode `leaf` (D-131) ;
  - **tranche 5b** : port `AccessPolicy` (Q-1), seuil d'administration asymétrique (#90, D-135),
    preuve d'équivoque et plafond de têtes (#89), question `expires_at` (D-153), avec son propre
    cadrage ; elle précède la tranche 6 ;
  - **mesures de clôture de la tranche 5** : (1) délai `Flash` sous saturation `Routine`, à la
    couture `Scheduler` (octets émis avant le `Flash`, convertis à 1 kbit/s, 30 graines), sans
    modèle de débit dans `mx-sim` (tranche 6, D-151) ; (2) octets économisés par la fusion des
    `obs` ; (3) pire `Tick` de recalcul et pic de tas, indépendants du nombre d'entités de l'auteur
    révoqué ; (4) octets d'accusé de garde par opération sécurisée, `k = 2` ; (5) les grandeurs de
    #241 sur une carte Cortex-M4F (nRF52840-DK), et en option un ESP32-C3, mesurées par
    l'utilisateur ; (6) durée maximale d'attente d'une entité après révocation (D-162), en `Tick`
    et en secondes à la période de `Tick` de la classe 0, pour 64, 256 et 1 000 entités, sur
    l'hôte et sur carte. Le coût selon `k = 1, 2, 3` reste en tranche 6 (D-054) ;
  - `expires_at` (tranche 5b) ne contraint pas `mx-sched`, qui ne lit pas le contenu de `_mx`.
- **Alternatives écartées** : une seule tranche 5 (PRD d'une vingtaine de tickets) ; l'accès et
  l'administration avant l'ordonnanceur (`leaf`, `_mx` au `LinkUp` et `NameHint` en dépendent) ;
  #283 hors des critères de clôture.
- **Conséquences** : `docs/PLAN.md` gagne une ligne 5b ; un jalon `Tranche 5b` est créé à la
  publication de son PRD ; la revendication « classe 0 » reste interdite jusqu'à la clôture de la
  tranche 5 (D-158, D-160).

## D-162 : étalement du recalcul de révocation : budget en entités par `Tick`, priorité à la demande

- **Statut** : acceptée (2026-12-19, cadrage de la tranche 5, choix de l'utilisateur) ; amende
  D-138 ; précise D-160 ; précisée par D-168 ; complétée par D-174 et D-244
- **Contexte** : en classe 0, le recalcul immédiat après révocation coûte 126 ms pour 1 000
  entités sur l'hôte, avec un pic de tas d'environ 2,2 Ko par entité (#241, `docs/RESULTATS.md`).
  #275 doit l'étaler. Pendant l'étalement, une entité pas encore recalculée garde un état publié
  qui contient les écritures révoquées ; leur relais est déjà filtré (D-138).
- **Décision** :
  - le budget compte des **entités recalculées par `Tick`** (`max_recalc_per_tick`, réglable par
    classe matérielle) ; le pic de tas du recalcul est borné par ce budget, pas par le nombre
    d'entités de l'auteur ;
  - une entité **en attente de recalcul** touchée par un événement (admission, lecture, émission)
    est recalculée avant usage, hors budget ; les autres le sont au fil des `Tick` ;
  - valeurs par défaut : **8** entités par `Tick` en classe 0 (cache de 8, D-160 ; environ 18 Ko
    de tas passager) ; **aucune limite** dans les autres classes, qui gardent le recalcul
    immédiat de la tranche 4 ; la mesure de #283 peut corriger ces valeurs ;
  - une entité attend au plus `ceil(N / budget)` `Tick` (N : entités de l'auteur révoqué) ;
    pendant l'attente, l'hôte garde la valeur déjà publiée, qui peut contenir une écriture
    révoquée, mais aucune écriture révoquée n'est relayée. C'est l'amendement de D-138 : la
    promesse « ne jamais afficher une valeur révoquée » (récit 19 du PRD #229) devient « ne plus
    l'afficher après au plus `ceil(N / budget)` `Tick` » ;
  - le moteur expose le nombre d'entités en attente de recalcul ;
  - l'état final ne dépend ni du budget ni de l'ordre des `Tick` (test de propriété de D-140
    rejoué avec un budget minimal).
- **Alternatives écartées** : budget en opérations (entité à moitié recalculée entre deux `Tick`) ;
  budget en temps (non déterministe en simulation) ; `Action::Retract` immédiat de toutes les
  entités de l'auteur (rafale d'actions, valeurs effacées sans écriture révoquée) ; budget seul,
  sans priorité à la demande.
- **Conséquences** : la durée d'attente maximale est une mesure de clôture de la tranche 5
  (D-161) ; `docs/LIMITES.md` ajoute L-19 ; `docs/INTEGRATION.md` signale la valeur périmée à la
  livraison de #275 ; le compteur rejoint `mx-metrics` en tranche 6.

## D-163 : `mx-sched` en tranche 5 : trames composites, demandes de parents, amorçage par `_mx` et `NameHint`, pas de *duty-cycle*

- **Statut** : acceptée (2026-12-19, cadrage de la tranche 5, choix de l'utilisateur) ; précise
  D-013, D-142 et D-152 ; complète D-147 ; complétée par D-167 et D-180 ; précisée par D-169 et
  D-171
- **Contexte** : `Scheduler` (`enqueue`, `next_frame(budget_bytes)`) est figé (D-051). La
  réflexion post-T3 (§B1, §B2, §B4) et D-130 proposent les trames composites, l'amorçage par
  `_mx` et une trame `NameHint` ; D-152 ouvre la question du *duty-cycle* avec cinq objections.
- **Décision** :
  - priorité stricte et réserve `Routine` de D-013, héritage de priorité vers les parents
    manquants ;
  - **trame composite** : plusieurs opérations unitaires (forme 3), accusés de garde et demandes de
    parents, rangés par priorité jusqu'au budget d'octets de la trame ; aucun lot (D-147) ; un
    `Flash` n'attend jamais le remplissage d'une trame ;
  - demandes de parents : budget par pair (L-13), priorité héritée de l'opération qui attend, et
    **bascule vers un autre voisin** après 3 échecs sur le même (réglable par classe) : un autre
    pair joignable par un lien direct ouvert, sans multi-sauts ni table de routage (D-053 reste
    entier) ;
  - au `LinkUp`, échange de l'empreinte du registre puis synchronisation de `_mx` en `Flash` ;
  - trame **`NameHint`** : `ShortNameId` (8 o) et nom complet, auto-certifiante (le récepteur
    recalcule l'identifiant court), décrite dans `docs/FORMAT.md` §11, hors de l'enveloppe gelée ;
  - **aucun mécanisme de *duty-cycle*** en tranche 5 : les cinq objections de D-152 tiennent ; la
    question revient avec le premier transport LoRa ; l'hôte règle déjà le débit par le budget
    d'octets qu'il passe à `next_frame`.
- **Alternatives écartées** : une opération par trame ; `NameHint` reporté en tranche 6 ; pas de
  bascule de voisin avant `mx-link` (T11) ; un seau de temps d'antenne dans `mx-sched`.
- **Conséquences** : `docs/FORMAT.md` décrit la trame composite et `NameHint` à la livraison ;
  L-13 se ferme à la livraison ; le délai `Flash` se mesure à la couture `Scheduler` (D-161).

## D-164 : accusé de garde : préfixes de 16 o, HLC signé du gardien ; l'hôte apprend la sécurisation par une action

- **Statut** : acceptée (2026-12-19, cadrage de la tranche 5, choix de l'utilisateur) ; confirme et
  précise D-159 ; complète D-028, D-051 et D-054 ; complétée par D-167, D-170 et D-172 ; amendée par
  D-204 ; complétée par D-251
- **Contexte** : D-159 oriente l'accusé de garde vers des préfixes d'`OpId` de 16 o et une
  empreinte de gardien de 4 o, à confirmer avant tout code `mx-custody`. Un accusé sans
  horodatage ne permet pas d'écarter les accusés forgés avec la clé volée d'un gardien révoqué.
- **Décision** :
  - l'accusé de garde porte l'empreinte du gardien (4 o, D-085), **son HLC**, et les préfixes de
    16 o (D-084) des opérations gardées ; il est signé par la clé de nœud du gardien autorisée par
    le registre, sous le contexte `mx/v1/sig-custody` (D-039) ; environ 4 à 5 opérations par
    accusé au palier 1 ; la désignation par racine de lot attend les lots (tranche 6) ;
  - un accusé dont l'HLC dépasse l'horizon de révocation de son gardien ne compte pas (règle de
    D-028) ; une révocation peut donc rendre une opération à nouveau **non sécurisée** ;
  - gardiens **déclarés par configuration** seuls (`StaticPolicy`) ; un nœud `leaf` ne garde pas
    (D-131) ; `k` compte des gardiens distincts de l'auteur (D-159) ;
  - le moteur rend `Action::Secured(OpId)` quand une opération devient sécurisée et
    `Action::Unsecured(OpId)` quand elle cesse de l'être ; `CustodyPolicy` reçoit la requête
    `is_secured` (D-054, décision de port au sens de D-051) ;
  - l'auteur réémet une opération non sécurisée vers les gardiens déclarés qui ne l'ont pas
    accusée, **à la priorité propre de l'opération** (avec l'héritage de D-013), avec attente
    exponentielle et aléa (D-141) ; l'intervalle est plafonné par classe, le nombre d'essais
    n'est **pas limité** (« `state` jamais perdu ») ; la réémission est suspendue tant qu'aucun
    lien vers le gardien n'est ouvert, et l'attente repart au `LinkUp` ; un gardien ne réémet
    pas ; les réémissions de garde partagent un **budget d'octets par fenêtre de `Tick`**, réglable
    par classe (bas en classe 0) : au-delà, elles attendent la fenêtre suivante, sans état
    terminal, ce qui borne l'énergie sans abandonner une opération ;
  - en cours de vie, un gardien révoqué perd ses accusés postérieurs à son horizon ; l'opération
    redevient non sécurisée et l'auteur réémet vers les gardiens restants ; si moins de `k`
    gardiens valides restent, le moteur expose un état « `k` inatteignable » à l'hôte, sans
    s'arrêter ; la mort d'un gardien non révoqué n'est pas détectée avant `mx-link` (T11, L-20) ;
  - l'assemblage d'un nœud échoue, avec une erreur nommée, s'il déclare moins de gardiens que
    `k`, les gardiens déclarés en mode feuille ne comptant pas (D-165) ; un petit réseau règle
    `k` explicitement (1 ou 0), en connaissance de L-3.
- **Alternatives écartées** : `OpId` complets de 32 o (2 à 3 opérations par accusé au palier 1) ;
  racine de lot dès la tranche 5 ; accusé sans HLC (accusés forgés après vol comptés) ; requête
  seule, sans action ; réémission par les gardiens aussi ; réémission toujours en `Routine` ;
  gardien opportuniste de repli (avec `ScoredPolicy`, T11).
- **Conséquences** : à la livraison, `docs/FORMAT.md` décrit la trame d'accusé, `docs/SECURITE.md`
  cite la règle d'horizon des accusés et `docs/INTEGRATION.md` décrit `Secured`, `Unsecured` et
  le refus d'un `k` inatteignable ; `docs/LIMITES.md` ajoute L-20.

## D-165 : le mode feuille est un réglage, actif par défaut dans le profil de classe 0

- **Statut** : acceptée (2026-12-20, cadrage de la tranche 5, choix de l'utilisateur) ; précise
  D-131 ; amendée par D-270
- **Contexte** : D-131 écrit « Classe 0 (MCU) en mode feuille (`leaf`, `custodian = false`,
  `relay = false`) ». On peut y lire qu'une classe 0 est toujours feuille, et seule à l'être.
- **Décision** : une classe matérielle est un jeu de valeurs par défaut ; le mode feuille est un
  réglage du moteur, actif par défaut dans le profil de classe 0, désactivable, et disponible
  dans toute classe (un téléphone sur batterie, par exemple). Un nœud feuille ne garde ni ne
  relaie les opérations des autres, et ne compte pas comme gardien.
- **Alternative écartée** : lier le mode feuille à la classe 0.
- **Conséquences** : `GLOSSARY.md` (« Nœud feuille ») ; la vérification de `k` (D-164) ne compte
  pas les gardiens déclarés qui sont feuilles.

## D-166 : porte de la preuve du besoin : trois entretiens comptés avant le cadrage de la tranche 6

- **Statut** : acceptée (2026-12-20, choix de l'utilisateur) ; amende D-143 ; complétée par D-179 ;
  amendée par D-238
- **Contexte** : D-143 verse le résultat des entretiens au cadrage de la tranche 6 et, sans
  preuve, écrit que la suite reste justifiée par la recherche seule. Au 2026-12-20, aucun
  entretien n'est tenu ; le kit est prêt (`docs/recherche/p19-kit-2026-12-19/`). La tranche 5
  démarre sans preuve, risque assumé (D-161).
- **Décision** : le cadrage de la tranche 6 ne commence qu'avec **au moins trois entretiens
  comptés**, quel qu'en soit le verdict. Un entretien compte s'il est un échange synchrone d'au
  moins 30 minutes avec un opérateur ou un intégrateur civil (ni vendeur, ni proche du projet),
  d'une organisation distincte des autres, avec la grille de verdict (`grille-verdict.md`)
  remplie et sa ligne de `suivi.md` renseignée. Si le compte est inférieur à trois à la clôture
  de la tranche 5b, le cadrage de la tranche 6 ne démarre pas, et l'utilisateur choisit par une
  `D-NNN` : attendre, ou passer outre en l'écrivant.
- **Alternatives écartées** : garder D-143 tel quel (la tranche 6 démarre sans entretien) ; exiger
  un verdict Fort et Intégrable avant la tranche 6.
- **Conséquences** : `docs/PLAN.md` (ligne 6) porte la porte ; les tranches 5 et 5b ne sont pas
  bloquées.

## D-167 : ports de la tranche 5 : `Outgoing` devient une énumération, `CustodyPolicy` reçoit les accusés de garde

- **Statut** : acceptée (2026-12-20, rédaction du PRD de la tranche 5, choix de l'utilisateur) ;
  complète D-051, D-163 et D-164 ; complétée par D-170 et D-172
- **Contexte** : `Outgoing` ne porte qu'une opération : le port `Scheduler` ne peut pas ranger
  par priorité les accusés de garde, les demandes de parents et les `NameHint` d'une trame
  composite (D-163). `CustodyPolicy` n'a que `take_custody`, `on_ack` (acquittement de proche en
  proche) et `due_for_retransmit` : rien pour l'accusé de garde ni pour la révocation d'un
  gardien (D-164). `mx-ports` est figé ; un ajout passe par une décision (D-051).
- **Décision** :
  - `Outgoing` devient une énumération : opération, accusé de garde, demande de parents,
    `NameHint`, chacun avec sa priorité ; `Scheduler` (`enqueue`, `promote`, `next_frame`) garde
    sa forme et range tous ces éléments en priorité stricte dans la trame composite ; la
    priorité vit à ce seul endroit et se teste à la couture du port `Scheduler` ;
  - `CustodyPolicy` reçoit `is_secured` (D-054, D-164), `on_custody_ack(op, gardien, hlc)` et
    `on_guardian_revoked(gardien, horizon)`, qui rend les opérations redevenues non sécurisées ;
  - le moteur vérifie la signature de l'accusé et l'autorisation du gardien avant d'appeler le
    port ; le port tient le compte des accusés par gardien, leur HLC et l'horizon de révocation
    de chaque gardien, qui écarte les accusés postérieurs.
- **Alternatives écartées** : le moteur assemble la trame autour du `Scheduler` (la priorité se
  déciderait en deux endroits) ; le moteur tient seul les accusés et le port ne reçoit que
  `is_secured` (une `ScoredPolicy` en T11 ne pourrait pas s'en servir).
- **Conséquences** : `docs/ARCHITECTURE.md` §4.2 décrit les ports à la livraison ; les
  implémentations existantes de `Scheduler` et `CustodyPolicy` (tests, `mx-sim`) suivent.

## D-168 : pic de tas du recalcul : lecture rectifiée de #241, écart accepté, parcours paginé en tranche 5

- **Statut** : acceptée (2026-12-20, relecture de la PR #297, choix de l'utilisateur) ; précise
  D-160 et D-162 ; complète D-051
- **Contexte** : D-160 attribue au recalcul après révocation un pic de tas d'environ 2,2 Ko par
  entité, tiré de `M_transitoire` (#241). La relecture de la PR #297 (#275) a vérifié que
  `M_transitoire` est le maximum du pic d'admission et du pic de révocation, identique avec ou sans
  cache : les 2,2 Ko par entité mesurent l'admission. La PR #297 mesure le pic du recalcul à part
  (`M_recalc`) : 27,2, 44,0 et 121,1 Ko pour 64, 256 et 1 000 entités en classe 0, soit environ
  120 o par entité, à cause de la liste complète rendue par `Store::entities_by_author` et des noms
  en attente. D-162 voulait un pic borné par le budget.
- **Décision** :
  - le chiffre de 2,2 Ko par entité de D-160 est celui de l'admission ; le pic du recalcul est
    `M_recalc` ; la conclusion de D-160 (cache de 8, étalement en tranche 5) est inchangée ;
  - l'écart de #297 est accepté : le temps par `Tick` est borné, le pic reste d'environ 120 o par
    entité de l'auteur révoqué ; L-19 le mentionne à la fusion de la PR #297, qui porte cette
    mise à jour ;
  - le port `Store` reçoit un parcours paginé des entités d'un auteur (curseur et nombre maximal,
    implémentation par défaut repliée sur la méthode actuelle), et le moteur ne garde qu'un curseur
    par auteur révoqué : issue #298, en tranche 5, après #287 ; l'objectif est un `M_recalc`
    constant pour 64, 256 et 1 000 entités.
- **Alternatives écartées** : paginer dans #275 (PR plus grosse, port gelé touché dans le même
  ticket) ; accepter définitivement 120 o par entité.
- **Conséquences** : `docs/RESULTATS.md` distingue `M_transitoire` (admission) et `M_recalc` (PR
  #297) ; `docs/ARCHITECTURE.md` §4.2 décrit le parcours paginé à la livraison de #298.

## D-169 : format de la trame composite ; la réserve `Routine` retarde un `Flash` d'au plus une trame

- **Statut** : acceptée (2026-12-20, relecture de la PR #303, choix de l'utilisateur) ; précise
  D-013 et D-163 ; complète D-130 ; complétée par D-171
- **Contexte** : D-163 décide la trame composite et renvoie son format à `docs/FORMAT.md` §11 ;
  D-130 exige une décision pour tout ajout au format avant le gel `format-v1.0`. La PR #303
  (#288) propose une disposition des octets. Sa relecture relève aussi que la réserve `Routine` de
  D-013 laisse partir une trame `Routine` avant un `Flash` déjà en file, alors que le critère de
  #288 disait « un `Flash` est dans la prochaine trame ». D-013 a retenu l'option A de
  `questions/04` Q3 : priorité stricte « sauf la réserve `Routine` ».
- **Décision** :
  - la trame composite a l'étiquette `02`, suivie de 1 à 8 éléments ; chaque élément est
    `[type][longueur][corps]`, avec `type` sur 1 octet (étiquette de l'élément seul : `00`
    enveloppe, `01` demande de parents, `03` accusé de garde et `04` `NameHint`, réservés pour
    leurs tickets), `longueur` sur 2 octets gros-boutistes et le corps ; un élément coûte
    `1 + 2 + longueur` octets ; un élément seul part sous sa trame simple, jamais sous `02` ;
    refus : aucun élément, plus de 8, longueur ou corps tronqué, `02` imbriqué, type inconnu,
    corps invalide pour son type ;
  - la réserve `Routine` peut retarder un `Flash` en file d'**au plus une trame `Routine`** ; avec
    une réserve de 0, un `Flash` en file est dans la prochaine trame.
- **Alternatives écartées** : longueur sur 1 octet (insuffisante au palier 3, 1 200 o) ; un `Flash`
  toujours avant toute `Routine` (la réserve ne jouerait plus que contre `Immediate`) ; réserve
  désactivée par défaut (famine de `Routine` sous charge `Flash` continue).
- **Conséquences** : `docs/FORMAT.md` §11 porte ce format à la fusion de la PR #303 ; le critère
  de #288 est corrigé ; le format reste modifiable jusqu'au gel `format-v1.0` (T9a).

## D-170 : `CustodyPolicy` désigne les gardiens à relancer, donne son échéance et réarme au `LinkUp`

- **Statut** : acceptée (2026-12-20, validation de l'utilisateur) ; complète D-051, D-164 et D-167 ;
  amendée par D-204
- **Contexte** : D-164 veut que l'auteur réémette une opération non sécurisée vers les gardiens
  déclarés qui ne l'ont pas accusée, et que l'attente reparte au `LinkUp`. Le port
  `CustodyPolicy` (D-167) n'expose que `due_for_retransmit(now)` : il ne dit ni quels gardiens
  n'ont pas accusé, ni quand la prochaine réémission est due, ni ne reçoit le `LinkUp`. Le port
  est gelé (D-051).
- **Décision** : `CustodyPolicy` reçoit trois méthodes :
  - `pending_guardians(op)` : les gardiens déclarés de l'opération qui ne l'ont pas encore
    accusée, vide si elle est sécurisée ou inconnue ;
  - `on_link_up(gardien, now)` : réarme l'attente des opérations dont ce voisin est un gardien
    déclaré non encore accusé ;
  - `next_retransmit_deadline()` : la plus proche échéance de réémission connue, ou rien ;
    implémentation par défaut qui ne rend rien ;
  le moteur réémet une opération échue seulement sur les liens ouverts vers un voisin de
  `pending_guardians`, appelle `on_link_up` à chaque `LinkUp` dont il connaît le voisin, et tient
  compte de `next_retransmit_deadline` dans sa propre prochaine échéance.
- **Alternatives écartées** : réémettre sur tous les liens ouverts dont le voisin n'a pas accusé
  (les non-gardiens reçoivent aussi, contraire à D-164, débit et énergie gaspillés) ; laisser le
  moteur tenir seul la liste des gardiens et des accusés (doublon de l'état du port) ; réveiller
  le moteur à intervalle fixe pour la garde (énergie gaspillée).
- **Conséquences** : `docs/ARCHITECTURE.md` §4.2 décrit les trois méthodes à la livraison de #293 ;
  la PR de #293 n'est pas fusionnable avant l'acceptation de cette décision.

## D-171 : trame d'empreinte du registre (`05`) et synchronisation complète de `_mx` en tranche 5

- **Statut** : acceptée (2026-12-20, relecture de la PR #313, choix de l'utilisateur) ; précise
  D-163 ; complète D-130 et D-169 ; complétée par D-175 et D-181 ;
  amendée par D-195
- **Contexte** : D-163 prévoit au `LinkUp` l'échange de l'empreinte du registre puis la
  synchronisation de `_mx` en `Flash`, sans en fixer les octets. D-130 exige une décision pour
  tout ajout au format avant le gel `format-v1.0`. Par ailleurs, #291 et D-163 parlent des
  opérations manquantes de `_mx`, mais un envoi différentiel demande une réconciliation, qui relève
  de `mx-sync` en tranche 6.
- **Décision** :
  - la trame d'empreinte du registre porte l'étiquette `05` (trame simple et élément de trame
    composite, D-169), suivie du corps CBOR canonique `bstr(32)` (35 o au total) ;
  - l'empreinte est `SHA-256("mx/v1/registry-fp" ‖ contenu)`, nouveau contexte de séparation de
    domaine sans préfixe commun avec les neuf contextes existants (D-039, D-087) ;
  - `contenu` est la valeur CBOR canonique `array(4)` : `[théâtre, ancre, enrôlements,
    révocations]` (`tstr`, `array` trié de `bstr(32)`, `array` trié de `[clé, auteur, HLC]`,
    `array` trié de `[clé, horizon]`) ;
  - en tranche 5, quand les empreintes diffèrent (ou après épuisement des relances d'empreinte),
    le nœud envoie l'ensemble des opérations `_mx` stockées en `Flash` ; la synchronisation
    différentielle relève de `mx-sync` en tranche 6.
- **Alternatives écartées** : envoi différentiel dès la tranche 5 (dupliquerait une partie de
  `mx-sync` avant la tranche 6) ; empreinte tronquée à moins de 32 o (gain faible sur une trame
  d'amorçage de 35 o déjà très inférieure au budget de 200 o).
- **Conséquences** : `docs/FORMAT.md` (§2 et §11) décrit le contexte `mx/v1/registry-fp` et la
  trame `05` à la fusion de la PR #313 ; le format reste modifiable jusqu'au gel `format-v1.0`
  (T9a).

## D-172 : `CustodyPolicy::is_k_unreachable` expose l'état « `k` inatteignable » au moteur

- **Statut** : acceptée (2026-12-20, développement de #294, choix de l'utilisateur) ; complète
  D-051, D-164 et D-167
- **Contexte** : D-164 demande que le moteur expose à l'hôte l'état « `k` inatteignable », sans
  s'arrêter, quand il reste moins de `k` gardiens valides après révocation. `Engine<S, G, Q, C>`
  est générique sur `C: CustodyPolicy` et ne connaît ni `k` ni la liste des gardiens déclarés,
  qui vivent dans la politique de garde (`StaticPolicy`, puis `ScoredPolicy` en tranche 11). Le
  port `CustodyPolicy` est gelé (D-051).
- **Décision** : `CustodyPolicy` reçoit la méthode `#[must_use] fn is_k_unreachable(&self) -> bool`
  avec une implémentation par défaut qui rend `false` (compatible objet, sans casser les doubles
  existants). Le moteur expose `Engine::is_k_unreachable(&self) -> bool`, qui délègue au port.
- **Alternative écartée** : n'exposer la méthode que sur `impl Engine<S, G, Q, StaticPolicy>`
  sans toucher `mx-ports` (casse l'abstraction hexagonale pour `ScoredPolicy` en tranche 11).
- **Conséquences** : `docs/ARCHITECTURE.md` §4.2 décrit la méthode à la livraison de #294.

## D-173 : essai de relecture croisée multi-modèles maintenu pour la tranche 5b

- **Statut** : remplacée par D-178 (2026-12-22, clôture de la tranche 5b) ; acceptée
  (2026-12-21, clôture de la tranche 5 et cadrage 5b, choix de l'utilisateur) ; amende
  temporairement D-100 ; complète D-109
- **Contexte** : D-100, `CLAUDE.md` et `AGENTS.md` fixaient la relecture (`code-review`, axes
  Standards et Spec) en Sonnet seul (avec relecture croisée optionnelle). En fin de tranche 5
  (PR #303 à #323), un essai de relecture croisée multi-modèles (relecteur d'un autre
  fournisseur/modèle que `dev-tdd`, notamment DeepSeek et Antigravity) a été mené avec succès et
  a relevé des défauts réels sans ralentir la tranche.
- **Décision** :
  - l'essai de **relecture croisée** est maintenu pour toute la durée de la tranche **5b** : sur
    chaque pull request, les deux axes de `code-review` (Standards et Spec) sont relus par un
    agent d'un fournisseur ou modèle distinct de celui qui a écrit la PR ;
  - cette règle amende temporairement D-100 (« relecteurs sur sonnet, relecture croisée
    optionnelle ») dans `CLAUDE.md` (inclus par `AGENTS.md`) ; les exigences de D-109 et D-122
    (verdict posté en commentaire avec le SHA relu, deux axes séparés, contrôle
    `git -C <arbre relu> status --porcelain`) restent intactes ;
  - le maintien définitif ou le retour à Sonnet seul sera tranché au `/retro` de fin de tranche
    5b.
- **Alternatives écartées** : revenir à Sonnet seul dès la 5b ; rendre la relecture croisée
  définitive sans bilan de fin de tranche ; relâcher la séparation des deux axes.
- **Conséquences** : `CLAUDE.md` (propagé à `AGENTS.md` par inclusion) et `GLOSSARY.md`
  (« Relecture croisée ») sont mis à jour ; l'essai de parallélisme sur un même crate (modules
  distincts, 2026-12-20) reste distinct.

## D-174 : contrôle d'accès par préfixe (`AccessPolicy`) en 5b : écriture seule, `_mx` *fail-closed* et retrait à horizon

- **Statut** : acceptée (2026-12-21, cadrage de la tranche 5b, choix de l'utilisateur) ; complète
  D-026, D-028, D-029, D-051, D-130, D-161 et D-162 ; complétée par D-180 et D-277
- **Contexte** : le registre n'offre qu'une autorisation binaire par théâtre (Q-1, R-8, M-6) :
  toute clé enrôlée écrit partout hors `_mx`. Un contrôle de lecture/relais par préfixe casserait
  la garde (T5) et la réconciliation globale (T6) sans apporter de confidentialité avant l'E2E
  (T15). Par ailleurs, un défaut *fail-open* sous partition laisserait une clé écrire hors
  périmètre tant que sa règle ACL n'est pas reçue.
- **Décision** :
  - **port `AccessPolicy` dans `mx-ports` (D-051)** : trait pur d'écriture seule
    `can_write(&self, author: &PublicKey, entity: &EntityName, hlc: Hlc) -> bool`, accompagné
    d'implémentations statiques légères (`AllowAll` pour les tests et réseaux de confiance,
    `StaticAccessPolicy` pour règles locales statiques par préfixe) ;
  - **état ACL propagé dans `_mx`** : vit dans `mx-registry::Registry` (qui implémente
    `AccessPolicy`, ***fail-closed* par défaut** : sans octroi valide, aucune écriture n'est
    permise). Entité `/{théâtre}/_mx/state/acl/{empreinte}` (`state`, `Flash`, `parents = []`,
    signée par une clé de l'ancre), contenu CBOR canonique `{0: 2, 2: cible, 3: préfixe}` (octroi)
    et `{0: 3, 1: horizon, 2: cible, 3: préfixe}` (retrait définitif à horizon HLC, même règle
    D-028/D-074 que les clés) ;
  - **préfixe relatif au théâtre** : chaîne relative au théâtre du registre (`""` pour tout le
    théâtre, `"c42"`, `"c42/state"`, `"c42/state/track"`, `"c42/state/track/7f3a"`), correspondance
    par segments complets sans wildcard (`/t1/c4` ne correspond pas à `/t1/c42`), jamais `_mx` ni
    `order`. La clé cible de 32 o reste dans le contenu (anti-collision 64 bits). En forme 3 nom
    complet (pire cas théâtre 8 o), un retrait ACL pèse `180 + len(préfixe)` o (tient dans 196 o
    pour un préfixe relatif ≤ 16 o ; les préfixes d'entité plus longs passent en `ShortNameId` ou
    en palier 2) ;
  - **recalcul et portée** : un retrait de préfixe ACL déclenche le même recalcul CRDT étalé
    (D-162) et le même filtre de relais (D-138) que la révocation de clé. `AccessPolicy` ne porte
    que sur les **écritures d'opérations** (`obs`/`state` hors `_mx`) : un gardien n'a pas besoin
    de droit d'écriture sur une entité pour en émettre l'accusé de garde (`03`).
- **Alternatives écartées** : filtrage lecture/relais dès 5b ; politique statique seule sans `_mx` ;
  défaut *fail-open* ; préfixe absolu répétant `/{théâtre}` (+9 o) ; séparation de l'état ACL hors
  de `Registry` (empêche d'appliquer directement les verrous D-135) ; retrait ré-octroyable par
  LWW ou octroi seul sans retrait.
- **Conséquences** : `docs/FORMAT.md` (§9), `docs/ARCHITECTURE.md` (§3.5, §4.2), `docs/SECURITE.md`
  (M-6), `docs/INTEGRATION.md` et `GLOSSARY.md` sont mis à jour à la livraison ; le format
  d'enveloppe v1 ne change pas (additif dans `_mx`, `v1-rc`, D-130).

## D-175 : seuil d'administration asymétrique (`#90`), verrous convergents et trame `05` étendue

- **Statut** : acceptée (2026-12-21, cadrage de la tranche 5b, choix de l'utilisateur) ; précise
  D-135 ; complète D-027, D-028, D-130 et D-171
- **Contexte** : D-135 pose le modèle asymétrique sans FROST et ses trois verrous anti-abus, mais
  laisse ouverts : la règle de non-circularité quand des administrateurs se révoquent mutuellement
  (D-027 vs D-135), l'alignement `hlc ≥ t_vol` vs `hlc > horizon` (D-028/D-074), la convergence du
  quota `R_max` indépendamment de l'ordre d'arrivée, l'application des verrous aux retraits ACL
  (D-174) et le contenu de l'empreinte du registre (trame `05`, D-171).
- **Décision** :
  - **seuil `k_admin`** : paramètre explicite du registre (`1 <= k_admin <= |ancre|`, défaut `2`
    dès 3 clés d'ancre ; erreur nommée hors bornes). Une révocation de clé d'administration exige
    `k_admin` clés d'administration distinctes ; son horizon effectif est le `k_admin`-ième plus
    petit ;
  - **règle sans circularité** : pour atteindre `k_admin` sur une **clé d'administration**, toute
    révocation signée par une clé de l'ancre compte toujours (comme D-027 : si deux groupes de
    `k_admin` se révoquent mutuellement, tous tombent en échec fermé). Une fois un administrateur
    révoqué au seuil `k_admin` à l'horizon `t_vol`, **toutes ses opérations `_mx` visant des nœuds
    terrain** (enrôlements, révocations de nœuds, octrois et retraits ACL) sont invalidées selon
    la règle d'horizon unique D-028/D-074 (`t_vol == 0 || hlc > t_vol`), en conservant les
    enregistrements complets `(cible, auteur, hlc_op, horizon)` dans `Registry` ;
  - **verrou 1 (horizon profond)** : toute révocation de clé de nœud **ou retrait ACL** dont
    `horizon == 0` ou `op_hlc - horizon > Δ` (défaut `Δ = 24 h`, configurable) exige `k_admin`
    signatures distinctes ;
  - **verrou 2 (quota anti-rafale convergent)** : par tranches HLC fixes
    (`op_hlc.physical_ms() / fenêtre`, défaut `fenêtre = 1 h`, `R_max = 3` cibles distinctes par
    administrateur et par tranche, configurable), pour les révocations de clés de nœuds et les
    retraits ACL. Les cibles d'une tranche sont triées par `(op_hlc, cible)` : seules les `R_max`
    premières comptent en solo, les suivantes exigent `k_admin` ; l'évaluation est commutative,
    associative et idempotente ;
  - **trame `05` (`RegistryFingerprint`)** : l'encodage canonique haché par `mx/v1/registry-fp`
    (D-171, `docs/FORMAT.md` §11) est étendu pour couvrir les votes partiels de révocation par
    auteur, les octrois/retraits ACL (D-174) et `expires_at` (D-176), afin que l'amorçage `LinkUp`
    détecte tout écart de registre.
- **Alternatives écartées** : point fixe circulaire entre administrateurs ; fenêtre glissante
  dépendante de l'ordre d'arrivée ; exempter les retraits ACL des verrous 1 et 2 (vecteur de DoS
  équivalent) ; ne pas mettre à jour la trame `05` (votes partiels et ACL invisibles au `LinkUp`).
- **Conséquences** : `docs/FORMAT.md` (§11, vecteur `trame-empreinte-registre`), `docs/SECURITE.md`
  (M-3), `docs/LIMITES.md` (L-3) et `GLOSSARY.md` sont mis à jour à la livraison ; la trame `05`
  reste modifiable avant le gel `format-v1.0` de T9a (D-130).

## D-176 : expiration optionnelle `expires_at` des enrôlements `_mx`

- **Statut** : acceptée (2026-12-21, cadrage de la tranche 5b, choix de l'utilisateur) ; précise
  D-153 ; complète D-026 et D-130
- **Contexte** : D-153 ouvrait au cadrage de la 5b la question d'une expiration à TTL long dans les
  enrôlements `_mx`, dernière fenêtre avant le gel `format-v1.0` de T9a.
- **Décision** :
  - un enrôlement `_mx` accepte une clé CBOR optionnelle `3: expires_at` (`uint`, HLC brut) :
    `{0: 0, 2: cible}` (sans expiration, 0 o ajouté) ou `{0: 0, 2: cible, 3: expires_at}` (+10 o,
    172 à 178 o en forme 3 selon la longueur du théâtre, tient dans 196 o) ;
  - **règle de fusion par union** : une clé de nœud est autorisée à `hlc` (hors révocation) s'il
    existe au moins un enrôlement valide (auteur non révoqué à l'HLC de l'enrôlement) sans
    `expires_at` ou tel que `hlc <= expires_at`. Plusieurs enrôlements d'une même clé se fusionnent
    par union (commutatif, associatif, idempotent) ; un nouvel enrôlement renouvelle la clé ;
  - **limite assumée** : l'HLC étant choisi par l'auteur, une clé volée peut antidater sous
    `expires_at`. L'expiration ne couvre qu'un nœud honnête oublié hors ligne, jamais un vol
    (qui relève de la révocation à horizon D-028).
- **Alternative écartée** : écarter `expires_at` de la v1 (prive les déploiements d'une hygiène
  d'expiration longue avant le gel `format-v1.0`).
- **Conséquences** : `docs/FORMAT.md` (§9), `docs/INTEGRATION.md` et `GLOSSARY.md` documentent le
  champ et sa limite anti-vol ; `RegistryFingerprint` (D-175) inclut `expires_at`.

## D-177 : équivoque (`#89`) : preuve auto-portante, `Action::Equivocation`, plafond de têtes et mesures de clôture 5b

- **Statut** : acceptée (2026-12-21, cadrage de la tranche 5b, choix de l'utilisateur) ; complète
  D-118 et D-161 ; amendée par D-252
- **Contexte** : la détection d'équivoque de la tranche 3 (D-118) ne regarde que les têtes
  courantes et dépend de l'ordre d'arrivée (relevé sur `#90`). De plus, deux opérations signées
  pèsent environ 300 à 400 o et ne tiennent pas dans une trame palier 1 de 200 o. Enfin, aucun
  plafond ne borne encore une bombe de branches concurrentes (L-3, M-10), et les mesures de clôture
  de la tranche 5b restaient à fixer (`docs/PLAN.md`).
- **Décision** :
  - **preuve auto-portante `EquivocationProof`** : paire canonique (`op_a.id() < op_b.id()`) de
    deux opérations `state` signées distinctes du même auteur sur la même entité (hors `_mx`),
    soit deux racines (`parents = []`), soit partageant au moins un parent commun. Une fonction
    pure `EquivocationProof::verify` vérifie les deux signatures Ed25519 strictes et ces invariants
    sans accès au DAG ni au `Store`. La preuve est encodable en CBOR canonique pour export vers un
    opérateur/administrateur, **hors fil 200 o** (aucun nouveau type de trame) ;
  - **détection indépendante de l'ordre et dédoublonnage** : à l'ingestion d'une opération `state`,
    la recherche de conflit s'appuie sur `store.entity_ops(entity)` (déjà indexé, D-129). Le moteur
    émet `Action::Equivocation(EquivocationProof)` **une seule fois par couple `(auteur, entité)`**
    (y compris si la détection survient sur une opération refusée par le plafond), sans aucun
    bannissement automatique ;
  - **plafond de têtes concurrentes par auteur et par entité** : réglage `max_heads_per_author` de
    `EngineConfig` (défaut **8** en classe 0, **16** hors classe 0). Une opération `state` entrante
    qui porterait les têtes non fusionnées de son auteur au-delà du plafond est rejetée localement
    par `Refusal::TooManyHeads` (ni stockée ni relayée). Compromis anti-DoS vs convergence des
    branches excédentaires assumé et inscrit en L-21 (`docs/LIMITES.md`) ;
  - **mesures de clôture de la tranche 5b (`docs/RESULTATS.md`)** : (1) tailles filaires exactes
    en forme 3 des opérations `_mx` (`expires_at`, octroi et retrait ACL contre 196 o) et taille
    CBOR d'`EquivocationProof` ; (2) latence médiane et p99 de `is_authorized`/`can_write` (100 et
    1 000 clés/règles) + pic de tas `M_recalc` en classe 0 après retrait ACL et après révocation
    d'un administrateur au seuil `k_admin` ; (3) scénario `mx-sim` sur 30 graines avec pertes
    vérifiant la convergence du registre (`k_admin`, `Δ`, `R_max`, récupération, ACL, équivoque et
    plafond de têtes).
- **Alternatives écartées** : nouvelle trame de preuve sur le fil dès 5b (hors budget 200 o) ;
  détection limitée aux têtes courantes (dépendante de l'ordre) ; alerte sans refus au plafond
  (laisse saturer le `Store`) ; émission répétée d'`Action::Equivocation` à chaque fork.
- **Conséquences** : `docs/LIMITES.md` ajoute L-21 ; `docs/PLAN.md` (ligne 5b), `docs/SECURITE.md`
  (M-10) et `GLOSSARY.md` sont mis à jour.

## D-178 : relecture croisée multi-modèles permanente et durcissement du parallélisme même-crate

- **Statut** : acceptée (2026-12-22, clôture et `/retro` de la tranche 5b, choix de
  l'utilisateur) ; amende définitivement D-100 ; remplace D-173 ; complète D-109 ;
  amendée par D-186 ; complétée par D-233
- **Contexte** : l'essai de relecture croisée multi-modèles mené sur la tranche 5b (D-173) a
  couvert 11 PR (`#325`, `#334` à `#338`, `#341`, `#343` à `#346`) et a intercepté de vrais
  défauts critiques avant fusion sur 7 PR sur 11 (logique de protocole, recalcul après révocation
  d'administrateur, quota `R_max`, `expires_at`, cohérence des vecteurs et mesures), avec 0 mutant
  survivant sur les 1 578 mutants de `sh scripts/mutants-full.sh`. En parallèle, l'essai de
  parallélisme sur un même crate (2026-12-20) a révélé un incident sur `#337` + `#338`
  (`mx-engine`) : fusionnées sans rebase malgré l'absence de conflit Git, elles ont cassé 12 tests
  de `heads.rs` sur `main` (`#340` / PR `#341`) parce que `#338` modifiait le défaut
  d'`Engine::new`.
- **Décision** :
  - **relecture croisée multi-modèles permanente** : sur chaque pull request (code, specs ou
    documentation), les deux axes indépendants de `code-review` (`Standards` et `Spec`) sont relus
    par un fournisseur ou modèle distinct de celui qui a écrit la PR. Cette règle amende
    définitivement D-100 (« relecteurs sur sonnet, relecture croisée optionnelle ») et remplace
    l'essai temporaire D-173 ; D-109 et D-122 (verdict commenté avec SHA relu, deux axes séparés,
    contrôle `git -C <arbre relu> status --porcelain`) restent intacts ;
  - **parallélisme sur un même crate encadré** : deux issues parallèles sur un même crate ne sont
    autorisées que si elles touchent des modules distincts **et** qu'aucune ne modifie un
    constructeur, une signature ou un comportement par défaut partagé ; la seconde PR est
    obligatoirement rebasée et revérifiée en CI après la fusion de la première (recommandation :
    activer la règle GitHub « Require branches to be up to date » sur `main`) ;
  - **suivi `/retro` 5b** : deux issues outillage ciblées sont ouvertes (`#347` pour la parité
    `scripts/ci.sh` / `scripts/ci.ps1` + vérifications `--locked` de `tools/mesure-alloc` et
    `fuzz`, `#348` pour affiner `guard-hook` L-12) ; la revue d'architecture
    `/improve-codebase-architecture` reste planifiée après la tranche 6 (`docs/PLAN.md` §1).
- **Alternatives écartées** : revenir à Sonnet seul ; prolonger D-173 à titre temporaire sur T6 ;
  autoriser le parallélisme même-crate sans restriction de constructeur/défaut ; déclencher la revue
  d'architecture dès la fin de 5b.
- **Conséquences** : `CLAUDE.md`, `AGENTS.md`, `GLOSSARY.md` (« Relecture croisée ») et
  `docs/agents/triage-labels.md` sont mis à jour ; la règle « le même modèle peut relire » pour
  `risk:low` disparaît au profit de la relecture croisée systématique.

## D-179 : franchissement de D-166, découpage T6a / T6b et report du stockage Flash classe 0 (`#342`)

- **Statut** : acceptée (2026-12-22, cadrage `/grill-with-docs` de la tranche 6, choix de
  l'utilisateur) ; amende D-130 ; complète D-143, D-147, D-157, D-158 et D-166 ;
  amendée par D-201 et D-224 ;
  précisée par D-217 et D-238
- **Contexte** : au 2026-12-22, trois entretiens civils distincts menés, fiches conservées hors du
  dépôt, franchissant la porte D-166 sans outrepassement (d'autres entretiens se poursuivent en
  parallèle).
  En parallèle, la ligne T6 du plan accumulait l'équivalent de deux tranches (`mx-sync`,
  `mx-metrics`, simulateur étendu, lots, garde-fou horloge, benchmark taille/cargaison, évaluations
  IBLT/FEC, console `#144` Phase 1 et stockage Flash MCU `#342`), au risque de diluer le chemin
  critique vers le MVP (`T7a`/`T8`/`T9a`). Par ailleurs, l'audit interne a mis en évidence des coûts
  O(N) cachés dans `stored_registry_operations` et `Registry::within_solo_quota` qui fausseraient
  les mesures T6.
- **Décision** :
  - **porte D-166 franchie** : aucune décision d'outrepassement n'est nécessaire ; les enseignements
    terrain (flotte 2–10 drones, lien IP saturé, 10 Hz + `Flash`, balises LoRa, environnement
    sans GNSS) guident les scénarios et la grille de mesure T6 ;
  - **découpage en deux tranches séquencées `T6a` et `T6b`** :
    - **T6a (socle & chiffre clé n° 2)**, livrée dans l'ordre de fusion strict : **(0)** correctifs
      de performance préalables (`stored_registry_operations` sans scan complet du journal, cache
      de `Registry::fingerprint()`, chemin rapide sans allocation dans `within_solo_quota`) ;
      **(1)** extension `mx-ports` (D-181) surchargée dans `MemStore` (`redb` en T7a) ;
      **(2)** `mx-sync` (`Range` trame `06` + `NaiveHeads` + oracle `negentropy`) ;
      **(3)** câblage moteur (`Outgoing::Sync`, budget par lien, nom court ciblé, `NameHint` `#312`,
      garde-fou horloge D-182) ;
      **(4)** `mx-transport-sim` / `mx-sim` socle (débit/sérialisation, file bornée, Gilbert-Elliott
      piloté par le temps, fenêtres, horloges par nœud, `S1`/`S2`, test 3 nœuds, **chiffre clé
      n° 2**) ;
      **(5)** `mx-metrics` et proxy énergétique à 4 compteurs (D-057, D-152) ;
    - **T6b (mesures complètes, évaluations & console)** : lots forme `4` en rattrapage (`Routine`
      uniquement, auteur local, `N = 1/4/8/16`, plafond de taille et de temps, D-147), scénarios
      `S3`/`S4` à 30 graines et perte définitive d'un nœud, **benchmark taille/cargaison en 2 vagues
      → frontière de Pareto par profil** (D-180), évaluation **Rateless IBLT** hors cœur (D-062),
      verdict du **critère FEC** (D-067) et **console d'observation `tools/mx-console/` Phase 1**
      (`#144`, D-136) ;
  - **stockage Flash classe 0 (`#342`) reporté en T7a** (avec les règles de quotas et de purge ; ou
    prototype borné sans GC hors format de production si nécessaire pour un essai terrain sur
    ESP32-S3, sans bloquer T6a/T6b ni `#283`). La frontière de confiance du stockage local est
    précisée (cohérente avec D-157 / L-17) : le `Store` local est supposé non hostile, protégé
    contre la corruption matérielle par CRC32/CRC64 sans re-vérification Ed25519 de tout le journal
    au boot (un relais ne dispense jamais un pair distant de vérifier à la réception).
- **Alternatives écartées** : conserver une unique tranche T6 monolithique incluant `#342` et
  `#144` ; re-vérifier les 1 280 signatures Ed25519 au démarrage sur MCU (plusieurs secondes de
  blocage).
- **Conséquences** : `docs/PLAN.md` scinde la ligne 6 en `6a` et `6b` et rattache `#342` à `7a` ;
  `docs/LIMITES.md` (L-17) et `docs/SECURITE.md` (M-2) documentent la frontière de confiance du
  `Store` local.

## D-180 : paliers provisoires, `budget_mx_utile`, budget par lien et `NameHint` (`#312`)

- **Statut** : acceptée (2026-12-22, cadrage `/grill-with-docs` de la tranche 6, choix de
  l'utilisateur) ; amende D-130 ; complète D-046, D-051, D-086, D-163 et D-174 ;
  complétée par D-198 et D-204 ; amendée par D-201 ; précisée par D-238
- **Contexte** : la note de recherche `docs/recherche/tailles-trames-liens-2026-12-22.md` (PR
  `#352`) montre que les plafonds radio réels forment un continuum (`51, 115, 184, 233, 242, 255,
  256, 340, 383, 464, 500, 1 232, 1 472, 1 500 o`), que le moteur applique encore un unique
  `config.frame_budget` à tous les liens, et que le retrait ACL long (`200 o` en nom complet,
  `167 o` en `ShortNameId`, `docs/RESULTATS.md` 5b) nécessite un producteur de `NameHint` (`#312`).
  En outre, appliquer les compromis des petits liens (`ShortNameId`, empreinte réduite) sur de
  gros liens (`≥ 400 o` / `1 200 o`) expose inutilement à des risques de désynchronisation de
  dictionnaire.
- **Décision** :
  - **paliers provisoires et grille de benchmark T6b en deux vagues** : les paliers `200 / 400 /
    1 200 o` de D-130 deviennent **provisoires** ; les seuils définitifs sont arrêtés par `D-NNN`
    en fin de T6b avant T9a. Le benchmark T6b mesure d'abord à format `v1-rc` constant : **Vague 1**
    (`128, 160, 184 o` + `200–1 500 o` par pas de `100 o` + points externes ci-dessus × cargaisons
    synthétiques `16–1 024 o` et 3 profils nommés hors GPL : balise/acoustique `16–64 o`, drone/CoT
    compact `64–225 o`, HYDRIS/état riche `176–256 o`), puis **Vague 2** (autour des meilleurs
    points : composites `1–8`, nom court/long, lots `N = 10/50`, pertes `0–50 %`, débits
    `1–50 kbit/s`, proxy 4 compteurs, Renode) → **frontière de Pareto par profil** et réglage
    recommandé ;
  - **points de mesure `< 200 o` et `budget_mx_utile`** : `128 / 160 / 184 o` restent de simples
    **points de mesure** en T6 (`D-046`/`D-130` restent à `>= 200 o` minimum configuré jusqu'à
    `D-NNN` post-T6b). Chaque profil de benchmark explicite la formule `budget_mx_utile =
    MTU_physique − en-tête_radio − surcoût_chiffrement_T8` (aucune promesse « 200 o chiffré »
    avant T8). **LoRaWAN lent (`51 / 115 o`), IEEE 802.15.4 (`~104 o`) et le pire cas `197 o`
    sur MeshCore `184 o` sont documentés hors périmètre v1** sans fermer la porte v2. Un éventuel
    ajustement de `v1-rc` avant T9a exige un **gain mesuré ≥ 5 %** sur un profil de référence
    (30 graines, au-delà de l'écart inter-séances) ou le franchissement d'un plafond réel ;
  - **budget par lien (niveau 1) et règle d'encodage asymétrique** : `mx-engine` porte un
    `FrameBudget` par lien (`LinkId → FrameBudget`, format `v1-rc` inchangé). Les contraintes de
    compression agressive (`ShortNameId`, empreinte sync réduite) ne s'appliquent **que sur les
    liens dont le budget l'exige** ; sur les gros liens où le nom complet tient confortablement, le
    moteur émet en **nom complet** pour éviter tout risque inutile de dictionnaire. Une opération
    dépassant `frame_budget(lien)` est **skippée sur ce lien** (et exclue de `to_send` en
    réconciliation sur ce lien, pour éviter toute boucle de redemande), jamais rejetée globalement ;
  - **ACL long et `#312` (`NameHint`)** : nom court ciblé uniquement si le nom complet dépasse le
    budget du lien (repli palier 2 si le lien le permet), et émission de `Outgoing::NameHint` par
    `mx-engine` en réponse à une demande de nom (`#312`, priorité héritée) au lieu de parcourir et
    ré-encoder toutes les opérations de l'entité.
- **Alternatives écartées** : abaisser dès T6a la borne `D-046` sous `200 o` avant mesure ; ouvrir
  une fragmentation dans le cœur pour LoRaWAN `51/115 o` ; comprimer le nom sur tous les liens y
  compris `1 200 o`.
- **Conséquences** : `GLOSSARY.md` ajoute *Budget par lien*, *Budget mx utile* et *Frontière de
  Pareto* ; la mesure du MTU réel sur ESP32-S3 est un prérequis avant un essai terrain.

## D-181 : extension `mx-ports` (D-051) et protocole `mx-sync` (trame `06`) en tranche 6a

- **Statut** : acceptée (2026-12-22, cadrage `/grill-with-docs` de la tranche 6, choix de
  l'utilisateur) ; complète D-051 et D-171 ; précise D-056 et D-066 ; précisée par D-183 ;
  complétée par D-195 ; amendée par D-203 ; précisée par D-214
- **Contexte** : `mx_ports::SyncKey` ne porte pas la priorité, `Store` n'expose pas de digest de
  plage (un répondeur stateless qui scanne `sync_keys` coûterait O(N) par message, créant un
  vecteur DoS CPU et faussant la grille 1M), `Outgoing` n'a pas de variante de synchronisation, et
  `_mx` dispose déjà de son amorçage dédié par empreinte `05` (D-171).
- **Décision** :
  - **extension ciblée de `mx-ports` (D-051)** : `SyncKey` reste gelé ; `Store` gagne trois
    méthodes avec implémentation par défaut de repli (surchargées nativement dans `MemStore` en
    T6a, puis dans `redb` en T7a) : `sync_keys_by_priority`, `sync_digest(range, priority)` et
    `max_local_hlc(author)`. `Outgoing` gagne la variante `Outgoing::Sync { priority, bytes }` pour
    passer par `Scheduler` dans le budget du lien ;
  - **périmètre et format de `mx-sync` (trame `06`)** : `_mx` reste synchronisé par l'amorçage sur
    empreinte `05` (D-171) ; `mx-sync` réconcilie les opérations applicatives en deux passes
    (`Flash` d'abord, puis `Immediate`/`Routine`). La trame `06` est encodée en CBOR canonique
    (`docs/FORMAT.md` §11) : répondeur **stateless** avec plafond de travail par message et par
    pair (anti-DoS), session initiateur `(LinkId, SessionId)` bornée en mémoire (classe 0 comprise),
    empreinte de plage `16 o` par défaut (parité oracle `negentropy`, réglable à `8 o` sur liens
    `≤ 200 o`), bascule `IdList` plafonnée **en octets** (pas en nombre fixe) et bornes d'intervalle
    explicites ;
  - **protocole du chiffre clé n° 2 (`NaiveHeads` vs `Range`)** : parité stricte de retry, framing,
    priorités et politique d'oversize entre `NaiveHeads` et `Range` ; mesure rapportée en **octets
    et en RTT total** (transfert des opérations inclus) ; grille `10k / 100k / 1M × 0,1 / 1 / 10 %`
    mesurée sur `Reconciler` pur avec jeu synthétique documenté, et `10k` sous perte sur le moteur
    complet dans `mx-sim`.
- **Alternatives écartées** : modifier l'ordre de `SyncKey` (casse le contrat de tous les stores) ;
  recalculer le digest par scan linéaire de `sync_keys` ; envoyer les messages de réconciliation
  hors `Scheduler` ; dupliquer la synchronisation de `_mx` dans `mx-sync`.
- **Conséquences** : `docs/FORMAT.md` §11 ajoutera la trame `06` lors de l'implémentation de
  `mx-sync` ; le repli par défaut O(N) de `sync_digest` n'est jamais utilisé dans les mesures T6.

## D-182 : simulateur réaliste T6a et garde-fou d'horloge physique locale (`Action::ClockFault`)

- **Statut** : acceptée (2026-12-22, cadrage `/grill-with-docs` de la tranche 6, choix de
  l'utilisateur) ; précise D-055 et D-151 ; précisée par D-184, D-185, D-187 et D-238 ;
  complétée par D-205
- **Contexte** : la perte i.i.d. (Bernoulli) et la latence fixe de `mx-transport-sim` masquent les
  rafales radio, le *bufferbloat* sous saturation concurrente et les biais de réémission. Par
  ailleurs, en environnement GNSS-denied, un reset RTC à 1970 ou un saut en cours d'exécution menace
  la monotonie HLC, tandis que le maximum global des HLC du `Store` est empoisonnable par un pair
  compromis (`state` sans plafond de dérive, D-137) et qu'une longue extinction légitime ne doit pas
  déclencher de faux positif.
- **Décision** :
  - **`mx-transport-sim` / `mx-sim` (T6a)** : ajout du temps de sérialisation (`frame_bytes × 8 /
    débit`), d'une file de service bornée distinguant `Dropped` (file pleine) de `Lost` (canal),
    d'un modèle de pertes en rafales **Gilbert-Elliott piloté par le temps** par direction, de
    fenêtres de disponibilité, d'horloges par nœud à domaines de temps séparés (conversion
    déterministe des échéances vers le temps global du simulateur) et d'un profil de charge
    concurrente optionnel. Les paramètres des scénarios D-055 / `S1–S4` sont alignés sur les cas
    civils et les entretiens P19 (flotte 2–10 drones `obs` 10 Hz + `Flash`, balises/relais) sans
    multiplier les fichiers TOML ;
  - **garde-fou d'horloge physique locale en mode diagnostic + holdover** :
    - au démarrage, la borne inférieure d'horloge est `max(BUILD_EPOCH, max_local_hlc)` issue des
      seules opérations **émises localement par ce signataire** (ou d'un état persisté par l'hôte,
      **jamais** du maximum global du `Store`), bloquant tout recul type 1970 sans faux positif lors
      d'une extinction prolongée ;
    - en cours d'exécution, les sauts brutaux sont détectés à chaque `Tick` par comparaison de
      l'horloge murale contre le temps monotone fourni par l'hôte (`holdover` local en cas de saut
      anormal) ;
    - côté pairs, un diagnostic complémentaire vérifie un quorum d'au moins **2 auteurs distincts
      autorisés, mutuellement concordants** sur des **échanges frais** (jamais sur des opérations
      différées de rattrapage) à un écart supérieur au seuil long configuré (défaut `6 h`) ;
    - réaction : émission de `Action::ClockFault` (mode diagnostic + holdover, préservant la
      disponibilité du nœud sans jamais rejeter `state`/`_mx` ni provoquer d'arrêt automatique). Le
      risque résiduel d'une horloge en retard face à un horizon de révocation est inscrit en `L-22`
      (`docs/LIMITES.md`) et dans `docs/SECURITE.md` (M-5).
- **Alternatives écartées** : Gilbert-Elliott piloté par paquet (confond durée de rafale et débit) ;
  initialisation au reboot sur le `max_hlc` global du `Store` (empoisonnable) ; rejet d'un saut en
  avant au boot (faux positif sur longue extinction) ; blocage des écritures locales
  (`EngineError::ClockUntrusted`) ou arrêt automatique à la CockroachDB (indisponibilité terrain).
- **Conséquences** : `GLOSSARY.md` ajoute *Défaut d'horloge locale* ; `docs/LIMITES.md` ajoute
  `L-22` ; `docs/SECURITE.md` (M-5) est mis à jour.

## D-183 : `mx-sync` dépend de `sha2` ; plafond de travail et clé de session précisés

- **Statut** : acceptée (2026-12-23, relecture de #365, choix de l'utilisateur) ; complète D-035,
  D-066, D-087 et D-181 ; complétée par D-188
- **Contexte** : l'empreinte de plage de la trame `06` est un SHA-256 tronqué, comme celle de
  `negentropy`. La liste blanche de `xtask` ne donnait aucune dépendance à `mx-sync`. D-181 parle
  d'un plafond de travail « par message et par pair » et d'une session `(LinkId, SessionId)`, alors
  que le trait `Reconciler` ne reçoit que le pair.
- **Décision** :
  - `mx-sync` dépend de `sha2` (`default-features = false`, D-087) pour l'empreinte de plage,
    SHA-256 tronqué à 16 o ou 8 o, avec la construction de `negentropy` ; `negentropy` et
    `mx-store-mem` ne sont que des dépendances de test de `mx-sync` ;
  - le répondeur est sans état et son plafond de travail est **par message** ; le plafond par pair
    et par fenêtre est porté par le moteur (#359) ;
  - la session de l'initiateur est indexée par `(NodeId, SessionId)` : le trait `Reconciler` ne
    reçoit que le pair, le moteur résout le `LinkId`.
- **Alternatives écartées** : injecter le hachage par un port de `mx-ports` (un port de plus pour
  une fonction pure, déjà admise par D-087).
- **Conséquences** : la liste blanche de `xtask` et `docs/ARCHITECTURE.md` §4.1 portent `sha2` pour
  `mx-sync`.

## D-184 : câblage de `mx-sync` dans `mx-engine`, fermeture des sessions d'un pair et preuves du quorum d'horloge

- **Statut** : acceptée (2026-12-23, choix de l'utilisateur avant le lancement de #359) ; complète
  D-051 ; précise D-182 ; précisée par D-185
- **Contexte** : le ticket #359 câble le `Reconciler` de `mx-sync` dans le moteur et ajoute le
  garde-fou d'horloge physique locale. Il demande trois choix que les décisions précédentes ne
  fixent pas : la dépendance du moteur, la fin des sessions d'un pair qui disparaît, et ce que
  « échanges frais » veut dire pour le quorum de D-182.
- **Décision** :
  1. **Dépendance** : `mx-engine` dépend de `mx-sync`, avec `RangeReconciler` par défaut et
     `NaiveHeads` injectable, comme pour `mx-sched` et `mx-custody` ; `Engine::new` garde sa
     signature. La liste blanche de `xtask` et `docs/ARCHITECTURE.md` §4.1 en portent la trace.
  2. **Port `Reconciler` (D-051)** : ajout additif d'une méthode de fermeture des sessions d'un
     pair, sans effet par défaut, implémentée par `RangeReconciler` et `NaiveHeads` ; le moteur
     l'appelle quand le dernier lien vers ce pair tombe.
  3. **« Échanges frais » du quorum d'horloge (D-182)** : seules comptent des preuves causales.
     Horloge locale en retard : opération d'un auteur autorisé datée au-delà de `now + seuil`.
     Horloge locale en avance : accusé de garde vérifié d'une opération émise par ce nœud, daté de
     plus du seuil avant l'HLC de cette opération. Un retard de livraison ne produit ni l'un ni
     l'autre.
- **Conséquences** : `docs/ARCHITECTURE.md` §4.1 et la liste blanche de `xtask` ajoutent `mx-sync`
  à `mx-engine` ; le trait `Reconciler` gagne `close_sessions`.

## D-185 : seuils distincts du quorum d'horloge selon le sens (`ClockFault`, #368)

- **Statut** : acceptée (2026-12-23, revue des décisions T6, choix de l'utilisateur) ; précise D-182
  et D-184
- **Contexte** : D-182 fixe un seuil unique de 6 h pour le quorum de pairs. Or au-delà de la fenêtre
  des `obs` (`max_clock_drift`, 10 min, D-137), un nœud dont l'horloge retarde refuse déjà les `obs`
  fraîches de ses pairs : le diagnostic doit accompagner ce refus, pas arriver 5 h 50 plus tard. Une
  opération datée de notre futur ne peut pas venir d'un retard de livraison (D-184). Le sens inverse
  (accusés de garde datés avant l'opération qu'ils accusent) n'a pas ce lien avec un refus.
- **Décision** :
  - **Horloge locale en retard** : le seuil par défaut est `max_clock_drift` (10 min) et suit cette
    configuration ; une valeur explicite le remplace. La concordance par défaut entre deux auteurs
    est resserrée en proportion, 100 s (1 h pour 6 h). Une `obs` refusée pour dérive reste une
    preuve si son auteur est autorisé à cette date ;
  - **Horloge locale en avance** : seuil de 6 h et concordance de 1 h inchangés ;
  - les deux sens ont des réglages distincts et des preuves tenues à part ; le quorum reste de deux
    auteurs distincts autorisés et concordants, la réaction reste `Action::ClockFault` sans rejet ;
  - **sortie du *holdover*** (décision de l'utilisateur, 2026-12-23, relecture de #376) : après un
    `Jump`, seulement si l'horloge murale revient au temps dérivé du monotone (dans la tolérance,
    pendant `holdover_exit_ticks` `Tick` consécutifs), ou si l'hôte confirme l'heure murale par
    `Engine::confirm_wall_clock`, dans les deux sens, y compris antérieure à l'HLC local (l'HLC
    reste monotone, seul le temps physique est corrigé) ; la confirmation efface les preuves
    retenues. Après `BelowFloor`, la sortie automatique reste celle de l'horloge qui suit le
    monotone au-dessus du plancher, et la confirmation de l'hôte y marche aussi ;
  - un accusé de garde ne prouve une avance que si l'opération accusée n'est pas elle-même datée
    au-delà du plafond de tirage sur le temps physique actuel.
- **Alternatives écartées** : un seuil unique de 10 min pour les deux sens (un décalage d'horodatage
  de gardien de quelques minutes deviendrait un diagnostic) ; un seuil unique de 6 h (aucun
  diagnostic entre 10 min et 6 h alors que les `obs` sont déjà refusées).
- **Conséquences** : `ClockGuardConfig` porte `late_threshold` (`None` : `max_clock_drift`),
  `late_concordance`, `early_threshold` et `early_concordance` ; `Engine` gagne
  `confirm_wall_clock`.

## D-186 : branche d'intégration par chaîne d'issues, relecture allégée, gabarit de PR réduit

- **Statut** : acceptée (2026-12-23, choix de l'utilisateur, allègement de la méthode) ; amende
  D-109 et D-178 sur le rythme de la relecture ; complète D-122 ; complétée par D-233
- **Contexte** : une issue coûtait 8 à 10 étapes (annonce, PR, deux relectures, verdict détaillé,
  gabarit de six sections), répétées pour chaque issue d'une chaîne « blocked by ». L'essai D-178
  garde sa valeur : la relecture croisée interceptait de vrais défauts avant fusion.
- **Décision** :
  1. **Branche d'intégration par chaîne** : les issues liées par « blocked by » partagent une
     branche `chaine/<n° de l'issue de tête>`. `dev-tdd` ouvre une PR par issue vers cette
     branche, avec CI verte ; ces PR n'ont pas de relecture individuelle.
  2. **Une relecture par chaîne** : `code-review` relit la branche entière contre `origin/main`,
     modèle distinct de l'auteur (D-178 conservée sur ce point). Un seul relecteur couvre Standards
     et Spec : D-178 est amendée, ses deux axes indépendants ne sont plus exigés que pour une
     chaîne sensible (format, crypto, D-NNN, règles).
  3. **Une PR vers `main` par chaîne** : l'utilisateur seul la fusionne. Le statut `code-review`
     (D-122) porte sur cette PR.
  4. **Verdict** : APPROUVÉ tient en une ligne « code-review : APPROUVÉ @<sha> » suivie de
     « vérifié : N critères, N tests » ; le détail n'est posté que s'il y a des remarques
     (D-109, D-122 inchangés pour le format de la ligne).
  5. **Accord unique** : l'orchestrateur annonce la chaîne une fois ; l'utilisateur la valide, et
     les issues s'enchaînent sans nouvel accord. La fusion reste à l'utilisateur seul.
  6. **Gabarit de PR** : trois sections, Closes, Tests, Deviations, Merge Danger.
- **Alternatives écartées** : `/implement-spec` tel quel (perd les contrôles du dépôt) ; garder
  une PR et deux relectures par issue.
- **Conséquences** : une chaîne trop grosse produit un diff difficile à relire ; au-delà de
  1 000 lignes de production estimées (hors tests et docs), la découper en deux chaînes. Le seuil
  était de 500 ; l'utilisateur a demandé le 2026-12-24 de le relever pour réduire le nombre
  d'issues, et a validé la valeur de 1 000 proposée par l'orchestrateur. Sa consigne : corriger
  dans la PR en cours, et n'ouvrir une issue qu'en cas de vraie nécessité. À réévaluer à la fin
  de T6.
- **Précisions de pratique (fin de T6a)** : GitHub ne ferme pas une issue dont la PR est fusionnée
  ailleurs que dans `main` : l'orchestrateur ferme chaque issue dès que l'utilisateur a fusionné sa
  PR (la dernière, s'il y en a plusieurs) dans la branche d'intégration, sinon `xtask claim` refuse
  l'issue suivante. Dans la pratique de T6a, chaque PR de chaîne a en outre eu sa relecture, en plus
  de celle de la chaîne entière.

## D-187 : le garde-fou d'horloge contrôle chaque événement daté, `HostTime` les date (#378)

- **Statut** : acceptée (2026-12-23, relecture de #376, choix de l'utilisateur) ; précise D-182 et
  D-185
- **Contexte** : D-182 ne compare l'horloge murale au temps monotone qu'au `Tick`. Une écriture
  faite après un saut et avant le `Tick` suivant était datée de l'heure sautée (reproduit avec un
  saut vers 2099) ; l'HLC étant monotone, une seule écriture suffit à bloquer durablement
  l'horloge du nœud.
- **Décision** :
  - `Event::LocalWrite`, `Event::FrameReceived`, `Event::LinkUp` et `Event::Tick` portent le même
    type `HostTime` : le temps Unix et le temps monotone, lus ensemble. Le moteur contrôle le saut
    à chaque événement daté, avant de dater quoi que ce soit, et émet `Action::ClockFault` en tête
    de la sortie de cet événement ; `LinkDown` ne porte aucun temps. `Engine::confirm_wall_clock`
    prend lui aussi un `HostTime` ;
  - le contrôle est le même pour tous les événements : tolérance de `jump_tolerance` plus un
    millième du temps écoulé depuis la dernière référence saine, temps monotone ramené à son
    dernier maximum, un défaut par entrée en *holdover*. Le plancher de démarrage se vérifie au
    premier événement daté, quel qu'il soit ;
  - la sortie du *holdover* n'avance qu'au `Tick` (`holdover_exit_ticks`) : plusieurs trames reçues
    au même instant ne prouvent pas que l'horloge murale a repris sa marche ; en *holdover*, un
    événement autre que `Tick` ne renouvelle pas la référence de stabilité, pour qu'un saut survenu
    avant lui reste visible au `Tick` suivant ;
  - un défaut constaté sur un événement dont le traitement échoue (`Err`, panne du stockage)
    n'est pas perdu : le moteur le retient et le rend en tête des actions de la prochaine sortie
    réussie, une seule fois, avant le défaut de cet événement. Il en retient 4 au plus
    (`MAX_PENDING_CLOCK_FAULTS`) ; au-delà, les plus anciens sont oubliés, parce que le dernier
    décrit l'état courant de l'horloge et qu'un défaut n'est émis qu'une fois par entrée en
    *holdover* ;
  - l'hôte fournit un temps monotone qui continue pendant la veille (sous Linux
    `CLOCK_BOOTTIME`) ; `docs/INTEGRATION.md` dit quoi faire de chaque `Action::ClockFault` et
    quand appeler `Engine::confirm_wall_clock`.
- **Alternatives écartées** : deux champs `now` et `monotonic` sur chaque variante (chaque ajout
  futur d'une lecture d'horloge retoucherait tous les appels) ; compter tous les événements dans la
  sortie du *holdover* (un paquet de trames au même instant suffirait à en sortir) ; ne rien changer
  au `Tick` seul (une écriture entre deux `Tick` date de l'heure sautée).
- **Conséquences** : `Event` et `confirm_wall_clock` changent de signature (les appelants de
  `mx-sim`, des benchmarks, des exemples et de `tools/mesure-mcu` suivent) ; `GLOSSARY.md` ajoute
  *Instant de l'hôte* ; `docs/LIMITES.md` (L-22) retire le saut suivi d'un événement daté et cite
  le saut survenu pendant un *holdover* de démarrage.

## D-188 : `NaiveHeads` échange les têtes ; l'envoi de tous les identifiants devient `NaiveIds` (#374)

- **Statut** : acceptée (2026-12-23, cadrage de #374 puis découpe en trois PR, choix de
  l'utilisateur) ; précise D-056 et D-181 ; complète D-051 et D-183
- **Contexte** : D-056 et `GLOSSARY.md` décrivent `NaiveHeads` comme un « échange des têtes à la
  reconnexion ». Le code livré par #365 envoie tous les identifiants du journal par tranches : la
  comparaison avantagerait `Range` plus qu'une vraie ligne de base. Le chiffre clé n° 2 (#373) a
  besoin des deux.
- **Décision** :
  - **Noms** : `NaiveIds` est l'envoi de tous les identifiants (le code de #365, renommé), seconde
    ligne de base. `NaiveHeads` est l'échange de têtes par entité, ligne de base de la tranche 6.
    Les deux sont des implémentations de `Reconciler` dans `mx-sync`, sur la trame `06` ;
  - **têtes** : pour une opération `state`, les têtes de `Store::heads` ; pour une `obs`,
    l'opération que retient `Store::latest_obs` (ordre `(hlc, auteur, OpId)`). Les entités sont
    énumérées dans `mx-sync` par un balayage de `Store::sync_keys_by_priority` et `Store::get` :
    aucun ajout à `mx-ports` (D-051) ;
  - **ancêtres d'une tête inconnue** : le pair qui l'ignore demande ses parents (corps de trame `06`
    « demande de parents », réponse « parents »), de proche en proche jusqu'aux opérations qu'il
    détient. Octets et allers-retours se comptent comme ceux de tout autre message ;
  - **tour de pilote** : le répondeur d'un échange de têtes ne peut pas demander de parents dans une
    réponse unique. Chaque pair lit donc à son tour les têtes de l'autre (initiateur puis pair,
    passe 0 puis passe 1), l'autre ne gardant aucun état ; un message sans entrée relaie le tour, un
    message de répondeur sans entrée clôt la session. `Reconciler::to_send` reste vide : chaque pair
    demande ce qui lui manque pendant son tour ;
  - **`obs` plus ancienne** : la réponse de parents porte, pour une `obs`, le nom de son entité, son
    HLC et son auteur. Le pilote ne demande jamais une `obs` plus ancienne que celle qu'il détient
    pour la même entité ;
  - **drapeau bit 3** de l'en-tête `06` : destinataire (0 l'initiateur de la session, 1 le pair qui
    l'a reprise). Il évite qu'une session ouverte par un pair et une session reprise portent le même
    numéro. Il vaut 0 pour `Range` et `NaiveIds` ;
  - **découpe** : trois PR vers `chaine/374` : renommage et format `06` (cette décision) ;
    `NaiveHeads` pour les `state` ; obsolescence des `obs`.
- **Alternatives écartées** : un échange en un seul tour où l'initiateur envoie ses têtes et le
  répondeur demande les parents (le répondeur n'a pas de message où les demander) ; ajouter une
  méthode d'énumération des entités à `Store` (gel de D-051) ; des noms d'entité dans chaque liste
  de têtes (octets de la ligne de base multipliés par le nombre d'`obs`).
- **Conséquences** : `docs/FORMAT.md` §11 décrit `NaiveIds`, `NaiveHeads`, les deux corps et le bit
  3 ; `GLOSSARY.md` nomme les deux lignes de base ; `docs/LIMITES.md` L-23 : le pilote n'a pas de
  plafond sur les identifiants qu'il demande, ce qui est acceptable pour une ligne de base de mesure
  non câblée dans `mx-engine`. Une opération `Flash` sous un descendant d'une autre priorité voyage
  dans la passe de ce descendant.

## D-189 : espacer les réconciliations vaines (#370)

- **Statut** : acceptée (2026-12-23, revue des décisions T6, choix de l'utilisateur) ; précise
  D-181 et D-183
- **Contexte** : mesuré sur `mx-sync` seul (5 000 opérations communes, trames de 200 o), un écart
  qui ne peut pas se résorber (opération révoquée, refusée ou trop grande pour le lien) coûte
  3 538 o par session pour 1 opération et 16 924 o pour 10, à chaque période de 30 s ; un lien à
  1 kbit/s ne passe que 3 750 o en 30 s.
- **Décision** :
  - une session est **vaine** quand elle est terminée (un message du pair n'appelle plus de
    réponse), que les ensembles ont différé (opérations à envoyer ou à demander) et que le lien n'a
    ni mis une opération en file d'envoi ni vu d'opération nouvelle s'insérer depuis son ouverture ;
  - à l'ouverture suivante, la période du lien double si la précédente était vaine, jusqu'à
    `EngineConfig::sync_period_max` (1 h par défaut) ; un plafond inférieur à `sync_period` la
    laisse inchangée ;
  - la période revient à `sync_period` sur `LinkUp` et dès qu'une opération nouvelle est insérée
    (écriture locale ou reçue), sur tous les liens ;
  - une session interrompue (message perdu) n'est jamais terminée : la période ne s'allonge pas ;
  - le moteur ne voit ni le rôle ni l'identifiant de session : une session ouverte par le pair sur
    le même lien est comptée avec la nôtre. Une fin de session du pair peut donc en masquer
    l'interruption de la nôtre ; l'effet est un doublement tardif, jamais un trafic plus dense.
  - toute opération mise en file d'envoi rend la session utile, même si le pair la refuse ensuite
    (signature, droits, horloge) : un écart « refusé » côté émetteur n'espace donc jamais ; seule
    la vue du côté qui ne reçoit rien (opération à demander, jamais insérée) double sa période.
    Limite assumée, comportement inchangé.
  - l'échéance est datée en temps Unix : une ouverture notée après l'instant courant (heure corrigée
    vers le passé, `confirm_wall_clock`) est traitée comme échue ; pas de bascule vers le temps
    monotone (hors périmètre).
- **Alternatives écartées** : jugement à la fin de la session (une demande d'opérations n'a de
  réponse qu'après elle) ; arrêt définitif des réconciliations d'un lien (une écriture ou une
  reconnexion doit les rouvrir) ; période fixe plus longue (pénalise les liens sains).
- **Conséquences** : un écart irrésoluble coûte une session de plus avant que la période double ;
  sur une heure, deux nœuds dont l'un détient une opération révoquée échangent 56 messages `06`
  au lieu de 968 (test `reconcile`).

## D-190 : file des messages au-delà du plafond, renvoi de la requête de session sans réponse (#400)

- **Statut** : acceptée (utilisateur, 2026-12-24, issue #400) ; précise D-189 et D-183 ; corrigée
  et complétée par D-192 et D-193 ; amendée par D-202 ;
  complétée par D-203 ; amendée par D-266
- **Contexte** : deux causes, prouvées sur S1 et S2 (12 graines, configuration par défaut). (A)
  `sync_messages_per_tick` (16) faisait ignorer l'excédent d'une fenêtre de `Tick` : la session
  s'arrêtait, S1 convergeait 0 fois sur 12 (12 sur 12 sans plafond). (B) une trame de session
  perdue tuait la session, que la période (30 s) rouvrait de zéro ; une session avec écarts demande
  une vingtaine de trames : S2 convergeait 3 fois sur 12 (7 sur 12 sans plafond, 12 sur 12 sans
  perte).
- **Décision** :
  - **file** : le message de réconciliation reçu au-delà du plafond attend dans une file par lien
    de `sync_messages_per_tick` messages au plus (mémoire et travail par `Tick` bornés par le même
    plafond) ; le `Tick` suivant la vide dans sa nouvelle fenêtre, et `Engine::next_deadline` donne
    l'instant courant tant qu'elle n'est pas vide. File pleine : le message est écarté, sans
    réponse ni compteur. Elle est vidée à `LinkDown` et à `LinkUp` ;
  - **renvoi** : le moteur retient, par lien, la dernière requête de session qu'il a émise (message
    dont l'émetteur attend une réponse : rôle initiateur de la trame `06`, lu par
    `mx_sync::is_request`, sans changement de format ni de `mx-ports`, donc valable pour `Range`,
    `NaiveIds` et `NaiveHeads`). Une réponse du pair la libère. Sans réponse après le délai, elle
    est renvoyée à l'identique, quatre fois au plus, le délai doublant à chaque renvoi (plafond
    120 s), puis abandonnée. `next_deadline` annonce l'échéance. Le renvoi est limité aux sessions
    dont le pair a déjà répondu : la première requête sans réponse reste rouverte par la période,
    comme avant, ce qui évite d'armer une échéance à chaque ouverture de lien ;
  - **délai** : 4 fois le temps d'aller-retour lissé (moyenne mobile `(3 x ancien + mesure) / 4`),
    entre 2 s et 120 s, mesuré sur les seuls échanges non renvoyés (règle de Karn) ; le délai doublé
    par un renvoi reste en vigueur jusqu'à la mesure suivante. La file du transport étant invisible
    du moteur, le délai suit la mesure plutôt qu'une constante : à 1 kbit/s, une trame de 200 o
    prend 1,6 s et une file de 2 048 o environ 16 s ;
  - **doublons** : une réponse identique à celle qui vient d'être traitée est ignorée, autant de
    fois que la requête a été renvoyée (au plus une réponse en double par renvoi) ; une autre
    réponse est traitée. Sans cela, un renvoi inutile (réponse lente) ferait mener la session en
    double, car `RangeReconciler::continue_session` ne contrôle que la passe et l'empreinte. Le
    répondeur, sans état, rejoue sa réponse sans danger : l'initiateur ignore la réponse d'une
    session remplacée (clé absente) ou d'une autre passe ; un double d'une étape déjà franchie,
    s'il différait de la première réponse, n'était pas reconnu : il menait la session en double,
    annulait le renvoi de la requête suivante ou faussait le délai mesuré (corrigé par D-192) ;
  - **session qui avance** : une session dont le pair a répondu et qui attend la suite n'est pas
    remplacée à l'échéance de la période, tant que ses renvois courent ;
  - **réponse d'une session remplacée** : une réponse n'est rapportée à la requête attendue que si
    elle porte le même numéro de session (`mx_sync::message_session`) ; sinon le réconciliateur la
    traite (il l'ignore) et l'attente de la session courante reste intacte ;
  - **échéances** : elles sont datées en temps Unix, décalées par `rebase` comme les autres. Un
    `Tick` daté avant l'envoi d'une requête la renvoie sans attendre le délai ; `next_deadline`
    annonce toujours l'envoi plus le délai, car il ne connaît pas l'heure du prochain `Tick`. Après
    une veille, un seul renvoi part par `Tick`.
- **Constantes** (mesurées, `mx-sim`, 12 graines, médiane de `t_converge` et octets émis, avant
  puis après) : S1 0/12 puis 12/12, 348 s, 193 ko ; S2 3/12 (médiane 4 986 s sur les trois) puis
  12/12, 410 s, 451 ko (les octets émis couvrent toute la durée du scénario, non le temps
  jusqu'à `t_converge`). Variantes essayées : délai constant de 5 s, S1 409 s et 233 ko, S2 925 s et
  598 ko ; constant de 20 s, S1 293 s et 190 ko, S2 2 804 s et 577 ko ; le délai mesuré est le seul
  bon sur les deux. Renvoi aussi de la première requête (prototype) : S1 308 s et 218 ko, S2
  972 s et 506 ko, sans gain. Quatre renvois : 3 ou 10 donnent 12/12 aussi (S2 761 s et 553 ko,
  1 048 s et 451 ko), le bruit des graines dépasse l'écart ; plancher de 0,5 s au lieu de 2 s :
  S2 1 435 s et 627 ko (renvois inutiles).
- **Validation** : sur les graines 13 à 60 (48 de plus, hors des 12 de la mesure), S1 et S2
  convergent 48 fois sur 48 : S1 médiane 308 s, maximum 431 s, 187 204 o ; S2 médiane 453 s,
  maximum 1 122 s, 511 686 o.
- **Alternatives écartées** : le minuteur armé quand la trame quitte l'ordonnanceur, comme LTP
  (RFC 5326, non vérifié) : le moteur ne voit pas la file du transport, la mesure du délai
  absorbe la file ; un délai fixe avec doublement, comme CoAP (RFC 7252, non vérifié), mesuré
  ci-dessus ; la variation du temps d'aller-retour de TCP (RFC 6298, non vérifié), un état de plus
  sans gain visible sur S1 et S2 ; une gigue aléatoire, inutile ici (une seule requête en vol par
  lien) ; un renvoi par session dans `RangeReconciler` (le port n'a pas d'horloge, D-051) ; un
  numéro d'étape dans la trame (changement de format).
- **Conséquences** : `docs/INTEGRATION.md` décrit la file et le renvoi ; L-24 : le renvoi ne couvre
  ni la première requête, ni la trame d'opérations qui suit la fin d'une session.
- **Précision (2026-12-25, L-27)** : ces plafonds bornent un `Tick`, pas un débit ; un `Tick`
  immédiat rouvre la fenêtre.

## D-191 : file d'envoi et demandes de parents de la réconciliation, bornées par lien (#387)

- **Statut** : acceptée (utilisateur, #387) pour le principe ; constantes mesurées ; précise D-181,
  D-189 et D-190 ; corrigée et complétée par D-192 ; amendée par D-202 ;
  amendée par D-241
- **Contexte** : le travail d'un lien était borné en messages reçus par fenêtre de `Tick`
  (`sync_messages_per_tick`), pas en ce que ces messages font émettre : un pair qui enchaîne des
  messages obtient, par message, autant d'opérations à envoyer et d'identifiants à demander que le
  réconciliateur en renvoie.
- **Décision** :
  - **où borner** : un compteur par lien dans la fenêtre de `Tick` de `sync_messages_per_tick`
    (remis à zéro au `Tick`, à `LinkDown` et à `LinkUp`), pas l'occupation de l'ordonnanceur. Le
    port `Scheduler` ne l'expose pas (gel de D-051) et le moteur vide l'ordonnanceur à chaque
    événement, sauf pendant l'amorçage `_mx` d'un lien, où il garde les éléments dans l'amorçage :
    ce qu'il y verrait est vide ou sans rapport avec le transport ; la file du transport lui est
    invisible (D-190). Le compteur borne ce que le moteur remet au transport ;
  - **opérations à envoyer** : octets de corps mis en file d'envoi, au plus `sync_frames_per_tick`
    fois le budget du lien, séparément pour `Flash` et `Immediate` d'une part,
    `Routine` de l'autre :
    `Routine` n'évince donc jamais une priorité haute. Une opération `Routine` qui est ancêtre
    d'une opération prioritaire du même message compte dans la classe prioritaire. Dans un message,
    les opérations sont prises parents avant enfants (tri de l'amendement #428 de D-192, l'HLC
    seul ne le garantit pas) ; une
    opération qui ne tient plus est écartée avec ses descendants, comme `parent_skipped` ; les
    opérations qui tiennent encore sont envoyées ;
  - **identifiants demandés** : au plus `sync_requests_per_tick` par lien et par fenêtre, dans
    l'ordre du réconciliateur ; les suivants ne sont pas demandés ;
  - **reprise** : ce qui est écarté n'est pas gardé, la réconciliation suivante le recalcule. Une
    opération ou un identifiant écarté rend la session utile (D-189) : la période ne double pas,
    sinon un écart qui se referme attendrait jusqu'à une heure entre deux sessions ;
  - **doublons** : non traités. Une opération déjà en file pour ce lien ne peut pas être détectée
    sans état par lien au-delà de la fenêtre (hors amorçage, le moteur vide l'ordonnanceur) ;
    dans la fenêtre,
    mesuré : 240 envois en double sur 4 462 (S1, 24 séries) et 144 sur 10 204 (S2), soit au plus
    0,6 % des octets émis ; non retenu.
- **Constantes** (mesurées, `mx-sim`, 12 graines, médiane de `t_converge` et octets émis ; référence
  S1 348 s et 193 387 o, S2 410 s et 451 388 o) : crête par fenêtre et par lien, sans plafond : S1
  10 opérations et 1 460 o (7 trames de 200 o), S2 51 opérations et 7 484 o (37 trames), deux nœuds
  à 2 000 opérations d'écart par côté 61 opérations, 7 198 o (36 trames) et 34 identifiants. Plafond
  d'envoi à 32 trames : S1 et S2 inchangés ; à 16 : S2 527 ko (+17 %) ; à 8 : S2 521 s (+27 %) et
  575 ko (+27 %). Plafond de demandes à 16 ou 32 : inchangés ; à 8 : S2 567 s (+38 %). Retenu : 64
  trames (1,7 fois la crête de 37) et 64 identifiants (1,9 fois la crête de 34) ; 16 et 16 en classe
  0 (non mesuré hors S1 et S2). Deux nœuds à 2 000 opérations d'écart par côté, lien à 9,6 kbit/s et
  file de 4 096 o (3 graines, hors dépôt) : sans plafond et à 64 trames, 633 s et 3 087 510 o ; à
  32, 633 s et 3 095 116 o ; à 16, 661 s (+4 %) et 3 196 351 o (+3,5 %) ; à 8, 768 s (+21 %) et
  3 553 235 o (+15 %) ; aucune trame refusée par la file du transport à aucune valeur :
  l'émission est déjà étalée par les sessions. Le plafond à 64 trames (12 800 o) dépasse la file de
  4 096 o sans en provoquer le refus dans cette mesure ; 32 est équivalent ici, 64 garde la marge
  de S2.
- **Attente du reste** : une opération ou un identifiant écarté n'est pas gardé ; il attend la
  prochaine session de réconciliation du lien, pas le prochain `Tick`. Cette attente est la période
  courante du lien, que des sessions vaines ont pu doubler jusqu'à `sync_period_max` ; D-192 la
  ramène à `sync_period` quand une opération est écartée.
- **Alternatives écartées** : lire l'occupation par un nouvel accesseur de `Scheduler` (changement
  de `mx-ports`, D-051) ; un compteur de messages seul (déjà là, il ne borne pas ce que chaque
  message fait émettre) ; garder les écartés dans une file de reprise (mémoire de plus, la
  réconciliation les recalcule) ; évincer des opérations déjà admises pour une plus prioritaire
  (inutile : deux classes indépendantes).
- **Conséquences** : `docs/INTEGRATION.md` décrit les deux plafonds ; une fenêtre pleine renvoie le
  reste à la période suivante (30 s), sans effet sur S1, S2 et le test à 2 000 opérations d'écart.
- **Précision (2026-12-25, L-27)** : ces plafonds bornent un `Tick`, pas un débit ; un `Tick`
  immédiat rouvre la fenêtre.

## D-192 : réconciliation menée à terme sur un gros écart d'un seul côté (#414)

- **Statut** : acceptée (utilisateur, 2026-12-25, issue #414) ; corrige D-190 et
  D-191, précise D-181, D-183 et D-189 ; complétée par D-203 ;
  **amendée le 2026-12-26 (#428)** (repli `answer` sur liste `Body::Ids` non vide et tri
  topologique DAG)
- **Contexte** : trois défauts de `chaine/360`, prouvés par des tests rouges. (1) Au-delà d'environ
  1 020 opérations contiguës absentes d'un pair, la session ne finissait pas : le pair vide répond
  des listes vides, que FORMAT §11 fusionne en une seule sur toute la plage ; l'autre pair, avec
  plus de clés que son plafond de travail, redécoupait et renvoyait le même message. À 9,6 kbit/s,
  `c7d5e73` n'a reçu aucune des 1 100 ou 2 000 opérations en 6 h (26 Mo émis). (2) `max_sessions`
  valait 4 pour tous les pairs : au-delà de 4 liens, la cinquième session évinçait la première. (3)
  Un double d'une réponse, recalculé après une insertion du pair, n'était pas reconnu comme double.
  Les correctifs de (1) laissent ensuite 1 000 opérations dans un seul `to_send` : sur un lien
  lent, la rafale dépasse la file du transport (4 096 o), les trames refusées créent des trous, et
  une chaîne d'une seule entité ne se rattrape plus que par les demandes de parents.
- **Décision** :
  - **liste vide sur une plage trop grande** : la fusion des listes vides (FORMAT §11) reste ; le
    répondeur lit les premières clés que le travail restant et la fenêtre d'envoi permettent, les
    rend à envoyer, déclare la plage égale jusqu'à la clé suivante, puis répond pour le reste.
    Chaque message avance ainsi la borne d'au moins une clé ; aucun octet du fil ne change ;
  - **fenêtre d'envoi** : pour une liste vide, un message rend à envoyer au plus deux listes
    pleines (`2 × (budget − 80) / 34` opérations, `mx_sync::send_window`) ; une liste non vide est
    comparée en entier, comme avant, car ses identifiants n'ont pas de position et la comparaison
    partielle perdrait des demandes ; `NaiveIds` n'est pas cadencé ;
  - **étapes** : `RangeReconciler` prend un numéro de session neuf à chaque message de
    l'initiateur et ne garde que le dernier ; le répondeur le recopie déjà. La réponse à une étape
    déjà franchie, renvoyée en double par le pair, ne correspond plus à aucune session : le
    réconciliateur l'ignore, le moteur ne libère pas l'attente de la requête suivante et ne mesure
    pas l'aller-retour (`mx_sync::message_session`, aucun changement de `mx-ports`). Le format ne
    change pas d'octet : le champ session existait, FORMAT §11 précise qu'il peut changer à chaque
    message ;
  - **sessions** : la borne `max_sessions` est par pair (4 par défaut), la plus ancienne d'un pair
    cède à sa plus récente, jamais à celle d'un autre ; la mémoire totale est bornée par le nombre
    de pairs, que `close_sessions` libère ;
  - **cadence** : quand un message rend à envoyer au moins une fenêtre d'opérations, le moteur met
    la requête qui suit derrière ces opérations, à la plus basse de leurs priorités ; la réponse
    du pair prouve alors qu'elles ont quitté la file, et la session ne dépasse plus le lien. Sous
    la fenêtre, la priorité propre du message reste (test existant) ;
  - **écartés** : le moteur retient, par lien et par fenêtre, les identifiants écartés (4 096 au
    plus) : le descendant d'une opération écartée par un message précédent de la fenêtre ne part
    plus seul (il occupait la salle d'attente du pair). Une opération écartée ramène la période du
    lien à `sync_period` : la reprise n'attend plus une période doublée par des sessions
    vaines.
- **Mesures** (`mx-sim`, deux nœuds, écritures toutes les 6 s pendant la coupure, file de 4 096 o,
  200 o de budget) : 2 000 opérations d'un seul côté, 9,6 kbit/s (transport 333 s) : `c7d5e73` 0
  reçue en 6 h ; ici `obs` 530 s, `state` de 10 entités 580 s, `state` d'une entité 3 640 s. À
  1 Mbit/s : `obs` 40 s, 10 entités 40 s, une entité 220 s ; 5 000 opérations : 100 s, 100 s et
  430 s. S1 (12 graines) 12/12, 253 s, 176 206 o (avant : 348 s, 193 387 o) ; S2 12/12, 519 s,
  494 549 o (avant : 410 s, 451 388 o), sur 60 graines 450 s et 506 302 o contre 423 s et
  504 733 o ; sur les graines 13 à 60, 443 s et 519 807 o. Avec les canaux de S2 (trois nœuds, 2 000
  opérations d'un seul côté, test
  `gros_ecart.rs`, graines 1 et 2) : `obs` 8 200 s et 10 000 s, `state` d'une entité 33 100 s et
  22 300 s ; le relecteur, sur 8 graines : `obs` 10 010 s, 10 entités 6 660 s, une entité
  22 120 s.
- **Limites** : un pair qui provoque toujours des écarts (opérations écartées ou identifiants non
  demandés à chaque session) garde la période de base : la période ne double plus pour lui, au
  prix d'une session par `sync_period` ; la cadence coûte à S2 (pertes en rafales) : sans elle,
  S2 revient à 418 s sur 60 graines, mais la chaîne d'une entité à 2 000 opérations ne converge plus
  en 6 h ; la fenêtre
  d'une liste vide est un choix par défaut, non adapté au débit. Une chaîne d'une seule entité à
  9,6 kbit/s reste à 11 fois le transport (trames encore refusées par la file de 4 096 o, un trou
  se rattrape par les demandes de parents) ; à 1 Mbit/s, la durée est celle des allers-retours
  (12 opérations par aller-retour), pas du débit.
- **Alternatives écartées** : retirer la fusion des listes vides (normative, FORMAT §11) ; une
  file de reprise des écartés dans le moteur (D-191, mémoire de plus) ; la fenêtre sur toute
  comparaison (S2 plus lent, deux pairs qui se renvoient leurs listes pleines) ; un numéro d'étape
  dans la trame (D-190, changement de format) ; ignorer les réponses de même octets seulement
  (D-190, ne reconnaît pas un double recalculé).
- **Conséquences** : FORMAT §11 et INTEGRATION décrivent la liste vide sur une plage trop grande et
  les sessions par pair ; L-24 est corrigée.
- **Amendement (2026-12-26, #428)** : l'exception accordée aux listes `Body::Ids` non vides
  (comparaison en entier sans fenêtre `send_window`) permettait à un message de quelques dizaines
  d'octets (1 à 3 `OpId`) de déverser jusqu'à ~1 022 opérations dans `to_send`, saturant la file
  FIFO (4 096 o) même entre pairs honnêtes et amplifiant jusqu'à 305–3 660× sur pair hostile.
  - Désormais, pour `Range` (`paced = true`), une liste vide reste bornée à une fenêtre
    (`send_window(budget)`) et une liste `Body::Ids` non vide est comparée entière si sa plage
    tient dans ce qui reste de deux fenêtres (utilisateur, 2026-12-26). Le total des opérations
    qu'un message rend à envoyer, toutes listes confondues, ne dépasse jamais deux fenêtres
    (`NaiveIds` reste non cadencé, `send_limit = usize::MAX`).
  - Sinon, pour une liste non vide : si la plage tient dans un message neuf (au plus deux
    fenêtres) et que le message rend déjà des opérations à envoyer, le répondeur le clôt
    (`close()`, `Flow::Closed`) ; sinon (plage de plus de deux fenêtres ou travail insuffisant),
    il se replie sur `answer` (découpage / liste bornée).
  - **Raison** : avec une tolérance d'une seule fenêtre, `answer` ne rend rien à envoyer même
    quand la plage dépasse la fenêtre de peu (8 à 10 opérations pour 6 au scénario
    `4-clock-jump-and-sleep`), et la convergence passait de 211 s à 272 s en médiane (3 graines,
    tête intermédiaire `d19fc03`).
  - **Coût** : par rapport à une tolérance d'une fenêtre, l'amplification maximale d'un message
    est doublée ; elle reste bornée par le budget de trame et non par le plafond de travail.
  - **Portée** : correction d'ordre et protection contre un pair hostile ; aucun gain de vitesse
    n'est mesuré (`docs/RESULTATS.md`, #428).
  - En complément dans `mx-engine` (`enqueue_sync_operations`), le tri par `(hlc, id)` est remplacé
    par un tri topologique du DAG `parents` (tie-break déterministe par `(hlc, id)`), car l'HLC
    n'est pas un ordre causal (D-137, L-29, FORMAT §2.4).
  - **Forme du tri** (utilisateur, 2026-12-26) : sur place, sur la liste des opérations (tri par
    `(hlc, id)`, dédoublonnage, puis rotation de la première opération dont aucun parent n'attend),
    pour le coût en Flash d'un tri sur arbres. Coût en `n log n` quand l'ordre `(hlc, id)` respecte
    déjà les parents, de l'ordre de `n²` quand il les inverse.
  - **Borne de `n` avec `Range`** : `min(2 fenêtres, travail restant)`, soit 12 à un budget de
    200 o, 128 à 1 200 o, et 1 024 au plus avec le plafond de travail par défaut. Pire coût mesuré
    sur hôte (`--release`, chaîne aux `HLC` inversés) : 0,4 ms à `n = 128`, 45 ms à `n = 1 024`.
  - `NaiveHeads` ne rend rien à envoyer. `NaiveIds` n'a aucune borne (`n` = tout le journal,
    5,5 s mesurées à `n = 10 000` dans le pire cas) : ligne de base de mesure, à ne pas exposer à
    un pair non fiable (utilisateur, 2026-12-26).

## D-193 — Sortie moteur sûre (`local_write`) et contre-pression minimale par crédit d'octets en vol (`Event::LinkReady`) (amende D-051, D-053, D-190)

- **Statut** : acceptée (utilisateur, 2026-12-26) ; complétée par D-196, D-202 et D-254
- **Contexte** : deux défauts de sortie moteur étaient masqués jusqu'ici :
  1. `Event::LocalWrite` mettait en file sans flusher ni armer `next_deadline` : sur un hôte réel
     réveillé par `next_deadline`, une écriture `Flash` attendait le prochain `Tick` (30 s par
     défaut). `Simulation::write` masquait le défaut en forçant un `Event::Tick` immédiat après
     chaque écriture, cassant en retour la coalescence `obs` et les trames composites ;
  2. `flush_link` / `flush_all` vidaient `LinkScheduler` jusqu'à épuisement dans la file FIFO du
     transport. Sur un lien saturé (`9,6 kbit/s`, file `4 096 o`, `Routine` + `obs` 10 Hz), la
     priorité `Flash` (D-013) et la coalescence `obs` cessaient d'agir dès la sortie du moteur
     (84/90 alertes `Flash` perdues par débordement, 2 640 drops, 16,6 % d'`obs` coalescées). En
     outre, `SyncSchedule::await_reply` armait son minuteur à la mise en file plutôt qu'à l'envoi
     effectif sur le fil, et sur un lien à `1 kbit/s` avec `sync_period = 1 s` (`break-5`),
     `start_sync` rouvrait sans cesse des sessions tant que la requête initiale attendait son
     émission ou un aller-retour plus long que `sync_period`.
- **Décision** :
  - **sortie `local_write`** : `Flash` et `Immediate` appellent `flush_all` dans la même sortie
    `Output` (dans la limite du crédit disponible, sans `Tick`) ; `Routine` ne flushe pas
    immédiatement mais arme une échéance courte `routine_flush_delay` (`Millis`, défaut `100 ms`,
    configurable dans `EngineConfig`), annoncée par `Engine::next_deadline` et recalée par
    `rebase()` après `confirm_wall_clock` ; `Simulation::write` dans `mx-sim` ne force plus de
    `Tick` ; dans `mx-sched`, la coalescence d'une `obs` remplace en place dans la même file de
    priorité pour éviter sa famine derrière les `state` `Routine` ;
  - **contre-pression minimale par crédit d'octets en vol** (avancée avant la supervision T11,
    amende D-053 et D-051) : ajout additif `Event::LinkReady { link: LinkId, bytes: ReleasedBytes,
    now: HostTime }`. Chaque lien dispose d'un crédit `link_credit_frames` (`Option<NonZeroUsize>`,
    défaut `Some(4)` soit `4 × budget` octets en vol, surchargeable par
    `Engine::set_link_credit_frames`, `None` pour un transport sans `LinkReady`). Chaque
    `Action::Send` (trames ordonnancées et empreintes de registre) débite le crédit de
    `frame.bytes.len()` ; `flush_link` / `flush_all` ne tirent de `LinkScheduler::next_frame` que
    tant que le crédit restant est au moins `budget`. `LinkReady` recharge le crédit (au plus le
    plafond) et rappelle `flush_link`. `LinkUp` initialise le crédit ; `LinkDown` le nettoie ;
  - **timer `await_reply` et garde-fou `break-5`** (amende D-190) : `await_reply` n'arme le
    minuteur de renvoi qu'à l'émission effective (`Action::Send`) de la trame `Sync` ; tant qu'une
    requête est en attente dans `LinkScheduler` (ou qu'un aller-retour mesuré `round_trip` n'a pas
    encore dépassé `delay`), `start_sync` ne rouvre pas de nouvelle session ; une baisse de budget
    qui rend la requête en file trop grande libère `awaiting` pour éviter un blocage ;
  - **simulateur** : `SimLink` (`mx-transport-sim`) expose la fin de sérialisation (`next_ready` /
    `drain_ready`), que `mx-sim` traduit en `Event::LinkReady`.
- **Mesures** (`cargo run --release -p mx-sim --example mesures_backpressure`, commit `2d12385`) :
  - `Flash` sous saturation `9,6 kbit/s` (file `4 096 o`, 400 `Routine` + `obs` 10 Hz, 15 `Flash`
    par graine) : sans crédit (`None`, 6 graines) 84/90 `Flash` manquées, 2 640 drops, 16,6 %
    d'`obs` coalescées ; avec crédit (`Some(4)`, 12 graines) 0/180 `Flash` manquée, p50 = 600 ms,
    p99 = 650 ms, max = 650 ms (< 2 s), 0 drop, 99,6 % d'`obs` coalescées (12/3 600 livrées,
    dernière valeur livrée sur chaque graine) ;
  - S1 (12 graines) : 12/12, p50 = 212 s (avant : 253 s), p99 = 222 s, 157 245 o, 0 drop ;
  - S2 (12 graines) : 12/12, p50 = 517 s (avant : 519 s), p99 = 879 s, 484 828 o, 0 drop ;
  - 5 scénarios `revue-externe` (3 graines chacun) : 15/15 convergés, 0 drop, dont
    `5-fast-tick-host` (`break-5`) 3/3 en 374 s médiane (avant : 0/3).
- **Limites** : la contre-pression par crédit borne les octets en vol dans le transport, pas le
  débit CPU/requêtes d'un pair hostile (L-27 reste ouverte pour T6b) ; un transport sans
  `LinkReady` (UDP brut) doit régler `link_credit_frames = None` (ou utiliser un seau à jetons en
  T8).
- **Alternatives écartées** : flusher immédiatement toutes les priorités (casse la coalescence
  `obs` et les trames composites) ; reporter toute contre-pression en T11 (laisse la priorité
  `Flash` inopérante sur lien saturé dès le MVP) ; changer le trait `Transport` dans `mx-ports`
  (l'événement `Event::LinkReady` sur le moteur suffit et reste purement additif).
- **Conséquences** : `Event::LinkReady`, `EngineConfig::routine_flush_delay` et
  `EngineConfig::link_credit_frames` entrent dans `mx-engine` ; `docs/INTEGRATION.md`,
  `docs/RESULTATS.md`, `docs/LIMITES.md`, `GLOSSARY.md` et `docs/PLAN.md` sont mis à jour.

## D-194 : contrat mémoire de la classe 0 : une copie en Flash interne, moteur ≤ 450 Ko, pic de pile ≤ 24 Ko

- **Statut** : acceptée (2026-12-26, choix de l'utilisateur) ; précise D-131 et D-158 ; précisée
  par D-207 ; amendée par D-208 et D-250
- **Contexte** : L-28 visait ≤ 350 Ko de Flash et < 16 Ko de pile avant `#283` et `#342`. Aucune
  variante mesurée sur émulateur ne passe sous 16 Ko de pile, et 350 Ko exige les tables plates et
  l'abandon de `ed25519/fast`. Avec un seul tri compact, `#446` mesure 407 228 o hors corpus sans
  signature, soit environ 443 Ko avec la vraie signature (calculé : +36 000 o, écart mesuré entre
  les deux firmwares ; les 30 720 o de `docs/RESULTATS.md` ne comptent que la table Ed25519). Les
  chiffres sans autre source viennent de l'étude `exp/flash-classe0` (base `db86322`, émulateur),
  branche locale non poussée.
- **Décision** :
  - **une seule copie** du firmware en Flash interne ; moteur **≤ 450 Ko** (450 000 o), hors corpus
    et avec la vraie signature Ed25519 ;
  - `ed25519/fast` est gardé jusqu'à la mesure sur carte (`#283`) : le retirer rend environ 38 Ko,
    mais signer coûte 2,6 fois plus et la pile monte ;
  - **32 Ko de pile réservés**, pic mesuré **≤ 24 Ko**, trame CBOR hostile comprise. La RAM de la
    pile BLE se chiffre à part sur `#283`.
- **Alternatives écartées** : tables plates hybrides, ≤ 360 Ko (environ 600 lignes, seconde passe
  de CI, blocs contigus ; deux copies et un journal `64×20` restent trop serrés), gardées en réserve
  si T8 consomme trop ; Flash QSPI externe (matériel imposé, pilote, énergie, usure), à rouvrir si
  la mise à jour à double copie ou un journal au-delà de `64×20` devient nécessaire.
- **Conséquences** : la cible de L-28 est remplacée. La marge est d'environ 7 Ko avant le code de
  T6b : un dépassement se compense ou rouvre cette décision. Pas de mise à jour à double copie en
  Flash interne ; le journal `64×20` (230 à 270 Ko, calculé) tient à côté du moteur (`#342`).

## D-195 : propagation de `_mx` sur liens stables (relais et empreinte `05` périodique), relais `Flash` réglable par lien

- **Statut** : acceptée (2026-12-26, choix de l'utilisateur) ; amende D-171 ; complète D-181 ;
  précise D-144 ; amendée par D-200, D-267, D-270, D-272 et D-278 ; complétée par D-277
- **Contexte** : le moteur ne relaie pas à la réception, `mx-sync` exclut `_mx` (D-181) et
  l'empreinte `05` ne part qu'à l'ouverture d'un lien. Deux tests rouges sur `3e15ee8` le
  confirment : sur `A–B–C` à liens stables, `C` ignore une révocation de `A` après 20
  `sync_period` ; sur `A–B` avec `k = 0`, une trame `_mx` perdue n'est pas rattrapée dans le même
  délai. Un `state` ordinaire passe dans les deux cas. Le scénario de gouvernance le masquait
  (topologie complète, anti-entropie injectée).
- **Décision** :
  - **relais de `_mx`** : une opération `_mx` nouvelle, admise et insérée est mise en file sur tous
    les autres liens ouverts ; jamais une opération déjà présente, jamais vers le lien d'origine ;
  - **réparation** : l'empreinte `05` est aussi émise périodiquement sur chaque lien ouvert, à la
    période de réconciliation ; un écart provoque l'envoi de tout `_mx` (D-171). La trame ne dit
    pas si son émetteur est en amorçage : un nœud répond donc à une empreinte égale, mais au plus
    une fois par lien et par période. L'échange s'éteint, et un voisin dont un `05` s'est perdu au
    `LinkUp` est libéré par cette réponse, par le `05` périodique ou, au pire, après ses relances ;
  - le plafond de réponses `05` par lien se renouvelle au lieu de durer jusqu'au prochain `LinkUp`.
    Un écart qui ne se résorbe pas espace les renvois jusqu'à `sync_period_max` ;
  - **relais `Flash`** : les opérations `Flash` ordinaires nouvelles suivent le même chemin sur les
    liens où l'intégrateur l'active ; **désactivé par défaut** ;
  - un nœud feuille ne relaie jamais (D-165) ; une écriture révoquée n'est jamais relayée (D-138).
- **Alternatives écartées** : empreinte `05` seule (jusqu'à une période d'attente par saut) ;
  relais seul (une perte reste sans réparation) ; `_mx` dans `mx-sync` (rouvre le périmètre de
  D-181) ; relais `Flash` actif par défaut (doublons sur un maillage cyclique ou un transport déjà
  routé).
- **Conséquences** : mx ne route toujours pas (D-053, D-144) : ni table, ni choix de chemin ;
  l'idempotence par `OpId` (D-005) absorbe les doublons. Coût au repos : 70 o au plus par sens et
  par période (un `05` périodique et une réponse). Le format sur le fil ne change pas.
  `docs/INTEGRATION.md` (réglage par lien) et `GLOSSARY.md` (« Empreinte du registre », « Filtre de
  relais ») suivront avec le code.

## D-196 : `mx-transport-udp` : une socket par lien, `LinkReady` au débit déclaré ; découpage de la tranche 8 et `turmoil` écarté

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 8, choix de
  l'utilisateur) ; complète D-133, D-153 et D-193 ; complétée par
  D-254
- **Contexte** : le port `Transport` rend un `NodeId` avec chaque trame, alors qu'UDP ne donne
  qu'une adresse. Le noyau accepte un datagramme aussitôt : UDP ne dit jamais quand une trame a
  fini de partir, donc `Event::LinkReady` n'a pas de source. La façade `matrix`, qui portera la
  boucle de pilotage, n'arrive qu'en tranche 9a.
- **Décision** :
  - **une instance et une socket par lien**, synchrone et non bloquante, sans `tokio` : adresse
    locale, adresse distante et `NodeId` du voisin sont fixés en configuration ; un datagramme
    d'une autre source est ignoré et compté. Pas de broadcast en tranche 8 ;
  - **`LinkReady` au débit déclaré** : si l'intégrateur déclare le débit du lien, un seau à jetons
    rend les octets à ce rythme ; sinon `link_credit_frames = None`. L'heure arrive par une méthode
    propre à l'adaptateur, hors du port. L'estimation du débit reste en tranche 11 ;
  - **premier ticket** : un exemple `deux_noeuds`, à lancer dans deux terminaux, et un test
    d'intégration sur boucle locale, avec `mx-engine` et `mx-store-mem` en `dev-dependencies` ;
  - **découpage** : UDP, puis deux chaînes indépendantes (`mx-crypto-link` ∥
    `mx-transport-zenoh`), puis un ticket d'empilement, de mesures et de documentation ;
  - **`turmoil` écarté de la tranche 8** : il ne simule que les sockets de `turmoil::net`. UDP et
    `mx-crypto-link` étant synchrones, la coupure de session et la rotation PSK se testent dans
    `mx-sim`. À rouvrir au cadrage T9a seulement si la boucle de `matrix` devient asynchrone.
- **Alternatives écartées** : une socket partagée par tous les liens (démultiplexage des crédits et
  des sessions) ; un débit obligatoire (contraignant sur un réseau local) ; le crédit désactivé
  partout (`Flash` retardé derrière `Routine` sur un lien lent) ; une boucle minimale dans `matrix`
  dès T8 (fige la façade avant son cadrage) ; tranche scindée en 8a et 8b.
- **Conséquences** : un port UDP local par voisin. Un débit déclaré trop haut rend la
  contre-pression inopérante ; trop bas, il bride le lien.

## D-197 : `mx-crypto-link` : sessions `Noise_XX`, nonces et rotation AEAD-PSK, coupure à la révocation

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 8, choix de
  l'utilisateur) ; complète D-134 et D-147 ; complétée par D-212, D-226 et D-247 ; amendée par D-227
  et D-268
- **Contexte** : D-134 fixe les trois modes sans changer le port `Transport`, qui ne donne pas
  l'heure ; or une poignée de main perdue sur UDP doit être renvoyée. D-147 demande de trancher la
  coupure à la révocation et la rotation PSK sous partition. De plus, les nœuds partagent la PSK et
  comptent chacun depuis zéro : sans séparation des émetteurs, deux nœuds produiraient le même
  nonce, ce qui casse AES-GCM.
- **Décision** :
  - **crates** : `snow` 0.10, `aes-gcm` 0.11 et `chacha20poly1305` 0.11, sans features par défaut ;
    `hkdf` 0.13 pour les sous-clés, `mx-crypto` pour vérifier l'attestation du voisin ;
    `snow` accepte les versions de `sha2` et `curve25519-dalek` du `Cargo.lock`. L'aléa est fourni
    par l'hôte (`getrandom` reste interdit) ;
  - **suite unique** `Noise_XX_25519_AESGCM_SHA256`, sans négociation (cohérente avec D-087) ;
  - **horloge** : une méthode `poll(now)` propre au décorateur, hors du port, renvoie les messages
    de poignée de main perdus et annonce l'ouverture et la chute de la session. Le moteur ne reçoit
    `LinkUp` qu'une fois la session établie ;
  - **identité** : la clé qui signe l'attestation X25519 (D-134) doit être celle du voisin
    configuré (D-196) ;
  - **trames Noise** : le compteur de 8 o, explicite, sert de nonce ; une fenêtre anti-rejeu de
    64 trames au moins admet les pertes et le désordre d'UDP ;
  - **révocation** : `mx-engine` expose une lecture « cette clé est-elle révoquée ? ». L'appelant
    la pose à la fin de la poignée de main et après chaque événement traité, puis ferme la session
    et émet `LinkDown`. Une clé encore inconnue du registre passe : un nœud neuf reçoit `_mx` par
    ce lien ;
  - **renouvellement** : nouvelle poignée de main quand un voisin a redémarré, et au plus tard
    toutes les 24 h (réglable). L'ancienne session sert jusqu'à ce que la nouvelle soit établie ;
  - **nonces PSK, AES-GCM** : chaque émetteur chiffre avec une sous-clé dérivée de la PSK et de son
    identité (HKDF-SHA-256). Le nonce réunit une époque et un compteur. L'époque est **unique pour
    tout le nœud** : l'hôte l'incrémente et l'écrit à chaque ouverture de lien, de façon atomique ;
    deux liens ouverts n'ont donc jamais la même. Si l'écriture échoue, AES-GCM est refusé ;
  - **nonces PSK, XChaCha20** : même sous-clé, sans époque. Le nonce de 24 o réunit 16 o tirés au
    hasard à chaque ouverture et un compteur de 8 o. Un préfixe nouveau ouvre une nouvelle fenêtre
    anti-rejeu : un voisin redémarré est accepté aussitôt ;
  - **rotation PSK** : 3 clés actives au plus, ajoutées et retirées par l'opérateur, sans
    expiration. L'octet d'identifiant de clé, authentifié, porte la clé utilisée et la plus récente
    que l'émetteur possède ; un nœud émet avec la plus récente commune aux deux. Cette annonce ne
    compte que dans une trame authentifiée et non rejouée, et ne redescend jamais au cours d'une
    ouverture. Tolérance : deux rotations manquées, quelle que soit leur durée ;
  - **`external`** : le crate expose la raison ; la trace `WARN`, les métriques et la console
    demandées par D-134 relèvent de la façade (T9a) ;
  - **niveau de contrôle du cœur** : compilation `no_std`, liste blanche de dépendances, mutation
    sur chaque PR, fuzzing du décodage des trames reçues, relecture en deux axes (chaîne sensible).
- **Alternatives écartées** : ajouter l'heure à `Transport` (figé) ; relancer la poignée de main à
  chaque envoi ; exiger une clé enrôlée (bloque le premier contact) ; une action du moteur à la
  révocation (second mécanisme requis pour la reconnexion) ; `clatter` (doublons `sha2` 0.10 et
  `x25519-dalek` 2) ; Noise écrit par nous ; ChaCha20-Poly1305 pour Noise ; expiration datée des PSK
  ; numéro d'émetteur dans le nonce ; identifiant de lien dans la sous-clé (une erreur de
  configuration recrée la faille) ; défi au voisin redémarré (perd le 0-RTT) ; renouvellement toutes
  les 2 min (environ 290 Ko par jour et par lien, calculé à 400 o par poignée de main).
- **Conséquences** : en AEAD-PSK, une révocation ferme le lien avec le nœud révoqué, mais seul le
  retrait de la PSK qu'il connaît l'empêche d'usurper un voisin ou de lire le trafic. Sur un lien à
  sens unique, l'émetteur n'apprend jamais les clés de son voisin : la tolérance de rotation ne s'y
  applique pas. Une trame PSK d'une ouverture oubliée (récepteur redémarré, ou ancien préfixe
  XChaCha20) peut être rejouée : opérations et accusés de garde restent signés, mais une trame de
  réconciliation rejouée peut provoquer des échanges inutiles. Un hôte qui restaure une ancienne
  sauvegarde fait reculer l'époque : il doit changer de PSK avant de rouvrir un lien AES-GCM. Le
  coût en Flash entame la marge d'environ 7 Ko de D-194 : il est mesuré en fin de tranche 8.

## D-198 : budget mx utile calculé à l'ouverture du lien, refus sous 200 o, 1 232 o par défaut sur IP

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 8, choix de
  l'utilisateur) ; complète D-046, D-134, D-147 et D-180 ; complétée par D-226 et D-254
- **Contexte** : un accusé de garde plein (168 o) ou une trame de réconciliation pleine (160 o) est
  écarté sans erreur dès que le budget passe sous sa taille ; 200 o est le minimum de D-046. Sur
  IPv6 (MTU de 1 280 o), une trame de 1 200 o fragmente dès que s'ajoutent le chiffrement et
  l'en-tête Zenoh.
- **Décision** :
  - budget mx utile = MTU du lien − en-têtes de transport − surcoût de chiffrement, calculé à
    l'ouverture du lien et transmis au moteur comme budget par lien (D-180, dont l'« en-tête radio »
    s'étend à tout en-tête de transport) ;
  - **refus d'ouvrir le lien sous 200 o**, quel que soit le mode : XChaCha20 n'est pas interdit au
    palier 1, il exige seulement la place ;
  - sur IP, la charge UDP est de **1 232 o** par défaut (1 280 − 48), sans fragmentation IPv6 ;
  - les octets rendus par `LinkReady` sont ceux des trames mx, surcoûts déduits : sinon le crédit
    du moteur (D-193) dérive.
- **Alternatives écartées** : interdire XChaCha20 au palier 1 (bloque des liens qui ont la place) ;
  avertir sans refuser (pertes silencieuses).
- **Conséquences** : MeshCore (184 o) reste hors périmètre v1 (D-180). Le palier de 1 200 o tient
  sur UDP avec Noise (1 207 o, calculé avec 25 o de surcoût), pas forcément sur Zenoh. Les surcoûts
  réels sont mesurés en fin de tranche 8.

## D-199 : Zenoh transporte des trames déjà chiffrées, à priorité unique, runtime interne et CI séparée

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 8, choix de
  l'utilisateur) ; amende D-058 ; complète D-106 ; complétée par D-232
- **Contexte** : D-058 donnait à une trame Zenoh la priorité la plus haute qu'elle contient. Or
  l'adaptateur reçoit des trames chiffrées et le port `Transport` ne transmet pas de priorité.
  Zenoh et `tokio` alourdiraient chaque build complet ; les jobs `mutants`, limités au cœur et à
  `mx-store-mem`, ne les compilent pas.
- **Décision** :
  - **empilement** : `mx-crypto-link` enveloppe l'adaptateur Zenoh comme il enveloppe UDP. Si Zenoh
    est en TLS ou QUIC, l'intégrateur peut choisir `external` avec sa raison ;
  - **une expression de clé exacte, courte et neutre par lien**, sans nom d'entité ;
  - **une seule priorité Zenoh** pour toutes les trames : `mx-sched` les a déjà ordonnées, et une
    priorité lisible signalerait chaque `Flash` à un observateur (M-1) ;
  - **multilink désactivé et non compilé**, sans évaluation : il retirerait à mx le choix du lien
    (D-053) ;
  - **runtime `tokio` interne à l'adaptateur**, sur ses propres threads, relié au moteur par deux
    files bornées ; file pleine = trame perdue et comptée. Le moteur ne tourne jamais sur un thread
    `tokio`, et `tokio` n'apparaît pas dans l'API publique ;
  - **CI** : `scripts/ci.sh` exclut `mx-transport-zenoh`, qui reste dans le workspace. Un job dédié
    le vérifie quand une PR touche ce crate, `mx-ports`, `mx-core` ou `Cargo.lock`, et toujours sur
    `main`.
- **Alternatives écartées** : s'en remettre au TLS/QUIC de Zenoh (ne couvre pas UDP, et un routeur
  lit les trames) ; les deux couches ensemble ; ajouter la priorité au port ; runtime fourni par
  l'hôte ; Zenoh hors du workspace (`matrix` ne pourrait plus l'activer par une feature).
- **Conséquences** : l'expression de clé et l'identifiant de session Zenoh restent visibles. En
  T9a, les features de `matrix` ne devront pas ramener Zenoh dans le build par défaut. Une PR qui
  ne touche que `mx-engine` ou `mx-crypto-link` ne lance pas le job Zenoh : une casse éventuelle
  n'apparaît que sur `main`.

## D-200 : une seule `05` par lien et par période, et trois envois de `_mx` avant d'espacer

- **Statut** : acceptée (2026-12-26, choix de l'utilisateur) ; amende D-195 ; amendée par D-267 ;
  amendée par D-278
- **Contexte** : la première version de D-195 (#453, `9a218ca`) doublait l'attente dès le premier
  envoi de `_mx` et laissait passer, par sens et par période, une annonce `05` et une réponse.
  Mesuré : p99 d'une révocation sur 3 sauts à 30 % de perte de 462,6 s ; 70 o au repos par sens et
  par période. La relecture a ensuite montré que des copies complètes de `_mx` s'empilaient dans la
  file d'un lien lent ou bloqué.
- **Décision** :
  - **espacement** : sur un écart qui dure, les trois premiers envois complets de `_mx` sont
    séparés d'une `sync_period` ; l'attente double ensuite, jusqu'à `sync_period_max`. Une
    empreinte égale ou une opération `_mx` nouvelle remet le compte à zéro. Au plus un envoi par
    lien et par période. L'envoi de sortie d'amorçage est hors compte ;
  - **un envoi en file à la fois** : aucun envoi complet ne part tant que le précédent, celui
    d'amorçage compris, n'a pas quitté la file du lien ; la période ou l'attente suivante se compte
    à partir de sa sortie. Sorti : remis au transport, écarté par un budget rétréci, ou file rendue
    vide par l'ordonnanceur. Un envoi d'amorçage remis au transport d'un seul vidage ne repousse
    rien : la relance d'un voisin qui l'a perdu l'obtient aussitôt ;
  - **une `05` par période** : hors amorçage, un nœud ne répond pas à une `05` s'il en a émis une
    sur ce lien dans la période, annonce ou réponse ; une réponse tient lieu d'annonce. La `05` du
    `LinkUp` et ses relances ne comptent pas, pour qu'un voisin encore en amorçage soit libéré par
    la réponse. Une `sync_period` nulle ne fait émettre aucune `05` périodique.
- **Mesures** (`cargo run --release -p mx-sim --example mesures_propagation_mx`) :

  | métrique | `9a218ca` (avant) | D-200 |
  |---|---:|---:|
  | repos (o par sens et par période) | 70 | 35 |
  | 3 sauts, 30 % de perte : p50 / p99 / max (s) | 20,7 / 462,6 / 660,6 | 19,4 / 223,3 / 333,3 |
  | S1 : `t_converge` p50 (s) ; octets émis p50 | 221 ; 188 954 | 214 ; 176 801 |
  | S2 : `t_converge` p50 (s) ; octets émis p50 | 407 ; 568 656 | 475 ; 544 262 |

- **Alternatives écartées** : espacer dès le premier envoi (la queue sous pertes double) ; un
  plafond d'attente propre à `_mx` (un réglage de plus) ; garder 70 o au repos (la réponse répète
  l'annonce) ; espacer la `05` au repos (retarde d'autant la détection d'un écart).
- **Conséquences** : chaque nœud émet toujours sa `05`, par réponse ou par annonce : les deux côtés
  d'un lien continuent de s'entendre. L'écart entre deux `05` d'un côté est d'au plus une période
  et un intervalle de `Tick`, soit deux périodes pour un hôte qui n'envoie qu'un `Tick` par période.
  Une `05` reçue un peu moins d'une période après le dernier envoi de `_mx` (gigue de latence,
  horloges qui dérivent) ne le relance pas : il attend la suivante (déduit du code, non mesuré).
  Un voisin qui rouvre le lien seul, sans que l'autre côté voie de `LinkUp`, peut rester sans
  réponse jusqu'à la fin de ses relances, puis envoie tout `_mx`. Format sur le fil inchangé.

## D-201 : tranche 6b resserrée ; grille de mesure à partir de 200 o

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 6b, choix de
  l'utilisateur) ; amende D-062, D-147, D-179 et D-180 ; complète D-067
- **Contexte** : la ligne 6b du plan cumule correctifs, campagnes, évaluations et console, au
  risque de retarder le palier 1 (`6b → 7a ∥ 8 → 9a`). D-198 refuse désormais d'ouvrir un lien
  sous 200 o : rendre `mx-sync` et les accusés de garde compatibles avec 128 et 160 o ne servirait
  qu'au banc.
- **Décision** :
  - **gardé** : correctifs (D-202 à D-204), `S3` et `S4`, perte définitive d'un nœud, canal radio
    à l'alternat, grille de pertes 5 à 50 % (verdict de D-067), garde `k = 1, 2, 3`, coût de
    révocation (D-151) et vague 1 du benchmark taille/cargaison, jusqu'aux paliers définitifs ;
  - **reporté hors du chemin critique** : lots forme `4`, Rateless IBLT, vague 2 du benchmark ;
    RLNC y reste (D-133) ;
  - **console** (`#144`) : sa chaîne se poursuit à part et ne bloque pas la tranche ;
  - **grille** : `200, 233, 300 o`, puis par pas de 100 o jusqu'à 1 500 o, avec les points
    externes de D-180 au-dessus de 200 o. Les points `128, 160` et `184 o` sont retirés ;
  - **ordre** : aucune campagne avant la livraison des correctifs, pour ne pas mesurer deux fois.
    Les mesures d'acceptation d'un ticket du simulateur ne sont pas des campagnes ;
  - **L-26** : une note chiffre le coût de l'attaque sur l'empreinte de plage. La décision est
    prise avant le gel `format-v1.0`, sans bloquer la tranche.
- **Alternatives écartées** : garder les lots forme `4` (code moteur en plus, marge Flash
  d'environ 7 Ko, D-194) ; retirer aussi `S3`, `S4` et l'alternat (verdict FEC sur des liens trop
  optimistes) ; garder 128 et 160 o (code moteur utile au seul banc) ; changer l'empreinte dès
  maintenant.
- **Conséquences** : rien ne mesurera l'intérêt de descendre sous 200 o. Si Rateless IBLT était
  retenu après le gel, il demanderait un ajout de format.

## D-202 : le travail du moteur est borné par unité de temps (L-27)

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 6b, choix de
  l'utilisateur) ; amende D-131, D-190 et D-191 ; complète D-193 ;
  amendée par D-241
- **Contexte** : les plafonds sont remis à zéro à chaque `Tick`, et un travail en attente demande
  un `Tick` immédiat : ils ne bornent aucun débit. Sur un lien sans crédit, une réponse en file
  fait tourner le moteur à vide. Hors classe 0, le nombre de vérifications n'a aucun plafond,
  malgré D-131. Les octets en vol sont déjà bornés par le crédit de D-193.
- **Décision** :
  - **seau de vérifications** Ed25519 pour le nœud, en temps monotone. Chaque lien actif garde une
    part égale. La rafale reprend la valeur de D-131 pour chaque classe ; le remplissage vise au
    plus la moitié du processeur, valeurs calibrées par mesure ;
  - **seau de travail de réconciliation** par lien ;
  - **seau vide** : l'élément attend dans une file bornée ; l'échéance annoncée est celle du
    prochain jeton, jamais l'instant courant ;
  - **pas de seau d'octets** : le crédit s'en charge, et un message ne fait envoyer que deux
    fenêtres au plus (D-192) ;
  - **réveils** : aucune échéance immédiate pour un travail que le crédit du lien empêche
    d'émettre.
- **Alternatives écartées** : seau d'octets en plus (double emploi, un débit de plus à régler) ;
  vérifications seules (la lecture du journal resterait ouverte) ; seau unique (un pair qui inonde
  son lien retarderait les `Flash` des autres) ; plafond en classe 0 seulement.
- **Conséquences** : un lien au crédit désactivé (UDP sans débit déclaré, D-196) n'a pas de borne
  directe en octets. L'état ajouté compte dans les 450 Ko de D-194.
- **Précision (2026-12-27, choix de l'utilisateur, #487)** : chaque part du seau de vérifications
  peut en contenir au moins une d'avance. La rafale totale du nœud peut donc dépasser celle de sa
  classe : environ 11 en classe 0 avec 10 voisins (10 liens et la part des liens non ouverts).

## D-203 : réglages de `mx-sync` livrés ensemble, puis comparaison d'un et de deux initiateurs

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 6b, choix de
  l'utilisateur) ; amende D-181 ; complète D-190 et D-192
- **Contexte** : à 200 o, une plage est coupée en 16 alors que 5 empreintes environ tiennent dans
  la trame. Sur les gros budgets, une plage part en liste dès qu'elle tient (`#404`). Chercher
  l'étendue d'une plage coûte 64 à 128 lectures d'empreinte. Enfin, les deux bouts d'un lien
  ouvrent chacun leur session : en retirer une réduit les octets, mais ralentit S2 sous perte
  (L-25).
- **Décision** :
  - **un seul lot, avant toute campagne** : découpage adapté au budget restant, liste
    d'identifiants plafonnée en nombre, recherche d'étendue bornée. Aucun octet du format ne
    change ;
  - le plafond de liste est choisi par mesure sur plusieurs graines et trois densités d'écart ;
  - **initiateurs** : après ce lot et D-202, comparer un et deux initiateurs sur 30 graines, avec
    et sans renvoi de la première requête. Un seul initiateur est retenu si les octets baissent
    d'au moins 20 % et si la convergence à 30 % de perte ne ralentit pas de plus de 10 % ; sinon
    rien ne change.
- **Alternatives écartées** : `#404` seul (le défaut de découpage resterait dans les mesures) ; y
  joindre les micro-coûts de décodage et d'allocation (relecture plus large, mêmes octets) ;
  session double réglable par lien.
- **Conséquences** : le plafond « en octets, pas en nombre fixe » de D-181 est abandonné. Le
  renvoi de la première requête n'est pas acquis : le prototype de D-190 n'y gagnait rien.

## D-204 : accusés de garde regroupés, attente et garde plus robustes, `mx-sched` sur preuve

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 6b, choix de
  l'utilisateur) ; amende D-123, D-164 et D-170 ; complète D-141 et D-180 ; amendée par D-223 et
  D-249 ; complétée par D-251
- **Contexte** : un accusé de garde part dès sa première opération, donc rarement groupé : 13,2 %
  des octets émis en médiane, 15,7 % au plus, sur S2 avec garde (`#429`). À 9,6 kbit/s, une trame
  de 200 o prend environ 167 ms : une fenêtre de 50 à 150 ms ne regrouperait presque rien.
  L'audit du 2026-12-26 relève aussi quatre défauts de robustesse, et des défauts de `mx-sched`
  lus dans le code, non mesurés.
- **Décision** :
  - **regroupement** : un accusé attend 1 s au plus, réglable ; un lot plein ou un accusé `Flash`
    part aussitôt. La valeur est confirmée par une mesure à 0, 100, 500 et 1 000 ms ;
  - **tampon des trames non vérifiées** (D-123) : plein, il évince l'entrée au HLC le plus élevé
    chez le pair qui occupe le plus de place, au lieu de la plus ancienne. Les autres tampons ne
    changent pas. Le HLC n'est qu'un indice, jamais une preuve de causalité (L-29) ;
  - **demandes de parents** : ne pas redemander un parent déjà demandé et encore attendu ;
  - **`NameHint`** : accepté seulement s'il répond à un identifiant court attendu ;
  - **échéances de garde** : un `LinkUp` ne repousse plus une échéance déjà fixée ; aucune
    réémission à vide quand `k` est inatteignable ;
  - **`mx-sched`** : les campagnes comptent doublons et place perdue. Un ticket n'est ouvert que
    si l'un dépasse 5 % des octets émis, ou si le p99 d'un `Flash` augmente de plus d'une trame.
- **Alternatives écartées** : fenêtre de 100 ms ; fenêtre calculée sur le débit (T11) ; aucun
  regroupement ; corriger `mx-sched` d'office (doublons mesurés à 0,6 % au plus, D-191).
- **Conséquences** : l'état « sécurisé » arrive jusqu'à 1 s plus tard. Un lot plein (168 o) tient
  dans tout lien admis par D-198 : sa taille n'a pas à suivre le budget. L-30 (`#437`) reste à
  traiter avant T7a.

## D-205 : Meshtastic, première cible radio : profils simulés, réglages conseillés et prototype USB

- **Statut** : acceptée (2026-12-26, cadrage `/grill-with-docs` de la tranche 6b, choix de
  l'utilisateur) ; amende D-148 ; complète D-144, D-152 et D-182 ; complétée par D-210
- **Contexte** : les premiers essais réels se feront sur des ESP32 LoRa, au-dessus de Meshtastic
  (233 o de charge utile). Documentation consultée le 2026-12-26 (`meshtastic.org/docs`, « Radio
  Settings », « LoRa », « Mesh Algorithm ») : en `EU_868`, 10 % d'émission par heure glissante,
  appliqués par le micrologiciel ; rediffusion par les voisins, 3 sauts par défaut. Un paquet LoRa
  de 255 o prend environ 0,2 s en ShortFast et 2,2 s en LongFast, le défaut (calculé, préambule de
  16 symboles), soit environ 1 760 et 167 paquets par heure avant toute rediffusion.
- **Décision** :
  - **`mx-sim`** : profils ShortFast et LongFast, avec temps d'antenne, canal partagé, rediffusion
    et quota de 10 % mesuré par nœud ;
  - **réglages conseillés par préréglage** (période de réconciliation, réémission de garde,
    regroupement des accusés), tirés de la campagne et publiés dans `docs/INTEGRATION.md`. Ils
    valent pour tout le nœud : un nœud mixte prend ceux de son lien le plus lent ;
  - **prototype jetable hors dépôt**, après T6b et en parallèle de T7a et T8 : mx sur PC ou
    Raspberry Pi, l'ESP32 servant de modem Meshtastic par USB. Il remplace le prototype MeshCore
    de D-148.
- **Alternatives écartées** : LoRa brute ; MeshCore (184 o, sous le minimum) ; LoRaWAN ; mx dans
  le micrologiciel (GPL-3.0, mémoire partagée) ; second microcontrôleur ; réglages par lien ou
  automatiques (T11) ; transport LoRa maintenu dès T8 ; essai après le gel du format.
- **Conséquences** : le prototype ne teste pas mx sur microcontrôleur (`#283` reste nécessaire).
  Le chiffrement mx laisse environ 204 o en Noise ou AES-GCM, mais 191 o en XChaCha20, que D-198
  refuse (calculé sur D-134). Le quota est appliqué par Meshtastic : pas de *duty-cycle* dans le
  cœur (D-163).

## D-206 : canal radio partagé simulé : tourniquet par nœud, sans diffusion

- **Statut** : acceptée (2026-12-26, question remontée par `#484`, choix de l'utilisateur) ; sur le
  canal de D-205 ; complétée par D-210
- **Contexte** : D-201 et D-205 demandent un canal à l'alternat sans dire qui émet quand il se
  libère. Une file unique dans l'ordre de soumission et une alternance par trame donnent des
  instants d'émission, donc des pertes en rafales et des mesures, différents.
- **Décision** :
  - **tourniquet par nœud**, une trame à la fois, arbitré à la libération du canal, sans aléa.
    Le suivant est le nœud d'indice le plus petit au-dessus du dernier à avoir émis, sinon le
    plus petit ; au départ, le plus petit. Un nœud à plusieurs liens a un seul tour et émet sa
    trame soumise en premier ;
  - **pas de diffusion** : une même information envoyée sur trois liens occupe trois fois le
    canal ;
  - file, pertes et fenêtres restent propres à chaque sens de lien, et la durée suit le débit du
    sens. Une trame perdue occupe le canal. Un sens sans débit est refusé sur un canal ;
  - un lien coupé abandonne ses trames en attente ; celle à l'antenne occupe le canal jusqu'à sa
    fin.
- **Alternatives écartées** : tirage à graine entre les nœuds en attente (résultats plus
  dispersés, un générateur de plus) ; file unique dans l'ordre de soumission (la rafale d'un nœud
  retarde le `Flash` d'un autre) ; collisions CSMA ; diffusion radio, à étudier avec les profils
  Meshtastic (`#485`).
- **Conséquences** : les mesures sur canal partagé sont pessimistes pour un nœud à plusieurs
  voisins. La charge concurrente (`cross_traffic`) n'est pas simulée sur un canal : elle y est
  refusée.

## D-207 : `rustc` fixé à 1.101.0 ; taille Flash de la classe 0 mesurée en CI, à titre informatif

- **Statut** : acceptée (2026-12-26, choix de l'utilisateur, `#502`) ; précise D-194 ; amende D-014
- **Contexte** : la taille du moteur dépend de la version de `rustc`. Sur `3a1b02b`, avec la vraie
  signature (Windows), elle est de 446 864 o en 1.101 et 451 832 o en 1.100.
- **Décision** :
  - **`rustc` 1.101.0**, pour le dépôt (`rust-toolchain.toml`) et la CI ;
  - **mode de mesure** : firmware de `tools/mesure-mcu` avec la vraie signature Ed25519, taille
    ELF, corpus `12x20` de graine 1, `MX_HEAP_BYTES=229376`, corpus retranché
    (`sh scripts/mesure-taille-classe0.sh`, sans Renode) ;
  - la taille est **informative** en CI : elle s'affiche avec le plafond, la marge et l'écart.
    Le plafond de D-194 ne change pas, et la CI ne le fait pas respecter.
- **Alternative écartée** : un job bloquant au plafond, avant le MVP.
- **Conséquences** : un dépassement se voit (avertissement et résumé du job) sans arrêter la CI.
  Changer de version de `rustc` suit `docs/agents/rust.md` §6.

## D-208 : données par lien du moteur en tables triées

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#503`) ; amende D-194
- **Contexte** : avec `#404` et `#455` réunies, la marge sous les 450 Ko de D-194 tombe à environ
  1,1 Ko (émulateur, signature calculée). Chaque `BTreeMap<LinkId, _>` de `mx-engine` instancie
  son propre code d'arbre. D-194 avait écarté les « tables plates hybrides », un lot plus large
  (environ 600 lignes), gardé en réserve.
- **Décision** : 16 tables indexées par lien de `mx-engine` sont des `LinkTable`, un tableau trié
  par `LinkId` interne au crate, parcouru dans le même ordre qu'une `BTreeMap`. `peers` reste une
  `BTreeMap` : non purgée à `LinkDown`, elle demanderait un bloc contigu qui grandit avec les
  `LinkId` vus. `Engine::dispatch` porte `#[inline(never)]` : sans lui, le pic de pile du prototype
  montait de 2 744 o. Les autres tables du moteur et des autres crates restent des arbres.
- **Mesures** (émulateur, `12×20`, `docs/RESULTATS.md`, `#503`, commit `5fc360b`) : Flash hors
  corpus avec signature calculée 446 280 → 407 944 o (−38 336) ; pic de pile 20 060 → 20 020 o ;
  pic de tas et plus grand bloc demandé (2 696 o) inchangés ; instructions d'admission et du pire
  `Tick` à moins de 0,1 %.
- **Alternatives écartées** : retirer `ed25519/fast` (signer coûte plus cher et la pile monte,
  D-194) ; convertir aussi les autres tables (certaines grandissent avec le journal, à décider table
  par table) ; une seule table `LinkId → état` (refonte plus large, gain non mesuré) ; convertir
  aussi `peers` (rend environ 1 Ko de plus, au prix du bloc contigu).
- **Conséquences** : chacune des 16 tables tient en un bloc contigu, qui grandit avec le nombre de
  liens et ne rétrécit pas ; sur PC, à 256 liens le plus grand bloc passe de 2 000 à 34 816 o.
  `peers` n'est toujours ni purgée ni bornée : elle grandit comme avant, sans grand bloc contigu.
  Un échec d'allocation arrête toujours le nœud, comme avant.

## D-209 : drones et passerelles sous Linux d'abord, microcontrôleurs ensuite

- **Statut** : acceptée pour l'ordre des cibles (2026-12-26 : proposition de la session de
  direction, acceptée par l'utilisateur) ; complète D-131 ; complétée par D-224
  et D-245.
  Les profils et le point d'entrée unique restent proposés.
- **Contexte** : D-131 définit les classes matérielles sans dire laquelle passe d'abord. Un petit
  microcontrôleur (nRF52840) garde environ 240 opérations en mémoire (émulateur, journal en RAM,
  `docs/RESULTATS.md`, « Tranche 6 : profil classe 0 ») : capteur ou balise, pas relais. Un drone
  avec un ordinateur Linux embarqué (Raspberry Pi, Jetson) peut être un nœud complet ; mx ne va pas
  sur l'autopilote. LoRa et les petits microcontrôleurs restent visés.
- **Décision** : drones et passerelles sous Linux d'abord, microcontrôleurs ensuite, avec le même
  format sur le fil.
- **Proposé, à valider par l'utilisateur** : deux profils nommés plus tard (complet, capteur), sans
  options libres ; d'ici là, un seul point d'entrée dans le moteur par module optionnel.
- **Alternative écartée** : les microcontrôleurs d'abord, non retenus par la question posée ;
  aucune autre alternative discutée.
- **Conséquences** : même format pour les deux ; l'ordre des tranches de `docs/PLAN.md` ne change
  pas ; le plafond de D-194 reste.

## D-210 : rediffusion radio simulée : une répétition par saut ; LongFast sur une charge allégée

- **Statut** : acceptée (2026-12-26 ; l'utilisateur a fusionné `#507` après avoir été prévenu que la
  fusion valait accord sur cette règle ; à corriger par lui si ce n'est pas le cas) ; complète D-205
  et D-206
- **Contexte** : D-205 demande la rediffusion sans dire qui répète ni qui entend. S2 tel quel sature
  LongFast.
- **Décision** : deux nœuds s'entendent s'ils ont un lien déclaré sur le canal. À chaque saut, parmi
  les voisins qui entendent la trame pour la première fois, hors destinataire, le premier à son tour
  au tourniquet la répète, les autres s'abstiennent ; 3 sauts par défaut. La répétition a lieu que
  le destinataire ait reçu la trame ou non, et compte au quota du répéteur. Pas de diffusion (D-206
  inchangée). Le scénario LongFast porte 10 écritures au lieu de 82.
- **Alternatives écartées** : facteur fixe d'occupation (ni seconde chance ni quota du voisin) ;
  tous les voisins répètent (plus pessimiste que Meshtastic) ; vraie diffusion (touche le moteur).
- **Conséquences** : plus proche de l'inondation que du routage par prochain saut des messages
  directs (Meshtastic 2.6) : l'occupation est sans doute surestimée. Rien ne dit que mx tient S2 en
  LongFast.

## D-211 : reprise de la dernière heure CoT après un redémarrage : relue dans l'observation mx

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#181`) ; complète D-125 ;
  complétée par D-213
- **Contexte** : D-125 refuse un événement CoT dont `time` est antérieur ou égal au dernier connu
  pour le même UID, mais seulement pendant la vie du processus. Il restait à choisir d'où vient
  cette référence après un redémarrage.
- **Décision** :
  - après un redémarrage, la référence d'un UID est le `time` CoT contenu dans l'observation mx de
    l'entité, y compris quand un voisin renvoie cette observation. Aucun fichier de plus ;
  - entité inconnue (aucune observation) : le premier événement non expiré est accepté et devient la
    référence ;
  - état perdu ou corrompu : même règle que l'entité inconnue.
- **Alternatives écartées** : un fichier dédié (une écriture à chaque mise à jour, une corruption de
  plus à gérer) ; la remise à zéro (un événement ancien non expiré peut remplacer une position plus
  récente).
- **Conséquences** :
  - si l'entité est inconnue ou l'état perdu, une position ancienne mais non expirée peut passer
    un court moment : jusqu'à un événement plus récent, au plus tard jusqu'à son expiration.
    Écrite avec un HLC plus récent (si l'horloge du nœud n'a pas reculé), elle l'emporte d'ici là
    aussi chez les voisins ;
  - après un redémarrage, le refus ne porte que sur le `time` de l'observation présente, qui peut
    être antérieur au dernier accepté avant l'arrêt ;
  - le contenu de l'observation garde le `time` CoT : le HLC de l'opération ne le remplace pas ;
  - test de redémarrage à porter par `#182`, avec un événement de `time` T accepté avant l'arrêt et
    des événements non expirés, sauf mention contraire :
    1. redémarrage avec l'état conservé : `time` antérieur ou égal à T refusé, postérieur accepté ;
    2. état perdu, puis observation renvoyée par un voisin avant tout événement CoT : même
       résultat ;
    3. état perdu, sans voisin : un événement expiré est refusé, le premier non expiré est accepté
       même s'il est antérieur à T, puis un événement antérieur ou égal à celui-ci est refusé ;
    4. contenu CoT de l'observation illisible : même résultat que le cas 3, sans panique. Un magasin
       illisible, une fois remplacé par un magasin vide, relève des cas 2 et 3.

## D-212 : trame, dérivation et anti-rejeu du mode AEAD-PSK AES-256-GCM

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#470`), sauf la section « Choix de
  conception », qui n'a pas fait l'objet de cette validation ; complète D-134 et D-197 ; complétée
  par D-227 et D-247
- **Contexte** : D-197 fixe les sous-clés par émetteur, l'époque de nœud et le compteur, mais ni
  le découpage de la trame, ni les largeurs, ni les entrées exactes de la dérivation. Deux nœuds
  ne se comprennent que s'ils les lisent de la même façon.

### Validé par l'utilisateur le 2026-12-27

- **Trame** : identifiant de clé (1 o), époque (4 o), compteur (4 o), texte chiffré, sceau (16 o),
  entiers en gros-boutiste ; surcoût de 25 o.
- **Nonce** de 12 o : 4 o à zéro, époque, compteur.
- **Identifiant de clé** : en poids fort, 4 bits pour la clé utilisée ; en poids faible, 4 bits
  pour la plus récente que l'émetteur possède. Avec une seule clé, les deux valeurs sont égales ;
  la rotation relève de `#471`.
- **Sous-clé** : HKDF-SHA-256 d'une PSK de 32 o exactement, sans sel, avec
  `info = "mx/v1/link-psk" | 1 o d'algorithme | NodeId de l'émetteur (32 o)` ; octet
  d'algorithme `0x01` pour AES-256-GCM, `0x02` pour XChaCha20-Poly1305 (à venir).
- **Données associées** : l'octet d'identifiant de clé puis le `NodeId` du destinataire (32 o).
  Une trame n'est acceptée que par le nœud auquel l'émetteur la destinait.
- **Fenêtre anti-rejeu** de 128 trames.
- **`zeroize`** en dépendance directe, sans features par défaut, et feature `zeroize`
  d'`aes-gcm`.
- **Compteur** : de 0 à 2^32 - 1 inclus, puis le lien se ferme durablement (`Closed`), sans
  reboucler ; l'hôte en rouvre un avec une nouvelle époque. La réception se ferme aussi, et ne
  rend plus rien.
- **Effacement** : feature `zeroize` de `sha2`, fixée pour `mx-crypto-link` seul. Sans elle, le
  tampon HMAC qui reçoit la PSK n'est pas effacé.
- **Époque** : l'hôte l'augmente puis l'écrit. Une fois la dernière atteinte, l'ouverture est
  refusée et la PSK doit changer.

### Choix de conception

- **Restes en mémoire** : la clé pseudo-aléatoire intermédiaire de HKDF et le bloc de clé HMAC
  qui en est tiré ; sur la pile, des copies de la sous-clé, de la PSK (laissées par ses
  déplacements) et des valeurs de calcul de SHA-256 ; les copies de la PSK que garde l'appelant.
  Le programme de clés AES et la clé GHASH sont effacés.
- **Numéro de clé** : de 0 à 15, donné par l'opérateur avec la PSK. L'octet d'algorithme `0x00`
  reste inutilisé, pour qu'un octet non renseigné ne désigne aucun algorithme.

### Alternatives écartées et conséquences

- **Alternatives écartées** : reboucler le compteur (réutiliserait un nonce) ; identifiant de
  lien dans la sous-clé (D-197) ; destinataire écrit dans la trame (32 o de plus sans protection
  supplémentaire).
- **Conséquences** : une sauvegarde restaurée fait reculer l'époque : l'hôte change de PSK avant
  de rouvrir. La diffusion n'a pas de destinataire à authentifier : ce mode la refuse.
  `external` et AEAD-PSK refusent tous deux un budget sous 200 o (D-198).

## D-213 : adaptateur CoT : encodage du contenu, dépendances et garde-fous de la réception

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#528`) ; complète D-063, D-125 et
  D-211 ; complétée par D-229 et D-231
- **Contexte** : D-063 et D-125 fixent les champs du contenu et le PRD `#179` sa borne de 196 o et
  le nom, sans le détail de l'encodage. Avant de recevoir des événements (`#182`), il restait à
  fixer les dépendances de l'adaptateur, le sort d'un `time` lointain, l'emploi de TLS et la
  lecture de la référence de D-211.
- **Décision** :
  - **contenu** : tableau CBOR canonique, sans flottant, dans l'ordre version (1), UID (1 à 64
    octets UTF-8), connexion (32 octets au plus), type (32 octets au plus), `time`, `stale`
    (millisecondes Unix), latitude, longitude (×10⁷), `hae`, `ce`, `le` (centimètres ; absent =
    `null` CBOR, choix de l'utilisateur du 2026-12-27, qui remplace la valeur 999999 fixée d'abord
    par le PRD `#179`). `start` n'est pas conservé. 196 o au plus ; un contenu trop gros est
    refusé, jamais coupé ;
  - **« inconnu » de CoT** : pour `hae`, `ce` et `le`, la valeur CoT `9999999.0` se lit comme
    absente, donc `null` (choix de l'utilisateur du 2026-12-27) ;
  - **dépendances autorisées de l'adaptateur** : `quick-xml` ; `rustls` avec `ring`, sans les
    options par défaut ; `rcgen` en test seulement ;
  - un événement dont `time` dépasse de plus de 10 minutes l'heure de l'adaptateur est refusé ;
  - TLS est obligatoire hors tests ;
  - le magasin est lu à la construction de l'adaptateur, avant de le confier au nœud ;
  - complément du 2026-12-27 (choix de l'utilisateur) : une observation renvoyée par un voisin
    avec un `time` à plus de 10 minutes dans le futur ne sert pas de référence ; l'UID est traité
    comme inconnu tant que c'est le cas, jugé à chaque événement, et l'événement normal suivant
    passe ;
  - complément du 2026-12-27 (choix de l'utilisateur) : à la borne d'UID suivis, une observation
    expirée (`stale` <= maintenant) n'occupe plus de place, à la relecture du magasin non plus.
    Contrepartie : un événement plus ancien mais non expiré du même objet peut alors passer.
- **Alternatives écartées** : accepter un `time` lointain (il bloquerait l'UID jusqu'à cette
  date) ; faire republier par le nœud ses observations au premier pas, pour tous les hôtes (la
  façade ne change pas) ; TCP sans TLS hors des tests ; 999999 pour dire « absent » (5 octets, et
  une vraie valeur de 9999,99 m impossible à porter).
- **Conséquences** :
  - l'encodage est décrit dans la documentation du crate `mx-adapter-cot`, pas dans
    `docs/FORMAT.md` : aucun octet du format mx ne change ;
  - le contenu le plus long fait 179 o. Avec un nom de 40 o, une trame de 200 o porte au plus 102 o
    de contenu, avec l'identifiant court du nom, et 69 o avec le nom complet (mesure :
    `crates/mx-adapter-cot/tests/frame.rs`).

## D-214 : journal persistant : index en mémoire, rechargé au démarrage

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; précise
  D-129 et D-181
- **Contexte** : D-181 prévoit que `mx-store-redb` fournisse lui-même les requêtes d'index. Des
  index sur disque multiplient les écritures. Mesuré sur PC : 100 000 opérations `state` occupent
  85 Mo de mémoire et se rechargent en 0,6 s sans revérifier les signatures
  (`docs/recherche/cadrage-t7a/README.md`).
- **Décision** : le journal est sur disque ; l'index reste en mémoire et se recharge au démarrage.
- **Alternative écartée** : un index sur disque (permet de dépasser la mémoire de la machine, mais
  plus long à écrire, avec plus d'écritures sur la carte SD).
- **Conséquences** : la mémoire et la durée du démarrage grandissent avec le journal ; durée non
  mesurée sur Raspberry Pi.

## D-215 : au redémarrage, le nœud réaffiche tout à l'hôte

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur)
- **Contexte** : après un redémarrage, le moteur ne rend rien à l'hôte avant une nouvelle écriture
  ou une trame reçue, même si le journal est conservé.
- **Décision** : au redémarrage, le moteur republie chaque valeur connue par `Action::Publish`,
  avec sa date d'origine.
- **Alternatives écartées** : attendre que l'hôte demande l'état (une fonction de plus, que chaque
  hôte devrait penser à appeler) ; ne montrer que les nouveautés (un nœud isolé resterait aveugle
  alors qu'il a l'information).
- **Conséquences** : une rafale de `Publish` au démarrage, proportionnelle au nombre d'entités ;
  l'hôte traite déjà `Publish` comme idempotente (`docs/INTEGRATION.md`).

## D-216 : journal abîmé : refus de démarrer, remise à zéro sur ordre explicite

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; complétée
  par D-222 et D-230
- **Contexte** : repartir d'un journal vide fait oublier les révocations reçues : un nœud révoqué
  pourrait être de nouveau accepté.
- **Décision** :
  - un nœud dont le journal est abîmé refuse de démarrer, avec un message clair, et garde le
    fichier ;
  - sur ordre explicite, il repart de zéro en récupérant les opérations `_mx` dont la signature se
    vérifie.
- **Alternatives écartées** : repartir de zéro automatiquement (révocations oubliées en silence) ;
  démarrer en écoute seule (un mode de plus à écrire et à tester).
- **Conséquences** : un nœud au journal abîmé reste hors service jusqu'à une intervention ; une
  opération `_mx` illisible n'est pas récupérée.

## D-217 : relecture du journal : signatures revérifiées pour les seules opérations `_mx`

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; précise
  D-179 ; complète D-025 et D-157
- **Contexte** : D-179 place le `Store` local dans la frontière de confiance, avec une somme de
  contrôle. Mais au démarrage le registre se rebâtit depuis le journal : qui peut écrire le fichier
  sans détenir de clé pourrait y inscrire un faux enrôlement.
- **Décision** : à la relecture, les signatures des seules opérations `_mx` (enrôlements,
  révocations, droits) sont revérifiées. Toutes les opérations ont une somme de contrôle.
- **Alternatives écartées** : ne rien revérifier (un faux enrôlement passerait) ; tout revérifier
  (environ 8 s pour 100 000 opérations sur PC, à chaque démarrage).
- **Conséquences** : `mx-store-redb` rejoint les appelants autorisés de
  `VerifiedOp::assume_verified` (D-025), pour les opérations hors `_mx`. Une fausse valeur écrite
  dans le fichier s'affiche sur ce nœud ; ses pairs la rejettent. Ni une opération supprimée ni un
  fichier remplacé par une ancienne copie ne sont détectés.

## D-218 : registre impossible à rebâtir : refus de démarrer, sauf promotion

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur)
- **Contexte** : la façade refuse déjà de démarrer si une opération `_mx` du journal est refusée,
  sans nommer l'opération. Un journal sain peut être refusé : ajouter à l'ancre une clé déjà enrôlée
  invalide son ancien enrôlement (lu dans le code, pas encore testé).
- **Décision** :
  - le nœud refuse de démarrer et nomme l'opération fautive ;
  - seule exception : l'ancien enrôlement et les anciens droits d'une clé devenue clé
    d'administration sont ignorés, avec un signalement.
- **Alternatives écartées** : refuser aussi après une promotion (nœud bloqué par un changement
  légitime) ; ignorer toute opération refusée (une révocation pourrait être perdue).
- **Conséquences** : hors promotion, le nœud reste arrêté jusqu'à une intervention.

## D-219 : clé retirée de l'ancre : démarrer et lister les révocations perdues

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur)
- **Contexte** : au redémarrage, les révocations signées par une clé retirée de l'ancre ne comptent
  plus, sans aucun signal. Ses enrôlements tombent aussi : le risque porte sur les clés qu'elle
  avait révoquées et qu'une autre clé d'administration avait enrôlées.
- **Décision** : le nœud démarre et liste les clés dont la révocation ne compte plus.
- **Alternatives écartées** : refuser de démarrer (chaque retrait peut arrêter les nœuds) ; garder
  ces révocations (une clé d'administration volée garderait son pouvoir de révoquer).
- **Conséquences** : une telle clé peut être acceptée jusqu'à ce qu'une clé d'administration
  restante la révoque de nouveau.

## D-220 : écriture impossible sur le disque : le nœud s'arrête

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ;
  précisée par D-262
- **Contexte** : disque plein ou carte SD morte. Quand l'écriture échoue, l'état en mémoire peut
  déjà être en avance sur le disque : cesser d'écrire ne suffit pas.
- **Décision** : rien de ce qui n'a pas pu être écrit n'est envoyé ni confirmé ; le nœud s'arrête
  avec un message clair.
- **Alternatives écartées** : continuer les seules `obs` (un mode de plus dans le moteur) ;
  continuer en mémoire avec une alerte (tout ce qui suit serait perdu à la coupure suivante, y
  compris une révocation).
- **Conséquences** : le nœud ne montre et ne relaie plus rien, `obs` comprises, tant que le support
  n'est pas réparé.

## D-221 : MVP livré sans purge, taille du journal visible

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; amende
  D-054, D-140 et D-153
- **Contexte** : D-054, D-140 et D-153 plaçaient la purge en tranche 7. Les `obs` ne s'accumulent
  pas (D-007) ; les `state`, si : 20 nœuds écrivant un `state` par minute demandent environ 25 Mo de
  mémoire par jour, 850 Mo après 35 jours (calculé). *Correction du 2026-12-30 (#546) : mesuré
  depuis (`docs/RESULTATS.md`), 867 o par opération pour le journal en mémoire et 1 000 à 1 280 o
  pour le journal `redb` rouvert (1 501 o au pic de l'ouverture), soit, à ce rythme, 25 à 37 Mo par
  jour et 0,87 à 1,29 Go après 35 jours (calculé) ; sur disque, 9 à 17 Mo de fichier par jour
  (calculé), le fichier d'un nœud en marche grandissant par paliers, de 297 à 594 o par opération.*
- **Décision** : la tranche 7a livre sans purge ; la taille du journal figure dans les métriques,
  sans nouveau blocage. La purge est notée pour après le MVP.
- **Alternative écartée** : la purge dans T7a (il faut d'abord décider qui déclare un nœud mort et
  que faire d'une opération tardive, L-5).
- **Conséquences** : un nœud bavard finit par manquer de mémoire après plusieurs semaines ; L-5
  reste ouverte. Les quotas de D-054, que la purge fait respecter, attendent avec elle.

## D-222 : après une remise à zéro : tout est permis, avec un avertissement

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; complète
  D-216 ; complétée par D-230 et D-239
- **Contexte** : après l'ordre explicite de D-216, certaines révocations peuvent être
  irrécupérables. Un nœud qui écrit un `state` avant d'avoir rattrapé un voisin peut aussi
  déclencher à tort `Action::Equivocation` chez ses pairs (déduit du code, pas encore testé) ;
  cette alerte ne bannit personne (D-177).
- **Décision** : le nœud repart aussitôt, sans restriction. Il avertit de joindre un voisin avant
  d'écrire et donne le nombre d'opérations `_mx` récupérées.
- **Alternatives écartées** : interdire les `state` avant un premier rattrapage (un nœud isolé ne
  pourrait plus écrire) ; changer de clé (il faudrait joindre un administrateur).
- **Conséquences** : une fausse alerte reste possible ; une clé dont la révocation est illisible
  peut être acceptée jusqu'au rattrapage.

## D-223 : persistance de la garde et `#437` reportées après le MVP

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; amende
  D-204
- **Contexte** : le nœud assemblé par la façade ne demande aucune garde (`k = 0`). D-204 plaçait
  `#437` (L-30) avant T7a ; sa mesure est faite (`docs/recherche/cadrage-t7a/README.md`).
- **Décision** :
  - la persistance de la garde est reportée après le MVP, et la documentation dit qu'un redémarrage
    l'oublie ;
  - `#437` se traite avant d'enregistrer la garde sur disque, et non plus avant T7a.
- **Alternatives écartées** : persister dès maintenant les accusés (un travail que le nœud livré
  n'utilise pas) ; persister une simple marque « sécurisée » (fausse si un gardien est révoqué
  ensuite) ; garder `#437` avant T7a.
- **Conséquences** : un hôte qui active la garde perd l'état « sécurisée » au redémarrage ; les
  opérations restent dans le journal et se propagent par la réconciliation. L-30 reste ouverte.

## D-224 : stockage Flash de la classe 0 (`#342`) hors de T7a

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; amende
  D-179 ; complète D-209
- **Contexte** : D-179 rattachait `#342` à T7a ; D-209 place Linux avant les microcontrôleurs.
- **Décision** : `#342` sort de T7a et se fait après le MVP, avant `#283`.
- **Alternative écartée** : garder `#342` dans T7a (deux stockages différents dans une même
  tranche).
- **Conséquences** : T7a est terminée quand un nœud Linux retrouve son état ; un nœud de classe 0
  perd encore son journal au redémarrage.

## D-225 : `state` et `_mx` durables avant tout envoi, `obs` validées au plus tard à 30 s

- **Statut** : acceptée (2026-12-27, cadrage de la tranche 7a, choix de l'utilisateur) ; complète
  D-051 ; amendée par D-259 ; précisée par D-262
- **Contexte** : une validation par opération écrit environ 33 Ko sur disque pour 214 o utiles et
  sature vers 330 op/s. Une étude jetable a comparé regroupement fixe, naturel et adaptatif avec
  `redb` 5.0.1. À l'usage plausible (2 `obs` et 0,33 `state` par seconde), la règle retenue écrit
  4,9 Ko par opération au lieu de 32,8, avec un délai p99 mesuré à 7,2 ms pour un `state` (horloge
  virtuelle ; jusqu'à 22 ms en temps réel).
- **Décision** :
  - une opération `state` ou `_mx` est durable avant tout envoi ou accusé ;
  - une validation au plus par tour de boucle, déclenchée par les seuls `state` et `_mx` ;
  - les `obs` partent avec la validation suivante, au plus tard à 30 s ;
  - ni curseur, ni délai adaptatif ;
  - le port `Store` gagne de quoi demander cette validation (D-051), sans effet pour le journal en
    mémoire ; la signature se fixe à l'implémentation.
- **Alternatives écartées** : une validation par opération (usure et débit) ; des lots à délai fixe
  de 50 ms ou 1 s (plus de délai pour un `state`, et plus d'écriture à l'usage plausible) ; un délai
  adaptatif (aucun gain à l'usage plausible) ; `obs` au plus tard à 5 s (18 % d'écriture en plus).
- **Conséquences** :
  - une coupure perd au plus 30 s d'`obs` du journal local, dont certaines déjà envoyées, et les
    opérations reçues mais pas encore validées, jamais accusées ;
  - sans aucun `state`, les `obs` s'accumulent : 12 000 en une validation à 1 000 op/s dans l'étude.
    L'étude n'a pas modélisé l'écrasement des `obs` par entité (D-007), qui doit réduire ces lots :
    à vérifier par un test dans le ticket de la validation groupée ;
  - à débit soutenu de `state`, le regroupement naturel ménage peu le disque (31 Ko par opération à
    100 op/s). Piste notée pour après le MVP : une attente constante de 10 ms, non mesurée avec
    cette règle.
- **Limites de l'étude** : un seul SSD, ni carte SD ni Raspberry Pi ; aucune coupure de courant
  testée, la garantie vient du contrat de `redb` ; `obs` gardées en mémoire, et non écrites en
  `Durability::None` ; horloge virtuelle, donc des p99 optimistes de 5 à 15 ms à faible débit ; ni
  moteur, ni signature, ni réseau ; `_mx` supposé traité comme `state`.

## D-226 : poignée de main et trame du mode `noise`

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#472`) ; complète D-134, D-197 et
  D-198 ; modifiée le 2026-12-27, choix de l'utilisateur, `#472` ; amendée par D-228 (réponse
  sans état, message 3, départ simultané, réglages, règle du doute, ancienne session)
- **Contexte** : D-134 et D-197 fixent `Noise_XX_25519_AESGCM_SHA256`, l'attestation de 96 o et le
  compteur explicite, mais ni l'en-tête des trames, ni le contenu exact de l'attestation, ni ce qui
  se passe quand les deux nœuds commencent ensemble ou qu'un message se perd.
- **Décision** :
  - **trame** : type (1 o ; 1 à 3 poignée de main, 4 données). Données : type, compteur (8 o,
    gros-boutiste), texte chiffré, sceau (16 o), soit 25 o de surcoût. Le type est authentifié en
    données associées, alors que le transport Noise standard les laisse vides ;
  - **attestation** : clé Ed25519 (32 o) puis signature (64 o) de `"mx/v1/link-x25519" ‖ clé X25519
    (32 o)`. La clé doit être celle du voisin configuré ;
  - **prologue** : `"mx/v1/link-noise" ‖ NodeId de l'initiateur ‖ NodeId du répondeur` : une
    session de lien ne vaut que pour ces deux nœuds, sans octet de plus sur le lien ;
  - **tailles** : 33, 193 et 193 o, octet de type compris (D-228) ;
  - **départ simultané** : si notre premier message attend sa réponse, la demande du plus petit
    `NodeId` l'emporte. Une demande identique reçoit la même réponse. Toute demande à nous restée
    sans suite expire. Le reste est fixé par D-228 ;
  - **réponse refusée** : un message 2 à l'attestation refusée est ignoré, et la demande et ses
    renvois attendent toujours la vraie réponse : une pause après ce refus laissait un tiers
    empêcher l'ouverture du lien. L'aléa de la demande est gardé jusqu'à la réponse valide ou
    l'abandon ;
  - **ouverture** : `LinkUp` seulement quand le voisin a prouvé qu'il a les clés. Le répondeur ouvre
    au troisième message valide et répond par une trame de données vide ; l'initiateur ouvre à la
    première trame authentifiée. Une trame vide n'est jamais remise au moteur.
- **Réglages** : hors format, propres à chaque nœud, modifiables après des essais radio. Renvoi
  après 500 ms, doublé jusqu'à 30 s ; abandon après 8 envois ; après un abandon et jusqu'à la
  session suivante, 30 s dès le premier renvoi ; une confirmation répétée au plus toutes les
  500 ms. Les délais de la règle du doute et de l'ancienne session sont fixés par D-228.
- **Alternatives écartées** : type non authentifié (un futur type sous les mêmes clés pourrait être
  confondu) ; signature seule, 64 o (amende D-134, diagnostic moins clair) ; identités hors de la
  poignée de main ; rôles fixes (un nœud redémarré attendrait l'autre) ; `LinkUp` dès le dernier
  message envoyé (premières trames perdues s'il se perd).
- **Conséquences** : l'attestation n'expire pas : une clé X25519 volée impose de révoquer
  l'identité. En `Noise_XX`, le répondeur envoie sa clé et son attestation avant d'avoir authentifié
  l'initiateur. L'hôte fournit un aléa qui ne se répète jamais, redémarrage compris. `snow` 0.10.3
  n'efface aucune des clés qu'il garde (clé X25519 de longue durée, clé éphémère, clé de chaînage,
  clés de transport) : `NoiseIdentity::new` et chaque état de poignée de main construit (demande,
  réponse, message 3 essayé) laissent en mémoire une copie de la clé X25519 de longue durée. La
  feature `zeroize` d'`aes-gcm` efface le programme de clés AES et la clé GHASH reconstruits à
  chaque chiffrement ou déchiffrement, pas la clé de 32 o que `snow` conserve.

## D-227 : rotation des clés AEAD-PSK et trame XChaCha20-Poly1305

- **Statut** : acceptée (2026-12-28, `#471`, choix de l'utilisateur) ; amende D-197, complète D-134
  et D-212
- **Contexte** : D-197 demande d'émettre avec la plus récente clé commune et interdit à l'annonce de
  redescendre. Deux blocages en découlent. Un nœud qui retire sa clé la plus récente laisse son
  voisin sur une clé disparue. Et si A possède les clés 1 et 2, B les clés 2 et 3, après un accord
  sur la clé 1 que B a retirée, A émet avec la 1 et B avec la 3 : aucun ne lit l'autre, alors que
  la 2 est commune.
- **Décision, AES-256-GCM** :
  - **clés actives** : de une à trois. Une quatrième est refusée, comme le retrait de la dernière.
    « La plus récente » est la dernière ajoutée par l'opérateur, pas le plus grand numéro ;
  - **annonce** : chaque trame annonce la clé la plus récente de son émetteur. Le nœud suit
    l'annonce d'une trame authentifiée et non rejouée, qui avance la plus haute position (époque,
    compteur) vue sous sa clé et n'est pas en retard, dans la même époque, sur la dernière annonce
    suivie. L'annonce peut redescendre ;
  - **anti-rejeu** : une fenêtre par clé. Une clé neuve est donc acceptée même si l'époque du voisin
    repart plus bas ;
  - **clé d'émission** : la clé annoncée par le voisin si elle est active ici ; sinon la dernière
    clé sous laquelle une trame du voisin a avancé la position, si elle est encore active ; sinon la
    plus récente d'ici ;
  - **essai des autres clés** : après 16 trames émises sans en lire une du voisin, une trame sur 4
    part avec une autre clé active, à tour de rôle. La première trame lue arrête les essais. Le
    format, l'époque et le compteur ne changent pas.
- **Décision, XChaCha20-Poly1305, à livrer** :
  - **trame** : identifiant de clé (1 o), préfixe (16 o), compteur (8 o), texte chiffré, sceau
    (16 o), soit 41 o de surcoût et non 42 (D-134). Données associées : celles de D-212 ;
  - **anti-rejeu** : par clé, 4 fenêtres complètes et le plus haut compteur de 64 ouvertures
    sorties. L'hôte fournit un préfixe qui ne se répète jamais, redémarrage compris.
- **Réglages** : 16 trames et une sur 4 sont propres à chaque nœud, hors format. Ils viennent d'un
  modèle, pas d'une radio : environ 3 500 états par cas, avec une clé commune, où seule la clé la
  plus ancienne se retire. Tous se rétablissent. Trames émises par A avant lecture dans les deux
  sens, 99ᵉ centile et maximum observé :

  | B émet | Pertes | Retour | Trames arrivées puis refusées après le retour |
  |---|---|---|---|
  | autant que A | 0 % | 17 / 21 | 0 % |
  | autant que A | 30 % | 20 / 31 | 0 % |
  | 10 fois moins | 0 % | 20 / 30 | 0 % |
  | 10 fois moins | 30 % | 50 / 100 | 1,91 % |

- **Alternatives écartées** : garder la règle de D-197 et documenter le blocage ; essayer les autres
  clés dès que le voisin n'annonce pas la nôtre (environ 13,6 % de trames refusées dans le même
  modèle, tant que plusieurs clés sont actives) ; suivre la plus haute position toutes clés
  confondues (l'annonce resterait figée après une époque repartie plus bas).
- **Conséquences et limites** :
  - **ancienne trame** : une trame d'une ouverture antérieure du voisin, jamais reçue, peut être
    acceptée une fois, sous une clé qui n'a rien reçu depuis cette ouverture. Elle peut faire
    redescendre l'annonce jusqu'à une prochaine trame du voisin. Retirer l'ancienne clé y met fin ;
  - **sauvegarde restaurée** : si le voisin change de PSK mais reprend l'époque de la dernière
    annonce suivie, ses annonces sont ignorées tant que son compteur n'a pas rejoint l'ancien. Il
    peut alors refuser nos trames alors que nous lisons les siennes, donc sans essai d'une autre
    clé. Retirer l'ancienne clé y met fin ;
  - **sens unique** : un émetteur qui ne reçoit rien et possède plusieurs clés continue les essais.
    Une trame sur 4 est refusée si le voisin n'a que la plus récente ;
  - **clé commune** : si chacun possède une clé neuve que l'autre n'a pas, le lien peut rester sur
    une clé commune plus ancienne que la plus récente commune, jusqu'à la rotation suivante ;
  - **clé compromise** : toute clé active peut servir, et un tiers qui coupe la réception provoque
    des essais. Seul le retrait d'une clé garantit qu'elle ne sert plus ;
  - **interdit d'usage** : une PSK retirée ne se remet jamais, sous aucun numéro. Sa fenêtre serait
    neuve et d'anciennes trames seraient acceptées une seconde fois.

## D-228 : le répondeur de la poignée de main ne garde plus d'état

- **Statut** : acceptée (2026-12-28, `#472`, choix de l'utilisateur) ; amende D-226 ; complétée
  par D-255 ; amendée par D-268
- **Contexte** : le répondeur gardait une seule poignée en attente, et le message 1 de `Noise_XX`
  ne prouve rien. Des demandes que le voisin n'avait pas émises, ou qu'il avait abandonnées,
  prenaient la place de la vraie et pouvaient empêcher l'ouverture du lien.
- **Décision** :
  - **réponse sans état** : la clé éphémère du répondeur est dérivée d'un secret local de 32 o et
    de la demande reçue (HKDF-SHA-256, secret en clé d'entrée, `info` =
    `"mx/v1/link-reply" ‖ demande de 33 o`). Même demande, même message 2, octet pour octet. Le
    répondeur ne renvoie rien de lui-même : une demande, une réponse ;
  - **message 3** : type (1 o) ‖ clé éphémère de l'initiateur recopiée (32 o) ‖ partie Noise
    (160 o), soit 193 o. Le répondeur refait l'état puis vérifie. Un message 3 refusé,
    attestation comprise, ne change rien ;
  - **un secret, une session** : le secret ouvre au plus une session de lien. Il est tiré au plus
    tard à la première réponse, et remplacé dans la même étape que toute session établie, dans les
    deux rôles. Le nouveau secret est tiré avant d'établir : sans aléa, la session est refusée et
    rien ne change, et un message ou une trame suivante permet de réessayer ;
  - **les deux sens** : chaque nœud garde sa demande pendant qu'il répond. Tant qu'elle attend
    une réponse, le plus petit `NodeId` écarte celle du voisin ; pendant qu'elle attend une
    confirmation, il répond et accepte aussi l'autre sens, et revient à sa propre session si une
    trame arrive sous ses clés. Le plus grand répond toujours, et abandonne sa demande quand il
    accepte un message 3 ;
  - **session douteuse** : le plus petit qui abandonne sa demande sans avoir reçu aucune trame de
    la session acceptée entre-temps la ferme, le dit à l'appelant et recommence. Sans cette règle,
    les deux nœuds pouvaient rester chacun sur sa session, sans rien émettre. Elle ne règle pas
    tout : après un message très retardé ou un redémarrage, les deux nœuds peuvent encore se
    séparer sans que rien n'attende, d'où la règle du doute ;
  - **voisin absent** : après 8 envois sans réponse, une demande toutes les 30 s, jusqu'à la
    session suivante ;
  - **doute** : un nœud qui a une session de lien et aucune poignée de main en attente, qui reçoit
    une trame de données qu'aucune de ses sessions n'authentifie et n'a reçu aucune trame valable
    depuis 30 s, émet une nouvelle demande et garde sa session. Sans aléa : une erreur, et rien ne
    change, l'écart non plus. Une trame tronquée ou de type inconnu ne compte pas comme illisible :
    seule compte une trame de données bien formée qu'aucune clé n'authentifie. Aucun octet du
    format ne change ;
  - **écart entre deux doutes** : un doute exige 30 s de silence ; l'écart jusqu'au suivant est de
    60 s au moins, puis double après chaque réouverture due au doute, jusqu'à 1 h. Après 2 h sans
    réouverture de ce genre, un doute ne redemande que les 30 s de silence, et le suivant attend de
    nouveau 60 s ;
  - **ancienne session** : au remplacement, dans les deux rôles, la session remplacée reste
    lisible jusqu'à la première trame de données reçue sous la nouvelle (une confirmation vide ne
    compte pas), 5 min au plus, une seule à la fois. Rien n'est émis sous elle ; une trame lue
    sous elle ne prouve pas la nouvelle et ne compte pas comme trame valable. Une session fermée
    (`Action::Closed`) ne devient pas une ancienne session, et celle qu'elle avait remplacée
    n'est plus lue non plus. Les 5 min dépassent la durée d'une demande faite après un abandon,
    240 s (8 envois à 30 s d'intervalle), contre 91,5 s pour une poignée de main ordinaire.
- **Écart à la règle de Noise** : Noise demande une clé éphémère neuve à chaque poignée de main.
  Ici la même clé est resservie, seulement pour la même demande et avec un message 2 identique.
  Plusieurs messages 3 peuvent être essayés contre elle, comme contre une clé X25519 fixe.
- **Réglages** : les quatre délais ci-dessus sont dans `HandshakeTiming`, hors format. La règle
  du doute et la lecture de l'ancienne session sont des entrées internes, que les trames de
  données appelleront. La partie de `#474` sur la lecture de l'ancienne session est ainsi avancée.
- **Effet d'une fuite** : le secret ne livre pas les sessions déjà établies (leur secret a été
  remplacé). Il permet en revanche, sans la clé X25519 du voisin, de se faire passer pour lui
  auprès de ce nœud, jusqu'au remplacement du secret. Un message 3 capturé et jamais reçu par le
  répondeur reste utilisable jusqu'à sa prochaine session ou son redémarrage. `snow` n'efface pas
  ses copies de la clé dérivée, et des copies peuvent rester sur la pile.
- **Prix** :
  - si aucune trame de la session acceptée n'arrive avant l'abandon, parce que le voisin est muet
    ou que ses trames se perdent, une session bonne est fermée puis rouverte. Des réouvertures
    provoquées par un tiers sans clé peuvent y mener. Il y faut en général des pertes, pas
    toujours : sur le lien lent, deux nœuds muets et sans aucune perte, un tiers signalant à des
    instants au hasard ferme une session bonne sur 6 graines sur 600 d'1 h (0 sur 600 en rapide et
    LoRa). Coupure maximum observée sans perte : 21,1 s (second essai, 300 cas sur le lien lent).
    Les séries du dépôt signalent aux deux nœuds au même instant et ne voient pas ce cas ;
  - le répondeur ne renvoyant plus sa réponse, l'ouverture peut être plus lente sous forte perte ;
  - le nœud qui n'a fait que répondre émet aussi sa propre demande ; une seconde session peut
    s'ouvrir avant que les deux nœuds reviennent à une seule, et une trame émise entre-temps
    peut être illisible ;
  - chaque demande et chaque message 3 reçus coûtent un calcul ;
  - un tiers sans clé peut faire émettre des demandes, au rythme de l'écart entre deux doutes ;
  - les clés de l'ancienne session restent en mémoire jusqu'à 5 min de plus.
- **Limites** : la règle du doute ne corrige rien sans trame reçue. 1 h est l'écart maximal entre
  deux tentatives de réouverture, pas la durée maximale d'une séparation : des pertes ou un
  brouillage pendant les tentatives la prolongent. La garde ne règle pas une vraie séparation.
- **Mesures** (SIMULÉ : simulateur du crate, pertes et retards tirés au sort, fenêtre anti-rejeu
  modélisée, ni radio ni trames chiffrées, temps d'antenne SF7 calculé ; liens rapide, lent
  (aller-retour 10 s) et type LoRa ; le rapide avance par pas de 100 ms chez le tiers sans clé,
  de 10 ms pour la session douteuse. Se rejouent depuis le dépôt (`--ignored`) les séries à
  2 000 et 4 000 graines avec la règle, la première heure, la moyenne sur 4 h et la garde ; le
  reste, colonnes « sans cette règle » comprises, vient d'essais non commités) :
  - session douteuse, 50 % de pertes, voisin muet, 2 000 graines par lien rapide et lent :
    sans cette règle, 21 graines sur 4 000 laissent les deux nœuds sur des
    sessions différentes ; avec elle, aucune des 4 000, suivies 1 h au plus ;
  - règle du doute, 10 min de retards, de pertes (30 %), de rejeux et de redémarrages, puis réseau
    sain, 4 000 graines : sans cette règle, 14 graines ne reviennent pas à une session commune ;
    avec elle, toutes les 4 000 y reviennent dans les 10 min que l'essai leur laisse ;
  - tiers sans clé signalant à chaque nœud une trame illisible par seconde, **première heure**,
    100 graines par cas, chaque valeur en médiane/maximum ; réouvertures pour les deux nœuds,
    octets et antenne par nœud. « Le grand » et « le petit » : seul ce `NodeId` émet des trames.

    | Lien, trafic | Réouvertures, 0 % | 30 % | Octets par nœud, 0 % | 30 % | Antenne SF7 par nœud (s), 0 % | 30 % |
    |---|---|---|---|---|---|---|
    | rapide, silence | 12/12 | 12/12 | 1 506/1 506 | 2 736/7 769 | 2,6/2,6 | 4,7/12,8 |
    | rapide, deux sens 5 s | 0/0 | 1/5 | 0/0 | 226/2 868 | 0,0/0,0 | 0,4/4,7 |
    | rapide, un sens 5 s, le grand | 6/6 | 6/9 | 1 356/1 356 | 2 323/4 964 | 2,3/2,3 | 3,9/8,2 |
    | rapide, un sens 5 s, le petit | 6/6 | 6/9 | 1 356/1 356 | 2 348/7 234 | 2,3/2,3 | 3,9/11,8 |
    | rapide, deux sens 45 s | 12/12 | 12/12 | 2 446/2 664 | 4 095/7 191 | 4,1/4,5 | 7,0/11,9 |
    | LoRa, silence | 12/12 | 12/12 | 4 281/5 078 | 3 710/8 776 | 7,1/8,4 | 6,4/14,4 |
    | LoRa, deux sens 5 s | 0/0 | 1/5 | 0/0 | 436/2 646 | 0,0/0,0 | 0,7/4,4 |
    | LoRa, un sens 5 s, le grand | 6/6 | 6/9 | 3 870/3 870 | 3 197/6 602 | 6,4/6,4 | 5,4/10,9 |
    | LoRa, un sens 5 s, le petit | 6/6 | 6/9 | 3 870/3 870 | 3 197/8 422 | 6,4/6,4 | 5,4/13,9 |
    | LoRa, deux sens 45 s | 12/12 | 12/12 | 5 882/6 486 | 5 253/8 765 | 9,8/10,8 | 8,8/14,5 |
    | lent, silence | 12/12 | 12/12 | 12 570/13 728 | 8 903/13 900 | 20,6/22,5 | 14,8/23,2 |
    | lent, deux sens 5 s | 0/0 | 1/5 | 0/0 | 704/5 595 | 0,0/0,0 | 1,2/9,4 |
    | lent, un sens 5 s, le grand | 6/6 | 6/9 | 11 412/11 412 | 7 938/11 637 | 18,8/18,8 | 13,2/19,3 |
    | lent, un sens 5 s, le petit | 6/6 | 6/9 | 11 412/11 412 | 7 997/13 782 | 18,8/18,8 | 13,4/22,9 |
    | lent, deux sens 45 s | 12/12 | 12/12 | 13 149/17 448 | 10 526/14 010 | 22,1/29,1 | 17,8/23,3 |

  - sur ces premières heures (3 000 h) : 34 trames de données illisibles sur 1 551 085 reçues, 257
    non émises faute de session, 83 fermetures, toutes à 30 % de pertes (1 500 h), dont 82 d'une
    session que le voisin tenait ;
  - même tiers, **moyenne sur 4 h**, 20 graines par cas, 0 et 30 % de pertes, qui ne borne ni la
    première heure ni une durée plus longue : 0 à 4,50 réouvertures par heure pour les deux nœuds ;
    par nœud et par heure, 0 à 5 227 o et 0 à 8,8 s d'antenne ; voisin éteint (10 h, sans perte,
    20 graines par cas), 1,50 réouverture par heure, 396 o et 0,9 s par heure.
    En 2 400 h avec trafic ou silence : 3 trames illisibles sur 1 239 374 reçues, 139 non émises,
    26 fermetures, toutes à 30 % de pertes et d'une session que le voisin tenait, coupure maximum
    observée 212,1 s ;
  - **coupure** (un nœud au moins sans session) sous ce tiers, sur 3 liens et 5 trafics, sauf
    indication. Maximums observés, **jamais des bornes** ; elle s'allonge avec les pertes :

    | Pertes | Maximum observé | Heures simulées | Depuis le dépôt |
    |---|---|---|---|
    | 30 % | 360,6 s | 6 000 (essais d'1 h), silence et « le petit » seuls | 300,5 s (1 500 h, premières heures) |
    | 50 % | 1 023,7 s | 6 000 (essais d'1 h), silence et « le petit » seuls | 720,7 s (960 h, essais de 4 h, garde, 4 trafics sans le silence : 60 fermetures, dont 59 d'une session tenue par le voisin) |
    | 70 % | 2 551,1 s | 1 200 (essais de 4 h) | aucune série |

  - coupure quand un tiers provoque les réouvertures et les pertes qu'il lui faut, nœuds muets, sans
    autre perte : maximum observé 0,5 s (rapide), 2,1 s (LoRa), 21,1 s (lent), 12 essais par lien ;
    avec 30 % de pertes en plus, 361,8 s (200 essais par lien) ;
  - séparation après une attente portée à 1 h, une trame toutes les 5 s dans un sens ou dans les
    deux, 200 graines par cas, maximum observé : 3 515 s sans perte, 7 114 s à 30 % de pertes,
    14 412 s à 50 % : chaque tentative qui échoue ajoute environ 1 h. Un second essai observe
    3 579 s sans perte (12 graines par lien). Sous un brouillage qui
    fait échouer chaque tentative, les nœuds sont encore séparés après 48 h (108 essais sur 108) ;
    avec 80 % de pertes au sort pendant les tentatives, ils se sont retrouvés dans les 108 essais,
    en 57 à 659 min ;
  - durée de garde de l'ancienne session, trames illisibles sur les séries avec trafic (essais de
    4 h, 20 graines par cas). À 0 et 30 % de pertes (1 920 h par durée) : 1 867 sans garde, 186 à
    10 s, 27 à 30 s, 3 de 60 s à 10 min. À 50 % (960 h) : 7 228 sans garde, 5 344 à 60 s, 5 090 à
    2 min, 4 634 à 4 min, 4 420 à 5 min, 3 611 à 10 min ;
  - demande faite après un abandon, pertes dans un sens pendant 230 s au plus, une trame toutes les
    5 s : tant qu'une trame du voisin arrive avant l'abandon ou que le voisin peut encore douter,
    maximum observé par essai 26 trames illisibles avec 2 min de garde et 1 avec 5 min (LoRa, 8
    graines par cas) ; 4 avec 5 min sur le lien lent (1 essai par durée).
    Quand les pertes durent plus que la garde, les trames illisibles augmentent avec leur durée : si
    le voisin peut encore douter, maximum observé avec 5 min de garde, 26 pour 400 s de pertes et 62
    pour 600 s, contre 62 et 99 avec 2 min (LoRa, seul le demandeur émet, 60 graines par cas). Si
    aucune trame du voisin n'arrive avant l'abandon et qu'il ne peut plus douter, la séparation est
    réelle quand seul le demandeur émet (maximum observé 3 210 s), et la garde y change peu : 618
    trames illisibles au plus par essai avec 2 min, 582 avec 5 min (LoRa, 60 graines par cas, 230 à
    300 s de pertes). Quand les deux émettent, mêmes pertes, ils se sont retrouvés dans tous les
    essais, en 306 s au maximum observé, avec 38 trames illisibles au plus avec 2 min et 2 avec
    5 min ;
  - après un abandon puis des pertes au sort, 400 graines d'1 h par cas, une trame toutes les 5 s,
    trames illisibles à 2 min puis à 5 min. Tiers signalant au seul demandeur, LoRa, lui seul
    émetteur : 25 et 11 à 30 % de pertes, 818 et 621 à 50 % ; à 70 %, sur 1 600 graines, 32 228 et
    26 436, soit 18 % de moins (sur les 400 premières, 7 455 et 7 980 : un écart dans le bruit).
    Même cas, les deux nœuds émetteurs, 400 graines : aucune trame illisible à 30 et 50 % ; à 70 %,
    184 et 256, sur 4 graines touchées. Tiers signalant aux deux, un seul émetteur, 3 liens, à
    70 % : 16 à 17 % de moins avec 5 min ; sans tiers, une baisse proche du bruit.
- **Alternatives écartées** : plusieurs poignées en attente (les places se remplissent aussi) ; un
  plafond de réponses (il écarte la vraie demande avec les autres) ; fermer la session au doute
  (une seule trame illisible aurait suffi à un tiers sans clé pour la couper ; avec la règle
  retenue, il faut aussi que les trames de la session acceptée manquent jusqu'à l'abandon :
  pertes, ou voisin muet sur un lien lent aux retards variables) ; un cookie (un échange de plus,
  et sans effet contre qui entend le canal).

## D-229 : adaptateur CoT : présentation facultative au serveur TAK

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#569`) ; complète D-125 et D-213 ;
  complétée par D-231
- **Contexte** : l'adaptateur n'envoyait rien au serveur. OpenTAKServer 1.8.4 n'envoie ses objets à
  un client qu'après un premier événement qui porte un nom : mesuré, le client reste connecté sans
  rien recevoir. `taky` 0.10 n'en a pas besoin.
- **Décision** :
  - sur réglage seulement, le client envoie un événement de présentation à chaque connexion, une
    fois le serveur authentifié. Sans réglage, aucun événement n'est envoyé ;
  - son type est `t-x-takp-q`, un message de service, et non une unité : mx ne doit pas apparaître
    sur la carte ;
  - il porte un nom choisi par l'opérateur, de 1 à 64 octets, qui sert aussi d'UID. Il ne contient
    ni position réelle, ni donnée de mx ;
  - la réception et l'arrêt n'attendent jamais cet envoi.
- **Alternatives écartées** : se présenter comme une unité (visible en 0°, 0°) ; toujours se
  présenter (le serveur le transmet aux autres clients) ; ne rien envoyer (OpenTAKServer
  inutilisable).
- **Conséquences** : les autres clients du serveur peuvent recevoir ce nom ; l'effet sur un vrai
  ATAK n'est pas connu. Deux clients au même nom peuvent être confondus par le serveur. L'envoi des
  objets de mx vers TAK reste à faire (D-125).

## D-230 : remise à zéro : seulement un journal abîmé, et un avertissement qui survit à une coupure

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur) ; complète D-216 et D-222
- **Contexte** : une identité lue dans un journal abîmé peut être fausse : un seul bit suffit à
  faire lire un autre nœud ou un autre théâtre, et refuser ce journal bloquerait l'opérateur. D-216
  ne dit pas ce que devient un journal sain. Une coupure juste après la mise en place du journal
  neuf ferait perdre l'avertissement de D-222.
- **Décision** :
  - la remise à zéro juge le fichier comme l'ouverture ;
  - **journal abîmé** : acceptée, quelle que soit l'origine lue. L'ancien fichier est gardé entier ;
    seules les opérations `_mx` du théâtre demandé, à la signature valide, sont reprises ;
  - **journal sain** : refusée par une erreur claire, sans rien toucher. Un fichier sain d'un autre
    nœud ou d'un autre théâtre, ou une base `redb` qui n'est pas un journal, reste refusé aussi. Un
    fichier que `redb` ne reconnaît pas est compté abîmé : il ne se distingue pas d'un journal à
    l'en-tête détruit ;
  - **avertissement** : le journal neuf porte une trace du nombre d'opérations reprises et de
    l'ancien fichier. Seule une confirmation de l'hôte l'efface ;
  - l'hôte lit cette trace **à chaque démarrage**, transmet l'avertissement à l'opérateur, puis
    confirme.
- **Alternatives écartées** : refuser un journal abîmé qui semble venir d'ailleurs (un vrai journal
  du nœud resterait bloqué) ; remettre à zéro un journal sain (un ordre donné par erreur ferait
  repartir le nœud sans ses données) ; documenter seulement la perte de l'avertissement ; une trace
  dans un fichier à part (une coupure pourrait laisser l'un sans l'autre).
- **Conséquences** : l'hôte peut voir l'avertissement deux fois, si une coupure survient avant sa
  confirmation, mais il ne le perd pas. Une seconde remise à zéro avant la confirmation le remplace
  par le sien ; les deux anciens fichiers restent. Un hôte qui ne lit pas la trace ne le voit pas.
  Un chemin donné par erreur vers un journal abîmé d'un autre nœud le met de côté, sans le perdre.

## D-231 : adaptateur CoT : publication vers TAK, sans boucle d'écho

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#183`) ; amende D-125 ; complète
  D-213 et D-229
- **Contexte** : D-125 limite la publication aux « entités CoT suivies par cette connexion » et
  l'interdit vers la connexion d'origine. Lu à la lettre, rien ne partirait jamais. Le contenu ne
  garde ni l'indicatif, ni les détails, ni `how`. Et l'origine seule ne coupe pas toutes les
  boucles : après une coupure, un autre nœud peut réécrire le même objet avec une autre origine.
- **Décision** :
  - **objets** : un nœud publie vers son serveur tout objet CoT valide de l'espace configuré,
    reçu par lui ou par un autre nœud, sauf si son origine est ce serveur. Ce qui n'est pas un
    contenu CoT valide n'est jamais publié ;
  - **identifiant de connexion** : il désigne le serveur, pas le nœud. Tous les nœuds reliés au
    même serveur utilisent le même ; deux serveurs différents en ont deux différents ;
  - **types** : positions et repères seulement (`a-…`, `b-m-p` et `b-m-p-…`) ;
  - **jamais** : un objet expiré au moment de l'envoi, un `time` à plus de 10 minutes dans le
    futur, un UID qui ne correspond pas au nom de l'entité ;
  - **règle contre les boucles** : pour chaque connexion et chaque UID, le nœud retient le plus
    grand `time` reçu de ce serveur ou envoyé à ce serveur, et ne publie qu'un `time` strictement
    plus grand. Un événement reçu dont le `time` est à plus de 10 minutes dans le futur ne compte
    pas. Un nœud envoie donc au plus une fois le même `time` d'un objet par connexion ;
  - **après une reconnexion** : cette mémoire repart de zéro ; la présentation part la première,
    puis la dernière valeur de chaque objet non expiré, puis les changements. Pendant une coupure,
    seule la dernière valeur de chaque objet est gardée ;
  - **contenu émis** : `time`, `stale`, type et position d'origine ; l'UID sert de nom affiché ;
    `how` vaut toujours `h-g-i-g-o`, car la source est perdue et `m-g` annoncerait un GPS ;
  - **réglage** : désactivée par défaut. L'activer sans la présentation de D-229 est une erreur de
    configuration ;
  - **précision de D-229** : la réception et l'arrêt n'attendent pas qu'un envoi soit parti, mais
    peuvent attendre l'essai d'écriture en cours, 250 ms au plus. À l'arrêt, deux essais au plus :
    celui en cours, puis l'annonce de fermeture TLS.
- **Alternatives écartées** : choisir une liste de serveurs d'origine (un réglage de plus, facile à
  oublier) ; un identifiant par nœud (deux nœuds d'un même serveur se renverraient ses objets) ; ne
  renvoyer que les changements après reconnexion (un serveur redémarré resterait incomplet) ;
  publier tous les types (sans détails, une discussion serait vide) ; transporter l'indicatif
  (change le contenu : décision séparée) ; garder la mémoire anti-boucle sur disque (un doublon ne
  justifie pas une écriture par envoi).
- **Conséquences** :
  - le serveur TAK, et ceux qui le lisent, voient tous les objets CoT publiés de l'espace ;
  - **doublons possibles, jamais sans fin** : même UID et même `time`, une fois par nœud et par
    connexion, après un redémarrage, une reconnexion, une coupure du réseau mx, si deux nœuds
    publient en même temps vers un serveur, ou si la mémoire bornée déborde. La réception refuse
    déjà un `time` égal (D-125) ;
  - un tel doublon peut remplacer sur la carte l'indicatif et les détails par l'UID, jusqu'à
    l'événement suivant de la source. Même risque si les deux serveurs sont déjà fédérés hors de
    mx ;
  - deux serveurs au même identifiant ne s'échangent rien ; un serveur sous deux identifiants
    reçoit des doublons. mx ne le détecte pas, et l'origine n'est pas authentifiée ;
  - un nœud resté coupé peut envoyer une position plus ancienne que celle du serveur, tant qu'il
    n'a pas reçu la plus récente. Effet sur un ATAK réel inconnu ;
  - un objet retiré de mx ou supprimé dans TAK reste affiché ailleurs jusqu'à son `stale`.

## D-232 : certificats d'un lien Zenoh en QUIC

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur, `#477`) ; complète D-058 et D-199
- **Contexte** : QUIC impose un certificat au bout qui écoute. D-058 demande d'essayer QUIC et D-199
  permet `external` au-dessus de lui, mais aucune ne dit qui fournit les certificats ni qui est
  vérifié.
- **Décision** :
  - **bout qui écoute** : l'hôte fournit son certificat et sa clé privée ;
  - **bout qui joint** : l'hôte fournit l'autorité de confiance. Le certificat reçu doit porter le
    nom ou l'adresse joints. Aucun réglage ne désactive ce contrôle ;
  - **manque ou refus** : sans ces éléments, l'adaptateur refuse d'ouvrir le lien ; un certificat
    refusé n'établit aucune session. mx ne crée pas de certificat et n'en fournit pas par défaut ;
  - **chiffrement de lien** : `mx-crypto-link` reste conseillé par-dessus QUIC ;
  - **dépendances** : features `transport_tcp` et `transport_quic` de Zenoh, et aucune autre en plus
    de celles déjà employées ; `rcgen` pour les tests seulement, qui créent leurs certificats.
- **Alternatives écartées** : certificats exigés des deux côtés (plus de fichiers à gérer sur chaque
  nœud) ; un réglage qui coupe la vérification du nom (n'importe quel certificat de la même autorité
  passerait) ; TCP seul (le critère QUIC de `#477` resterait ouvert).
- **Conséquences** : le bout qui écoute ne sait pas qui le joint : le premier pair Zenoh arrivé
  prend le lien, comme en UDP. QUIC seul n'authentifie donc pas le voisin ; `mx-crypto-link` le
  fait. Renouveler un certificat est à la charge de l'hôte.
- **Limite** (lu dans les sources de Zenoh 1.10.2, non essayé) : Zenoh ajoute l'autorité de l'hôte à
  la liste des autorités publiques du web, sans réglage pour les retirer. Un certificat délivré par
  l'une d'elles pour ce nom ou cette adresse serait donc accepté aussi. `mx-crypto-link` couvre ce
  cas.

## D-233 : un relecteur au moins aussi fort que l'auteur, qui essaie et qui prouve

- **Statut** : acceptée (2026-12-27, choix de l'utilisateur) ; complète D-178 et D-186 ;
  complétée par D-237
- **Contexte** : D-178 demande un modèle distinct de l'auteur, sans dire lequel ; les fiches des
  relecteurs indiquaient Sonnet, comme celle de `dev-tdd`. Une seconde relecture de `#562`, avec des
  sondes exécutées, a trouvé deux défauts importants que la première n'avait pas vus (`#588`,
  `#589`). Une étude publiée indique qu'un relecteur plus faible que l'auteur peut dégrader un code
  juste ; elle porte sur un petit banc en Python (arXiv 2607.21656).
- **Décision** :
  1. **Modèle** : le relecteur est distinct de l'auteur et au moins aussi fort que lui. L'auteur
     étant Sonnet, les fiches `relecteur-*` passent à Opus. Si l'auteur est lui-même un Opus,
     l'orchestrateur choisit au lancement un autre modèle de force au moins égale, sinon il demande
     à l'utilisateur : seule exception, avec un relecteur sans fiche, à l'interdiction de passer un
     paramètre `model`.
  2. **Essai ciblé** : sur un sujet important (chaîne sensible qui change du code, réseau, stockage,
     reprise après panne), au moins un relecteur exécute un essai que les tests de la PR ne font
     pas, dans une copie jetable. Ailleurs, l'essai est facultatif.
  3. **Preuve** : tout bloquant ou important porte un essai, une commande, le chemin exact dans le
     code avec ce qui le fait échouer, ou la règle ou le critère enfreint avec son emplacement.
     Sans preuve, la remarque est notée « à vérifier » et reste mineure.
  4. **Indépendance** : l'orchestrateur ne donne au relecteur ni avis ni résultat à croire.
  5. **Emplacement** : le détail est dans `docs/agents/relecture.md`, que tout relecteur lit.
- **Alternatives écartées** : ajouter un relecteur de plus (plus cher, gain non mesuré) ; un essai
  exécuté pour chaque PR, même simple ; faire relire Sonnet par Sonnet (lèverait D-178).
- **Conséquences** : une relecture avec essai dure plus longtemps. L'orchestrateur mesure le gain
  au `/retro` qui suit la dixième PR relue ainsi, depuis la ligne « relecture » de chaque verdict :
  défauts, fausses alertes, tours de correction et coût.
  Point de départ, du 25 au 27 décembre 2026 : 107 verdicts sur 77 PR, 25 refus sur 23 PR, 9
  bloquants et 34 importants, dont 18 défauts de comportement ; 50 PR en un tour, 24 en deux, 3 en
  trois. On y revient si les essais ne trouvent rien que la lecture n'ait vu, ou si un modèle moins
  cher trouve autant de défauts sur nos cas réels.

## D-234 : une écriture retirée est redonnée quand une écriture valide en dépend

- **Statut** : acceptée (2026-12-29, choix de l'utilisateur, `#521`) ; amende D-028 et D-138 ;
  complétée par D-252
- **Contexte** : après une révocation à horizon, une écriture honnête posée sur une écriture retirée
  n'atteint pas un nœud qui était coupé et n'a jamais reçu la retirée : il garde une ancienne
  valeur. Simulé (S3) : 11 graines sur 30 convergent.
- **Décision** :
  - une écriture retirée par un horizon reste exclue de toute valeur publiée sur un nœud qui connaît
    cet horizon ;
  - elle n'est donnée qu'en réponse à un voisin qui la demande, et seulement si une écriture valide
    et transmissible en descend ; ni le relais ni la réconciliation ne l'envoient d'eux-mêmes ;
  - elle n'est donnée qu'à un voisin dont la dernière empreinte de registre connue égale la nôtre ;
  - le receveur la garde à part, en nombre borné, et ne la range qu'avec l'écriture valide et
    autorisée qui en dépend ; il ne l'applique jamais ;
  - un nœud informé ne cite plus une tête retirée ; il cite toujours une écriture valide, même posée
    sur une retirée, sauf si elle est bloquée ;
  - une écriture est bloquée si plus de 12 écritures retirées la séparent des écritures valides les
    plus proches, toutes branches additionnées, ou si elle descend d'une écriture bloquée : elle
    n'est ni citée ni envoyée, et l'hôte en est averti.
- **Alternatives écartées** : limite à 8 (perd les piles de 9 à 11, même trafic) ; limite à 15 (gain
  négligeable, une seule place libre sur 16) ; ne compter que les enfants d'un auteur non révoqué
  (perd une écriture honnête) ; donner à tout voisin (une retirée redevient publiée chez un nœud qui
  ignore la révocation).
- **Conséquences** :
  - un nœud coupé peut ne pas recevoir une écriture honnête posée sur une plus longue pile ;
  - tant que deux registres diffèrent, le parent retiré n'est pas donné et l'écriture qui en dépend
    attend, sans avertissement ;
  - une petite carte ne redonne pas l'écriture retirée d'un autre : si elle est la seule voisine, sa
    propre écriture posée dessus attend un autre voisin ;
  - un nœud d'une version antérieure refuse l'écriture retirée qu'il a demandée, et peut la
    redemander à chaque réconciliation ;
  - une clé révoquée peut encore, en antidatant sous l'horizon, faire ranger au plus 12 retirées par
    écriture ;
  - si une révocation est oubliée (L-33), les retirées rangées redeviennent visibles ;
  - aucun format de trame ne change.
- **On y revient si** le dépassement des 12 écritures retirées est signalé hors d'un essai à clé
  capturée, ou quand `#489` (tampon à 128 places) est livré.

## D-235 : le journal enlève l'observation retirée par une révocation

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; amende D-156 ; met à jour L-16 ;
  ajout au port `Store` au titre de D-051
- **Contexte** : le journal garde une `obs` par entité (D-007) et `Store` ne sait pas supprimer. Une
  `obs` retirée par un horizon occupe la place : une observation honnête plus ancienne est affichée
  mais pas rangée (`AppliedNotStored`), donc jamais redonnée. Simulé : 24 graines sur 30 finissent
  en désaccord.
- **Décision** :
  - quand un horizon retire l'`obs` gardée d'une entité, le nœud l'enlève de son journal dès la
    prise en compte de la révocation, sans attendre la purge (D-221) ;
  - seules des `obs` sont enlevées : ni `state`, ni opération `_mx` ; le retrait par une règle
    d'accès, qui peut être annulé, n'efface rien ;
  - le port `Store` reçoit `remove_obs(entité)`, sans effet s'il n'y a rien à enlever et sans corps
    par défaut, en mémoire et dans `redb` (schéma inchangé) ;
  - une observation valide reçue ensuite est rangée, relayée et réconciliée comme les autres ;
  - une observation enlevée n'est jamais reprise d'un voisin : le nœud la refuse toujours ;
  - après une coupure entre la révocation rangée et le retrait, le nœud achève le retrait au
    redémarrage.
- **Alternatives écartées** : attendre la purge ; remplacer par une observation plus récente (il
  faudrait la signer, et elle serait relayée) ; servir l'ancienne hors du journal (perdue au
  redémarrage) ; un corps par défaut vide (l'`obs` resterait sans que rien ne le dise).
- **Conséquences** :
  - une observation que plus aucun nœud n'a reste perdue ;
  - après la réautorisation d'une clé (L-33), une observation enlevée ne revient que d'un nœud qui
    l'a encore ;
  - `AppliedNotStored` reste pour le seul retrait par règle d'accès ;
  - L-16 : le point 2 est levé, le point 1 reste.
- **On y revient si** une graine de S3 finit avec des valeurs différentes alors qu'un nœud honnête a
  encore l'observation valide, ou quand la purge du journal (D-221) est cadrée.

## D-237 : méthode des agents, un essai mesuré et des critères de retour

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; complète D-233
- **Contexte** : `dev-tdd` est en Sonnet pour son prix, sans comparaison sur nos tickets. Les
  décisions disent rarement ce qui les ferait revoir. La skill `red-team-slice` ne prévoit que son
  format complet, trop lourd pour une seule question. Les entretiens menés ne remplacent pas un
  essai du produit par des utilisateurs de TAK.
- **Décision** :
  1. **Relecture** : aucune nouvelle règle avant le bilan de D-233 sur dix PR.
  2. **Essai de codage**, après ce bilan : dix tickets comparables, cinq codés par Sonnet à
     l'effort habituel, cinq par Opus à l'effort bas. Les tickets sont mis par paires (taille,
     crate), puis tirés au sort avant le lancement. Ni chiffrement, ni format, ni règles. Le même
     modèle de relecteur sert aux dix, distinct des deux auteurs et au moins aussi fort qu'eux. On
     compare le coût, les défauts bloquants et importants, les tours de correction et la durée. Le
     résultat est présenté à l'utilisateur, qui choisit ; d'ici là, la fiche `dev-tdd` ne change
     pas.
  3. **Critère de retour** : toute nouvelle décision finit par « On y revient si »
     (`docs/agents/domain.md`).
  4. **Red team** : le mode court devient le défaut de `red-team-slice` ; le mode complet reste
     pour une tranche entière ou un gel de format.
  5. **Utilisateurs de TAK** : deux ou trois essais du produit par des opérateurs civils (D-124),
     selon `docs/recherche/essai-utilisateurs-tak.md`. L'utilisateur prend seul les contacts.
- **Alternatives écartées** : passer `dev-tdd` à Opus sans mesure ; compléter toutes les anciennes
  décisions (long, et beaucoup ne seront jamais rouvertes) ; supprimer la red team, qui a déjà
  changé des choix.
- **Conséquences** : cinq tickets par modèle ne montrent qu'un gros écart. Les relectures de
  l'essai peuvent coûter plus cher que d'habitude.
- **On y revient si** : à la moitié de l'essai, Opus coûte au moins 20 % de plus par ticket sans
  réduire ni les tours ni les défauts (l'essai s'arrête) ; ou si deux red teams courtes manquent
  un défaut grave trouvé ensuite.

## D-238 : fiches d'entretien conservées hors du dépôt

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; amende D-166 ; complète D-112
- **Contexte** : le dépôt est public, et des fiches d'entretien n'ont pas à y figurer. D-166 compte
  un entretien si sa ligne de `suivi.md` est remplie, et D-112 interdit de réécrire le corps d'une
  décision.
- **Décision** :
  - les fiches, leurs verdicts et le suivi détaillé sont conservés hors du dépôt. `suivi.md` ne
    garde qu'une attestation : trois entretiens civils tenus le 2026-12-22 avec trois organisations
    distinctes, comptés selon D-166, grilles remplies. La porte de D-166 reste franchie ;
  - par exception à D-112, les détails d'entretien sont retirés du corps de D-179, D-180 et D-182,
    sans changer aucun choix, seuil ni règle. Cette exception ne vaut que pour la confidentialité,
    et chaque emploi demande l'accord de l'utilisateur.
- **Alternatives écartées** : garder les fiches dans le dépôt.
- **Conséquences** : les entretiens suivants suivent la même règle.

## D-239 : après une remise à zéro : aucune interdiction ajoutée, mais des droits parfois perdus

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; complète D-222
- **Contexte** : le titre de D-222 dit « tout est permis ». Or une remise à zéro peut perdre
  l'enrôlement et les droits du nœud. Si l'application ne les fournit pas, ses écritures hors `_mx`
  sont alors refusées, comme celles de tout nœud sans droits.
- **Décision** : la remise à zéro n'ajoute aucune interdiction. Si l'enrôlement ou les droits du
  nœud n'ont été ni récupérés, ni fournis d'avance par l'application, ses écritures hors `_mx` sont
  refusées jusqu'à ce qu'un voisin qui les a dans son journal les lui transmette.
- **Alternatives écartées** : dispenser le nœud de ses droits jusqu'au rattrapage (il admettrait
  chez lui des écritures que ses voisins refuseraient).
- **Conséquences** : l'application qui veut écrire aussitôt fournit l'enrôlement et les droits au
  `registry` de `NodeBuilder`. Si elle y met aussi ceux d'une clé révoquée depuis, dont la
  révocation n'a pas été reprise, cette clé est de nouveau acceptée jusqu'au rattrapage (L-33).

## D-240 : chiffrement de lien livré par étapes : aucun mode par défaut avant `noise`

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; complète D-134 ; amendée par D-256
- **Contexte** : D-134 fait de `noise` le mode par défaut dès la tranche 8. Le mode à clé partagée
  et `external` sont livrés avant lui.
- **Décision** : tant que `noise` n'est pas complet (`#472`), aucun mode n'est choisi par défaut ;
  l'hôte indique `aead_psk` ou `external`, et un programme du dépôt qui ouvre un lien refuse de
  démarrer sans ce choix. `noise` redevient le défaut quand il est livré.
- **Alternatives écartées** : attendre `noise` pour livrer les autres modes ; choisir `aead_psk`
  par défaut (il faut une clé que seul l'hôte peut donner).
- **Conséquences** : un hôte qui branche un transport sans l'envelopper émet en clair ;
  `docs/INTEGRATION.md` §9 et `docs/SECURITE.md` M-1 le disent.
- **On y revient si** : `noise` est livré et relu (`#472` fermée), ou si le premier essai réel
  montre qu'un hôte a émis en clair faute d'avoir choisi un mode.

## D-241 : réconciliation : dette d'octets, demandes fusionnées, lien sans crédit et file d'envoi

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur, #488) ; amende D-191 et D-202
- **Contexte** : les plafonds de D-191 bornaient un `Tick`, pas un débit (L-27). D-202 écartait le
  seau d'octets, le crédit s'en chargeant ; mais le crédit ne borne pas la file d'un lien qui en
  reçoit plus qu'il n'en sort, et un lien sans crédit (D-193) n'a aucune autre borne. D-191 ne
  traitait pas les doublons. Le moteur ne vide plus l'ordonnanceur à chaque événement : il ne le
  vide que dans la limite du crédit du lien ; la file du transport lui reste invisible (D-190).
- **Décision** :
  - **seau d'octets** par lien, avec dette : les octets de corps des opérations que la
    réconciliation envoie sont payés à ce seau, de rafale `sync_frames_per_tick` fois le budget du
    lien, rempli en `sync_refill`. Un message part en entier : aucune opération n'est écartée faute
    d'octets, et le seau peut finir endetté. Le message de réconciliation suivant du lien n'est
    traité que quand la dette est payée et qu'une trame tient de nouveau. Une demande de parents
    arrivée après lui sur ce lien passe après lui, sauf si elle rejoint une demande plus ancienne ;
    elle n'attend pas la dette elle-même ;
  - **reprise** : une opération n'étant plus écartée faute d'octets, seul un identifiant non
    demandé, parmi ce qui est écarté, garde la session utile (D-189) et ramène la période à
    `sync_period` (D-192) ;
  - **demandes de parents** : celles qui attendent sur un même lien sont fusionnées, jusqu'à 8
    références par demande ;
  - **doublons** : une opération déjà en file d'un lien n'y est pas remise, ni une réponse (de
    réconciliation ou de nom) ou une demande de parents de mêmes octets ; la priorité est relevée si
    la nouvelle est plus haute, jamais abaissée. Limite : des réponses ou des demandes qui diffèrent
    les unes des autres s'accumulent toujours dans la file d'un lien sans crédit ;
  - **lien sans crédit** : les réponses de parents `Routine` ne sont plus versées dans la file
    d'envoi ; la réconciliation continue, et rien de ce qui est déjà en file n'y est remis ;
  - **limite acceptée pour le MVP** (choix de l'utilisateur, 2026-12-28, #488) : un voisin fautif
    ou hostile qui annonce chaque fois des identifiants différents, pendant que notre lien ne peut
    plus émettre, fait grossir la file (L-27 ; chiffres simulés). Une vraie limite de taille est
    prévue après le MVP ; aucun seuil nouveau d'ici là.
- **Alternatives écartées** : pas de seau d'octets, le crédit s'en chargeant (D-202) ; écarter,
  faute d'octets, les opérations et leurs descendants, avec un plafond par classe de priorité
  (D-191) ; laisser les doublons (D-191).
- **Conséquences** : sur un lien au crédit désactivé (UDP sans débit déclaré, D-196), le seau
  d'octets borne les opérations que la réconciliation envoie ; les réponses aux demandes de parents
  ne le paient pas : elles sont bornées par le nombre de travaux par `sync_refill` (8 références au
  plus par demande) et par la place de leur file, sans limite d'octets. Une demande de parents, donc
  une alerte qui en dépend, peut attendre derrière un message que la dette retient : mesuré en
  simulation au pire 0,18 s en rattrapage honnête à 1 200 o, et 2,8 s avec 16 messages rejoués
  d'affilée ; quand aucune demande en attente n'a plus de place et que la file du lien contient déjà
  `sync_messages_per_tick` travaux, ce qui ne tient pas est jeté et le voisin doit le redemander. Le
  code ajouté compte dans les 450 Ko de Flash de D-194 (+3 592 o, mesuré sur émulateur).
- **On y revient si** : la file d'envoi d'un lien met à court de mémoire un nœud dont tous les
  voisins suivent le protocole, sur une carte ou en simulation ; ou le rattrapage S2 devient plus
  lent de plus de 10 % en médiane qu'avant `#488`.

## D-242 : contenu du MVP resserré, démo Docker réduite et gel du format en dernier

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; amende D-057, D-133, D-136 et D-153 ;
  complète D-147 ; complétée par D-258 et D-275 ; amendée par D-273
- **Contexte** : D-133 met dans la tranche 9a TAK Protobuf, la démo Docker et la phase 2 de la
  console. Au 2026-12-28, aucun de ces points n'est commencé, et le PRD de l'adaptateur CoT (#179)
  laisse Protobuf hors périmètre.
- **Décision** :
  - le MVP garde la démo Docker, l'export JSON des métriques (D-057) et le contrôle des vecteurs
    contre `format-v1.0` (D-147) ;
  - passent après le MVP : TAK Protobuf, Conflict Inbox, la suite de la console `#144`, phase 2
    comprise, et l'option Prometheus de D-057. D'ici là, l'adaptateur CoT ne parle que le XML ;
  - la démo Docker est réduite : cinq nœuds sous Linux, coupures par script. Le proxy pour Windows
    et le pilotage par la console passent après le MVP. La comparaison de D-144, avec et sans mx
    après une coupure, reste ;
  - le tag `format-v1.0` est posé en dernier, après les mesures de #494 et #478 et la décision sur
    L-26 (D-201, note #496), par l'utilisateur. Le contrôle des vecteurs contre ce tag s'active en
    CI juste après.
- **Alternatives écartées** : garder toute la tranche 9a de D-133 (2 à 7 jours de travail en plus
  sur une place, estimés) ; poser le tag avant ces mesures et avant la décision sur L-26.
- **Conséquences** : `docs/PLAN.md` (lignes 7a, 9a et 13, R-15), `docs/ARCHITECTURE.md`
  (`mx-adapter-cot`), `GLOSSARY.md` (console et trace d'observation) et `UNDERSTANDING.md` (ligne
  9a) sont alignés. Le plan garde une ligne « après le MVP » pour chaque point reporté. Une fois le
  tag posé, tout octet changé dans l'enveloppe est une nouvelle version. Les trames
  (`docs/FORMAT.md` §11) sont aujourd'hui hors du gel : les y faire entrer ou non se décide avec les
  mesures, avant le tag.
- **On y revient si** : un essai réel montre un appareil ou un serveur TAK qui n'accepte pas le
  XML ; ou un utilisateur réel ne peut lancer la démo que sous Windows.

## D-243 : les tranches 6b, 7a, 8 et 9a sont conduites en parallèle

- **Statut** : acceptée (2026-12-28, validée par l'utilisateur le 2026-12-28) ; amende D-133 ;
  amendée par D-257
- **Contexte** : D-133 et `docs/PLAN.md` §1 donnent l'ordre `6b → (7a ∥ 8) → 9a`. Dans les faits,
  les quatre tranches avancent en même temps, chacune avec son PRD (`#483`, `#537`, `#467`,
  `#179`), sans décision qui le dise.
- **Décision** : les tranches 6b, 7a, 8 et 9a sont conduites en parallèle. La direction répartit
  les lots, des orchestrateurs lancent les agents, l'utilisateur fusionne. Les conflits de crates
  sont gérés selon D-178 : deux instances au maximum, sur des crates différentes ou des modules
  distincts ; la seconde PR est rebasée et revérifiée.
- **Alternative écartée** : revenir à l'ordre de D-133.
- **Conséquences** : les relations « blocked by » entre tickets restent la règle d'ordre. Les
  documents communs (`DECISIONS.md`, `RESULTATS.md`, `Cargo.lock`) sont le premier lieu de conflit.
- **On y revient si** : deux PR de tranches différentes se bloquent plus de deux jours sur les
  mêmes fichiers, ou la tranche 9a attend un livrable de 6b, 7a ou 8 sans autre ticket prêt.

## D-244 : seuil de gel de la classe 0 à 100 ms par événement, provisoire

- **Statut** : acceptée à titre provisoire (2026-12-28, validée par l'utilisateur le 2026-12-28) ;
  complète D-162
- **Contexte** : `docs/RESULTATS.md` juge le recalcul de la classe 0 contre un seuil de 100 ms,
  choix de l'agent de mesure (commit `1be71a6`, 2026-12-18, `#241`) qu'aucune décision ne portait.
- **Décision** : en classe 0, un événement ne dépasse pas 100 ms, facteur 100 entre l'hôte et le
  microcontrôleur inclus. Ce seuil est la référence provisoire pour juger
  `max_recalc_per_tick = 8` (D-162). Il est à confirmer sur carte nRF52840-DK (`#283`, fermée
  faute de carte, à rouvrir quand une carte sera disponible) : si le pire événement mesuré dépasse
  100 ms, le seuil est révisé ou le mécanisme change (budget, cache, algorithme).
- **Alternative écartée** : attendre la carte sans écrire de seuil.
- **Conséquences** : le facteur 100 reste une hypothèse. Une mesure sur carte se compare au seuil
  sans ce facteur. Aucun seuil n'est fixé pour Linux ni pour les classes 1 à 3. Au
  facteur 100 supposé, les médianes vont déjà de 81 à 139 ms (`docs/RESULTATS.md`) : le seuil n'est
  pas tenu partout.
- **On y revient si** : la mesure sur carte (`#283`) donne un pire événement au-dessus de 100 ms,
  ou un facteur hôte vers microcontrôleur différent de 100.

## D-245 : besoins des entretiens P19 d'abord, TAK à sa place en tranche 9a

- **Statut** : acceptée (2026-12-28, validée par l'utilisateur le 2026-12-28) ; complète D-209
- **Contexte** : l'ordre des lots entre TAK et les autres besoins n'était écrit nulle part dans le
  dépôt.
- **Décision** : les besoins relevés dans les entretiens P19 sont prioritaires. TAK reste en
  tranche 9a (PRD `#179`), pas devant. L'ordre « TAK avant les drones » n'est pas retenu.
- **Alternative écartée** : TAK avant les drones.
- **Conséquences** : le contenu de la tranche 9a ne change pas, et ses tickets en cours vont à leur
  terme. L'ordre vaut pour les lots suivants.
- **On y revient si** : un utilisateur prêt à essayer mx demande TAK, ou la tranche 9a est livrée.

## D-246 : la révocation se présente « garantie hors partition simultanée » jusqu'à `#521`

- **Statut** : acceptée (2026-12-28, validée par l'utilisateur le 2026-12-28) ; complète D-146
- **Contexte** : scénario S3 (`docs/RESULTATS.md`, `#486`, simulé) : un nœud compromis est révoqué
  pendant qu'un autre est coupé, et une écriture honnête est posée sur une écriture révoquée.
  17 graines sur 30 ne convergent pas (L-32). La révocation elle-même tient : à la fin, aucune
  écriture d'après l'horizon n'est visible. Ce qui manque au nœud coupé est l'écriture honnête.
- **Décision** : jusqu'à la correction de `#521`, toute présentation de mx dit « révocation garantie
  hors partition simultanée », jamais « révocation garantie ». `#521` bloque la tranche 9a.
- **Alternative écartée** : garder la formule sans réserve.
- **Conséquences** : la réserve tombe quand S3 converge sur 30 graines (critère de `#521`).
- **On y revient si** : S3 converge sur 30 graines après `#521`, ou une écriture d'après l'horizon
  reste visible dans un scénario.

## D-247 : effacement des clés en XChaCha20-Poly1305

- **Statut** : acceptée (2026-12-28, `#471`) ; complète D-197 et D-212
- **Contexte** : D-197 accepte `chacha20poly1305` sans features par défaut. Sans sa feature
  `zeroize`, la bibliothèque n'efface pas ses clés. `aes-gcm` a déjà la sienne (D-212).
- **Décision** : activer la seule feature `zeroize` de `chacha20poly1305`, pour
  `mx-crypto-link`, dans la liste blanche de `xtask`. Elle efface la sous-clé de l'émetteur gardée
  par le chiffreur, l'état de ChaCha20 et la clé à usage unique donnée à Poly1305.
- **Alternatives écartées** : ne rien activer (la sous-clé de l'émetteur resterait en mémoire après
  le retrait d'une clé) ; activer aussi la feature `zeroize` de `poly1305` (une dépendance directe
  de plus, pour des valeurs qui ne servent qu'à une trame).
- **Conséquences** : lu dans les sources, non essayé, deux valeurs peuvent rester en mémoire après
  chaque trame : l'état de Poly1305, propre à cette trame ; et, sur la pile, la clé que XChaCha20
  dérive de la sous-clé et du préfixe, valable pour toutes les trames d'un émetteur pendant une
  ouverture. Ni l'une ni l'autre ne donne la clé partagée. D-212 admet déjà pire en AES-256-GCM :
  des copies de la sous-clé et de la clé partagée sur la pile.
- **On y revient si** : la bibliothèque efface elle-même ces valeurs, ou si une cible exige qu'un
  nœud capturé ne livre aucune clé de lien depuis sa mémoire vive.

## D-249 : les accusés de garde ne sont plus retardés par défaut

- **Statut** : acceptée (2026-12-28, `#490`, choix de l'utilisateur) ; amende D-204
- **Contexte** : D-204 fait attendre un accusé de garde 1 s au plus pour le regrouper, valeur à
  confirmer par une mesure. La mesure ne la confirme pas. Simulé sur S2 avec garde, à 9,6 kbit/s,
  30 graines, 1 s contre 0 :
  - 25 % de signatures d'accusés et 19 % de leurs octets en moins ;
  - octets émis au total : −1,8 %, écart non prouvé (p = 0,10) ;
  - délai médian avant « sécurisé » : 30,5 s contre 21,2 s, soit +2,2 s en écart apparié
    (p = 0,016), alors que D-204 annonçait 1 s au plus.
- **Décision** :
  - `EngineConfig::custody_ack_delay` vaut 0 par défaut, dans les deux profils : un accusé part au
    `Tick` suivant, et seuls ceux déjà en attente à ce `Tick` sont regroupés ;
  - le réglage reste : un hôte qui veut économiser des signatures le met, par exemple, à 1 s ;
  - le reste de D-204 ne change pas : un lot plein ou un accusé `Flash` part aussitôt, et un
    `LinkUp` ne repousse plus une échéance déjà fixée.
- **Alternatives écartées** : garder 1 s (gain sur les signatures, mais état « sécurisé » plus
  tardif) ; 100 ms (ne regroupe rien) ; 500 ms (regroupe moins que 1 s et retarde autant ou plus) ;
  retirer le réglage.
- **Conséquences** : un gardien signe plus souvent qu'avec 1 s : 166 accusés contre 125 en médiane
  sur 30 min simulées. Au retour d'une coupure sous 15 % de pertes, le regroupement à 1 s coûtait
  2,7 % des écritures `Routine` reçues ; à 0, aucun écart n'est mesuré avec la version d'avant
  (429,5 contre 431, écart apparié médian nul, p = 0,77 ; simulé, 20 graines, une seule durée de
  coupure : ce n'est pas une preuve d'égalité).
- **On y revient si** : la même mesure, refaite après `#489`, prouve à 1 s une baisse des octets
  émis au total sans retarder l'état « sécurisé » ; ou un gardien réel sur petite carte montre que
  les signatures d'accusés pèsent sur son énergie ou son temps de calcul.

## D-250 : la taille du moteur en classe 0 devient une alerte jusqu'à la mesure sur carte

- **Statut** : acceptée (2026-12-28, validée par l'utilisateur le 2026-12-28) ; amende D-194
- **Contexte** : D-194 demande qu'un dépassement de 450 000 o de Flash soit compensé, et les
  tickets du moteur en font un critère. Or Linux passe d'abord (D-209), et la taille n'est mesurée
  que sur l'image du firmware. La CI l'affiche déjà sans bloquer (D-207).
- **Décision** : jusqu'à `#283`, fermée faute de carte, à rouvrir quand une carte sera disponible,
  dépasser 450 000 o n'empêche plus de fusionner : l'écart est mesuré et écrit dans la PR.
  La limite de pile de 24 Ko reste bloquante.
- **Alternative écartée** : garder le plafond bloquant.
- **Conséquences** : une cure d'amaigrissement peut être nécessaire avant de viser la petite puce.
- **On y revient si** : le moteur dépasse 480 000 o, ou un utilisateur demande la petite puce.

## D-251 : le port de garde dit si une opération est arrêtée

- **Statut** : acceptée (2026-12-28, `#490`, choix de l'utilisateur) ; complète D-164 et D-204
- **Contexte** : D-204 interdit de réémettre à vide quand `k` est inatteignable. D-164 veut qu'un
  envoi au-delà du budget attende la fenêtre suivante. Quand il reste moins de `k` gardiens valides,
  certaines opérations peuvent encore atteindre `k` grâce à leurs accusés déjà comptés, d'autres non
  ; le moteur ne pouvait pas les distinguer.
- **Décision** : `CustodyPolicy` gagne `is_retransmit_stopped(op)`, faux par défaut, vrai quand `op`
  ne peut plus atteindre `k`. Une opération arrêtée n'est pas réémise, envois déjà différés compris,
  tant qu'elle le reste ; les autres gardent la fenêtre suivante de D-164.
- **Alternatives écartées** : laisser partir les envois déjà différés (réémission à vide) ; les
  faire tous attendre leur échéance (simulé, un cas : 153 s au lieu de 47 s pour 20 opérations, 624
  s au lieu de 81 s pour 60).
- **Conséquences** : une politique existante reste valable sans changement ; aucun octet du format
  ne change.
- **On y revient si** : une mesure montre qu'un gardien encore valide ne reçoit pas une opération
  jugée arrêtée alors que son accusé l'aurait sécurisée, ou si #625 change la règle d'arrêt.

## D-252 : une écriture bloquée n'accuse personne et ne résiste pas à une suppression

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur, `#521`) ; complète D-234 ; amende D-139
  et D-177
- **Contexte** : une écriture valide placée derrière plus de 12 écritures retirées est bloquée : ni
  citée, ni envoyée (D-234). Une écriture bloquée peut donner une alerte de contradiction à tort, et
  une suppression qui n'en descend pas ne l'efface pas.
- **Décision** :
  - une écriture bloquée ne sert jamais de moitié à une alerte de contradiction ;
  - une suppression non bloquée efface aussi, pour le même élément, les ajouts bloqués dont la date
    est antérieure à la sienne ;
  - l'hôte reçoit un événement qui nomme l'objet, l'écriture et son auteur ; dans un ensemble ou un
    dictionnaire, cette écriture est à refaire. Le nœud ne la refait pas lui-même ;
  - retirer une clé vise tous ses éléments ;
  - l'alerte de contradiction est jugée à la seule arrivée de l'écriture ;
  - « bloquée » se calcule à partir du journal et des retraits connus : deux nœuds qui ont les mêmes
    trouvent le même résultat.
- **Alternatives écartées** : refaire l'écriture sans ordre de l'hôte (un élément supprimé ailleurs
  peut réapparaître) ; relever la limite (un appareil capturé peut toujours la dépasser) ; masquer
  l'écriture bloquée partout (perd une écriture honnête dont l'auteur a disparu).
- **Conséquences** :
  - **prix, contradictions** : une contradiction réelle cachée derrière plus de 12 écritures
    retirées n'est plus signalée. Simulé : 427 contradictions réelles sur
    1 494 ne sont signalées par aucun nœud, contre 23 sans cette
    décision. Le tirage les place exprès derrière de telles piles : ce n'est pas une fréquence
    réelle ;
  - **prix, ajouts** : un ajout bloqué concurrent d'une suppression est perdu, exception à l'ajout
    gagnant. Simulé sur 2 000 histoires construites pour ce cas : 264 ajouts perdus
    dans 184 histoires, sans qu'aucune suppression les ait vus. L'hôte apprend
    quelle écriture est à refaire ;
  - une suppression elle-même bloquée n'efface pas les ajouts bloqués : ils restent dans la valeur
    (10 ajouts dans 10 des 2 000 histoires) ;
  - si l'administrateur qui a signé le retrait est lui-même révoqué à une date d'avant ce retrait,
    un élément effacé par cette règle réapparaît, et une contradiction restée tue n'est pas signalée
    après coup ;
  - à date égale, l'ajout bloqué est gardé : seule une suppression de date strictement postérieure
    l'efface ;
  - une alerte émise par un nœud qui ignorait encore le retrait peut être fausse, et n'est pas
    reprise ensuite ;
  - format et cryptographie inchangés.
- **On y revient si** un hôte utilise des ensembles ou des dictionnaires en service.

## D-255 : ouverture `noise` : demande abandonnée par le plus petit nœud, pertes plus longues que la garde

- **Statut** : acceptée (2026-12-28, `#472`, choix de l'utilisateur) ; complète D-228
- **Contexte** : D-228 ne dit pas ce que le plus petit nœud fait de sa demande restée sans réponse
  quand il accepte un message 3. Et ses chiffres sur les pertes plus longues que la garde, quand les
  deux nœuds émettent, ne valent que pour LoRa, sans que le texte le dise.
- **Décision** : quand il accepte un message 3, le plus petit nœud abandonne lui aussi sa demande,
  si elle attend encore une réponse ; il la garde si elle attend une confirmation. Le code le fait
  déjà ; aucune règle ne change.
- **Mesures** (essais simulés, rejouables : séries `long_series_after_a_given_up_request_on_a_*` de
  `mx-crypto-link`) : demande faite après un abandon, 230 à 300 s de pertes, une trame toutes les
  5 s, voisin qui ne peut plus douter. Quand les deux émettent, ils se sont retrouvés dans tous les
  essais, en 306 s au maximum observé, avec 38 trames illisibles au plus avec 2 min de garde et 2
  avec 5 min (LoRa, 60 graines par cas) ; sur le lien lent, 331 s, 49 et 13 (60 graines par cas).
- **Alternatives écartées** : laisser ces deux points dans le code et ses tests seulement (un
  lecteur de D-228 croirait que le plus petit garde toujours sa demande, et que les chiffres valent
  pour tout lien).
- **On y revient si** : une mesure montre deux nœuds qui ne se retrouvent pas après une demande
  abandonnée, ou si la durée de garde d'une session remplacée change.

## D-256 : `noise` ne devient le mode par défaut qu'après un essai sur radio et sur petite carte

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; amende D-240
- **Contexte** : D-240 fait de `noise` le défaut dès sa livraison. Il est livré sans essai sur une
  vraie radio ni sur une petite carte.
- **Décision** : aucun mode n'est choisi par défaut tant que `noise` n'a pas ouvert un lien et
  synchronisé deux nœuds sur une vraie radio, et tourné sur une petite carte. L'hôte indique
  `noise`, `aead_psk` ou `external`, et un programme du dépôt qui ouvre un lien refuse toujours de
  démarrer sans ce choix.
- **Alternatives écartées** : `noise` par défaut dès la fermeture de `#472` (un mode jamais essayé
  sur le matériel visé s'imposerait à qui n'a rien choisi).
- **Conséquences** : inchangées depuis D-240 : un hôte qui branche un transport sans l'envelopper
  émet en clair.
- **On y revient si** : les deux essais sont faits.

## D-257 : trois agents de code sur la machine de calcul, deux sur le poste de travail

- **Statut** : acceptée (2026-12-28, choix de l'utilisateur) ; amende D-243
- **Contexte** : D-243 fixe deux instances `dev-tdd` au maximum, sans dire si ce nombre vaut pour
  chaque machine. Le travail est réparti entre une machine de calcul et un poste de travail.
- **Décision** : trois agents de code au maximum sur la machine de calcul et deux sur le poste de
  travail, avec une seule vérification lourde (ci.sh complet, mutation, mesure) à la fois sur chaque
  machine. La règle des crates de D-178 ne change pas.
- **Alternative écartée** : garder deux instances au maximum.
- **Conséquences** : `CLAUDE.md` et `AGENTS.md` sont mis à jour.
- **On y revient si** : une machine manque de mémoire, ou des vérifications attendent plus de
  30 min, ou une machine s'ajoute.

## D-258 : pont ROS 2 et liaison C++ après le MVP, sur besoin constaté
- **Statut** : acceptée (2026-12-29, choix de l'utilisateur) ; complète D-136 et D-242
- **Contexte** : après une coupure de 10 min, les outils ROS 2 bien réglés rendent la dernière
  position et toutes les alertes (mesuré en conteneurs, deux participants, un à trois passages, sans
  mx). Ils ne rendent pas les alertes d'avant un redémarrage à bord, ne départagent pas deux
  écritures et acceptent un participant compromis.
- **Décision** : ni pont ROS 2 ni liaison C++ avant le MVP. On les cadre si un utilisateur a l'un de
  ces trois besoins ; sa réponse dit lequel vient en premier.
- **Alternatives écartées** : le pont avant le MVP (`mx-node` ne transmet aucune alerte : il ferait
  moins bien que l'existant) ; y renoncer.
- **Conséquences** : la liaison C++ demandera une décision sur `unsafe`, interdit dans le workspace.
- **On y revient si** un utilisateur constate l'un des trois besoins, ou si l'essai à trois
  participants montre un autre écart.

## D-259 : une `obs` `Flash` va sur le disque à la fin du tour, sans attendre pour partir

- **Statut** : acceptée (2026-12-29, choix de l'utilisateur) ; amende D-225 ; ajout au port `Store`
  au titre de D-051
- **Contexte** : D-225 ne déclenche la validation que pour `state` et `_mx`. Une alerte écrite en
  `obs` `Flash` pouvait rester 30 s hors du disque, et disparaître si l'engin s'arrêtait brutalement
  avant d'avoir vu un voisin.
- **Décision** :
  - une `obs` `Flash`, écrite ici ou reçue, déclenche aussi la validation du tour ;
  - dans un tour sans `state` ni `_mx`, elle est envoyée et publiée sans attendre cette validation,
    faite à la fin du tour ; avec un `state` ou un `_mx`, elle peut attendre, comme toute `obs` ;
  - une validation au plus par tour, quel que soit le nombre d'alertes ;
  - si cette validation échoue, le nœud s'arrête (D-220) ; l'alerte déjà partie ne peut pas être
    reprise ;
  - la demande de validation du port `Store` n'a pas de corps par défaut, comme `remove_obs`
    (D-235) ; le journal en mémoire l'écrit vide.
- **Alternatives écartées** : laisser les alertes à 30 s et conseiller le `state` (chaque
  développeur devrait y penser, et l'alerte attendrait le disque à chaque saut) ; ne valider que les
  alertes écrites ici (un relais qui s'arrête perdrait l'alerte d'un engin déjà détruit) ; un corps
  par défaut vide (un journal qui oublie d'écrire ne se verrait pas).
- **Conséquences** :
  - une coupure pendant le tour ou pendant sa validation peut encore perdre l'alerte du journal
    local ;
  - les autres `obs` gardent la règle de D-225 : 30 s au plus ;
  - environ 41 Ko écrits par validation avec peu d'objets (essai jetable, un passage) : une alerte
    par minute ferait 60 Mo par jour (calculé) ; à remplacer par la mesure de #544 ;
  - un hôte ou un voisin qui marque tout `Flash` ramène une validation par tour.
- **On y revient si** : une mesure sur la carte SD visée montre une validation de plus de 100 ms, ou
  si les alertes d'un usage réel écrivent plus de 1 Go par jour sur un nœud.

## D-260 : l'échange repart dès que le lien revient, sur demande de l'hôte ou à la première opération reçue après un silence

- **Statut** : acceptée (2026-12-30, `#670`) ; avance une petite part de D-053, qui reste en tranche
  11 ; amendée par D-269 et D-271
- **Contexte** : après une coupure, un nœud attend l'échange périodique, jusqu'à 30 s. Mesuré sur
  une machine, sans perte, coupure de 5 s : 23,3 à 23,5 s (4 essais). Un second `LinkUp` relance
  l'échange, mais vide la file d'envoi, l'amorçage et les réponses en attente du lien.
- **Décision** :
  - le moteur reçoit un événement neuf, « le lien est revenu ». Il rouvre aussitôt l'échange avec ce
    voisin et lui envoie l'empreinte du registre, pour que les révocations repartent aussi. Il ne
    jette rien de ce qui attend de partir ;
  - la façade `matrix` l'offre à l'hôte par une fonction qui prend un voisin déclaré. Un voisin
    inconnu ou un nœud arrêté rend une erreur ;
  - sur un lien IP, le moteur fait de même tout seul quand un voisin lui envoie une opération qu'il
    ne refuse pas, après au moins 3 s sans aucune opération de ce voisin ;
  - les messages d'échange et les empreintes de registre ne déclenchent rien : ils circulent aussi
    au repos, et relanceraient l'échange sans fin ;
  - sur un lien radio, la relance automatique est éteinte ; la fonction de l'hôte y reste permise ;
  - une relance au plus par seconde et par lien, demandes de l'hôte comprises. Une demande arrivée
    trop tôt n'est pas perdue : elle est faite à la fin de cette seconde ;
  - le silence et cette seconde se comptent au temps monotone. Aucun réglage n'est ajouté.
- **Alternatives écartées** : un second `LinkUp` (jette des données) ; l'appel de l'hôte seul (il ne
  voit pas toujours le retour) ; la relance automatique seule (sans effet sur un lien muet) ; la
  relance à toute trame reçue (l'empreinte de registre, émise toutes les 30 s, la déclencherait au
  repos) ; un échange toutes les 2 s sur IP (coût sous charge inconnu) ; attendre `mx-link` et la
  tranche 11 (trop tard pour le MVP).
- **Conséquences** :
  - si des opérations passent, le rattrapage commence à la première reçue ; sur un lien muet et sans
    appel de l'hôte, rien ne change : jusqu'à 30 s ;
  - sous pertes, l'échange relancé peut se perdre ; l'échange périodique reste le secours ;
  - un voisin qui écrit moins d'une fois toutes les 3 s relance l'échange à chaque écriture : le
    coût en octets est à mesurer avant la fusion ;
  - qui peut envoyer ou rejouer une opération valide peut provoquer des relances, une par seconde au
    plus et par lien ;
  - aucun format de trame ne change ; mémoire, pile et Flash sont à mesurer en classe 0.
- **On y revient si** : les octets ajoutés dépassent 5 % du trafic d'un scénario mesuré, ou quand
  `mx-link` (D-053) livre l'état des liens.

## D-262 : deux sorties d'un tour échappent à la validation en panne

- **Statut** : acceptée (2026-12-30, `#544`) ; précise D-220 et D-225
- **Contexte** : quand la validation d'un tour échoue, tout ce que ce tour devait sortir est jeté et
  le nœud s'arrête. Deux sorties ne suivent pas cette règle.
- **Décision** :
  - une `obs` écrite par l'hôte lui est rendue tout de suite si aucun `state` n'attend ; elle n'est
    pas reprise si le disque lâche ensuite dans le même tour ;
  - les `Retract` en attente sont rendus dans l'erreur d'arrêt.
- **Alternatives écartées** : retenir toute `obs` jusqu'à la validation ; jeter les `Retract`.
- **Conséquences** :
  - si un `state` arrive plus tard dans le même tour et que la validation échoue, l'hôte peut avoir
    affiché une `obs` que ni son journal ni ses voisins n'ont : les trames de ce tour sont jetées ;
  - dans un tour sans `state`, les `obs` sont émises avant la validation (D-225, D-259) : les
    voisins peuvent donc avoir une `obs` que le journal local n'a pas.
- **On y revient si** : un essai ou un hôte constate un tort causé par une `obs` affichée qui manque
  au journal ; ou un hôte ne peut rien faire des `Retract` rendus dans l'erreur d'arrêt.

## D-263 : les études closes et les anciens cadrages quittent `main`, le tag les garde

- **Statut** : acceptée (2026-12-30) ; amende D-124, D-143, D-148 et D-154
- **Contexte** : 26 documents clos (501 Ko, un quart de `docs/`) restent dans `main`, et
  `CLAUDE.md` en fait lire deux à chaque cadrage. D-124 garde `docs/questions/` tel quel, D-148
  garde la source externe dans le dossier de son étude, D-154 garde la veille du 2026-12-17.
- **Décision** :
  - le tag `archive-docs-2026-12` est posé sur un commit de `main` qui contient ces documents,
    avant leur retrait ; il n'est ni déplacé ni supprimé ;
  - `docs/questions/`, `docs/recherche/etude-faisabilite-t4/`,
    `docs/recherche/veille-axes-innovation-2026-12-17/` et six notes de `docs/recherche/` sont
    retirés de `main` ; leur texte d'origine est celui du tag ;
  - `docs/recherche/README.md` donne pour chacun l'ancien chemin, le sujet, les décisions qui le
    citent et le lien vers le tag ;
  - les chemins cités dans les décisions plus anciennes ne sont pas réécrits (D-112) : l'index les
    résout.
- **Alternative écartée** : un dossier `docs/archive/` (les recherches des agents tombent encore
  dessus) ; une branche d'archive (elle peut bouger) ; un dépôt ou dossier privé (liens cassés
  depuis un dépôt public) ; réécrire l'historique git.
- **Conséquences** : `main` perd 501 Ko ; le clone et la CI ne changent pas. `CLAUDE.md`,
  `LIMITES.md`, `SECURITE.md` et le questionnaire P19 renvoient à l'index ou au tag. La session
  « Business Model » demandée par D-143 est reportée après le premier produit utilisable.
- **On y revient si** : un agent ou un lecteur a besoin d'un document archivé dans deux cadrages de
  suite ; ou le tag ne s'ouvre plus.

## D-265 : `mx-ports` reçoit un port `SessionTransport` pour les liens à session

- **Statut** : acceptée (2026-12-30, `#676`) ; ajout au port gelé (D-031, D-045, D-051) ;
  complétée par D-268 et D-276
- **Contexte** : en mode `noise`, un lien ne peut rien porter avant la fin de la poignée de main.
  `Transport` ne sait pas dire quand une session s'ouvre, change ou se ferme ; la façade `matrix` ne
  peut donc pas employer `NoiseLink`.
- **Décision** :
  - un port `SessionTransport`, qui étend `Transport`, dit si la session est ouverte, fait avancer
    la poignée de main, rend les changements (ouverte, remplacée, fermée) et s'il reste à lire ;
  - il n'a aucune méthode par défaut ; faire avancer la poignée de main peut rendre une erreur ;
  - `Transport` ne change pas.
- **Alternatives écartées** : des méthodes par défaut sur `Transport` (une enveloppe les perdrait
  sans erreur) ; des événements remis par l'hôte (les lectures ont lieu dans `step`) ; le port dans
  `mx-crypto-link` (`matrix` dépendrait de ce crate).
- **Conséquences** : un hôte en clé partagée ou en `external` ne change rien ; une enveloppe d'un
  lien à session doit écrire toutes les méthodes.
- **On y revient si** : un second lien à session ne tient pas dans ces méthodes, ou si le
  renouvellement (`#474`) en demande une autre.

## D-266 : attente de renvoi d'une requête de réconciliation, plafonnée et réglable (#629)

- **Statut** : acceptée (utilisateur, 2026-12-30, `#629`) ; amende D-190 (délai de 2 s à 120 s)
- **Contexte** : l'attente doublait jusqu'à 120 s sur tous les liens. Sous pertes, un lien restait
  vide : rattrapage de 2 000 `obs` en 6 702 s simulées à 9,6 kbit/s et 30 % de pertes, 386 s sur un
  lien IP à 10 %. Mesures : `docs/RESULTATS.md`, section `#629`.
- **Décision** : avec un aller-retour mesuré, le premier délai est 4 fois l'aller-retour, au moins
  `sync_resend_min` (500 ms ; 2 s en classe 0), et l'attente doublée ne dépasse pas
  `sync_resend_max_backoff` (4) fois ce délai. Les deux sont réglables. Sans mesure, départ à 2 s.
  Restent fixes : 120 s au plus, quatre renvois au plus. Le format des trames ne change pas. Après
  une requête renvoyée puis répondue, l'attente allongée reste en vigueur jusqu'à la mesure
  suivante.
- **Alternative écartée** : minimum à 200 ms (76 s au lieu de 115 s en IP à 10 %, mais +61 %
  d'octets au lieu de +23 % sur 10 entités) ; minimum à 2 s (331 s) ; facteurs 2 et 3 (6 à 18 %
  plus rapides à 30 % de pertes avec un minimum de 2 s, mais revue 2 plus lente ou plus de trames
  refusées) ; plafond fixe de 10 s (ralentit S1).
- **Conséquences** : rattrapages plus courts ; revue 5 (1 kbit/s) plus lente, 155 → 210 s, avec des
  trames refusées ; plus d'octets sur certains liens. Patience totale avant abandon d'une requête :
  15 fois le premier délai au lieu de 31, 20 au plus quand l'attente était déjà allongée par la
  requête précédente. Un lien dont l'aller-retour saute subit des renvois inutiles. La limite de
  quatre renvois vaut par requête, pas par session, comme avant : un voisin qui répond juste avant
  l'abandon garde une session ouverte et obtient 1 803 trames par heure au lieu de 37 ; un voisin
  qui répond à tout en 100 ms en obtient déjà 36 000.
- **On y revient si** : sur un lien réel, les octets d'un rattrapage dépassent de plus d'un quart
  ceux obtenus à 2 s ; ou des sessions sont abandonnées alors que le pair répond.

## D-267 : une `05` de plus par période quand un envoi de `_mx` vient d'être accordé

- **Statut** : acceptée (2026-12-30, choix de l'utilisateur, `#670`) ; amende D-195 et D-200 ;
  amendée par D-270
- **Contexte** : au retour d'un lien (D-260), l'hôte d'un côté envoie sa `05`. Le voisin, s'il a
  émis la sienne depuis moins d'une période, se taisait : l'appelant ne voyait pas l'écart et son
  `_mx` attendait la prochaine annonce. Mesuré sur deux moteurs, sans perte à latence nulle,
  période de 30 s : une clé révoquée pendant une coupure commencée à 40 ou 100 s arrivait 15 s
  après le retour.
- **Décision** : un nœud répond à une empreinte au plus une fois par lien et par période, plus une
  fois quand un envoi du registre vient d'être accordé parce que les registres diffèrent. Une
  feuille répond de même, sans rien envoyer. Une `sync_period` nulle n'ouvre pas cette réponse de
  plus. Les envois de `_mx` gardent leur espacement (D-200).
- **Alternatives écartées** : répondre à toute empreinte différente (sans borne) ; ne rien changer
  (la révocation attend jusqu'à une période) ; lever aussi l'espacement des envois de `_mx` au
  retour (la seule borne à ce trafic est l'espacement que tient celui qui envoie `_mx`, et un
  voisin pourrait alors la faire sauter).
- **Conséquences** :
  - la même mesure donne 0 s après le retour ;
  - sur des registres égaux, rien ne change et l'échange s'éteint comme avant ; sur des registres
    différents, chaque réponse de plus consomme un envoi accordé, et ceux-ci restent séparés d'une
    période puis s'espacent : les réponses à un voisin qui diffère restent bornées par cet
    espacement ;
  - mesuré sur une heure et des registres qui diffèrent durablement : 128 `05` au lieu de 120,
    21 234 o au lieu de 20 954 par nœud (+1,3 %) ; au repos, registres égaux : inchangé ;
  - un second écart proche du premier attend encore l'espacement : 8 s avec un seul appel, une
    période entière si les deux côtés appellent ;
  - si un seul sens était coupé, l'attente ne se limite pas à une période : l'émetteur, qui
    recevait encore les `05` du voisin, a usé ses envois dans le vide et leur espacement s'est
    allongé, jusqu'à `sync_period_max`. Mesuré en simulation : 30 s après 45 s de coupure, 390 s
    après 10 min, malgré l'appel ;
  - l'essai `a_revocation_written_during_a_cut_crosses_as_soon_as_one_side_reports_the_return`
    (`cargo test -p mx-engine --test engine a_revocation_written`) reproduit le 0 s ; les autres
    chiffres viennent d'essais jetables, non gardés dans le dépôt ;
  - le format sur le fil ne change pas.
- **On y revient si** : le délai d'un second écart proche gêne un usage réel, ou les `05` d'un
  écart durable pèsent plus de 5 % du trafic d'un scénario mesuré.

## D-254 : un lien annonce à la façade les octets qu'il a émis
- **Statut** : acceptée (2026-12-28, choix de l'utilisateur, `#637`) ; complète D-193, D-196 et
  D-198 ; ajout au port `Transport` au titre de D-051
- **Contexte** : le moteur borne les octets en vol quand un lien lui dit ce qu'il a émis
  (`Event::LinkReady`). La façade garde le transport pour elle et le port ne sait pas le dire : le
  crédit y est donc coupé, et le budget de trame est le même pour tous les voisins.
- **Décision** :
  - le port `Transport` gagne `poll_released(now)`, qui rend un voisin et le nombre d'octets de
    trames mx émis pour lui depuis l'appel précédent, surcoûts déduits ; rien par défaut ;
  - la façade l'interroge à chaque pas et en fait des `LinkReady` ;
  - le crédit reste coupé par défaut. L'hôte l'active voisin par voisin, seulement sur un lien qui
    annonce ses octets ; il règle de même le budget de trame de chaque voisin ;
  - un transport qui en enveloppe un autre transmet l'annonce ; toute trame remise finit par être
    comptée, refusée ou perdue comprise.
- **Alternatives écartées** : un appel fait par l'hôte (chacun devrait partager le transport avec la
  façade, et l'oublier bloque le lien) ; régler seulement le budget par voisin (une radio saturée
  continue de perdre des alertes).
- **Revient sur** : D-193 écartait de changer le trait `Transport`, l'événement `Event::LinkReady`
  du moteur suffisant. Il ne suffit pas à la façade, qui garde le transport pour elle.
- **Conséquences** : un transport existant reste valable sans changement. Activer le crédit sur un
  lien qui n'annonce rien le bloque : le mode d'emploi le dit. Sur un réseau IP sans débit déclaré,
  rien ne change. Aucun octet du format ne change. Sur `NoiseLink`, le premier `poll_released`
  précède le premier retrait d'événement : les octets remis avant un remplacement restent alors
  annoncés.
- **On y revient si** : un lien réel n'annonce pas ses octets de façon fiable.

## D-268 : renouvellement des sessions `noise` par une règle locale, sans changer le format

- **Statut** : acceptée (2026-12-30, choix de l'utilisateur, `#474`) ; amende D-197 et D-228
  (garde de l'ancienne session) ; complète D-265
- **Contexte** : D-197 demande une nouvelle poignée de main au redémarrage d'un voisin et au plus
  tard toutes les 24 h. Aucun octet ne distingue les deux.
- **Décision** :
  - le plus petit `NodeId` demande une nouvelle poignée de main à 24 h (réglable), l'autre en
    secours 30 min plus tard. Après un abandon, nouvel essai 1 h plus tard ; l'ancienne session
    reste utilisable. Aucune rafale. Les échéances se comptent au temps monotone ;
  - remplacer une session âgée d'au moins (durée réglée − 10 min) est un renouvellement :
    événement distinct, ni `LinkDown` ni `LinkUp`, crédit gardé ; l'hôte signale au moteur le
    retour du lien (`Event::LinkRestored`, D-260), qui relance l'échange sans rien jeter. Avant,
    c'est un redémarrage, relayé comme aujourd'hui. Aucun octet du format ne change ;
  - après la première trame de données reçue sous la nouvelle session, l'ancienne reste lisible
    10 s (réglable), 5 min au plus. Rien n'est émis sous elle.
- **Limites acceptées** : un voisin redémarré après 23 h 50 n'est pas signalé par `LinkDown` ; un
  `LinkDown` rare en trop juste après un renouvellement ; sur un lien lent avec pertes, la relance
  peut retarder une révocation d'une période (`sync_period`) ; au-delà de 10 s d'écart de retard,
  des trames se perdent au renouvellement ; sans réponse du voisin, une clé sert sans limite de
  durée.
- **Alternatives écartées** : un octet dans le message 3 (change le format) ; tout relayer (coupure
  à chaque renouvellement) ; la règle sans relance (jusqu'à une période d'attente après un
  redémarrage) ; garde de 30 s ; échéance sur l'horloge murale.
- **Conséquences** :
  - un hôte qui n'appelle pas le retour du lien ne perd rien mais attend après un redémarrage tardif
    du voisin : jusqu'à 113 s en classe 0 et 23 s par défaut, sans perte (simulés, essai jetable) ;
  - aucune valeur perdue par la règle sur 8 784 essais comparés (simulés, essai jetable) ;
  - sous pertes, le rattrapage après un redémarrage reste plus lent que par un relais complet ;
  - pour D-255, l'ancienne session reste lisible 10 s après la première trame de données de la
    nouvelle au lieu de s'arrêter à cette trame, 5 min au plus en tout, et les séries
    `long_series_after_a_given_up_request_on_a_*` rejouées avec cette règle redonnent ses chiffres.
- **On y revient si** : une valeur se perd par la règle ou la relance ; le délai après redémarrage
  sous pertes gêne un usage ; un contrôle doit voir chaque redémarrage ; un lien réel désordonne de
  plus de 10 s ; avant un changement de format.

## D-269 : la relance automatique suit le rythme du voisin et renvoie la requête au lieu de la remplacer

- **Statut** : acceptée (2026-12-30, choix de l'utilisateur, `#670`) ; amende D-260. Exception à la
  relance reportée ajoutée le 2026-12-31, choix de l'utilisateur ; amendée par D-271
- **Contexte** : D-260 relance l'échange après 3 s sans opération du voisin, et chaque relance ouvre
  une session neuve. Essai préalable jetable, simulé : ce seuil fixe ajoute jusqu'à 154 % d'octets
  et laisse 267 essais sur 4 320 sans reprise.
- **Décision** :
  - la relance automatique demande un silence d'au moins 3 s et d'au moins deux fois le plus grand
    des deux derniers écarts d'une seconde ou plus entre les opérations du voisin (tant qu'aucun
    n'est connu : 3 s). L'attente depuis l'ouverture du lien n'est pas un écart ;
  - une trame qui ne peut pas être vérifiée, faute d'une référence (nom, parent) ou de son auteur,
    ne compte pas comme entendue. Une opération vérifiée dont des parents manquent compte ;
  - la relance automatique ne remplace pas une requête partie restée sans réponse : elle la
    renvoie, dans les quatre renvois de D-266. Une exception, quand la borne d'une par seconde l'a
    reportée : une requête partie après la réception qui l'a demandée, dans une session à laquelle
    le voisin a déjà répondu, n'est pas renvoyée et suit sa seule échéance. L'appel de l'hôte, lui,
    ne change pas ;
  - le reste de D-260 ne change pas.
- **Alternatives écartées** (chiffres simulés d'un essai jetable) : le seuil fixe de 3 s (jusqu'à
  +154 % d'octets, 267 essais sur 4 320 sans reprise) ; le renvoi de la requête sans tenir compte du
  rythme (jusqu'à +109 % d'octets) ; aucune relance automatique.
- **Conséquences** :
  - un voisin qui écrit à rythme régulier ne relance plus rien une fois un écart connu ;
  - limites acceptées : le gain est plus faible sous pertes ; un voisin qui écrit toutes les 30 s en
    profite peu ; pour une coupure unique, la médiane du délai de reprise est plus lente que sans
    relance dans quelques cas (6 sur 144 à l'essai préalable, 4 sur le code retenu) ;
  - pour deux coupures rapprochées, l'écart de la première sert encore de référence : la médiane est
    plus lente que sans relance dans 10 cas sur 48 (exemple : 6,0 s sans, 18,1 s avec, pour un
    maximum plus bas) ;
  - la requête renvoyée porte l'empreinte `Flash` du moment où elle a été faite : une alerte `Flash`
    écrite ensuite, pendant la coupure, peut attendre l'échange périodique. Essai jetable, simulé,
    60 phases : après 5 s de coupure, médiane 0,7 s et maximum 29,2 s (`main` 14,9 et 29,7) ; après
    20 s, 14,4 et 29,2 s. Aucune phase n'est plus lente que sur `main`. L'essai
    `an_alert_written_after_the_lost_request_waits_for_the_periodic_exchange`
    (`cargo test -p mx-engine --test engine an_alert_written`) fixe ce comportement ;
  - qui peut envoyer ou rejouer une opération valide peut provoquer des relances, une par seconde au
    plus et par lien ; en régime établi une toutes les 5 s, 720 par heure au plus. À l'ouverture
    d'un lien, elles peuvent être plus rapprochées (à 3, 6 puis 11 s) ;
  - l'exception évite des doublons à l'hôte qui appelle dès le retour : à 384 kbit/s après 10 min,
    âge médian de la position de 4,0 s au lieu de 5,2 (simulé) ; au-delà d'un aller d'environ
    0,5 s, la requête part avant la réception et le doublon reste ;
  - sous 5 à 10 % de pertes, sans appel, le rattrapage médian de la trace après 10 min est plus
    lent de 0,3 à 0,7 s, pour un pire égal ou meilleur (simulé) ;
  - aucun format de trame ne change ; pour la mémoire, la pile et la Flash en classe 0, voir les
    mesures de `docs/RESULTATS.md`.
- **On y revient si** : les octets ajoutés dépassent 5 % du trafic d'un scénario mesuré, une alerte
  `Flash` d'un usage réel attend l'échange périodique après une coupure, ou quand `mx-link` (D-053)
  livre l'état des liens.

## D-270 : une feuille répare un écart de registre en envoyant tout `_mx`

- **Statut** : acceptée (2026-12-30, choix de l'utilisateur, `#521`) ; amende D-165, D-195 et D-267
- **Contexte** : une feuille n'envoyait jamais `_mx` sur écart d'empreinte. Une révocation, un
  enrôlement, un octroi ou un retrait d'accès qu'elle seule tenait n'atteignait alors jamais un
  voisin qui l'avait manqué : simulé sur deux moteurs, le voisin acceptait encore la clé révoquée
  après 24 h. Cela valait aussi pour les opérations que la feuille avait signées elle-même.
- **Décision** : le registre fait exception à D-165. Une feuille n'envoie toujours rien des autres à
  la réception ni sur demande, mais quand l'empreinte `05` d'un voisin diffère de la sienne, ou
  après épuisement de ses relances d'empreinte, elle envoie les opérations `_mx` stockées, comme un
  nœud complet et avec le même espacement (D-200, D-267). Une feuille répond donc à une empreinte
  comme dit D-267, puis envoie `_mx`. Dans D-195, « un nœud feuille ne relaie jamais » se lit « à la
  réception ».
- **Alternatives écartées** : envoyer les seules opérations de la feuille, ou les seules
  révocations : un voisin qui a aussi manqué l'enrôlement parent ne reçoit alors rien, et l'écart
  ne se résorbe pas (simulé, 0 graine sur 30).
- **Conséquences** :
  - à registres égaux, rien ne change ; le format sur le fil ne change pas ;
  - en classe 0, le moteur gagne 708 o de Flash (446 288 → 446 996 o) ;
  - en cas d'écart, la feuille envoie tout le registre et non la seule opération manquante : air et
    batterie, au plus un envoi par lien et par période, puis espacés. L'envoi d'amorçage, à
    l'ouverture du lien, est hors compte (D-200) : une réouverture de lien avec un écart peut donc
    coûter un envoi du registre de plus, la même règle que pour un nœud complet ;
  - un voisin qui écarte ce qu'il reçoit garde les registres différents : la relance ne s'arrête
    pas, elle s'espace jusqu'à `sync_period_max` ;
  - limites : un parent perdu en route n'est pas servi à la demande quand il est d'un autre auteur,
    il attend l'envoi complet suivant ; une feuille ne relaie pas à la réception, donc deux sauts de
    feuilles coûtent une période.
- **On y revient si** : les envois de `_mx` d'une feuille pèsent plus de 5 % du trafic d'un scénario
  mesuré, ou une révocation tarde plus d'une période dans une chaîne de feuilles d'un usage réel.

## D-271 : après une relance automatique, une requête devenue vieille d'une alerte est remplacée

- **Statut** : acceptée (2026-12-31, choix du mainteneur, `#564`) ; amende D-260 et D-269
- **Contexte** : la relance automatique renvoie telle quelle la requête restée sans réponse (D-269).
  Si une alerte `Flash` a été écrite ou reçue depuis sa construction, son empreinte ne la contient
  pas, et l'alerte attend l'échange périodique. Simulé, sans perte, coupure de 5 ou 20 s, voisin qui
  écrit chaque seconde : jusqu'à 29,2 s après le retour.
- **Décision** :
  - à une relance automatique, si une opération `Flash` a été écrite par le nœud ou insérée à la
    réception depuis la construction de la requête en attente, le moteur ouvre une session neuve au
    lieu de renvoyer l'ancienne ;
  - cela vaut aussi quand les quatre renvois de D-266 sont épuisés, et pour la requête que
    l'exception de D-269 retiendrait (partie après la réception qui a demandé la relance, dans une
    session à laquelle le voisin a déjà répondu) : l'alerte l'emporte sur l'exception ;
  - une session que ce remplacement a ouverte n'est plus remplacée à son tour, même après une
    réponse du voisin : ses requêtes sont renvoyées dans les quatre renvois de D-266, ou retenues
    par l'exception de D-269. Une session ouverte autrement (échéance périodique, appel de l'hôte,
    relance sans requête en attente) peut être remplacée de nouveau ;
  - sinon rien ne change : la requête est renvoyée dans les quatre renvois de D-266, ou retenue par
    l'exception de D-269 ;
  - une requête encore en file n'est pas touchée ; une opération rejouée ou déjà connue ne compte
    pas ;
  - l'appel `LinkRestored` de l'hôte ne change pas (il ouvre déjà une session neuve).
- **Alternatives écartées** (chiffres de l'étude, simulés) : une session neuve après la réponse de
  la requête renvoyée (même effet sur IP, rien sur un aller long, plus d'octets émis) ; remplacer
  toujours (écarté dans `#670`) ; le renvoi borné de l'alerte (ne couvre pas une alerte écrite plus
  de 8 s avant le retour ; reste ouvert pour les pertes) ; ne protéger la session neuve que jusqu'à
  la première réponse du voisin, borner à deux remplacements entre deux réponses, ou ne remplacer
  qu'une requête en retard ou restée sans réponse : chacun laissait des cas sans reprise.
- **Conséquences** :
  - une réponse à la requête remplacée est ignorée ;
  - des alertes en salves des deux côtés et des coupures répétées peuvent retarder les autres
    données : à 2 s d'aller, le pire essayé passe de 121 à 864 s ; à 3 s, 4 arrivées sur 24
    manquent encore après 50 min, contre 2 sans la règle. Après une seule coupure à 8 s d'aller, le
    pire passe de 394 à 320 s ;
  - restent à l'échange périodique : un voisin muet, un lien radio ou non déclaré (pas de relance),
    une requête encore en file quand l'alerte est écrite (si elle part ensuite, la relance suivante
    la remplace), une seconde alerte perdue pendant que la session ouverte par la règle attend sa
    réponse, et une alerte perdue hors coupure ;
  - le format sur le fil ne change pas ; aucun réglage ; mesures dans `docs/RESULTATS.md`.
- **On y revient si** : sur un lien réel, des alertes en salves retardent les autres données bien
  plus que sans la règle, ou quand `mx-link` livre l'état des liens (D-053).

## D-272 : renvoi borné d'une alerte `Flash`, sans accusé

- **Statut** : acceptée (2026-12-31, choix du mainteneur, `#564`) ; amende D-195
- **Contexte** : une alerte `Flash` part une fois par lien, et son relais (D-195) n'est ni acquitté
  ni réémis. Perdue hors coupure, elle attend la réconciliation, que D-271 n'accélère pas. Simulé,
  10 % de pertes isolées, deux nœuds : p99 de 25,5 s.
- **Décision** :
  - sur un lien où le renvoi est actif, une opération `Flash` hors `_mx`, écrite par le nœud ou
    relayée par lui, est renvoyée au plus deux fois, 3 s et 8 s après son premier envoi sur ce lien,
    sans attendre d'accusé ;
  - c'est un réglage par lien, à part du relais `Flash` : coupé par défaut dans le moteur, activé
    par la façade vers tout voisin, même si la nature du lien n'est pas déclarée ; l'hôte peut le
    couper pour un voisin ;
  - au plus 32 alertes attendent un renvoi par lien ; au-delà, l'alerte n'est pas renvoyée, attend
    la réconciliation, et un compteur le montre à l'hôte ;
  - un renvoi reste dans le budget du lien et passe après toute donnée `Flash` ou `Immediate` en
    attente dans le moteur ; un seul renvoi à la fois est en file par lien ; sans crédit de lien,
    l'ordre est celui du transport ;
  - une alerte remplacée par une version plus récente du même objet, révoquée ou devenue interdite
    n'est plus renvoyée ; une opération que la garde renvoie déjà à ce voisin non plus ;
  - un nœud feuille ne renvoie que ses propres alertes (D-165) ; `LinkDown` vide l'attente du lien.
  - le port `Scheduler` gagne `next_frame_claimed`, obligatoire : vrai si la trame suivante revient
    d'abord à ce qui est déjà en file.
- **Alternatives écartées** : radio seulement (un hôte qui ne déclare pas ses liens n'y gagne
  rien) ; accuser chaque alerte (octets et état par voisin) ; raccourcir la réconciliation (coûte
  aussi au repos).
- **Conséquences** : une alerte peut arriver deux ou trois fois, `OpId` l'absorbe et l'hôte n'en
  voit qu'une ; après une coupure, une alerte écrite plus de 8 s avant le retour ne compte que sur
  la relance (D-271) ou la réconciliation ; le format sur le fil ne change pas.
- **On y revient si** : une mesure réelle ne montre pas de gain net ; sans perte, une rafale de 50
  alertes allonge de plus de 2 s le pire retard des autres données à 9 600 bit/s (simulé : +1,8 s) ;
  ou un délai de moins de 3 s est exigé sur IP.

## D-273 : contenu du MVP, complété pour les drones et les robots

- **Statut** : acceptée (2026-12-31, choix de l'utilisateur) ; amende D-242
- **Contexte** : les premiers utilisateurs visés ont des drones ou des robots sous Linux. `mx-node`
  ne parle que TAK, une machine exclue lit encore les données neuves, et une position met de moins
  d'une seconde à une minute pour traverser trois liens (mesuré en conteneurs, une seule machine).
- **Décision** : entrent dans le MVP
  - une entrée et une sortie en texte JSON dans `mx-node` (#714) ;
  - une clé par machine, créée sur elle, le lien coupé à l'exclusion, deux clés d'administration dès
    le départ (#473, #672, #676) ;
  - le relais immédiat de la dernière position sur IP (#573) ;
  - la réception sûre du registre en classe 0 (#704), le moteur sans les tris de `core` (#715), la
    recherche de défauts au hasard (#716), la position binaire de l'exemple (#670), un avis avant
    qu'un nœud soit plein (#583) ;
  - `mx-node` prêt à télécharger, sans compiler (#718) ;
  - en dernier : `MemStore` allégé (#583), le rattrapage en petites trames (#489), les trames de
    contrôle doublées sur un lien très mauvais (#492).
  Le reste de D-242 ne change pas.
- **Alternatives écartées** : livrer sans ces points (2 à 4 jours de moins, estimés) ; effacer de
  vieilles données dès le MVP.
- **Conséquences** : environ dix PR de plus ; l'effacement signé (#583) et la reprise des
  révocations d'un journal abîmé (#595) passent après le MVP.
- **On y revient si** : le délai devient trop long ; les points « en dernier » sortent d'abord.

## D-275 : les trames restent hors du gel, et un nœud annonce celles qu'il comprend

- **Statut** : acceptée (2026-12-31, choix de l'utilisateur, #611) ; complète D-130 et D-242
- **Contexte** : `format-v1.0` fige les données signées. Les trames, l'emballage entre deux voisins,
  peuvent encore gagner en taille.
- **Décision** : le tag ne fige pas les trames. Un nœud annonce à son voisin les versions de trames
  qu'il comprend ; chacun n'envoie que ce que l'autre comprend, et le plus ancien jeu commun en cas
  de doute.
- **Alternatives écartées** : figer les trames avec le format.
- **Conséquences** : la forme de l'annonce, sa taille et sa protection sont à concevoir et à montrer
  avant le code (#611) ; deux versions du produit restent compatibles tant que ce jeu commun existe.
- **On y revient si** : un autre logiciel que mx doit parler directement ces trames.

## D-276 : `SessionTransport` ferme et rouvre le lien d'un voisin

- **Statut** : acceptée (2027-01-01, choix de l'utilisateur, `#473`) ; complète D-265 ; ajout au
  port gelé (D-031, D-045, D-051)
- **Contexte** : l'hôte n'a aucun moyen de couper la session de lien d'un voisin révoqué : sans lui,
  le lien resterait ouvert ou se rouvrirait de lui-même.
- **Décision** :
  - le port `SessionTransport` ferme aussi le lien d'un voisin et le rouvre ;
  - fermé, un lien oublie ses clés de session, n'émet rien et jette ce qu'il reçoit, demandes
    d'ouverture comprises, jusqu'à ce que l'hôte le rouvre ;
  - une fermeture demandée par l'hôte ne rend pas de changement : l'hôte remet lui-même `LinkDown` ;
  - aucune méthode par défaut ; fermer et rouvrir ne rendent pas d'erreur ; `Transport` ne change
    pas.
- **Alternatives écartées** : remettre seulement `LinkDown` au moteur (la session et ses clés
  resteraient, et le lien répondrait encore) ; détruire le lien et en créer un autre (la façade
  possède le transport et ne sait pas le refaire).
- **Conséquences** : une enveloppe d'un lien à session doit écrire aussi ces deux méthodes ; l'autre
  machine n'est pas prévenue d'une fermeture ; sans effet en clé partagée ou en `external`, où il
  n'y a pas de session. Le port ne décide pas quand fermer : une révocation ne ferme un lien que si
  l'hôte appelle cette méthode (`#473`). L'effacement des clés a les limites déjà dites dans
  `docs/SECURITE.md`.
- **On y revient si** : un second lien à session ne tient pas dans ces méthodes, ou si l'autre
  machine doit être prévenue d'une fermeture.

## D-277 : `mx-node` range au journal les opérations de son fichier des droits

- **Statut** : acceptée (2027-01-01, choix du mainteneur, `#672`) ; complète D-174 et D-195
- **Contexte** : données au seul registre, ces opérations n'étaient pas transmises aux voisins ;
  ajouter un nœud imposait de changer le fichier des droits de tous les autres.
- **Décision** : au démarrage, `mx-node` range au journal les opérations du fichier des droits qui y
  manquent, les valide, puis assemble le nœud ; une panne empêche le démarrage. Le moteur les
  transmet comme toute autre opération.
- **Alternative écartée** : recopier le même fichier sur tous les nœuds à chaque ajout.
- **Conséquences** : un nœud neuf se fait connaître par son propre fichier. Effacer une ligne d'un
  fichier, ou un nœud de ce fichier, ne retire plus aucun droit : seuls un retrait signé du droit ou
  une révocation de la clé le font, et ils sont définitifs. Des fichiers différents d'un nœud à
  l'autre s'additionnent.
- **On y revient si** : un usage demande d'écarter un nœud sans clé d'administration.

## D-278 : un renvoi répété du registre part au rythme d'un nœud de classe 0

- **Statut** : acceptée (2027-01-01, choix de l'utilisateur, `#704`) ; amende D-195 et D-200 ;
  cadence ramenée à 15 par seconde le 2027-01-02, choix de l'utilisateur
- **Contexte** : un nœud de classe 0 vérifie 3 signatures d'emblée puis 33 par seconde, et garde 16
  trames en attente. Un registre de quelques dizaines d'opérations envoyé d'un trait déborde cette
  file, et ce sont toujours les mêmes opérations qui tombent : elles n'arrivaient jamais (simulé).
- **Décision** : les envois de `_mx` de sortie d'amorçage et le premier renvoi d'un écart partent à
  pleine vitesse. À partir du deuxième renvoi du même écart, les opérations sont mises en file à 15
  par seconde, rafale de 3, sans réglage public ; `next_deadline` annonce la suite. La
  reconnaissance d'une opération déjà appliquée coûte un tiers de jeton de vérification.
  L'espacement entre envois ne change pas et se compte toujours depuis la sortie de file du
  précédent. Pendant un envoi cadencé, le renvoi d'une alerte `Flash` (D-272) ne l'attend pas, et
  aucune réconciliation ne s'ouvre sur ce lien : l'envoi dure le nombre d'opérations divisé par 15,
  en secondes.
- **Alternatives écartées** : cadencer dès le premier envoi (une alerte `Flash` écrite pendant
  l'amorçage attend la fin de l'envoi, jusqu'à 6,7 s pour 200 opérations, et 400 opérations entre
  nœuds ordinaires à 10 Mbit/s passent de 0,1 s à 6 s) ; cadencer dès le premier renvoi (médiane
  d'un nœud neuf ramenée à environ 1 min sans perte et avec un voisin, 160 s sur la série complète ;
  un premier renvoi sur un écart ordinaire serait ralenti). Ces deux essais ont été simulés à 30 par
  seconde, la reconnaissance à un seizième de jeton.
- **Cadence et prix d'une reconnaissance** (simulé ; 50 et 200 opérations, graines 101 à 110, 240
  passes par cas) : la reconnaissance d'une opération coûte un tiers de jeton et l'envoi part à 15
  par seconde (nœud neuf : médiane 320 s, pire 1 120 s ; 240/240, comme la révocation manquante).
  Écartés : un tiers et 30 par seconde (nœud neuf 180/240, révocation 195/240, échecs à 4 voisins) ;
  un quart de jeton et 20 par seconde (médiane 310 s, pire 880 s, 240/240, et une révocation
  manquante en moins de 10 s dans 121 passes sur 240 au lieu de 94, avec le même 9e décile et le
  même pire, mais moins de marge sur le coût mesuré sur x86, rien sur une carte) ; un quart et 30
  par seconde (à 4 voisins seulement, 120 passes : médiane 4 365 s, pire 15 600 s, 120/120).
- **Conséquences** : un nœud neuf de classe 0 reçoit tout le registre, mais en 320 s de médiane (220
  s pour 32 opérations) et 1 120 s au pire (simulé) : il attend surtout le premier renvoi, déclenché
  par sa propre empreinte, qu'il n'émet qu'à sa `sync_period` de 120 s. Une révocation manquante
  n'arrive en moins de 10 s que dans 94 passes sur 240, pire 430 s : les autres attendent un renvoi,
  selon le nombre de voisins, la taille du registre et le débit (`docs/RESULTATS.md`, `#704`).
- **On y revient si** : ce délai gêne un déploiement, ou si un voisin plus lent que la classe 0
  doit recevoir le registre.
