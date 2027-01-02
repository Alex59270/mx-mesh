# mx

Synchronisation et confiance pour réseaux maillés dégradés : journal d'opérations signé,
CRDT, priorités et réconciliation après partition, sous un système hôte (par exemple CoT/TAK ou
HYDRIS).

Format : **terme** (nom dans le code, s'il existe), définition, synonymes à éviter. Un
terme = un sens.

## Organisation du travail

**Tranche** :
Unité du plan de travail (docs/PLAN.md) : un incrément vertical qui traverse toutes les
couches concernées et se teste de bout en bout. Ce que l'utilisateur appelle « étape » est
une tranche (D-034). Les numéros ne disent pas l'ordre d'exécution : Palier 1 MVP
`1 → … → 6a → (6b ∥ 7a ∥ 8 ∥ 9a)`, puis Palier 2 `11 → [10] → 13 → [9b / 14] → 15` ; le
numéro 12 est inutilisé (D-052, D-133, D-243).
_À éviter_ : étape, phase, sprint

**Revue d'architecture** :
Passe de l'architecte toutes les 3 tranches **réalisées** (pas toutes les 3 numéros) :
nouvelles décisions, issues de refactor, mise à jour de la liste des menaces (D-052,
D-064).

**Liste des menaces** :
Menaces traitées et non traitées, rendue par l'architecte à chaque revue d'architecture,
écrite par l'orchestrateur dans `docs/SECURITE.md`, relue par la revue de sécurité de la
tranche 15 (D-064).
_À éviter_ : liste des risques (les risques R-n du plan sont plus larges)

**Résumé de fin de tranche** :
Cinq lignes, dans cet ordre : fait, reste, chiffres mesurés, risques, décision à valider.
« Reste » = ce que la tranche n'a pas fait de son PRD et ce qui en découle (D-070).
_À éviter_ : bilan, compte rendu

**Niveau de risque** (`risk:low|med|high`) :
Classement d'une branche selon les fichiers touchés et la taille du diff, calculé par
`xtask` ; il fixe la relecture exigée avant qu'une PR quitte l'état de brouillon. On peut
le monter, jamais le descendre sous le niveau calculé (D-099).
_À éviter_ : tier, criticité, sévérité

**Tampon** :
Preuve locale, liée au SHA de HEAD et à un arbre propre, qu'une étape a réussi : tampon CI
(CI locale verte) ou tampon de relecture (APPROUVÉ de `code-review`, avec auteur, relecteur
et niveau). Un nouveau commit le rend périmé (D-099).
_À éviter_ : stamp, visa, attestation

**Relecture croisée** :
Règle permanente (D-178, amendée par D-186, complétée par D-233) : les axes de `code-review`
(Standards et Spec) sont relus par un fournisseur ou modèle distinct de celui qui a écrit la pull
request, et au moins aussi fort que lui.
_À éviter_ : double relecture (les deux axes étaient déjà séparés)

**Point d'extension** :
Endroit prévu dans le format ou l'architecture pour un sujet hors périmètre (bout en bout,
post-quantique, Bundle Protocol…), sans code (D-069).
_À éviter_ : hook, plugin

**Cœur** :
Ensemble des bibliothèques pures de mx : sans entrées-sorties, sans horloge lue, sans
dépendance à un transport, à un stockage ni à un système hôte. Il décide ; les adaptateurs
parlent au monde (D-002, D-017).

**Moteur** :
Machine à états du nœud, sans entrées-sorties, générique sur les ports : elle reçoit des
événements et produit des actions. Elle est pilotée par la façade et par le simulateur
(D-065).
_À éviter_ : nœud (le nœud est le participant du réseau)

**Façade** :
Point d'entrée de l'intégrateur, hors du cœur : configuration TOML, assemblage d'un nœud,
boucle d'entrées-sorties, export des métriques (D-057, D-068).

**Règle de dépendance** :
Liste blanche des dépendances directes de chaque crate du cœur, liste noire sur son arbre
complet, contrôle des appelants de `assume_verified` ; vérifiée par l'outil de développement
du dépôt (D-017, D-035).
_À éviter_ : règle d'architecture (trop vague)

## Données et nommage

**Entité** :
Unité de donnée synchronisée, désignée par un nom d'entité unique. Une entité a une classe
et reçoit des opérations.
_À éviter_ : objet, ressource, enregistrement

**Nom d'entité** (`EntityName`) :
Identifiant unique d'une entité, `/theatre/cell/class/type/id`, 5 segments
`[a-z0-9_-]{1,64}`, texte complet de 40 o au plus (D-015, D-092). Porté par le champ `id` de l'opération (D-005). Pour une entité `state`, le
préfixe du segment `type` fixe le type CRDT : `set-` OR-set, `map-` OR-map à valeurs registres,
`mapset-` OR-map à valeurs OR-set, sinon registre LWW (D-150, D-155).
_À éviter_ : Name, chemin, clé (sauf « clé Zenoh »), identifiant d'entité dans le code

**Théâtre** (`theatre`) :
Premier segment du nom d'entité. Le registre de clés est propre à un théâtre, limité à
8 octets au plus pour le registre (D-098) pour que le nom de registre tienne dans 40 o
(D-029).

**Cellule** (`cell`) :
Deuxième segment du nom d'entité.

**Cellule réservée `_mx`** :
Cellule réservée aux opérations de registre ; le système hôte ne peut pas y écrire (D-029).

**Clé Zenoh** :
Le nom d'entité sans son `/` initial ; conversion bijective (D-015). Sert seulement si des
entités sont exposées sur Zenoh hors du protocole de mx ; ce n'est **pas** l'expression de
clé sous laquelle le transport Zenoh publie les trames, qui dépend de la destination
(D-049).
_À éviter_ : clé de trame, clé de publication

**Classe** (`DataClass`) :
Troisième segment du nom d'entité, qui fixe la sémantique : `obs`, `state` ou `order`
(D-010). Codes sur le fil 0, 1, 2 (D-023).
_À éviter_ : Class, type (le type est le quatrième segment), catégorie

**Observation** (`obs`) :
Classe des valeurs qui se remplacent : seule la dernière compte, perte acceptable, hors DAG
(D-007). Son contenu est opaque pour mx (D-004).

**État** (`state`) :
Classe des données jamais perdues : CRDT par deltas, DAG par entité, sous garde.

