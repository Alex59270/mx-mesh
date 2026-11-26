# mx

Synchronisation et confiance pour réseaux maillés dégradés : journal d'opérations signé,
CRDT, priorités et réconciliation après partition, sous un système hôte comme HYDRIS.

Format : **terme** (nom dans le code, s'il existe), définition, synonymes à éviter. Un
terme = un sens.

## Organisation du travail

**Tranche** :
Unité du plan de travail (docs/PLAN.md) : un incrément vertical qui traverse toutes les
couches concernées et se teste de bout en bout. Ce que l'utilisateur appelle « étape » est
une tranche (D-034).
_À éviter_ : étape, phase, sprint

## Données et nommage

**Entité** :
Unité de donnée synchronisée, désignée par un nom d'entité unique. Une entité a une classe
et reçoit des opérations.
_À éviter_ : objet, ressource, enregistrement

**Nom d'entité** (`EntityName`) :
Identifiant unique d'une entité, `/theatre/cell/class/type/id`, 5 segments
`[a-z0-9_-]{1,64}` (D-015). Porté par le champ `id` de l'opération (D-005).
_À éviter_ : Name, chemin, clé (sauf « clé Zenoh »), identifiant d'entité dans le code

**Théâtre** (`theatre`) :
Premier segment du nom d'entité. Le registre de clés est propre à un théâtre (D-029).

**Cellule** (`cell`) :
Deuxième segment du nom d'entité.

**Cellule réservée `_mx`** :
Cellule réservée aux opérations de registre ; le système hôte ne peut pas y écrire (D-029).

**Clé Zenoh** :
Le nom d'entité sans son `/` initial ; conversion bijective (D-015).

**Classe** (`DataClass`) :
Troisième segment du nom d'entité, qui fixe la sémantique : `obs`, `state` ou `order`
(D-010). Codes sur le fil 0, 1, 2 (D-023).
_À éviter_ : Class, type (le type est le quatrième segment), catégorie

**Observation** (`obs`) :
Classe des valeurs qui se remplacent : seule la dernière compte, perte acceptable, hors DAG
(D-007). Son contenu est opaque pour mx (D-004).

**État** (`state`) :
Classe des données jamais perdues : CRDT par deltas, DAG par entité, sous garde.

**Ordre** (`order`) :
Classe réservée, interface vide ; toute opération `order` est rejetée (D-011).
_À éviter_ : commande

**Priorité** (`Priority`) :
`Flash` > `Immediate` > `Routine` ; codes sur le fil 2, 1, 0 (D-013, D-023).
_À éviter_ : urgence, niveau

## Journal

**Opération** (`Operation`) :
Unité du journal : une écriture sur une entité, signée par son auteur. Champs : version,
`id`, parents, HLC, auteur, classe, priorité, contenu (ARCHITECTURE §3.2).
_À éviter_ : Op (dans le code comme dans les textes), message, événement, transaction

**Contenu** (`payload`) :
Partie de l'opération propre à sa classe. Opaque pour une `obs` écrite par l'hôte ; en
forme canonique pour les contenus définis par mx (D-004, D-021).
_À éviter_ : charge utile, corps, données

**Identifiant d'opération** (`OpId`) :
BLAKE3, séparé par domaine, de l'encodage canonique de l'opération ; toujours recalculé,
jamais transporté (D-005).
_À éviter_ : hash, id (le champ `id` est le nom d'entité), empreinte

**Parents** :
Identifiants des têtes de la même entité connues à l'écriture (D-006) ; vide pour `obs`.

**Tête** :
Opération `state` d'une entité qu'aucune autre ne cite comme parent.

**Auteur** (`author`, `NodeId`) :
Clé publique Ed25519 qui a signé l'opération.
_À éviter_ : émetteur (l'émetteur est le voisin qui a transmis la trame, non authentifié)

**Opération vérifiée** (`VerifiedOp`) :
Opération dont l'attestation a été vérifiée ; seul type admis dans le `Store`. Construite
par `VerifiedOp::assume_verified`, réservé à `mx-crypto` et aux tests (D-025).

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

**Plafond de dérive** :
Avance maximale admise d'un HLC reçu sur le temps Unix local ; au-delà, l'opération est
rejetée (D-008, D-022).

## Format sur le fil

**Forme canonique** :
L'unique encodage CBOR admis pour une valeur : forme la plus courte, longueurs définies,
clés de map triées selon RFC 8949 §4.2.1, sans flottant ni étiquette ; toute autre forme est
rejetée au décodage (D-004, D-021). « CBOR déterministe », terme de la RFC, désigne la même
chose : dans nos textes, dire « canonique ».
_À éviter_ : normalisé, sérialisé trié

**Enveloppe** (`Envelope`) :
Unité sur le fil qui porte une opération ou un lot avec son attestation :
`[version d'enveloppe, forme, …]`. Sa version est distincte de celle de l'opération (D-019).
_À éviter_ : paquet, message, trame

**Trame** (`Frame`) :
Unité d'émission sur un lien, bornée par le budget d'octets du lien (200 o dans
l'hypothèse de dimensionnement). Une trame contient des enveloppes ou des messages de
réconciliation.
_À éviter_ : paquet, datagramme

**Surcoût** (par opération) :
Octets de l'enveloppe moins octets du contenu ; pour un lot entier, part de l'enveloppe
ramenée à une opération (D-033).
_À éviter_ : overhead, en-tête (l'en-tête n'en est qu'une partie)

**Format v1 provisoire** :
Format de l'opération et de l'enveloppe produit par la tranche 1 ; modifiable sans
compatibilité jusqu'à son gel à la fin de la tranche 2 (D-033, D-034).

## Signature

**Attestation** :
Ce qui prouve qu'une opération vient de son auteur : une signature unitaire, ou une preuve
d'inclusion et la signature de la racine du lot (D-018).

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
Vérification en une passe de plusieurs signatures unitaires, avec les contrôles de la
vérification stricte (D-024). Ne pas confondre avec la signature par lots.
_À éviter_ : vérification par lot, batch verify

**Vérification stricte** :
`verify_strict` d'Ed25519 : rejette clés et points `R` d'ordre faible (anti-malléabilité).

## Confiance

**Nœud** :
Participant du réseau, identifié par sa clé de nœud.
_À éviter_ : client, hôte (le système hôte est l'application qui embarque le nœud)

**Clé de nœud** (`NodeId`) :
Paire Ed25519 propre à un nœud ; sa partie publique est l'identité du nœud et l'auteur de
ses opérations.

**Clé d'administration** :
Clé Ed25519 de l'ancre de confiance, distincte des clés de nœud, qui seule signe les
opérations de registre (D-027).
_À éviter_ : clé racine, autorité, admin

**Ancre de confiance** :
La liste des clés d'administration, fixée par la configuration de chaque nœud (D-027).
_À éviter_ : racine de confiance

**Registre de clés** (`mx-registry`) :
Ensemble, qui ne fait que croître, des enrôlements et des révocations valides d'un
théâtre ; répond à « la clé K est-elle autorisée pour une opération d'HLC h ? » (D-026).
_À éviter_ : annuaire, liste blanche, trousseau

**Opération de registre** :
Enrôlement ou révocation : opération `state`, priorité `Flash`, sur l'entité
`/{theatre}/_mx/state/key/{clé en hexadécimal}` (D-029).

**Enrôlement** :
Opération de registre, signée par une clé d'administration, qui autorise une clé de nœud
dans le théâtre (D-026).
_À éviter_ : inscription, ajout, autorisation (c'est son effet)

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

**Coupure totale** :
Révocation d'horizon 0 : aucune opération de la clé ne reste valide (D-028).

## Crates

**`mx-core`** :
Types du domaine, validation, HLC, encodage canonique de l'opération, de l'enveloppe et des
valeurs génériques (D-017).
_À éviter_ : matrix-core, mx-model, mx-codec-cbor (crates disparus)

**`mx-crypto`** :
Primitives : `OpId`, signature, vérification stricte et groupée, arbre de Merkle et preuves.
_À éviter_ : matrix-crypto
