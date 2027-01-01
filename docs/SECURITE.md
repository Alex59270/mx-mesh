# Menaces et sécurité de mx

> Ce fichier tient la liste des menaces, traitées et non traitées (D-064). Elle est mise à
> jour à chaque revue d'architecture, puis relue par la revue de sécurité de la tranche 15.
> Mise à jour complète lors de la 1ʳᵉ revue d'architecture post-tranche 3 (2026-12-14, D-052,
> D-064, D-129 à D-136).

Les menaces sont numérotées M-n, dans l'ordre d'inscription. Chaque entrée donne : la menace, ce
que mx fait, ce qui est reporté.

## M-1 : analyse de trafic sur les identifiants courts (D-089, D-134)

- **Menace.** Sans chiffrement de lien, un observateur lit en clair l'identifiant court ou le nom
  de l'entité, la priorité, l'HLC et l'empreinte d'auteur. Ces identifiants sont stables : il peut
  suivre un nœud et repérer un `Flash`. Chiffrer le seul contenu applicatif côté hôte sur un lien
  nu **ne protège pas** contre cette menace (`docs/LIMITES.md` §L-2).
- **Parade retenue.** Le décorateur de `Transport` `mx-crypto-link`, que l'hôte branche lui-même
  (D-134, D-240, D-256). Livrés : `AEAD-PSK` à clé partagée (AES-256-GCM ou XChaCha20-Poly1305,
  trois clés au plus, rotation sans rouvrir le lien, D-227), et `external` avec une raison
  obligatoire, qui ne chiffre rien et s'en remet à la radio ou au VPN. Le mode `noise` est livré
  aussi (`NoiseLink`, `#472`), essayé en simulation et sur des sockets UDP locales, ni sur radio ni
  sur petite carte. Aucun mode n'est choisi par défaut, `noise` compris : un hôte qui branche son
  transport sans l'envelopper émet en clair, sans avertissement. En mode `noise` non plus, une
  révocation ne ferme pas le lien (`#473`).
- **Limites du mode à clé partagée.** Pas de fermeture du lien à la révocation (`#473`) ; une
  ancienne trame peut être acceptée une seconde fois après un redémarrage du récepteur ; en
  AES-256-GCM, l'hôte garde l'époque sur disque (`docs/INTEGRATION.md` §9). Toute clé active peut
  servir à l'émission, et un tiers qui coupe la réception provoque des essais. Seul le retrait d'une
  clé garantit qu'elle ne sert plus. En XChaCha20-Poly1305, au-delà de 68 ouvertures sous une même
  clé, des trames enregistrées peuvent être acceptées de nouveau.
- **Clés du mode `noise` en mémoire (`#474`).** Le lien donne à `snow` son propre chiffre AES-GCM :
  la clé de 32 o de chaque sens est effacée quand le chiffre est détruit. C'est le cas, pour la
  session de lien remplacée, au plus tard au premier `NoiseLink::poll` qui suit sa durée de
  garde ; puis à la fermeture, à l'abandon d'une poignée de main non confirmée, à un second
  remplacement et à la destruction du lien. Un hôte qui n'appelle plus le lien sans le détruire
  garde ces clés. De même, un lien au compteur d'envoi épuisé (2^64 trames, théorique) ne mène
  plus la poignée de main : `poll` n'y efface rien, et ses clés restent jusqu'à sa destruction ou
  sa fermeture par l'hôte (`SessionTransport::close`, D-276).
  **Cet effacement ne garantit pas qu'une ancienne session ne soit plus lisible par qui lit la
  mémoire.** Constaté par essai sur x86-64 en `--release` : la clé de chaînage d'une poignée de
  main a été retrouvée en mémoire, et une clé de transport recalculée à partir d'elle. Ce que
  `snow` 0.10.3 et ses primitives laissent, d'après la lecture des sources ; hors ce qui vient
  d'être dit, rien de cette liste n'a été essayé :
  - la clé de chaînage de chaque poignée de main, dont les deux clés de transport se recalculent,
    ainsi que la clé du dernier chiffrement de poignée de main et le condensé ;
  - la clé X25519 de longue durée (une copie par identité et par poignée de main construite) et la
    clé éphémère, qui, ensemble et avec les messages captés, permettent aussi ce calcul ;
  - sur la pile, les clés de transport au moment de leur dérivation, les secrets X25519 partagés
    (`HandshakeState::dh`) et les valeurs intermédiaires de HMAC.

  Constaté aussi par essai sur x86-64 en `--release`, et non seulement à la dérivation : chaque
  trame lue laisse aussi sur la pile la clé de réception, en morceaux, y compris après la
  destruction du lien, jusqu'à la réécriture de cette zone. La cause exacte n'est pas établie. Ni
  ARM ni petite carte n'ont été essayés.

  Ces copies sont dans de la mémoire libérée ou sur la pile : elles restent jusqu'à leur
  réécriture, sans durée connue.