**Ajout gagnant** (add-wins) :
Règle des ensembles et des maps `state` : une suppression n'efface que les ajouts qu'elle a
vus, c'est-à-dire ses ancêtres dans le DAG ; un ajout concurrent survit (D-139).
_À éviter_ : dernier écrivain gagne (c'est la règle des registres et des `obs`)

**Registre LWW** (`state`) :
Valeur opaque d'une entité `state` : une écriture descendante remplace toujours son ancêtre ;
`(hlc, author, OpId)` ne départage que des écritures concurrentes (D-061, D-132, D-139).
_À éviter_ : registre seul (c'est le registre de clés de `mx-registry`)

**Ensemble OR** (OR-set, `state`) :
Entité `state` dont le type est préfixé `set-` (D-150) : « ajouter » et « retirer » des éléments
opaques, règle de l'ajout gagnant (D-139). La valeur publiée est la liste triée des éléments
vivants.

**Carte OR** (OR-map, `state`) :
Entité `state` dont le type est préfixé `map-` (valeurs registres LWW) ou `mapset-` (valeurs
OR-set) (D-155) : « poser » ou « ajouter » une clé, « retirer » une clé, règle de l'ajout gagnant
(D-139) ; chaque mutation ne porte que la clé touchée. La valeur publiée est la liste, triée par
clé, des clés vivantes avec leur valeur.

**Mutation** :
Contenu d'une opération `state`, CBOR canonique : « poser » une valeur (registre), « ajouter » ou
« retirer » un élément (ensemble OR), « poser », « ajouter », « ôter » ou « retirer » une clé
(carte OR), ou « sans effet ». La
forme sur le fil est dans `docs/FORMAT.md` (§9, contenu d'une opération `state`).
_À éviter_ : patch

**Taille de delta** (`payload_bytes`) :
Taille en octets du contenu CBOR d'une mutation (`Mutation::encode`), sans enveloppe, sans signature
ni trame. Elle se compare à la taille de l'état publié (`Snapshot::value`) de l'entité. Elle ne
mesure pas le fil : le fil complet est `bytes_tx` (tranche 6, D-152). Mesures : `docs/RESULTATS.md`
(tranche 4, #240).
_À éviter_ : taille du delta sur le fil, bytes_tx (grandeur distincte)

**État fusionné** (`EntityState`, `Snapshot`) :
Valeur d'une entité calculée par `mx-crdt` à partir de ses opérations : la dernière pour une
`obs` (ordre `(hlc, author, OpId)`), le gagnant du registre LWW pour une `state`. Le moteur
le publie à l'hôte par `Action::Publish` (`EntityUpdate`) quand il change ; une entité qui n'a plus de
valeur après une révocation à horizon (D-138) est signalée par `Action::Retract`. La relation causale
dont il a besoin lui est fournie par le journal (`Causality`).
_À éviter_ : vue, cache (un cache d'états est un choix de mémoire, pas ce terme)

**Ordre** (`order`) :
Classe réservée, interface vide ; toute opération `order` est rejetée (D-011).
_À éviter_ : commande

**Priorité** (`Priority`) :
`Flash` > `Immediate` > `Routine` ; codes sur le fil 2, 1, 0 (D-013, D-023).
_À éviter_ : urgence, niveau

## Interopérabilité

**Cursor-on-Target (CoT)** :
Format d'événements géolocalisés, historiquement représentés en XML, avec un UID, un type,
des temps de validité et une position. TAK Protocol v1 peut représenter les mêmes événements
en Protocol Buffers. CoT ne prouve pas l'identité de l'émetteur de l'événement (D-063, D-125).

**Identifiant de connexion CoT** :
Étiquette configurée qui désigne un serveur CoT, et non le nœud qui s'y relie : la même pour
tous les nœuds d'un serveur, une par serveur (D-231). Elle est conservée avec l'UID CoT à titre
de provenance et ne constitue pas une identité authentifiée (D-125).

**Présentation** (CoT) :
Événement de service `t-x-takp-q` que l'adaptateur envoie, sur réglage, à chaque connexion, sous
un nom choisi par l'opérateur ; sans position réelle ni donnée de mx (D-229). La publication vers le
serveur l'exige (D-231).
_À éviter_ : annonce, salut, enregistrement

**Provenance CoT** :
UID de l'événement CoT et identifiant de la connexion configurée par laquelle il a été reçu.
Elle renseigne mx sur le contexte de l'observation, sans prouver qui a créé l'événement
(D-125).

## Journal

**Opération** (`Operation`) :
Unité du journal : une écriture sur une entité, signée par son auteur. Champs : version,
`id`, parents, HLC, auteur, classe, priorité, contenu (FORMAT §2.3). Sa classe est
toujours celle de son nom d'entité ; une opération invalide n'existe pas (D-077).
_À éviter_ : Op (dans le code comme dans les textes), message, événement, transaction

**Contenu** (`payload`) :
Partie de l'opération propre à sa classe. Opaque pour une `obs` écrite par l'hôte ; en
forme canonique pour les contenus définis par mx (D-004, D-021).
_À éviter_ : charge utile, corps, données

**En-tête d'opération** :
Les champs de l'opération autres que son contenu : version, `id`, parents, HLC, auteur,
classe, priorité (D-004, D-038).
_À éviter_ : en-tête seul (ambigu avec l'en-tête de transport)

**Identifiant d'opération** (`OpId`) :
SHA-256, séparé par domaine, de l'encodage canonique de l'opération ; toujours recalculé,
jamais transporté (D-005, D-087).
_À éviter_ : hash, id (le champ `id` est le nom d'entité), empreinte

**Parents** :
Identifiants des têtes de la même entité connues à l'écriture (D-006), au plus
`MAX_PARENTS = 3` (D-091), sans doublon, en octets strictement croissants (D-077) ; vide
pour `obs`. Un nœud qui connaît une révocation cite à leur place les écritures ni retirées ni
bloquées dont aucune autre du même genre ne descend (D-234).

**Tête** :
Opération `state` d'une entité qu'aucune autre ne cite comme parent.

**Auteur** (`author`, `PublicKey`) :
Clé publique qui a signé l'opération : clé de nœud, ou clé d'administration pour une
opération de registre (D-036).
_À éviter_ : émetteur (l'émetteur est le voisin qui a transmis la trame, non authentifié),
`NodeId` (réservé au voisin)

**Version d'opération** :
Premier champ de l'opération sur le fil ; entre dans l'`OpId` ; change avec le contenu de
l'opération ou le hachage (D-019, D-038). Vaut 1 ; fixe, jamais choisie par l'appelant
(D-077).
_À éviter_ : version du format (ambigu avec la version d'enveloppe)

**Opération vérifiée** (`VerifiedOp`) :
Opération, son `OpId` et son attestation, vérifiée à la réception ou signée par le nœud ; seul
type admis dans le `Store`. Construite par `VerifiedOp::assume_verified`, réservé à
`mx-crypto`, aux tests et à `mx-store-redb`, qui relit son journal sans revérifier les
signatures hors `_mx` ; ce que contrôle `xtask` (D-025, D-035, D-041, D-217).
_À éviter_ : `SignedOp` (type supprimé, D-041), opération signée

**Reconnaissance** :
Réception d'une opération `_mx` déjà appliquée, retrouvée dans le journal à son `OpId` sans
vérifier de signature ; la copie reçue n'est ni gardée ni relayée. Elle coûte un tiers de jeton
de vérification du lien, un jeton entier si un accusé de garde est à signer (D-278, #704).
_À éviter_ : doublon (se dit aussi d'une opération revérifiée)

**Opération en attente** :
Opération dont au moins un parent ou une référence manque au nœud ; elle attend avant
d'entrer dans le journal. Reçue en forme compressée, elle n'est pas encore vérifiée (D-116,
D-123).
_À éviter_ : opération orpheline, opération pendante

**Équivoque** :
Plusieurs têtes concurrentes d'un même auteur sur une même entité. Un écrivain honnête n'en
produit pas : c'est l'indice d'une clé capturée ou dupliquée (L-3, D-118, D-177). D-252 la nomme
« contradiction ».
_À éviter_ : fork, conflit (un conflit entre auteurs différents est normal)

**Preuve d'équivoque** (`EquivocationProof`) :
Paire canonique de deux opérations `state` signées distinctes d'un même auteur sur une même
entité, soit deux racines, soit partageant au moins un parent commun ; vérifiable sans le DAG
et transmissible hors fil 200 o pour décision d'administration (D-177).
_À éviter_ : preuve de fork, alerte d'équivoque (l'alerte est l'action qui la porte)

**Plafond de têtes** (`max_heads_per_author`) :
Nombre maximal de têtes concurrentes non fusionnées qu'un même auteur peut maintenir sur une
entité `state` ; au-delà, les opérations entrantes de cet auteur sont refusées localement
(`Refusal::TooManyHeads`, L-21, D-177).
_À éviter_ : quota d'opérations, limite de branches

**Entité inactive** :
Entité dont le nœud n'a reçu, relayé ni écrit aucune opération depuis une durée
configurable (D-117).
_À éviter_ : entité morte, entité expirée

**Relance de parents** :
Nouvelle émission d'une demande de parents restée sans réponse, avec une attente qui double
et un aléa ; après `parents_retry_limit` relances, l'opération en attente est abandonnée
(D-126, D-141).
_À éviter_ : réémission (réservée à la garde)

**Relance de l'échange** :
Réconciliation reprise avec un voisin sans attendre la période, avec l'empreinte du registre, sans
rien jeter de ce qui attend : sur demande de l'hôte, qui ouvre une session neuve, ou, sur un lien
IP, à la première opération reçue après un silence, qui renvoie la requête en cours quand elle est
restée sans réponse au lieu d'ouvrir une session, sauf exception de D-269, ou remplace cette
requête si une alerte `Flash` a été écrite ou reçue depuis sa construction, sauf dans une session
ainsi ouverte (D-260, D-269, D-271).
_À éviter_ : reconnexion, réouverture du lien

**Filtre de relais** :
Règle du moteur : une opération déjà stockée qu'un horizon de révocation connu invalide n'est
plus renvoyée (réponse à une demande de parents ou de noms). Exception : une écriture `state`
retirée est redonnée, sur demande seulement, à un voisin de même registre, si une écriture servie
en descend, et jamais par une feuille (D-234). Les opérations du registre sous
`_mx` sont toujours renvoyées, et un nœud relaie à ses autres liens celles qu'il vient
d'insérer ; un nœud feuille ne relaie rien à la réception (D-028, D-138, D-165, D-195, D-270).
_À éviter_ : liste noire

**Relais `Flash`** :
Réglage par lien, coupé par défaut : une opération `Flash` hors `_mx`, reçue d'un autre lien et
nouvelle dans le journal, y part aussitôt. Ce n'est pas un routage : ni table ni choix de chemin
(D-053, D-195). La façade `matrix` l'allume sur un lien que l'hôte déclare IP.
_À éviter_ : routage, inondation

**Renvoi** (d'une alerte) :
Nouvel envoi d'une opération `Flash` sur un lien, au plus deux fois, sans attendre d'accusé.
Distinct du relais, qui la porte plus loin, et de la réémission de garde, qui attend un accusé.

**Profil de classe 0** (`EngineConfig::class_0()`) :
Réglages du moteur d'un nœud de classe matérielle 0 (microcontrôleur) : tampons réduits, peu
de relances, débit de vérifications et résolutions plafonnés. Les valeurs sont dans
`docs/INTEGRATION.md` §4 (D-131, D-142).
_À éviter_ : mode léger

## Temps

**HLC** (`Hlc`) :
Horodatage logique hybride sur 64 bits : 48 bits de millisecondes Unix, 16 bits de compteur
(D-008). Ordonne les opérations entre nœuds ; ce n'est pas une preuve de date.
_À éviter_ : timestamp, date, heure

**Temps Unix** (`UnixMillis`) :
Temps physique en millisecondes Unix, passé en paramètre au calcul de l'HLC (D-022).
_À éviter_ : horloge murale, now

**Temps local monotone** (`Millis`) :
Temps local en millisecondes, pour les échéances ; ne circule pas et ne s'ordonne pas entre
nœuds.
_À éviter_ : horodatage

**Instant de l'hôte** (`HostTime`) :
Temps Unix et temps local monotone lus ensemble par l'hôte, portés par chaque événement daté
(`LocalWrite`, `FrameReceived`, `LinkUp`, `LinkRestored`, `LinkReady`, `Tick`) ; le moteur compare l'un à
l'autre à chaque événement pour détecter un saut de l'horloge murale (D-187). Le temps monotone
doit continuer pendant la veille.
_À éviter_ : now (nu), horodatage

**Plafond de dérive** :
Avance maximale admise de l'HLC d'une `obs` reçue sur le temps Unix local ; au-delà, l'`obs`
est rejetée. Une opération `state` ou `_mx` n'a pas de plafond de dérive (D-008, D-022,
D-137).
_À éviter_ : fenêtre d'admission (pour `state` et `_mx`)

**Plafond de tirage** :
Avance maximale que l'horloge locale prend sur le temps Unix local en recevant un HLC plus
avancé ; l'opération est admise, mais l'horloge ne la suit que jusqu'au plafond (D-137).
_À éviter_ : contagion (c'est l'effet que le plafond borne)

**Anomalie d'horloge** :
Dépassement du plafond de tirage par l'HLC d'une opération insérée ; le moteur le compte par
auteur (`Engine::clock_anomalies`, D-137).
_À éviter_ : dérive (c'est le plafond qui rejette une `obs`)

**Défaut d'horloge locale** (`ClockFault`) :
Diagnostic émis par le moteur (`Action::ClockFault`) lorsqu'une panne d'horloge physique locale
est détectée (recul au boot sous `max(BUILD_EPOCH, max_local_hlc)`, saut brutal en cours de run
contre le temps monotone à chaque événement daté, ou écart prolongé face à un quorum concordant de
pairs sur échanges frais) ; le recul au boot et le saut brutal déclenchent le mode *holdover*, le
diagnostic des pairs non ; jamais d'arrêt du nœud ni de rejet de `state`/`_mx` (D-182, D-185,
D-187).
_À éviter_ : anomalie d'horloge (réservée à un pair en avance, D-137), dérive

## Format sur le fil

**Forme canonique** :
L'unique encodage CBOR admis pour une valeur : forme la plus courte, longueurs définies,
clés de map triées selon RFC 8949 §4.2.1, sans flottant ni étiquette ; toute autre forme est
rejetée au décodage (D-004, D-021). « CBOR déterministe », terme de la RFC, désigne la même
chose : dans nos textes, dire « canonique ».
_À éviter_ : normalisé, sérialisé trié

**Enveloppe** (`Envelope`) :
Unité sur le fil qui porte une opération ou un lot avec son attestation :
`[version d'enveloppe, forme, …]`. Formes canoniques `0`, `1`, `2` (`Envelope`, D-040) et
formes compressées `3`, `4`, `5` (`CompressedUnit`, `CompressedBatch`,
`CompressedBatchProof`, D-081, `docs/FORMAT.md`). Sa version est distincte de la version
d'opération et change avec la forme ou l'algorithme de signature (D-019).
_À éviter_ : paquet, message, trame

**Séparation de domaine** :
Préfixe ou contexte propre à chaque usage d'un hachage ou d'une signature, pour qu'une
valeur calculée pour un usage ne soit jamais valide pour un autre. Les 10 contextes exacts
du format v1, sans préfixe commun, sont : `mx/v1/op-id`, `mx/v1/merkle-leaf`,
`mx/v1/merkle-node`, `mx/v1/sig-op`, `mx/v1/sig-batch-root` (D-039, D-087),
`mx/v1/key-name` (D-098), `mx/v1/author-fp` (D-085), `mx/v1/name-id` (D-103),
`mx/v1/sig-custody` (D-164 ; voir `docs/FORMAT.md`) et `mx/v1/registry-fp` (D-142, D-163).
_À éviter_ : sel, préfixe magique

**Vecteur de référence** :
Entrée et sortie exactes, commitées, d'un encodage, d'un hachage ou d'une signature ; fixe
le format octet par octet (D-045).
_À éviter_ : exemple, fixture

**Surcoût** (par opération) :
Octets de l'enveloppe moins octets du contenu ; pour un lot entier, part de l'enveloppe
ramenée à une opération (D-033). L'étiquette de trame et l'en-tête de transport n'en font
pas partie.
_À éviter_ : overhead, en-tête (ambigu, et l'en-tête d'opération n'en est qu'une partie)

**Tient** (une enveloppe tient dans une trame) :
L'enveloppe peut partir seule dans une trame : sa taille est au plus le budget de trame
moins la réserve d'étiquette de trame, soit 196 o dans l'hypothèse de dimensionnement
(D-047).
_À éviter_ : « tient dans 200 o » (ignore la réserve d'étiquette)

**Forme compressée** :
Encodage d'une opération sur le fil dans lequel des champs sont remplacés par des références
(empreinte d'auteur, identifiant court de nom, préfixe de parent) que le récepteur résout
avec son dictionnaire, son registre et son journal (formes `3`, `4`, `5`). Le récepteur
reconstruit la forme canonique avant de vérifier : signature et `OpId` portent toujours sur
la forme canonique (D-081, D-084 à D-086, D-092, D-102, D-104). Une référence non résolue
est traitée comme un parent manquant.
_À éviter_ : forme signée compacte, forme courte

**Lot compressé** :
Lot entier compressé (forme `4`, `CompressedBatch`) ou lot avec preuve compressé (forme
`5`, `CompressedBatchProof`) dont chaque entrée est une opération en forme compressée
complète, sans auteur mis en facteur (D-094). La signature est celle de la racine du lot,
reprise telle quelle : racine et preuves d'inclusion portent sur les `OpId` de la forme
canonique, que le récepteur reconstruit entrée par entrée avant de les recalculer (D-081).
En forme `4`, un préfixe de parent peut aussi désigner un **parent interne**, c'est-à-dire
une entrée antérieure du même lot (D-104).
_À éviter_ : lot signé compact, lot à auteur commun

**Identifiant court de nom** (`ShortNameId`) :
Les 8 premiers octets de SHA-256(`"mx/v1/name-id"` ‖ texte du nom d'entité complet), qui
remplacent le nom dans la forme compressée au choix de l'émetteur, opération par opération
(D-086, D-092, D-103). Ce contexte de séparation de domaine lui est propre : aucune autre
empreinte n'en est un préfixe ni ne lui est égale. Chaque nœud le résout avec son
dictionnaire de noms.
_À éviter_ : alias, index de nom, ID d'entité

**Indice de nom** (`NameHint`) :
Message qui associe un identifiant court de nom au nom complet ; le récepteur le vérifie en
recalculant l'identifiant, sans faire confiance à l'émetteur (D-163).
_À éviter_ : alias, annonce de nom

**Dictionnaire de noms** (`NameDictionary`) :
Table propre à un nœud, définie dans `mx-crypto`, de l'identifiant court de nom vers le nom
complet ; elle ne contient que les noms des entités que le nœud reçoit, relaie ou écrit et
n'implémente pas `Resolver` (D-093, D-103). Sa capacité est bornée : elle évince d'abord
les entités inactives, et un nom évincé redevient une donnée manquante. Deux noms vus pour
un même identifiant court sont un conflit : l'entrée ne résout plus rien et le nom complet
est exigé pour cette entité (D-086).

**Empreinte d'auteur** (`AuthorFingerprint`) :
Les 4 premiers octets de SHA-256(`"mx/v1/author-fp"` ‖ clé publique), qui remplacent la clé
d'un auteur dans la forme compressée ; le récepteur la résout parmi les clés enrôlées
(D-085). Ce contexte de séparation de domaine lui est propre : aucune autre empreinte de clé
n'en est un préfixe ni ne lui est égale.
_À éviter_ : index d'auteur (ancien nom, attribué par le registre dans D-034)

**Empreinte de clé** (`KeyFingerprint`) :
Les 8 premiers octets de SHA-256(`"mx/v1/key-name"` ‖ clé publique), formatés en 16
caractères hexadécimaux minuscules dans le dernier segment du nom d'une opération de
registre (D-098). Distincte de l'**empreinte d'auteur** sur 4 octets (`mx/v1/author-fp`,
D-085) : aucune n'est préfixe de l'autre.
_À éviter_ : empreinte d'auteur (usage et contexte différents)

**Empreinte du registre** (`RegistryFingerprint`) :
Les 32 octets de SHA-256(`"mx/v1/registry-fp"` ‖ contenu canonique du registre), échangés au
`LinkUp`, puis sur chaque lien ouvert à la période de réconciliation, pour décider si les
opérations `_mx` partent en `Flash` ; au `LinkUp`, avant tout autre trafic. Un écart qui dure
espace les envois (D-142, D-163, D-171, D-195, D-267 ; `docs/FORMAT.md` §11).
_À éviter_ : hash du registre, empreinte d'auteur

**Résolveur** (`Resolver`) :
Trait pur de `mx-core`, qui n'est pas un port : donne les candidats d'un identifiant court de
nom (dictionnaire), d'une empreinte d'auteur (clés enrôlées) et d'un préfixe de parent
(journal). Ses candidats ne sont jamais crus : l'ouverture de la forme compressée les essaie
un à un, dans la limite de `MAX_RESOLUTION_TRIES = 16` combinaisons (nom, auteur, parents),
et garde celui dont la signature est valide (D-081, D-084, D-085, D-102). En lot compressé
(forme `4`), la résolution inclut aussi les parents internes issus des entrées antérieures
du même lot (D-104).
_À éviter_ : registre (le registre n'en fournit que les clés), index

**Préfixe de parent** (`ParentPrefix`) :
Les 16 premiers octets de l'`OpId` d'un parent, qui le remplacent dans la forme compressée
(D-084).
_À éviter_ : parent tronqué (la forme canonique garde l'`OpId` complet)

**Format v1** :
Format de l'opération et de l'enveloppe, gelé contre un budget de trame de 200 o (D-033, D-034,
D-046, D-097) et maintenu en gel de travail (`v1-rc`) jusqu'au palier MVP T9a (D-130). Sa
spécification normative est `docs/FORMAT.md` (D-095) ; une évolution majeure de l'opération ou de
l'enveloppe est une nouvelle version d'enveloppe (D-108) ; les trames ne sont pas figées (D-275).

## Lien et transport

**Transport** (port `Transport`) :
Le logiciel qui achemine les trames de mx d'un nœud à l'autre : le transport simulé de
`mx-sim`, l'adaptateur Zenoh (tranche 8) ou un transport écrit par l'intégrateur pour sa
radio. Il ajoute son en-tête de transport à chaque trame. Une instance par lien : le port
ne connaît pas l'identifiant de lien (D-051).
_À éviter_ : lien (le lien est le support physique), réseau

**Lien** :
Le support physique ou logique qui porte les trames de lien : radio, liaison série,
réseau IP. Un voisin peut être joignable par plusieurs liens.
_À éviter_ : transport, canal

**Identifiant de lien** :
Ce qui distingue les liens d'un nœud dans les événements du moteur (`LinkUp`, `LinkDown`,
`LinkRestored`, `LinkReady`, `FrameReceived`) et dans l'action `Send`, dès la tranche 3, même avec
un seul lien (D-051, D-193).
_À éviter_ : interface, port (sauf au sens réseau)

**Fenêtre de disponibilité** :
Intervalle de temps, décrit dans un scénario `mx-sim`, pendant lequel un lien prévisible
(satellite défilant, créneau radio) est utilisable (D-055).
_À éviter_ : créneau seul, coupure programmée (c'est l'inverse)

**Canal partagé** :
Support radio simulé à l'alternat : une seule émission à la fois entre tous les liens qui le
nomment, chaque nœud à son tour (D-206). Une trame reste adressée à un lien.
_À éviter_ : canal seul (le « channel » de Meshtastic est autre chose), lien partagé, diffusion

**Tourniquet** :
Ordre d'émission d'un canal partagé : à chaque libération, le nœud en attente d'indice le plus petit
au-dessus du dernier à avoir émis, sinon le plus petit (D-206).
_À éviter_ : file unique, tour de parole

**Préréglage** (LoRa) :
Jeu nommé de réglages radio de Meshtastic (`ShortFast`, `LongFast`) qui fixe le débit, donc la
portée et le temps d'antenne. Tous les nœuds d'un même canal radio ont le même.
_À éviter_ : profil seul (le profil de lien est la description simulée d'un sens), mode

**Temps d'antenne** :
Durée pendant laquelle un paquet occupe la radio de celui qui l'émet, préambule compris.
_À éviter_ : latence, durée de transfert

**Quota d'émission** :
Temps d'antenne permis à un nœud sur une heure glissante, répétitions comprises : 10 % en `EU_868`,
appliqué par Meshtastic et non par le cœur de mx (D-163).
_À éviter_ : *duty-cycle* seul, débit

**Rediffusion** :
Réémission d'un paquet par un voisin qui l'a entendu. Une **répétition** est chacune de ces
réémissions ; un **saut** en est une dans la chaîne, bornée par la limite de sauts.
_À éviter_ : relais (nom d'un nœud des scénarios, et le relais de mx transporte des opérations),
retransmission et réémission (par l'émetteur d'origine)

**Trame** (`Frame`) :
Bloc d'octets que mx remet au transport (`Transport::send`) ou reçoit de lui
(`Transport::poll_recv`) ; sa taille ne dépasse jamais le budget de trame. Elle commence
par l'étiquette de trame et contient des enveloppes, des messages de réconciliation ou des
acquittements (D-046, D-047).
_À éviter_ : paquet, datagramme, message ; trame seule pour désigner la trame de lien

**Trame composite** :
Trame qui réunit plusieurs opérations unitaires, accusés de garde et demandes de parents,
rangés par priorité jusqu'au budget de trame. Ce n'est pas un lot : chaque opération garde sa
propre signature (D-163).
_À éviter_ : lot, paquet groupé

**Budget de trame** (`transport.frame_bytes`, `budget_bytes`) :
Taille maximale d'une trame, en octets, **en-têtes de transport non compris** : 200 o dans
l'hypothèse de dimensionnement, au moins 200 o par configuration (D-046). C'est la valeur
passée en `budget_bytes` à l'ordonnanceur et à la réconciliation.
_À éviter_ : trame utile, MTU, taille de trame (ambigu avec la trame de lien)

**Budget par lien** (`FrameBudget`) :
Budget de trame propre à chaque lien d'un nœud (`LinkId → FrameBudget`), sans modifier le format
sur le fil ; les contraintes des petits liens (`ShortNameId`, empreinte sync réduite) ne
s'appliquent que sur les liens dont le budget l'exige, et une opération dépassant ce budget est
ignorée sur ce lien seulement (D-180).
_À éviter_ : budget global

**Budget mx utile** :
Charge utile réellement disponible pour une trame mx sur un lien physique donné, égale à
`MTU_physique − en-têtes de transport − surcoût de chiffrement` ; sert à qualifier les profils du
benchmark T6b sans masquer le coût du chiffrement de lien (D-180) et fixe le budget par lien à
l'ouverture (D-198).
_À éviter_ : MTU (qui inclut les en-têtes)

**Débit déclaré** :
Débit d'un lien annoncé par l'intégrateur, au rythme duquel un transport qui ignore la fin
d'émission rend le crédit d'octets en vol (D-196).
_À éviter_ : débit estimé (mesuré par la supervision des liens, tranche 11)

**Session de lien** :
État de chiffrement partagé par les deux nœuds d'un lien après une poignée de main ; coupée à la
révocation du voisin et renouvelée sans couper le lien (D-197).
_À éviter_ : session seule (la réconciliation et Zenoh ont les leurs), connexion

**Renouvellement de session de lien** :
Remplacement d'une session de lien assez âgée par une neuve, prévu à l'avance pour changer de
clés ; le moteur ne voit aucune coupure (D-268). Un voisin qui redémarre aussi tard passe pour un
renouvellement.
_À éviter_ : reconnexion, rotation (celle des clés partagées)

**Session de lien non prouvée** :
Session de lien ouverte à la demande du voisin pendant que notre propre demande attendait sa
confirmation, et où aucune trame n'a encore été reçue. Elle est fermée si notre demande est
abandonnée avant (D-228).

**Réouverture due au doute** :
Nouvelle demande de poignée de main émise, la session de lien restant en place, parce qu'une
trame de données est illisible alors qu'aucune trame valable n'est arrivée depuis un moment
(D-228).
_À éviter_ : renouvellement (celui de D-197 est prévu à l'avance), coupure

**Ancienne session de lien** :
Session de lien remplacée, gardée un temps borné pour lire seulement les trames encore en route ;
rien n'est plus émis sous elle (D-228, D-268).

**Attestation de lien** :
Signature, par la clé d'un nœud, de la clé dédiée au chiffrement d'un lien ; elle prouve au voisin
à qui il parle (D-134, D-197).
_À éviter_ : certificat, attestation seule (réservée à la signature d'une opération)

**Époque d'émission** :
Numéro propre à une ouverture de lien à clé partagée, unique pour tout le nœud et conservé d'un
redémarrage à l'autre, pour que deux trames ne soient jamais chiffrées de la même façon ; sans
objet quand le nœud n'a pas de stockage fiable (D-197).
_À éviter_ : HLC, version de clé

**Ouverture de lien** :
Ce qui va d'un `open` d'un lien à clé partagée à sa destruction, chez un émetteur. Ses trames se
distinguent de celles de ses autres ouvertures par l'époque d'émission (AES-256-GCM) ou par le
préfixe d'ouverture (XChaCha20-Poly1305) (D-227).
_À éviter_ : session de lien (elle suit une poignée de main)

**Préfixe d'ouverture** :
16 octets tirés au hasard à une ouverture de lien XChaCha20-Poly1305 et portés en clair par chacune
de ses trames ; ils ne doivent jamais se répéter sous la même PSK (D-197, D-227).
_À éviter_ : préfixe seul (préfixe d'entité, préfixe de parent), époque

**Annonce de clé** :
Numéro de la clé la plus récente de l'émetteur, porté par chaque trame d'un lien à clé partagée. Le
voisin qui la suit émet avec cette clé s'il la possède (D-227).
_À éviter_ : annonce seule, négociation

**Étiquette de trame** :
Octets que mx place en tête de chaque trame pour que le récepteur sache ce qu'elle
contient (enveloppe, message de réconciliation, acquittement…). Format fixé aux tranches 3
et 5 ; au plus 4 o pour une trame qui porte une seule enveloppe (D-047). La tranche 3
définit la trame d'enveloppe et la demande de parents (D-115).
_À éviter_ : en-tête de trame (ambigu avec l'en-tête de transport), type de message

**Demande de parents** :
Trame par laquelle un nœud demande à un voisin ce qui manque à une opération en attente :
des opérations désignées par préfixe, des noms désignés par identifiant court (D-115,
D-123).
_À éviter_ : requête, demande ciblée seule

**Réserve d'étiquette de trame** :
Les 4 o du budget de trame réservés à l'étiquette de trame quand on juge si une enveloppe
tient (D-047).

**En-tête de transport** :
Octets que le transport et les couches en dessous de lui (par exemple UDP et IP) ajoutent
autour d'une trame pour leur propre usage. Il ne compte pas dans le budget de trame
(D-046).
_À éviter_ : en-tête seul (ambigu avec l'en-tête d'opération), surcoût (réservé à
l'enveloppe)

**Trame de lien** :
Bloc d'octets que le lien envoie d'un seul coup : l'en-tête de transport puis la trame de
mx. Un lien entre dans l'hypothèse de dimensionnement si une trame de lien porte une trame
de 200 o plus l'en-tête de transport, sans fragmentation (D-046).
_À éviter_ : trame seule, paquet

**MTU** :
Taille maximale d'une trame de lien, fixée par le lien.
_À éviter_ : budget de trame (le budget ne compte pas l'en-tête de transport)

**Fragmentation** :
Découpage par le transport d'une trame trop grande pour une trame de lien en plusieurs
morceaux. Sans réémission, la perte d'un morceau fait perdre la trame entière ; un lien qui
fragmente une trame de la taille du budget n'entre pas dans l'hypothèse (D-046).
_À éviter_ : segmentation, découpage (seul)

**Mode « au mieux »** :
Mode de Zenoh qui émet chaque message une fois, sans réémission ; mode retenu, la garde de
mx assurant les réémissions (D-058, R-6). Le contrôle de congestion de Zenoh est un autre
réglage : `drop` pour toutes les trames (D-058).
_À éviter_ : best effort, mode non fiable

**Expression de clé** (Zenoh) :
Adresse texte sous laquelle Zenoh publie un message. Elle part en texte dans chaque
message, ou est **déclarée** une fois puis remplacée par un petit numéro. Le transport
Zenoh publie les trames sous une expression de clé par destination (D-049).
_À éviter_ : clé Zenoh (réservé à la correspondance avec un nom d'entité), topic, sujet

## Supervision des liens et choix du lien

**Supervision des liens** :
Mesure, par lien et par voisin, de la vivacité et de la qualité : suspicion, pertes, RTT,
débit estimé, ETX ; et classification d'un silence (D-053).
_À éviter_ : monitoring, surveillance, santé du lien

**État d'un lien** :
Ce que rend la supervision pour un lien : suspicion, pertes, RTT, débit estimé, ETX,
classification. Publié en `obs` (dernière valeur, perte sans conséquence), hors de `_mx`
(D-053).
_À éviter_ : statut du lien, qualité (seule)

**Signe de vie** :
Ce qui prouve qu'un voisin est joignable sur un lien. Toute trame reçue en tient lieu ; une
trame de signe de vie explicite n'est émise que si le lien est muet, à intervalle adaptatif,
et ses octets comptent dans le budget du lien. Non authentifié en v1 (D-053).
_À éviter_ : heartbeat, battement, ping, keepalive

**Suspicion** (phi accrual) :
Niveau continu de soupçon de panne d'un voisin sur un lien, calculé par le détecteur phi
accrual à partir de la distribution des intervalles entre signes de vie, au lieu d'un délai
fixe (D-053).
_À éviter_ : timeout, délai de garde

**ETX** :
Nombre attendu d'émissions pour qu'une trame passe sur un lien, dans les deux sens (D-053).

**Débit estimé** :
Débit qu'un lien peut écouler selon la supervision ; borne la contre-pression (D-053).
_À éviter_ : bande passante, capacité

**Sonde indirecte** :
Demande faite à un tiers de sonder un voisin muet (à la SWIM), pour distinguer lien coupé,
nœud perdu et partition. Type de message de trame ajouté en tranche 11 ; non authentifiée en
v1 (D-053).
_À éviter_ : ping indirect

**Classification** (d'un silence) :
Verdict de la supervision sur un voisin muet : **lien coupé**, **nœud perdu** ou
**partition**, distingués grâce aux autres liens et aux sondes indirectes. Critères exacts
fixés au PRD de la tranche 11 (D-053).

**Choix du lien** :
Décision, par opération, du ou des liens sur lesquels elle part : fonction pure de
`mx-sched` (classe, priorité, état des liens → liens retenus). Un `Flash` peut être doublé ;
l'idempotence par `OpId` absorbe le doublon (D-053).
_À éviter_ : routage (mx ne route pas), sélection d'interface

**Contre-pression** :
Règle du moteur : il ne demande une trame à l'ordonnanceur d'un lien (`next_frame`) que si le
crédit d'octets en vol du lien (contre-pression minimale par `Event::LinkReady`, D-193) et, à
partir de la tranche 11, le débit estimé du lien le permettent (D-053).
_À éviter_ : backpressure, contrôle de congestion (réservé au réglage de Zenoh, D-058)

**Crédit d'octets en vol** (`link_credit_frames`) :
Plafond d'octets qu'un moteur peut maintenir simultanément dans la file d'émission d'un lien
(`n × budget` ; 4 trames par défaut dans le moteur, coupé par défaut sous la façade `matrix`, qui
l'active voisin par voisin), décrémenté à chaque `Action::Send` et rechargé par
`Event::LinkReady` quand le transport achève la sérialisation ; `None` désactive la limite pour un
transport sans `LinkReady` (D-193).
_À éviter_ : fenêtre TCP, quota de lien

**Seau de travail** :
Réserve qui se remplit avec le temps et que le moteur dépense : pour vérifier une signature, et,
lien par lien, pour traiter un message de réconciliation ou une demande de parents, envoyer les
octets des opérations d'une réconciliation (avec dette) et demander des identifiants. Vide, le
travail attend. Borne un débit de travail, là où le crédit d'octets en vol borne ce qui est en
cours d'émission (D-202, D-241). Chaque lien ouvert garde une part égale du seau des
vérifications.
_À éviter_ : quota par `Tick`, limiteur

## Garde

**Garde** :
Mécanisme qui empêche la perte d'une opération `state` : conservation et réémission de
proche en proche (acquittement), puis par k gardiens (accusé de garde). Ne s'applique pas
aux `obs` (k = 0) (D-054).
_À éviter_ : custody (dans les textes), persistance

**Acquittement** (de proche en proche) :
Réponse d'un voisin qui a reçu une opération ; arrête la réémission vers ce voisin. Ne vaut
pas accusé de garde (D-054).
_À éviter_ : ack, accusé (seul)

**Gardien** :
Nœud, distinct de l'auteur, qui a accepté de conserver une opération `state` et l'a confirmé
par un accusé de garde. Déclaré par configuration (`StaticPolicy`, tranche 5), puis choisi par
score (`ScoredPolicy`, tranche 11). Un nœud feuille n'est jamais gardien (D-054, D-131, D-133,
D-159).
_À éviter_ : custodian, dépositaire, réplique

**Nœud feuille** (`leaf`) :
Nœud qui ne garde pas les opérations des autres et ne les relaie ni à la réception ni sur demande.
Le registre fait exception : quand l'empreinte d'un voisin diffère de la sienne, il envoie le sien
en entier. C'est un réglage, actif par défaut dans le profil de classe 0 et possible dans toute
classe matérielle (D-131, D-165, D-270).
_À éviter_ : client, nœud passif

**Accusé de garde** :
Message signé et horodaté (HLC) par un gardien, qui confirme la garde d'une ou plusieurs
opérations désignées par préfixe ; distinct de l'acquittement de proche en proche. Un accusé
postérieur à l'horizon de révocation de son gardien ne compte pas (D-054, D-164).
_À éviter_ : acquittement (réservé au proche en proche), ack

**Facteur de garde** (k) :
Nombre de gardiens distincts de l'auteur requis pour qu'une opération soit sécurisée, fixé
par classe de données : `state` 2, opérations de registre 2, `obs` 0 par défaut. Un nœud doit
déclarer au moins k gardiens (D-054, D-159, D-164).
_À éviter_ : facteur de réplication

**Sécurisée** (opération) :
Opération dont k gardiens ont confirmé la garde par un accusé qui compte. Une révocation de
gardien peut la rendre de nouveau non sécurisée. Seule une opération `state` sécurisée peut
être purgée (D-054, D-164).
_À éviter_ : répliquée, persistée, validée

**Quota** :
Limite de stockage local d'un nœud ; la purge le fait respecter (D-054). Prévu avec elle après le
MVP (D-221).

**Purge** :
Suppression locale d'opérations pour tenir un quota : d'abord les `obs` périmées, puis les
`Routine` anciennes ; jamais un `state` non sécurisé (D-054).
_À éviter_ : élagage, compaction, garbage collection, nettoyage

**Horizon de purge** :
Borne, à fixer avec la purge après le MVP (D-221), en deçà de laquelle la réconciliation ne redemande
pas les opérations purgées (D-054).
_À éviter_ : horizon seul (ambigu avec l'horizon de révocation)

## Signature

**Attestation** (`Attestation`) :
Ce qui prouve qu'une opération vient de son auteur : une signature unitaire (`Unit`), ou une
preuve d'inclusion et la signature de la racine du lot (`BatchProof`). Une opération reçue
en lot entier est conservée avec une `BatchProof` calculée par le récepteur (D-018, D-041).

**Forme de signature** :
Une des trois formes d'enveloppe : signature unitaire, lot entier, lot avec preuve (D-018).

**Signature unitaire** :
Signature Ed25519 d'une seule opération, sur son contexte et son `OpId`. Forme par défaut.
_À éviter_ : signature simple, signature individuelle

**Lot** :
Suite de N opérations d'un même auteur, attestées par une seule signature de leur racine de
lot.
_À éviter_ : batch, paquet

**Racine de lot** :
Racine de l'arbre de Merkle (RFC 9162) dont les feuilles sont les `OpId` du lot (D-020).
_À éviter_ : racine Merkle seule, hash racine

**Lot entier** :
Forme de signature où le lot voyage d'un bloc : le récepteur recalcule la racine, aucune
preuve ne circule (D-009, D-018).
_À éviter_ : mode lot (ambigu)

**Lot avec preuve** :
Forme de signature où une opération voyage seule avec sa preuve d'inclusion et la signature
de la racine. Sert surtout au relais d'une opération reçue en lot entier (D-018).
_À éviter_ : mode lot (ambigu)

**Preuve d'inclusion** :
Position de la feuille, taille du lot et hachages frères qui permettent de recalculer la
racine de lot à partir d'un `OpId` (RFC 9162 §2.1.3, D-020).
_À éviter_ : chemin d'audit, preuve Merkle

**Vérification groupée** :
Ouverture de plusieurs enveloppes de forme 0 en un appel (`open_all`) ; chaque signature
reçoit la vérification stricte, une à une (D-079). Ne pas confondre avec la signature par
lots.
_À éviter_ : vérification par lot, batch verify

**Vérification stricte** :
`verify_strict` d'Ed25519 : rejette clés et points `R` d'ordre faible (anti-malléabilité).

**Clé faible** :
Clé publique Ed25519 d'ordre faible (`VerifyingKey::is_weak`) ; refusée à l'enrôlement et à
la vérification (D-024, D-079).

**Graine** (de clé) :
32 octets dont `mx-crypto` dérive une paire Ed25519 ; le cœur ne génère aucune clé (D-044).
Ne pas confondre avec la graine d'un scénario `mx-sim` (D-016).

## Confiance

**Nœud** :
Participant du réseau, identifié par sa clé de nœud.
_À éviter_ : client, hôte (le système hôte est l'application qui embarque le nœud)

**Clé publique** (`PublicKey`) :
Clé publique Ed25519 de 32 octets, de nœud ou d'administration. Type de l'auteur, du
signataire (`Signer::public_key`) et des clés du registre (D-036).

**Clé de nœud** :
Paire Ed25519 propre à un nœud ; sa clé publique est l'auteur de ses opérations, et
fonde son identité de voisin (`NodeId`).

**Voisin** (`NodeId`) :
Nœud vu du réseau : destinataire d'une trame, émetteur, pair d'une réconciliation ou d'un
acquittement. `NodeId` enveloppe la clé publique du nœud ; il ne désigne jamais une clé
d'administration (D-036).
_À éviter_ : pair (sauf dans « réconciliation avec un pair »), auteur

**Émetteur** :
Voisin qui a transmis une trame, tel que l'annonce le transport ; non authentifié, il ne
prouve rien sur l'auteur des opérations qu'elle contient.
_À éviter_ : auteur, source

**Clé d'administration** :
Clé Ed25519 de l'ancre de confiance, distincte des clés de nœud, qui seule signe les
opérations de registre (D-027). Sa partie publique est une `PublicKey`, jamais un `NodeId` ;
elle ne peut pas être enrôlée, mais peut être révoquée (D-043, D-074).
_À éviter_ : clé racine, autorité, admin

**Ancre de confiance** :
La liste des clés d'administration, fixée par la configuration de chaque nœud (D-027).
_À éviter_ : racine de confiance

**Registre de clés** :
Ensemble, qui ne fait que croître, des enrôlements et des révocations valides d'un
théâtre ; répond à « la clé K est-elle autorisée pour une opération d'HLC h ? » (D-026).
_À éviter_ : annuaire, liste blanche, trousseau

**Opération de registre** :
Enrôlement, révocation, octroi ou retrait d'accès par préfixe : opération `state` de priorité
`Flash` dans la cellule réservée `_mx` (D-029, D-098, D-174). Nom et contenu sur le fil :
`docs/FORMAT.md` §9.

**Enrôlement** :
Opération de registre, signée par une clé d'administration, qui autorise une clé de nœud
dans le théâtre, éventuellement jusqu'à une expiration d'enrôlement (D-026, D-176).
_À éviter_ : inscription, ajout, autorisation (c'est son effet)

**Expiration d'enrôlement** (`expires_at`) :
HLC optionnel porté par un enrôlement : au-delà, cet enrôlement n'autorise plus la clé (un
nouvel enrôlement la renouvelle). Couvre un nœud honnête oublié hors ligne, jamais un vol de
clé (D-153, D-176).
_À éviter_ : TTL seul, révocation automatique

**Seuil d'administration** (`k_admin`) :
Nombre minimal de clés d'administration distinctes requis pour révoquer une clé
d'administration, imposer un horizon profond ou dépasser le quota anti-rafale (D-135, D-175).
_À éviter_ : quorum seul, multi-signature

**Préfixe d'entité** :
Préfixe de segments complets relatif au théâtre (`""`, `"c42"`, `"c42/state"`, …), sans
joker, jamais sous `_mx` ni `order`, qui borne le droit d'écriture d'une clé (D-174).
_À éviter_ : motif, expression de clé, wildcard

**Politique d'accès** (`AccessPolicy`) :
Règle d'écriture par préfixe d'entité (`can_write`), propagée dans le registre en mode
*fail-closed* par défaut (octroi et retrait définitif à horizon) ou fournie statiquement ; ne
s'applique ni à la garde ni au relais (D-174).
_À éviter_ : ACL seule pour le port, contrôle de lecture

**Révocation** :
Opération de registre, signée par une clé d'administration, qui retire définitivement
l'autorisation d'une clé au-delà de son horizon ; une clé révoquée ne se réenrôle pas
(D-026, D-028).
_À éviter_ : bannissement, exclusion (c'est son effet), désenrôlement

**Horizon de révocation** :
HLC porté par une révocation : les opérations de la clé d'HLC inférieur ou égal restent
valides, les autres sont rejetées partout. Plusieurs révocations : le plus petit horizon
l'emporte (D-028).
_À éviter_ : date de révocation, date de coupure

**Fichier d'exclusion** :
Fichier qui porte une même révocation (même clé, même horizon de révocation), signée par un ou
plusieurs administrateurs, une ligne chacun.

**Écriture retirée** (`is_cut_write`) :
Opération d'une clé révoquée, d'HLC supérieur à l'horizon de révocation, ou d'une clé enrôlée par
une clé d'administration révoquée avant cet enrôlement, sans autre enrôlement qui compte, quel que
soit alors l'HLC de l'opération : jamais appliquée, et jamais citée par un nœud qui connaît la
révocation (D-028, D-234). Sans rapport avec « retirer » un élément ou une clé, qui est une mutation.
_À éviter_ : écriture supprimée, écriture révoquée

**Antichambre** (`Aside`, `KeptAside`) :
Places bornées en mémoire, moins nombreuses en mode feuille (`docs/INTEGRATION.md`, « Mode
feuille »), distinctes des tampons d'attente et partagées entre les voisins, où une écriture retirée
citée reste gardée à part : elle n'a pas de valeur publiée et n'entre au journal qu'avec une
écriture qui en descend (D-234).
_À éviter_ : réserve (désigne ici l'étiquette de trame et le débit), tampon d'attente, quarantaine

**Écriture bloquée** (`WriteBlocked`) :
Opération `state` séparée des écritures non retirées les plus proches par plus de 12 écritures
retirées distinctes, ou qui descend d'une écriture bloquée. Elle n'est plus citée ni mise en file
d'envoi, et ne sert jamais de moitié à une preuve d'équivoque ; l'hôte est averti si elle n'est pas
elle-même retirée (D-234, D-252).
_À éviter_ : écriture refusée, opération en attente

**Entité en attente de recalcul** :
Entité d'un auteur révoqué dont l'état n'a pas encore été recalculé sans ses écritures
postérieures à l'horizon. Elle est recalculée avant tout usage, sinon au fil des `Tick`
(D-162).
_À éviter_ : entité sale, entité invalide

**Coupure totale** :
Révocation d'horizon 0 : aucune opération de la clé ne reste valide, y compris une
opération d'HLC 0 (D-028, D-074).

## Mesure

**Ligne de base** :
Ce à quoi la méthode d'une tranche est comparée. Tranche 1 : la signature unitaire (D-037) ;
tranche 2 : les mesures de la tranche 1 (D-096) ; tranche 6 : `NaiveHeads` (D-056, D-188).
_À éviter_ : référence (ambigu avec vecteur de référence)

**Opération de référence** :
Une des opérations fixes de la mesure du surcoût : `obs` sans parent
`/t1/c42/obs/track/7f3a`, `state` à un parent `/t1/c42/state/track/7f3a` (D-033, D-073) et,
en tranche 2, `state` à deux parents de contenu 32 o (D-080), HLC du 2026-01-01 ; définies
une seule fois dans `crates/mx-crypto/examples/surcout/reference.rs`.
_À éviter_ : opération de test, exemple

**`NaiveHeads`** :
Réconciliation naïve par échange de têtes, seconde implémentation de `Reconciler` dans `mx-sync` :
chaque pair, à son tour, lit les têtes de l'autre et en remonte les ancêtres par des demandes de
parents. Ligne de base de la réconciliation par plages (D-056, D-188).
_À éviter_ : sync naïve, baseline

**`NaiveIds`** :
Réconciliation naïve par envoi de tous les identifiants du journal, par tranches, troisième
implémentation de `Reconciler` dans `mx-sync` ; seconde ligne de base (D-188).
_À éviter_ : `NaiveHeads` (nom qu'elle portait avant D-188)

**Chiffre clé** :
Une des quatre mesures du brief qui comptent : n° 1 surcoût par opération ; n° 2 octets de
rattrapage, par plages vs `NaiveHeads` (et `NaiveIds`) ; n° 3 délai `Flash` sous charge sur liens
hétérogènes ; n° 4 pertes et reconvergence, HYDRIS seul vs avec mx (D-060).
_À éviter_ : KPI, indicateur

**Scénario** :
Fichier qui décrit une expérience : topologie, liens et leurs fenêtres de disponibilité,
charge par classe, coupures ; rejouable par graine. Le banc réel lit le même format
(D-016, D-055, D-059).
_À éviter_ : cas de test, fixture

**Banc réel** (`bench/`) :
Conteneurs et liens émulés par `tc netem`, qui rejouent les scénarios de `mx-sim` ; par
opposition au simulateur. Dossier sans code Rust (D-059, tranche 13).
_À éviter_ : banc de test seul, testbed, émulateur

**Profil netem** :
Réglage de `tc netem` d'un lien du banc réel : nominal, dégradé, coupure, lien qui bat
(D-059).

**Nœud de banc** :
Binaire construit sur la façade et un transport réel, qui joue un nœud dans le banc réel
(D-059, D-133).

**Console d'observation** :
Outil de développement local hors cœur (`tools/mx-console/`, workspace Cargo séparé, écoute
`127.0.0.1`) qui visualise les traces d'observation. Cible de `#144` (D-136), pas encore livrée et
reportée après le MVP (D-242) : piloter interactivement `mx-sim` (Phase 1) puis le banc Docker
(Phase 2) et exporter les sessions en scénarios TOML rejouables.
_À éviter_ : dashboard, interface de contrôle

**Trace d'observation** :
Journal NDJSON versionné produit par `mx-sim --trace` (et par le banc Docker après le MVP, D-242),
en mode `détaillé` ou `métriques seules`, lu par la console d'observation (`#144`, D-136).
_À éviter_ : log, dump

**Frontière de Pareto** (par profil) :
Ensemble des réglages (`frame_bytes`, mode d'encodage, lots) qui ne sont dominés par aucun autre
sur les métriques mesurées (octets sur le fil par octet utile, délai à débit fixé, convergence)
pour un profil donné de lien et de cargaison ; sortie du benchmark T6b (D-180).
_À éviter_ : optimum unique, taille universelle
