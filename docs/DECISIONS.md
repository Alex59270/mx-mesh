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

- **Statut** : acceptée (questions/01, Q7)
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

- **Statut** : acceptée (questions/01, Q7) ; précisée par D-022 (temps Unix en paramètre)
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

- **Statut** : acceptée (questions/01, Q7), corrigée par D-030 (`ed25519-dalek` 3.x au lieu
  de 2.x)
- **Décision** :
  - `minicbor` : encodeur bas niveau, contrôle total du format (D-004) ;
  - `blake3` (officielle) ;
  - `ed25519-dalek` 3.x (D-030) avec `verify_strict` et vérification groupée (D-024) ;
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

---

## D-017 : `mx-core` réunit les types du domaine et leur codec ; le codec n'est plus un port

- **Statut** : acceptée (questions/01, Q2, option C ; recommandation de l'architecte non
  suivie)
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

- **Statut** : acceptée (questions/01, Q3)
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

- **Statut** : proposée (questions/01, tranché sans question ; répond à la demande d'une
  « Envelope versionnée »)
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

- **Statut** : acceptée (questions/01, Q3 ; P-4 acceptée, étendue aux preuves)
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

- **Statut** : proposée (questions/01, tranché sans question ; répond à « même valeur, mêmes
  octets quel que soit l'ordre d'insertion »)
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

- **Statut** : proposée (questions/01, tranché sans question ; précise D-008)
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

- **Statut** : proposée (questions/01, tranché sans question)
- **Décision** : classes `obs` = 0, `state` = 1, `order` = 2 ; priorités `Routine` = 0,
  `Immediate` = 1, `Flash` = 2. Tout code inconnu est rejeté au décodage. La classe de
  l'opération doit être égale au segment de classe de son nom, sinon l'opération est
  rejetée.
- **Alternative écartée** : déduire la classe du seul nom et retirer le champ (1 octet
  gagné). C'est un levier de la tranche 2 (D-034), pas un changement de cette tranche.

## D-024 : vérification groupée, avec les contrôles de la vérification stricte

- **Statut** : proposée (questions/01, tranché sans question ; parade de R-4)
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

## D-025 : `VerifiedOp` construit par un constructeur explicite et surveillé

- **Statut** : proposée (questions/01, tranché sans question)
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

- **Statut** : acceptée (questions/01, Q1 ; crate tranché sans question)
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

- **Statut** : acceptée (questions/01, Q4)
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

- **Statut** : acceptée (questions/01, Q5)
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

## D-029 : nommage des opérations de registre, cellule réservée `_mx`

- **Statut** : acceptée (questions/01, Q6)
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
- **Conséquences** : un nom d'environ 83 octets, acceptable pour des opérations rares. Le
  registre est propre à un théâtre ; un registre commun à plusieurs théâtres est hors
  périmètre.

## D-030 : `ed25519-dalek` 3.x (P-5)

- **Statut** : acceptée (questions/01, Q7)
- **Contexte** : D-012 retenait la 2.x ; la 3.0.0 est publiée (vérifié le 2026-11-25).
- **Décision** : `ed25519-dalek` 3.x, fonctionnalités `batch` et `zeroize`.
- **Alternative écartée** : la 2.x, qui imposerait une migration.
- **Conséquences** : exige Rust 1.85 au moins (D-032). Le comportement de `verify_batch`
  décrit par D-024 a été vérifié dans le source de la 3.0.0.

## D-031 : ports affinés (P-6), sans le port `Codec`

- **Statut** : acceptée (questions/01, Q7), avec le retrait de `Codec` (D-017)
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

## D-032 : `rust-version` 1.90, édition 2021 (P-8)

- **Statut** : acceptée (questions/01, Q7)
- **Décision** : `rust-version = "1.90"` dans le workspace ; édition 2021 conservée
  (D-014).
- **Alternative écartée** : l'édition 2024, sans bénéfice pour cette tranche ; la migration
  reste mécanique (`cargo fix --edition`).