- **Reporté.** Le chiffrement de bout en bout de groupe face à un relais compromis et le
  chiffrement d'en-tête v2 (tranche 15, D-108).
- **Statut.** Parade partielle en T8 : `AEAD-PSK`, `external` et `noise` livrés, `noise` sans essai
  sur radio ni petite carte ; chiffrement E2E reporté (tranche 15).

## M-2 : capture du dictionnaire de noms et de l'état local au repos (D-093, D-128, D-157)

- **Menace.** Un nœud capturé livre son journal persistant (`redb`), stocké en clair sur disque,
  ainsi que son état CRDT et son dictionnaire de noms en mémoire. S'il gardait tous les noms du
  théâtre, il livrerait la carte de l'organisation (`docs/LIMITES.md` §L-1 risque 5, §L-17).
- **Parade retenue.** Le dictionnaire ne contient que les noms des entités que le nœud reçoit,
  relaie ou écrit ; sa capacité est bornée par classe matérielle (D-131) et il évince d'abord les
  entités inactives (D-093, D-117, D-128, `#125`). Pour le stockage au repos, `mx` ne chiffre pas
  le journal `redb` par défaut : le chiffrement du support (système de fichiers chiffré, FBE,
  LUKS, FileVault, trousseau OS) est un prérequis d'intégration à la charge de l'hôte (D-157,
  `docs/INTEGRATION.md` §9).
- **Reporté.** Variante optionnelle de `Store` chiffré (`mx-store-redb-encrypted`) hors store par
  défaut si un intégrateur l'exige (D-157).
- **Statut.** Parade mémoire dictionnaire implémentée en T3 (`#125`) ; chiffrement au repos et
  intégrité du `Store` local acceptés en v1 comme responsabilité de l'hôte (D-157, D-179, L-17 ;
  un pair distant re-vérifie toujours à la réception). `mx-store-redb` détecte une ligne abîmée par
  son CRC-32 et revérifie à l'ouverture les seules signatures `_mx` (D-217). Il vérifie aussi les
  sommes de `redb` sur tout le fichier et refuse un journal abîmé sans le modifier ; ces sommes ne
  sont pas cryptographiques. Restent non détectés
  une fausse valeur hors `_mx` écrite avec une somme juste, une suppression et une ancienne copie du
  fichier.

## M-3 : clé d'administration capturée (L-3 ; D-107, D-113, D-135, D-175)

- **Menace.** Une clé d'administration capturée peut tenter une révocation massive à l'horizon 0,
  des révocations en rafale de nœuds terrain ou d'ACL, des enrôlements antidatés sous son horizon
  ou des écritures pendant une partition (`docs/LIMITES.md` §L-3).
- **Parade retenue.** Modèle asymétrique sans FROST dans le cœur (D-135, D-175, `#90`, T5b) :
  1 admin seul pour une révocation urgente de nœud terrain ou d'ACL à horizon récent (plafonnée
  par quota anti-rafale convergent `R_max = 3` cibles distinctes / admin / tranche HLC d'une
  heure), et `k_admin` révocations ordinaires asynchrones pour révoquer un admin ou imposer un
  horizon profond (`== 0` ou `op_hlc - horizon > Δ`, défaut 24 h). Règle sans circularité : toute
  révocation d'ancre compte pour atteindre `k_admin` sur un admin ; une fois révoqué à `t_vol`,
  ses opérations `_mx` visant des nœuds terrain (enrôlements, révocations, ACL) postérieures à
  `t_vol` sont invalidées selon D-028/D-074.
- **Mise en œuvre.** Tranche 5b (`#90`, D-175) : `RegistryConfig` (`k_admin`, Δ, `R_max`,
  fenêtre), enregistrements complets `(cible, auteur, op_hlc, horizon)`, verrous convergents sur
  les clés et les ACL, invalidation des opérations terrain d'un admin révoqué et empreinte `05`
  étendue aux votes partiels.
- **Statut.** Traitée en tranche 5b (`#90`, D-175) ; la limite de déploiement L-3 (D-159) reste.

## M-4 : signature Ed25519 malléable ou d'ordre faible (R-4 ; D-079, D-083, L-8)

- **Menace.** Une vérification groupée (`verify_batch`) ou non stricte peut accepter une signature
  ou une clé publique à composante de torsion qu'un autre nœud refuserait, brisant la convergence
  et permettant la malléabilité de signatures (`docs/PLAN.md` R-4, `docs/LIMITES.md` §L-8).
- **Parade retenue.** Vérification stricte une à une (`verify_strict`, FIPS 186-5), rejet des
  clés faibles (`VerifyingKey::is_weak`, D-024), règle normative dans `docs/FORMAT.md` et preuve
  par les vecteurs 100 à 111 de l'errata RFC 8032 dans `mx-crypto` (D-079, D-083).
- **Reporté.** Vérification d'interopérabilité si une seconde implémentation hors
  `ed25519-dalek` est écrite (L-8).
- **Statut.** Traitée (tranches 1 et 2).

## M-5 : horloge avancée ou dérive HLC sur partition longue (R-7 ; L-4, D-022, D-090, D-137)

- **Menace.** Un nœud dont l'horloge avance fortement peut gagner les arbitrages LWW concurrents
  ou entraîner l'horloge logique de ses voisins ; à l'inverse, un rejet dur `+5 s` exclut les
  nœuds honnêtes sans GPS/NTP dès 1,45 jour de partition et bloque descendants DAG comme
  révocations (`docs/RESULTATS.md`, `docs/LIMITES.md` §L-4).
- **Parade retenue (D-137, cadrage T4).** Aucun plafond de dérive sur `state` et `_mx` : leur
  admission ne dépend plus de l'horloge locale, et l'ordre causal du DAG prime sur l'HLC dans
  `mx-crdt`. Plafond de dérive des `obs` de 10 min, configurable. Plafond de tirage de l'horloge
  locale (`max_clock_pull`, 5 s par défaut) contre la contagion, avec un compteur d'anomalie par
  auteur.
- **Reporté.** Piste non décidée : un outil d'administration qui
  propose l'horizon de révocation d'après le dernier HLC observé de la clé
  (`docs/recherche/reflexion-post-t3.md` §2B (archivé, `docs/recherche/README.md`)). Estimation
  relative d'horloge par médiane des
  voisins, en option en tranche 11 (`mx-link`). Risque résiduel accepté (D-137) : un nœud compromis
  non révoqué peut avancer son HLC pour gagner un départage strictement concurrent sur `state`,
  ou une `obs` dans la fenêtre de 10 min.
- **Statut.** Règle HLC implémentée en tranche 4 (D-137) ; garde-fou d'horloge physique locale en
  mode diagnostic + *holdover* (`Action::ClockFault`, borne de boot `max_local_hlc` non
  empoisonnable, sauts bornés par `Tick` contre le temps monotone, quorum concordant sur échanges
  frais) livré en T6a (D-182), avec risque résiduel d'horloge en retard inscrit en `L-22`.

## M-6 : absence de contrôle d'accès par préfixe (R-8 ; Q-1, D-026 à D-029, D-174)

- **Menace.** Sans politique d'accès par préfixe, toute clé de nœud enrôlée dans un théâtre peut
  écrire sur n'importe quelle entité de ce théâtre (`docs/PLAN.md` R-8).
- **Parade retenue.** En T1–T5 : séparation stricte entre clés de nœud et clés d'administration,
  blocage de la cellule `_mx` pour l'hôte (D-029), rejet mécanique de la classe `order` (D-011).
  En T5b (D-174) : port `AccessPolicy` en écriture seule (`can_write`) avec règles par préfixe
  relatif propagées dans `_mx` en mode *fail-closed* par défaut, retrait définitif à horizon HLC
  déclenchant le recalcul étalé (D-162) et le filtre de relais (D-138), soumis aux verrous D-175.