- **Conséquences** : 1.90 est imposé par `redb` 5 (tranche 7) ; `ed25519-dalek` 3 demande
  1.85.

## D-033 : format v1 provisoire ; mesure du surcoût par opération

- **Statut** : acceptée (questions/01, Q8)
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

---

## D-035 : règle de dépendance vérifiée par un crate `xtask`, liste blanche et liste noire

- **Statut** : acceptée (questions/02, Q1)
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
    | `mx-crypto` | `mx-core`, `mx-ports` | `blake3`, `ed25519-dalek` (`batch`, `fast`, `zeroize`), `thiserror` |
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

## D-038 : encodage exact de l'opération et règles de validité au décodage

- **Statut** : proposée (questions/02, T-1 et T-2, tranché sans question ; précise D-004)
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

- **Statut** : proposée (questions/02, T-3, tranché sans question ; précise D-005, D-019,
  D-020)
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

- **Statut** : proposée (questions/02, T-4, tranché sans question ; précise D-018, D-019)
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

- **Statut** : proposée (questions/02, T-5, tranché sans question ; suite de D-018)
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

- **Statut** : proposée (questions/02, T-6, tranché sans question ; précise D-008, D-022)
- **Décision** : quand le compteur atteint 65 535 dans la même milliseconde, la partie
  milliseconde avance de 1 et le compteur repart à 0 ; un temps physique ≥ 2⁴⁸ ms est une
  erreur ; la fonction de réception de `mx-core` rejette un HLC au-delà de `maintenant +
  dérive` (dérive en paramètre, 5 000 ms par défaut).
- **Alternative écartée** : refuser d'écrire quand le compteur sature. Cela bloquerait une
  écriture `Flash` à cause d'une rafale.
- **Conséquences** : la monotonie stricte est garantie dans tous les cas ; l'avance prise
  sur le temps physique reste d'une milliseconde par tranche de 65 536 écritures.

## D-043 : registre : entrée, contenu, évaluation et requête

- **Statut** : proposée (questions/02, T-7, tranché sans question ; précise D-026 à D-029)
- **Décision** :
  - construction : théâtre et liste des clés d'administration de l'ancre, en paramètres ;
  - entrée : une `VerifiedOp` (signature déjà vérifiée par `mx-crypto`). Le registre
    contrôle : nom `/{théâtre}/_mx/state/key/{64 hexadécimaux minuscules}` de son théâtre ;
    classe `state` ; priorité `Flash` ; auteur dans l'ancre ; contenu valide ; clé visée non
    faible (D-024) ; clé visée qui n'est pas une clé d'administration (D-027). Toute
    violation est une erreur et rien n'est retenu ;
  - contenu, en forme canonique (D-021), map à clés entières : enrôlement `{0: 0}` ;
    révocation `{0: 1, 1: horizon}` (HLC brut, uint). Clé ou valeur inconnue : rejet ;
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

## D-044 : clés construites à partir d'une graine ; aucun aléa dans le cœur

- **Statut** : proposée (questions/02, T-8, tranché sans question)
- **Décision** : `mx-crypto` construit un signataire à partir d'une graine de 32 octets ; le
  cœur ne génère aucune clé et ne lit aucun aléa du système. La génération de clé arrive avec
  la façade (`matrix::identity::generate`, tranche 9). Les tests dérivent leurs clés de
  graines fixes ; les vecteurs de clés faibles viennent des points d'ordre faible
  d'Ed25519.
- **Alternative écartée** : une génération de clé dans `mx-crypto` via `getrandom`. Ce
  serait une entrée-sortie dans le cœur (D-002) et un test non déterministe.
- **Conséquences** : `getrandom` est en liste noire (D-035).

## D-045 : critères de fin de la tranche 1 et gel de `mx-ports`

- **Statut** : proposée (questions/02, T-10 et T-11, tranché sans question)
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

- **Statut** : acceptée (questions/03, Q1 ; T-2 et T-4 acceptés tels quels)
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

- **Statut** : acceptée (questions/03, Q3 ; T-3 accepté tel quel)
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