- **Reporté.** Rien pour le port et les règles, livrés en tranche 5b (D-174).
- **Statut.** Traitée en tranche 5b (`#327`, `#331`) ; configurer les droits reste obligatoire avant
  déploiement.

## M-7 : signes de vie et sondes indirectes non authentifiés (R-14 ; D-053, D-064)

- **Menace.** En tranche 11 (`mx-link`), les signes de vie et sondes indirectes ne sont pas
  signés individuellement : un pair hostile peut masquer la perte d'un voisin ou fausser la
  mesure ETX/qualité d'un lien (`docs/PLAN.md` R-14).
- **Parade retenue.** Risque accepté en v1 pour éviter 64 o de signature par signe de vie ;
  atténué face aux observateurs et injecteurs externes, depuis la tranche 8, sur les seuls liens
  que l'hôte enveloppe dans le chiffrement authentifié de `mx-crypto-link` (`AeadPskLink`,
  `XChaChaPskLink` ou `NoiseLink`, D-134, D-226, D-227).
  Aucun mode n'est actif par défaut (D-240, D-256).
- **Reporté.** Réévaluation complète en revue de sécurité de tranche 15 (D-064).
- **Statut.** Risque accepté en v1 (atténué en externe depuis T8 sur les seuls liens enveloppés par
  l'hôte ; réévalué en T15).

## M-8 : déni de service par amplification de requêtes ou saturation CPU (L-13, L-15 ; D-129, D-131)

- **Menace.** Un voisin enrôlé défaillant ou hostile peut répéter des `ParentsRequest` ou demandes
  de noms (jusqu'à 8 références par trame), provoquant des parcours complets du journal (L-15),
  une saturation du lien radio (L-13) ou un gel CPU par vérifications Ed25519 en rafale sur les
  petites cibles.
- **Parade retenue.** Borne `MAX_RESOLUTION_TRIES = 16` (abaissable sur MCU, D-130/D-131) et
  taille de trame bornée en T2–T3 ; **pré-T4 (D-129)** : indexation $O(\log N)$ dans
  `mx-ports::Store` (clôt L-15) ; **#289** : demandes et réponses `ParentsRequest` par
  `mx-sched`, file de réponses bornée par lien (capacité configurable, excédent écarté et
  compté) et budget de trame par lien et par `Tick` (L-13) ; **#487** : seau de vérifications en
  temps monotone par classe matérielle (D-131, D-202), à part égale par lien ouvert ; **#488** :
  travail de réconciliation d'un lien borné par unité de temps (messages, demandes de parents,
  octets des opérations que la réconciliation envoie, identifiants ; D-202, D-241), et pas de
  doublon dans la file d'envoi (D-241).
- **Reporté.** La file d'envoi d'un lien n'a pas de capacité : sur un lien sans crédit, les
  demandes de parents et les réponses de réconciliation différentes les unes des autres s'y
  accumulent sans borne, de quoi épuiser la mémoire d'un nœud de classe 0 (L-27). Accepté pour le
  MVP (utilisateur, 2026-12-28) ; une vraie limite de taille est prévue après.
- **Statut.** L-15 corrigée en pré-T4 ; L-13 traitée par #289 ; mémoire de la file d'envoi :
  bornée en partie seulement (L-27).

## M-9 : blocage de la cellule d'administration `_mx` et révocation hors budget (L-14 ; D-129)

- **Menace.** En fin de tranche 3, une entité `_mx` chaînée dans le DAG se bloque définitivement
  au-delà de 3 écritures concurrentes (`fold_heads` à contenu vide rejeté par `Registry::admit`,
  L-14), et une révocation émise en forme canonique 0 dépasse 200 o (~203–237 o, `TooLarge`).
- **Parade retenue.** Refactor pré-T4 (D-129) : émettre `_mx` avec `parents = []` (permis par
  `FORMAT §2.3`) et inclure les clés d'ancre dans `author_candidates` tout en maintenant
  `is_authorized == false` hors `_mx` (~174 o en forme 3, 0 attente de parent).
- **Reporté.** Rien.
- **Statut.** Traitée en pré-T4 (D-129, `#214`).

## M-10 : équivoque et bombe de branches concurrentes (L-3, L-21 ; `#89`, D-118, D-177)

- **Menace.** Une clé de nœud capturée ou dupliquée peut émettre des centaines de têtes
  concurrentes sur une même entité, saturant le journal et les fusions (`docs/LIMITES.md` §L-3).
- **Parade retenue.** Détection et comptage des équivoques par auteur livrés en T3 (`mx-dag`,
  D-118, `#89`). En T5b (D-177) : preuve auto-portante `EquivocationProof` (deux racines ou parent
  commun) détectée sur `entity_ops` indépendamment de l'ordre d'arrivée, remontée une fois par
  `(auteur, entité)` via `Action::Equivocation` (hors fil 200 o, sans bannissement automatique) et
  plafond `max_heads_per_author` (8 en classe 0, 16 hors classe 0) rejetant l'excédent par
  `Refusal::TooManyHeads` (compromis L-21).
- **Reporté.** Aucun bannissement automatique ; compromis du plafond suivi en `L-21`.
- **Statut.** Détection (T3), preuve auto-portante et plafond (T5b, `#329`, `#330`) livrés.

## M-11 : contournement de `VerifiedOp::assume_verified` et limites des hooks d'outillage (L-10 à L-12 ; D-025)

- **Menace.** `VerifiedOp::assume_verified` est publique dans `mx-core` pour permettre à
  `mx-crypto` de la construire : un consommateur externe de `mx-core` pourrait l'appeler sans
  vérifier la signature (L-10). Côté processus, un hook `PreToolUse` en échec ou un mot
  reconstruit par le shell échappe au filet brut de `guard-hook` (L-11, L-12).
- **Parade retenue.** Dans ce dépôt, `xtask check-deps` interdit mécaniquement tout appel à
  `assume_verified` hors `mx-crypto`, `mx-store-redb` et tests (D-025, D-035, D-217) ; côté GitHub,
  la protection de branche et la porte `code-review` (D-122) doublent les hooks locaux.
- **Reporté.** Documenter la restriction dans `mx-core` rustdoc / réexaminer le scellement si
  `mx-core` est publié séparément sur crates.io (tranche 15).
- **Statut.** Atténuée mécaniquement dans le dépôt ; vigilance maintenue pour usage externe.

## M-12 : menace post-quantique (*harvest now, decrypt/forge later*) (L-6 ; D-087, D-108)

- **Menace.** Un adversaire disposant à terme d'un calculateur quantique cryptographiquement
  pertinent pourrait forger des signatures Ed25519 ou déchiffrer du trafic X25519 enregistré
  (`docs/LIMITES.md` §L-6).
- **Parade retenue.** Risque accepté en v1 (les signatures post-quantiques ML-DSA-44 = 2 420 o et
  FN-DSA-512 = 666 o dépassent le budget 200 o). Le champ `version` d'enveloppe (`D-108`) réserve
  la voie v2 ; côté confidentialité de lien, une hybridation ML-KEM sur `mx-crypto-link` reste
  possible sans toucher au format v1.
- **Reporté.** Voie v2 hors périmètre du prototype v1 (`docs/ARCHITECTURE.md` §1).
- **Statut.** Risque accepté en v1 ; point d'accroche réservé.

## M-13 : accusé de garde forgé ou postérieur à un horizon de révocation (D-028, D-054, D-159, D-164)

- **Menace.** Un nœud hostile, ou la clé volée d'un gardien révoqué, émet un accusé de garde
  qui désigne une opération non gardée ; l'auteur croirait son `state` sécurisé, arrêterait sa
  réémission et pourrait le purger (D-054).
- **Parade retenue.** L'accusé de garde est signé par la clé de nœud du gardien sous le
  contexte `mx/v1/sig-custody` (D-039, `docs/FORMAT.md` §4.1 et §11) et vérifié par la règle
  Ed25519 stricte (§6.4). Un accusé ne compte que si son signataire est un gardien déclaré,
  enrôlé et autorisé par le registre à l'HLC signé de l'accusé ; l'auteur de l'opération ne
  compte jamais pour `k` (D-159) ; un gardien n'est compté qu'une fois. La règle d'horizon
  s'applique à la réception : à l'arrivée d'un accusé, son HLC est confronté à l'horizon de
  révocation déjà connu de son gardien, et un accusé dont l'HLC dépasse cet horizon ne compte
  pas (D-028, D-164).
- **Reporté.** La mort d'un gardien non révoqué n'est pas détectée avant `mx-link` (L-20,
  tranche 11).
- **Statut.** Format, signature et comptage disponibles (#292) ; règle d'horizon appliquée à
  la réception ; retrait après coup des accusés déjà comptés et `Action::Unsecured` livrés (#294).

## M-14 : le serveur CoT voit les objets publiés (D-231)

- **Menace.** Avec la publication activée, le serveur TAK, et tous ceux qui le lisent, reçoivent
  la position de chaque objet CoT publié de l'espace, y compris ceux venus d'autres nœuds et
  d'autres serveurs. L'origine d'un objet n'est pas authentifiée.
- **Parade retenue.** La publication est désactivée par défaut et se règle par client. Le serveur
  est authentifié par TLS avant tout envoi.
- **Non traité.** Aucun filtre par objet ni par destinataire : activer la publication vers un
  serveur, c'est lui confier les positions et repères de tout l'espace.
- **Révocation.** L'hôte retire l'objet de la sortie à chaque `Action::Retract`
  (`CotOutput::retract`) ; sans cet appel, il est renvoyé à chaque connexion. Le serveur garde
  affiché jusqu'au `stale` ce qu'il a déjà reçu : mx n'envoie pas de suppression.
- **Redémarrage.** Rien ne part avant le premier `step` du nœud, qui ne republie que les valeurs que
  son registre admet alors : une observation que la révocation d'un auteur ou le retrait de son
  droit d'écriture écarte ne repart pas ; avec un horizon, une observation écrite avant lui repart
  si le journal l'a encore. Cela vaut pour ce que le nœud sait à ce moment-là ; une révocation
  reçue ensuite passe par `Action::Retract`.
- **Contenu à l'UID d'un autre objet.** Il est ignoré, et la dernière valeur valide reste à
  publier. Limite acceptée pour le MVP (utilisateur, 2026-12-28) : si son auteur est ensuite
  révoqué, ou perd son droit d'écriture, tant que ce contenu couvre le nom, aucun `Retract` ne
  vient, et l'objet est encore envoyé jusqu'à son `stale`.

## M-15 : empêcher l'ouverture d'un lien chiffré, ou charger le nœud, sans clé (D-226, D-228)

- **Menace.** Le premier message d'une poignée de main et une trame de données illisible ne
  prouvent rien : un tiers sans clé peut en émettre, pour empêcher un lien de s'ouvrir, faire
  calculer le nœud ou le faire émettre.
- **Parade retenue.** Le répondeur ne garde aucun état par demande et n'émet qu'une réponse par
  demande (D-228) : les demandes d'un tiers ne prennent pas la place de celle du voisin et, à elles
  seules, ne coupent pas une session établie. Un secret local n'ouvre qu'une session. Une
  réouverture due à des trames illisibles part en gardant la session en place, et ces réouvertures
  s'espacent jusqu'à une par heure et par nœud.
- **Limites.** Une réouverture provoquée peut finir par la fermeture d'une session bonne, si les
  trames de la session acceptée manquent jusqu'à l'abandon : pertes, ou voisin muet sur un lien lent
  aux retards variables (sans aucune perte : 6 graines sur 600 d'1 h sur ce lien ; coupure maximum
  observée sans perte : 21,1 s, sur 300 cas). Coupures en simulation sous un tiers qui émet à
  chaque nœud une trame illisible par seconde, maximums observés et non des bornes, plus longues
  avec les pertes : 360,6 s à 30 % (6 000 h simulées), 1 023,7 s à 50 % (6 000 h), 2 551,1 s à
  70 % (1 200 h) ; les 6 000 h ne couvrent que le silence et les trames émises par le seul plus
  petit `NodeId` (« le petit »). Quand le tiers provoque aussi les pertes, nœuds muets, sans autre
  perte : 0,5 à 21,1 s selon le lien (12 essais par lien) ; avec 30 % de pertes en plus, 361,8 s
  (200 essais par lien). Sur LoRa, un émetteur hostile proche peut saturer le canal et empêcher
  l'ouverture.
  Sur petite carte, chaque message de poignée de main qui
  demande un calcul coûte de l'ordre de 100 ms (estimation, aucune carte mesurée), sans plafond par
  seconde ; un message de taille ou de type faux, une demande écartée ou un message que rien
  n'attend ne coûtent presque rien. Un tiers peut faire émettre des demandes, en nombre borné ;
  après une longue attaque, deux tentatives de réouverture peuvent être espacées d'une heure. Ce
  n'est pas la durée maximale d'une séparation : chaque tentative qui échoue ajoute environ 1 h.
  Maximums observés en simulation : 3 579 s sans perte, 7 114 s à 30 % de pertes, 14 412 s à 50 %
  (200 graines par cas, 12 pour 3 579 s) ; sous un brouillage qui fait échouer chaque tentative,
  les nœuds sont encore séparés après 48 h (108 essais sur 108). Un troisième message capturé et
  jamais reçu reste utilisable jusqu'à la session suivante ou au redémarrage.
- **Renouvellement (D-268).** La session de lien est renouvelée toutes les 24 h (réglable). Sans
  réponse du voisin, la clé en place sert sans limite de durée. Quelqu'un qui supprime sur le
  réseau les seuls messages de poignée de main empêche donc le renouvellement aussi longtemps qu'il
  agit : les données passent toujours, la session en place continue de servir et l'hôte n'en est pas
  averti. La session remplacée reste lisible 10 s après la première trame de données de la
  nouvelle, 5 min au plus, et rien n'est émis sous elle.
- **Fuite du secret de réponse.** Elle ne livre pas les sessions déjà établies. Elle permet en
  revanche, sans la clé X25519 du voisin, de se faire passer pour lui auprès de ce nœud, jusqu'au
  remplacement du secret.
- **Effet sur les données.** Sur un lien lent, les réponses aux demandes peuvent retarder le
  trafic, `Flash` compris (`docs/LIMITES.md` L-39). Une coupure ou un remplacement de session
  interrompt les données ; la synchronisation rattrape ce qui manque, sauf sans réconciliation ni
  garde (L-38).
- **Statut.** Poignée de main et trames de données livrées (`#472`), essayées en simulation et sur
  des sockets UDP locales, ni sur radio ni sur petite carte.

## M-16 : journal sans borne de quantité (L-35 ; D-054, D-221)

- **Menace.** Un nœud autorisé, fautif ou capturé, écrit des `state`, des `_mx` ou des `obs` sous
  des noms toujours neufs (`#583`) jusqu'à remplir la mémoire ou le disque de ses pairs, qui
  s'arrêtent alors (D-220 pour le disque). La révocation de sa clé arrête ses écritures
  suivantes, mais n'enlève pas du journal ses `state`. Les essais créés par `mx-node create`
  donnent à chaque nœud le droit d'écrire sous `<cellule>/state` (`#714`).
- **Parade retenue.** Aucune borne. Le droit d'écriture par préfixe limite qui peut écrire, le
  seau de vérifications le rythme (D-131) sans borner le total. L'hôte lit le nombre
  d'opérations et la taille du fichier (`docs/INTEGRATION.md` §10).
- **Avis (`mx-node`, sous Linux).** Il écrit sur sa sortie d'erreur quand la place libre passe sous
  le plus grand de 64 Mio et de la taille du journal, quand la mémoire disponible passe sous le plus
  grand de 128 Mio et d'un dixième du total, et quand 1,5 Ko par opération dépasse la moitié de la
  mémoire totale (seuils **supposés**). Il n'arrête pas l'attaque : il ne refuse et n'efface rien.
  Il ne voit ni une limite de conteneur ou de service, ni des inodes épuisés, ni une carte SD en fin
  de vie, ni une montée plus rapide que 10 s, et ne sert que si la sortie est lue.
- **Reporté.** Quotas et purge, après le MVP (D-054, D-221).
- **Statut.** Risque accepté pour le MVP pour les `state` et `_mx` (D-221). La part des `obs` de
  noms toujours neufs est ouverte, suivie par `#583` (`docs/LIMITES.md` L-35).
