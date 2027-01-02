# Limites de mx : mise à l'épreuve

> Analyse du 2026-11-30, à l'état de `main` après la PR #60 (tranche 1 en cours).
> Ce document **ne décide rien** : il recense des limites pour nourrir les cadrages
> (`/grill-with-docs`) et la liste des menaces (`docs/SECURITE.md`, D-064). Une limite
> retenue devient une décision D-NNN ou une issue ; une limite écartée est justifiée ici.
>
> **Complément post-tranche 3 (2026-12-14)** : réflexion archivée,
> [`docs/recherche/reflexion-post-t3.md`](https://github.com/Alex59270/mx-mesh/blob/archive-docs-2026-12/docs/recherche/reflexion-post-t3.md)
> (propositions sur L-1, L-3, L-4, L-5, L-13, L-14, L-15, classes matérielles, veille 2025–2026 et
> séquencement).
>
> **Complément de veille (2026-12-17)** : l'audit des 16 axes d'innovation est archivé dans
> [`docs/recherche/veille-axes-innovation-2026-12-17/README.md`](https://github.com/Alex59270/mx-mesh/blob/archive-docs-2026-12/docs/recherche/veille-axes-innovation-2026-12-17/README.md)
> (suites tranchées dans D-151 à D-154).
>
> **Complément post-T6a (2026-12-26)** : l'audit complet des bottlenecks restants et le débat
> multi-modèles sont répartis par tranche dans
> [`docs/recherche/audit-bottlenecks-2026-12-26/README.md`](recherche/audit-bottlenecks-2026-12-26/README.md)
> (fiches T6b, T7a, T8, T9a / pré-gel `format-v1.0` et T11 ; suites déjà actées : D-194 à D-199).

Chaque limite donne : le **constat** dans le dépôt, l'**état de l'art** (sources en fin de
document), la **conséquence**, des **pistes**, et son **statut** :

- *connue* : déjà inscrite (risque R-x, décision D-x) ; l'apport ici est un complément ;
- *nouvelle* : absente des documents du dépôt.

Les calculs marqués « estimation » sont faits ici et restent à confirmer par la mesure
(issue #15, tranche 2).

## Synthèse

| # | Limite | Gravité | Statut | Tranche concernée |
|---|---|---|---|---|
| L-1 | Budget de trame déjà presque plein (signature, parents, nom) | haute | connue (R-1) + nouveau ; **traitée** | 2 (gel du format) |
| L-2 | Signé sans chiffrement : analyse de trafic | haute | nouvelle (angle) ; **parade lien T8** (D-134), E2E reporté T15 | 8, 15 |
| L-3 | Clé capturée dans un réseau partitionné | haute | connue (D-027, D-028) ; **mise en œuvre en T5b** (`#89`, `#90`, D-135, D-161, D-175, D-177) | 3, 5b |
| L-4 | Plafond de dérive HLC contre partitions longues | moyenne | connue (R-7) + nouveau ; **mesurée, règle décidée** (D-137) | 2, 4 |
| L-5 | Croissance des CRDT `state` | moyenne | connue (R-10) ; **mesurée en T4** (D-140), règle après le MVP (D-221) | 4, après MVP |
| L-6 | Pas de voie post-quantique dans 200 o | moyenne | connue en partie ; **close** (D-095) | 2 |
| L-7 | Réconciliation par plages : allers-retours sous forte latence | faible | nouvelle ; **reportée** (D-082) | 6 |
| L-8 | Règle de vérification Ed25519 non spécifiée pour d'autres implémentations | faible | nouvelle ; **close** (D-083) | 2 |
| L-9 | Positionnement face à l'existant (chiffrement, FIPS) | faible | connue en partie (R-9) ; **traitée** pour le format (D-087) | 15 |
| L-10 | `VerifiedOp::assume_verified` est publique | faible | nouvelle ; **traitée** par `check-deps` (D-035) | 3 |
| L-11 | Un hook `PreToolUse` qui échoue laisse passer l'outil | faible | nouvelle | outillage |
| L-12 | Le filet de `guard-hook` ne voit pas un mot de fusion reconstruit par le shell | faible | nouvelle | outillage |
| L-13 | La réponse à une demande de parents n'est pas plafonnée par voisin | faible | nouvelle (#177) ; **traitée** (#289, D-163) | 5 |
| L-14 | Une entité de registre à plus de 3 têtes concurrentes bloque l'opération d'administration finale | faible | nouvelle (#189) ; **traitée** en pré-T4 (`D-129`, `#214`) | pré-T4 |
| L-15 | La réponse à une demande de nom parcourt tout le journal pour chaque nom demandé | faible | nouvelle (#195) ; **traitée** en pré-T4 (`D-129`, `#213`) | pré-T4 |
| L-16 | La révocation à horizon ne garde pas l'historique des `obs` | faible | nouvelle (#238) ; **acceptée** (D-156), amendée par D-235 | 4, après MVP |
| L-17 | `mx` ne chiffre pas au repos (journal `redb` en clair sur disque) | moyenne | nouvelle (`#273`) ; **acceptée v1** (hôte responsable, D-157) ; relecture précisée par D-217 | 7a |
| L-18 | Le cœur exige `alloc` (*bare metal* sans *heap* hors périmètre v1) | moyenne | nouvelle (`#274`) ; **acceptée v1** (D-158) | 4 |
| L-19 | Après une révocation, l'hôte peut afficher une valeur révoquée pendant au plus `ceil(N / budget)` `Tick` | faible | nouvelle (cadrage T5) ; **acceptée** (D-162), mesurée en T5 | 5 |
| L-20 | Un gardien mort sans être révoqué compte encore pour `k` | moyenne | nouvelle (cadrage T5) ; **acceptée** jusqu'à `mx-link` (D-164) | 5, 11 |
| L-21 | Au-delà du plafond de têtes d'un auteur, le refus local prime sur la convergence des branches excédentaires | faible | nouvelle (cadrage T5b) ; **acceptée** (D-177) | 5b |
| L-22 | En mode *holdover* / diagnostic (`Action::ClockFault`), un nœud dont l'horloge reste en retard peut émettre des opérations antérieures à un horizon de révocation futur ; LoRaWAN lent (`51/115 o`) et 802.15.4 (`~104 o`) hors périmètre v1 | moyenne | nouvelle (cadrage T6) ; **acceptée v1** (D-180, D-182) | 6a, 6b |
| L-23 | Le pilote de `NaiveHeads` ne plafonne pas les identifiants qu'il demande : un pair hostile peut le tenir occupé | faible | nouvelle (#374) ; **acceptée** (D-188), ligne de base de mesure non câblée dans `mx-engine` | 6a |
| L-24 | Le renvoi d'une session ne couvre ni la première requête ni les opérations envoyées après la fin d'une session | faible | nouvelle (#400) ; **acceptée** (D-190) | 6a |
| L-25 | Goulot possible : rattrapage lent sous fortes pertes, et longue chaîne de `state` sur une seule entité | moyenne | nouvelle (#414) ; **acceptée en T6a** (D-192), à surveiller dans chaque mesure et simulation | 6a, 6b, 7a |
| L-26 | L'empreinte de plage est une somme d'`OpId` : un auteur autorisé aux moyens de calcul très importants pourrait fabriquer des ensembles de même empreinte | faible | nouvelle (2026-12-25) ; note de coût, puis décision avant `format-v1.0` (D-201) | 6b, 9a |
| L-27 | Les plafonds de réconciliation bornent un `Tick`, pas un débit : un pair hostile peut faire émettre et calculer bien plus qu'il n'envoie, sur son lien | moyenne | nouvelle (revue externe, 2026-12-25) ; crédit d'octets en vol (D-193, 0 drop sur les liens lents) et seaux de travail par unité de temps (#487, #488, D-202, D-241) livrés ; file d'envoi d'un lien sans crédit toujours sans capacité ; façade : crédit par voisin, coupé par défaut (D-254) | 6b |
| L-28 | Flash et pile du monolithe classe 0 au-dessus de la cible (`sha512::compress512`, `Engine` par valeur, forme 4 liée) | haute | nouvelle (`#427`, 2026-12-26) ; `prune()` `O(M)` (`O(R × M)` si `R` éléments/clés avec ≥ 1 retrait ou ≥ 2 `adds`) + `opt-level = "z"` livrés, `sha2` compact + ICF (`#435`), cible fixée par D-194, avant `#283` / `#342` | 6b, après MVP |
| L-29 | L'HLC n'est pas un ordre causal : même un nœud honnête peut émettre `HLC(enfant) < HLC(parent)` (`max_clock_pull`, D-137) | faible | documentée (`#428`, 2026-12-26) ; **acceptée** (FORMAT §2.4, tri topologique DAG dans `mx-engine`) | 6a, format-v1.0 |
| L-30 | La garde ne purge jamais son suivi : `StaticPolicy::ops` et `CustodyState::reported` grandissent avec le nombre d'opérations `state` | moyenne | nouvelle (`#429`, 2026-12-26) ; constat ouvert | après le MVP, avant de persister la garde (D-223, `#437`) |
| L-31 | Sous pertes, la réparation de `_mx` peut tarder : après trois envois perdus, l'attente double, jusqu'à `sync_period_max` (1 h) | moyenne | nouvelle (`#453`, 2026-12-26) ; **acceptée** (D-200) | 6b |
| L-32 | Après une révocation, une écriture honnête posée sur une écriture retirée peut ne pas atteindre un nœud qui était coupé (D-234) | moyenne | nouvelle (`#486`, 2026-12-27) ; réduite, ouverte, suivie par `#521` ; trafic sur plusieurs entités **accepté** pour le MVP | 6 |
| L-33 | Une clé révoquée peut être acceptée de nouveau après le retrait d'une clé d'administration ou une remise à zéro du journal | moyenne | nouvelle (cadrage T7a, 2026-12-27) ; **acceptée** (D-219, D-222, D-230, D-239) | 7a |
| L-34 | Sur un lien Zenoh en UDP, une déclaration d'abonnement perdue peut rendre un sens muet toute la session | haute | nouvelle (`#476`, 2026-12-27) ; ouverte, suivie par `#550` | 8 |
| L-35 | MVP sans purge : le journal des `state`, de `_mx` et des `obs` de noms neufs grandit sans borne, sur disque et en mémoire | moyenne | nouvelle (2026-12-28) ; `state` et `_mx` : **acceptée** jusqu'à la purge (D-221) ; `obs` de noms neufs : ouverte, suivie par `#583` | 7a, après MVP |
| L-36 | Un journal remplacé par une ancienne copie, ou amputé d'opérations, n'est pas détecté au démarrage | moyenne | nouvelle (2026-12-28), extraite de L-17 ; **acceptée** (D-217) | 7a |
| L-37 | Après le retrait d'une `obs` révoquée, un voisin non informé est sollicité à chaque échange | faible | nouvelle (#592) ; **acceptée** (D-235) | 6 |
| L-38 | Avec `reconcile = false`, le relais d'un remplacement de session de lien chiffré perd la file d'envoi | moyenne | nouvelle (`#472`, 2026-12-28) ; **acceptée** | 8 |
| L-39 | Sur un lien chiffré lent, les réponses de poignée de main peuvent retarder le trafic | moyenne | nouvelle (`#472`, 2026-12-28) ; **acceptée** pour le MVP, borne suivie par `#623` | 8 |
| L-40 | En XChaCha20-Poly1305, au-delà de 68 ouvertures du voisin sous une même clé, des trames enregistrées peuvent être acceptées de nouveau | moyenne | nouvelle (`#471`, 2026-12-28) ; **acceptée** (D-227) | 8 |
| L-41 | Une coupure qui perd une `obs` déjà envoyée, avec une horloge d'hôte en retard : les nouvelles valeurs du nœud sont ignorées par ses voisins jusqu'à ce qu'un voisin lui rende la perdue | faible | nouvelle (#544, D-225) ; ouverte | 7a |
| L-42 | L'hôte ne peut pas remettre à un `matrix::Node` en marche une opération de registre signée ailleurs | moyenne | nouvelle (2026-12-29, #599) ; ouverte, suivie par `#672` | 9 |
| L-43 | Après une révocation connue, des écritures locales et des réceptions relisent l'historique de leur entité | faible | nouvelle (`#521`, 2026-12-30) ; **acceptée** | 6 |
| L-44 | Des chaînes d'écritures retirées reçues en même temps peuvent n'entrer ni les unes ni les autres si elles dépassent l'antichambre : de plusieurs voisins, et un seul voisin peut suffire quand plusieurs entités en ont chacune une longue | moyenne | nouvelle (`#521`, 2026-12-31) ; plusieurs voisins : **acceptée** ; cas d'un seul voisin : **accepté** pour le MVP (2027-01-01), correction après le MVP | 6 |

**Cadrage de la tranche 2 (2026-12-01).** L-1 : D-080, D-081, D-084 à D-088, D-091 à D-094.
L-2 : D-089. L-3 : D-090 (issues des tranches 3 et 5). L-4 : D-090 (étude HLC à graines en
tranche 2, règle en tranche 4). L-6 : D-095. L-8 : D-083, D-095. L-9 : D-087. L-5, L-7 et
L-10 restent reportées (D-082). Audit de Heilmeier : D-097.

Les trois limites hautes touchent le **format sur le fil**. Au gel du format v1 (#88, D-097) :
L-1 est traitée, L-2 close, L-3 reportée sans effet sur le fil (D-107, D-113).

---

## L-1 : le budget de trame est déjà presque plein

**Constat.**

- Le surcoût fixe est d'environ 142 o pour une `obs` et 179 o pour un `state` à un parent
  (R-1, D-033) : auteur 34 o, signature 66 o, 34 o par parent. Une enveloppe « tient » à
  196 o au plus (D-047).
- Le code ne borne pas le nombre de parents d'une opération (`crates/mx-core/src/operation.rs`).
- Un nom d'entité admet 5 segments de 1 à 64 octets (`crates/mx-core/src/lib.rs`), soit
  environ 330 o au maximum. Aucune règle ne relie la longueur du nom au budget de trame.

**Conséquence** (estimation).

- Un `state` à **deux** têtes concurrentes fait environ 213 o et ne tient plus. Or l'écriture
  qui fusionne deux branches après une coupure est le cas normal : l'opération la plus grosse
  arrive au pire moment.
- Un nom long ne tient jamais, quelle que soit la forme de signature.

**État de l'art.** LoRa en Europe (EU868) plafonne la charge utile à 222 o aux débits rapides
et à 51 o en SF12, avec 1 % de temps d'émission [LORA-EU868, LORA-LIM]. L'hypothèse de 200 o
exclut donc les radios les plus contraintes ; D-046 le dit pour le transport, mais pas pour
le lecteur qui choisit une radio.

**Pistes.**

1. Plafond de parents dans `Operation::new`, avec une règle de fusion en plusieurs
   opérations quand les têtes sont trop nombreuses.
2. Longueur maximale de nom déduite du budget (ou dictionnaire de noms : identifiant court
   sur le fil, nom complet en registre).
3. Demi-agrégation des signatures EdDSA pour les lots : environ la moitié de la taille
   [HALF-AGG, HALF-AGG-TIGHT]. Coût : cryptographie non standard, sans bibliothèque mûre.
4. Écrire dans `INTEGRATION.md` la classe de radios exclue par l'hypothèse de 200 o.

### Décompte octet par octet (forme 0, signature unitaire)

Calculé sur l'encodage réel (`Operation::to_value`, `Envelope::encode`) pour l'`obs` de
référence de D-033 (`/t1/c42/obs/track/7f3a`, contenu de 64 o). Retombe sur l'estimation de
D-033 ; à confirmer par la mesure (#15).

| Champ | Octets | Remarque |
|---|---|---|
| Signature Ed25519 | 66 | 64 o + en-tête CBOR de 2 o |
| Clé d'auteur | 34 | clé publique complète |
| Nom | 23 | texte complet, répété à chaque opération |
| HLC | 9 | entier CBOR de 64 bits |
| Versions, classe, priorité, cadres CBOR | 8 | la classe est en double (nom et code) |
| Contenu | 66 | 64 o + 2 o |
| **Enveloppe** | **≈ 206** | surcoût ≈ 142 o |

Chaque parent d'un `state` ajoute 34 o. Signature, auteur et nom font environ 70 % du
surcoût ; seule la signature est incompressible.

### Leviers

Déjà prévus en tranche 2 (D-034) :

| Levier | Gain estimé |
|---|---|
| Index court d'auteur attribué par le registre | ≈ −31 o |
| Théâtre et cellule implicites | ≈ −8 o |
| Code de classe redondant supprimé | −1 o |
| Auteur mis en facteur dans un lot | −34 o par opération après la première |

Proposés par cette analyse (à cadrer) :

| Levier | Gain estimé | Contrepartie |
|---|---|---|
| Parents tronqués à 16 o | −17 o par parent | marge de collision réduite (128 bits) |
| Identifiant court d'entité (voir ci-dessous) | ≈ −14 o | dictionnaire de noms |
| HLC compact (écart à une époque, 6 o) | ≈ −3 o | époque de référence à fixer |
| Champs bruts de taille fixe au lieu de chaînes d'octets CBOR | ≈ −2 o par champ | écart au CBOR générique |
| Lot : une signature pour N opérations | 66/N o par opération | attente du lot ; inutile pour un `Flash` isolé |

Estimation avec tous les leviers : `obs` de 64 o ≈ 140 o, `state` à 2 parents ≈ 175 o ;
les deux tiennent dans 196 o. Tous les leviers changent l'encodage, donc les `OpId` et les
vecteurs : ils sont à décider **avant le gel du format v1**.

### Étude : nom complet envoyé une fois, identifiant court ensuite

**Principe retenu par le porteur (2026-11-30).** Chaque nœud tient un dictionnaire
identifiant court → nom complet. La première opération d'une entité (ou une définition
envoyée à part) porte le nom complet ; les suivantes, l'identifiant court.

**Règle de sûreté.** La signature et l'`OpId` restent calculés sur le **nom complet**
(forme canonique actuelle). L'identifiant court n'est qu'une compression du fil : le
récepteur reconstruit le nom avant de vérifier. Un dictionnaire faux ne produit qu'une
signature invalide (rejet), jamais une donnée mal attribuée.

| # | Risque | Gravité | Parade |
|---|---|---|---|
| 1 | Entrée absente (définition perdue, partition, nouveau nœud) : l'opération ne peut pas être vérifiée | haute | Mise en attente et demande ciblée du nom, comme un parent manquant |
| 2 | Deux nœuds attribuent le même identifiant à deux noms, de part et d'autre d'une partition | haute si compteur | Identifiant **auto-certifiant** : `id = empreinte(nom complet)` tronquée ; aucune coordination |
| 3 | Collision fabriquée par un nœud hostile (chercher un nom de même empreinte) | moyenne | 8 o (2⁶⁴ essais) plutôt que 6 o (2⁴⁸, faisable, estimation) ; deux noms vus pour un même identifiant → repli sur le nom complet pour cette entité |
| 4 | Dictionnaire empoisonné (fausse correspondance annoncée) | moyenne | Supprimé par l'identifiant auto-certifiant : la correspondance se recalcule |
| 5 | Un nœud capturé livre la carte de toute l'organisation s'il garde l'architecture globale | haute | Ne garder que les noms des entités reçues ou relayées ; stockage chiffré ; inscrire dans `docs/SECURITE.md`. **Traité (D-093)** : dictionnaire limité aux noms utiles, menace inscrite (M-2) ; stockage chiffré reporté |
| 6 | Mémoire (≈ 30 o par nom, ≈ 3 Mo pour 100 000 entités, estimation) ; l'éviction ramène au risque 1 | faible | Éviction des entités inactives d'abord ; un nom oublié est redemandé |
| 7 | La première opération paie le nom complet ; un nom long ne tient pas dans 196 o | moyenne | Longueur maximale de nom telle que la forme complète tienne, ou définition envoyée juste avant |
| 8 | Un identifiant stable reste traçable ; la définition passe en clair une fois | faible | Inchangé par rapport à aujourd'hui ; traité par L-2. **Traité (D-089)** : chiffrement par lien en prérequis de déploiement (M-1) |
| 9 | Nouvel état dans le cœur, cas limites | faible | Proptest et scénarios `mx-sim` à dictionnaires désynchronisés |

**Recommandation.** Identifiant de 8 o = empreinte tronquée du nom complet, avec la même
fonction de hachage que l'`OpId` (voir L-9) ; signature et `OpId` sur le nom complet ;
identifiant inconnu traité comme un parent manquant ; dictionnaire limité aux noms utiles au
nœud. Gain ≈ −14 o par opération (23 o → 9 o).

**Statut final (gel du format v1, 2026-12-08) : traitée.** Cible D-080 atteinte en forme
compressée, en régime établi (`docs/RESULTATS.md`, tranche 2) ; la forme canonique, signée et
hachée, ne tient pas. Leviers retenus : D-084 à D-086, D-091, D-092 ; abandonnés : D-094. Reste
ouvert, hors format : le coût d'amorçage (premier message d'un auteur ou d'un nom, rattrapage).

## L-2 : signé n'est pas confidentiel, l'analyse de trafic reste possible

**Constat.** Aucun chiffrement d'enveloppe (phases suivantes, `ARCHITECTURE.md` §1). Sur un lien
que l'hôte n'a pas chiffré, chaque opération expose en clair : le nom
(`/théâtre/cellule/classe/type/id`), la priorité, l'HLC et
la **clé publique de l'auteur**.

**Conséquence.**

- La clé publique est un identifiant stable : elle permet de suivre un nœud dans le temps.
- La priorité `Flash` signale à un observateur le moment d'un événement urgent.
- Les noms révèlent l'organisation (théâtres, cellules, types d'entités).

**État de l'art.** Sur les radios P25, les seuls identifiants d'unité en clair suffisent à
analyser le réseau, et une attaque active localise tous les utilisateurs [P25-BLAZE,
P25-SCHNEIER]. La parade classique est la sécurité du flux de trafic (masquer présence et
propriétés des messages) [TRAFFIC-ANALYSIS].

**Pistes.**

1. Faire d'un chiffrement **par lien** (clé de réseau) un prérequis de déploiement, au même
   titre que R-8 ; mesurer son coût (de l'ordre de 16 o de tag par trame, estimation).
2. Envisager un chiffrement de l'en-tête (nom, priorité, auteur) distinct du contenu.
3. Inscrire la menace dans `docs/SECURITE.md`.

**Statut (D-089, 2026-12-01 ; amendé par D-134, 2026-12-14) : parade de lien retenue en T8.**
`mx-crypto-link` livre `AEAD-PSK` à clé partagée, `external` et `noise` (sans essai sur radio ni
petite carte), que l'hôte branche lui-même ; aucun mode n'est choisi par défaut (D-240, D-256,
`docs/INTEGRATION.md` §9, `docs/SECURITE.md` M-1). Le chiffrement E2E / d'en-tête v2 reste
reporté à la tranche 15 (D-108).

## L-3 : clé capturée dans un réseau partitionné

**Constat** (choix acceptés).

- D-027 : chaque clé d'administration suffit seule à enrôler et à révoquer ; une révocation
  compte même si son auteur est révoqué. Conséquence écrite : « une clé d'administration
  capturée peut révoquer toutes les autres », échec fermé.
- D-028 : les opérations d'HLC ≤ horizon restent valides ; l'antidatage sous l'horizon reste
  possible.
- Vérifié dans `crates/mx-registry/src/lib.rs` (`admit`, `keep_revocation`) : la
  révocation ne garde pas son auteur, et le plus petit horizon gagne.

**Conséquences non écrites.**

1. **Déni de service total par une seule clé d'administration.** Révoquer toutes les clés
   de nœud et toutes les autres clés d'administration à l'horizon 0 coupe tout le théâtre.
   La seule réparation est de reconfigurer chaque nœud (nouvelle ancre). En réseau partitionné
   pendant des jours, c'est une indisponibilité de plusieurs jours.
2. **Enrôlements fantômes antidatés.** Une clé d'administration capturée, puis révoquée avec
   un horizon h > 0, peut encore signer des enrôlements d'HLC ≤ h : ils restent valides.
   D-028 confie le choix de h à la prudence de l'administrateur, mais la capture d'une clé
   d'administration n'a pas de « dernier contact sûr » évident.
3. **La révocation ne voyage qu'avec la connectivité.** De l'autre côté d'une partition, la
   clé capturée écrit et est acceptée jusqu'à la reconnexion.
4. **Bombe de branches (équivoque).** Une clé capturée peut créer des milliers de branches
   concurrentes sur une entité. Le DAG de hachages garantit la convergence, mais la fusion
   suivante doit citer des milliers de parents : elle ne tient plus dans une trame (L-1).

**État de l'art.**

- Le graphe de hachages rend les CRDT tolérants aux nœuds byzantins et aux attaques Sybil
  [BFT-CRDT] : c'est le choix de mx, et il est sain.
- Ces schémas **tolèrent** l'équivoque sans la détecter ni la sanctionner [EQUIVOCATION,
  BLOCKLACE].
- Dans les réseaux ad hoc mobiles (MANET), la littérature conclut qu'une révocation viable
  exige une forme de vote ou de seuil, et que les listes de révocation ne sont pas toujours
  disponibles [MANET-REVOCATION, VCER].

**Pistes.**

1. Seuil k sur n **pour la seule révocation d'une clé d'administration** et pour l'horizon 0
   massif, en gardant une clé seule pour révoquer une clé de nœud (la révocation urgente
   reste possible). D-027 a écarté le seuil pour toutes les révocations ; ce cas restreint
   n'a pas été évalué.
   L-3 ne bloque pas le gel (D-107). La forme du seuil (k révocations ordinaires, ou FROST,
   signature Ed25519 standard de 64 o) est choisie au cadrage de la tranche 5b (D-113, D-161, #90) ;
   aucune des deux ne change le fil.
2. Détection d'équivoque : plusieurs têtes concurrentes du même auteur sur la même entité
   sont un signal ; l'exposer en métrique, voire en preuve transmissible pour révocation.
3. Quota de têtes par auteur et par entité dans `mx-dag` (tranche 3).

**Statut (revue post-T3, 2026-12-14 ; complété par D-159, D-175 et D-177) : mise en œuvre en 5b.**
Seuil `k_admin`, trois verrous convergents (`k_admin`, horizon profond `Δ`, quota `R_max` par
tranches HLC fixes, invalidation sans circularité des opérations terrain post-horizon d'un admin
révoqué au seuil `k_admin`, y compris ACL) et trame `05` étendue livrés par `#90` ; preuve
auto-portante et plafond de têtes (`#89`, D-177). Limite de déploiement (D-159) : `k = 2`
gardiens hors auteur exige au moins 3 nœuds ; sous ce seuil, la garde et la propagation de
révocation redeviennent *best-effort*.

## L-4 : plafond de dérive HLC et partitions longues

**Constat.** Un HLC reçu au-delà de « maintenant + plafond de dérive » est rejeté
(`DEFAULT_MAX_DRIFT_MS`, `crates/mx-core/src/hlc.rs`)  ; valeur : D-137.
Le contexte annonce des partitions de plusieurs jours sans NTP garanti (`ARCHITECTURE.md` §2).
R-7 traite le nœud en avance.

**Conséquences** (estimation).

- **Faux rejet d'un nœud honnête.** Un quartz courant dérive d'environ 20 ppm, soit environ
  1,7 s par jour. Après environ 3 jours sans synchronisation, l'écart entre deux nœuds
  honnêtes peut dépasser le plafond : les écritures du nœud en avance sont rejetées.
- **Contagion.** Un nœud hostile peut avancer du plafond, presque, à chaque échange et gagner les
  arbitrages LWW ; les nœuds honnêtes qui reprennent son HLC propagent cette avance.

**Mesure (tranche 2, `docs/RESULTATS.md`).** L'estimation ci-dessus est trop optimiste : les
deux horloges dérivent, le plafond est franchi dès 1,45 jour à ±20 ppm, et 3,33 % des paires
honnêtes sont rejetées à 2 jours (médiane).

**État de l'art.** Pour les horloges de confiance, un nœud compromis peut pousser les nœuds
honnêtes vers des dates arbitrairement lointaines, par contagion ; la parade est de ne pas
laisser les messages des pairs régler l'horloge locale [TRIHARD]. Les synchronisations
byzantines gardent des **bornes** plutôt qu'une valeur [DOUCEUR-HOWELL].

**Pistes.**

1. Mesurer en simulation (`mx-sim`) le taux de faux rejets en fonction de la durée de
   partition et de la dérive des horloges.
2. Plafond de dérive fonction du temps écoulé depuis la dernière synchronisation, ou
   ré-horodatage accepté d'une écriture rejetée.
3. Borner l'avance que la réception d'un HLC peut imposer à l'horloge locale.

**Statut final (gel du format v1, 2026-12-08) : mesurée.** Étude de la tranche 2 : le plafond est
franchi dès 1,45 jour à ±20 ppm (`docs/RESULTATS.md`). La règle (pistes 2 et 3) est décidée en
tranche 4 avec ces chiffres (D-090) ; le plafond actuel est un paramètre, pas un champ du fil.

**Règle (cadrage de la tranche 4, 2026-12-16) : décidée** (D-137, complétée par D-151 pour le
garde-fou d'horloge physique locale à seuil long multi-auteurs en tranche 6). Plus de plafond de
dérive sur `state` et `_mx`, fenêtre des `obs`, plafond de tirage de l'horloge locale (piste 3) et
compteur d'anomalie par auteur : les valeurs sont celles de D-137 et de `docs/INTEGRATION.md` §4
(D-111).

**Constat simulé (`mx-sim`, `8c782971`, 2026-12-29).** Cinq nœuds en maillage complet, 10 % de
pertes, l'horloge d'un seul nœud décalée : à 9 min d'écart, les positions (`obs`) passent ;
à 11 min, celles du nœud en avance sont refusées par les autres, **sans erreur pour celui qui
écrit**, et un nœud en retard refuse celles des autres. Les `state`, alertes comprises, passent
jusqu'à 24 h d'écart, le plus grand essayé.

## L-5 : croissance des CRDT `state`

**Constat.** R-10 : les marqueurs de suppression d'un OR-Set ne sont compactés que sous
stabilité causale, qui n'arrive jamais si un nœud est perdu.

**État de l'art.** La suppression des marqueurs demande une coordination globale ou la
stabilité causale [CAUSAL-STABILITY] ; les delta-CRDT qui les nettoient quand même risquent
de devoir retransmettre l'**état complet** [CONFLICTSYNC, DELTA-CRDT]. Les métadonnées
grandissent en général avec le nombre de répliques [CRDT-OVERVIEW].

**Conséquence.** À 1 kbit/s, une retransmission d'état complet peut durer des heures.

**Piste.** Décider **qui déclare un nœud mort** (décision de gouvernance, signée comme une
opération de registre ?) pour débloquer la stabilité causale : renvoyé après le MVP (voir
ci-dessous).

**Statut final (gel du format v1, 2026-12-08) : reportée** à la tranche 4 (D-082), sans effet sur
le format.

**Cadrage de la tranche 4 (2026-12-16, complété par D-153).** La tranche 4 mesure la croissance de
l'état et du journal (D-140) sans rien purger. Qui déclare un nœud mort, l'horizon de purge qui
borne la rétroactivité de D-028, la convergence face aux opérations tardives, l'index 16 o et le
signal d'audit associé se tranchent après le MVP (D-153, amendée par D-221) ; piste candidate : une
révocation à horizon vaut déclaration de mort.

## L-6 : pas de voie post-quantique dans 200 o

**Constat.** `ARCHITECTURE.md` §1 note ML-DSA-44 hors budget ; R-9 renvoie un changement de
primitive au champ `version`.

**État de l'art.** ML-DSA-44 : 2 420 o par signature. FN-DSA-512 (Falcon) : 666 o par
signature, 897 o de clé publique, norme FIPS 206 non finalisée, signature délicate à
implémenter en temps constant [FN-DSA-COSE, PQ-SIZES].

**Conséquence.** Aucune signature post-quantique ne tient dans une trame. Le passage ne serait
pas un changement de `version`, mais un changement de modèle : fragmentation, ou signature
des seules racines de gros lots. Le format v1 ne doit pas être présenté comme évolutif sur ce
point.

**Piste.** Écrire, au gel du format, ce que deviendrait le format post-quantique (lots
obligatoires ? fragmentation ?), même sans l'implémenter.

**Statut final (gel du format v1, 2026-12-08) : close** (D-095, complétée par D-154). La voie
envisagée (signature des seules racines de lots, fragmentation) est écrite dans `docs/FORMAT.md`
§8, non implémentée. Complément NIST (D-154) : ML-KEM-768 = 1 184 o de clé publique et 1 088 o de
chiffré (1 568 o est ML-KEM-1024) ; une hybridation `X25519 + ML-KEM-768` n'est envisageable qu'en
T15 sur le palier 3 (≥ 1 200 o) ; tailles ML-DSA-44 et FN-DSA-512 : `docs/FORMAT.md` §8 (D-111).

## L-7 : réconciliation par plages sous forte latence

**Constat.** Réconciliation par plages écrite à la main (P-2), tranche 6 ; chiffre clé n° 2 en
octets et allers-retours contre `NaiveHeads`.

**État de l'art.** Le nombre **logarithmique d'allers-retours** est l'inconvénient majeur de la
méthode ; elle échange des allers-retours contre des octets [RBSR, SET-UNION].

**Conséquence.** Sur satellite ou HF (aller-retour de plusieurs secondes), avec des trames de
200 o qui obligent à découper davantage, le temps de rattrapage peut être dominé par la
latence, pas par les octets.

**Piste.** Ajouter aux scénarios `mx-sim` de la tranche 6 un lien à forte latence, et mesurer
le **temps** de rattrapage en plus des octets.

**Statut final (gel du format v1, 2026-12-08) : reportée** à la tranche 6 (D-082), sans effet sur
le format.

## L-8 : règle de vérification Ed25519 pour une autre implémentation

**Constat.** mx vérifie toutes les signatures avec `verify_strict` d'`ed25519-dalek`
(D-079), ce qui est cohérent entre nœuds mx.

**État de l'art.** Les bibliothèques Ed25519 divergent sur la validité de certaines signatures
(vérification avec ou sans cofacteur, ZIP-215, clés faibles) ; la plupart ne suivent pas les
recommandations récentes [EDDSA-TAMING, EDDSA-NIST]. Les vecteurs 100 à 111 de l'errata de la
RFC 8032 viennent de ce travail [RFC8032-ERRATA].

**Conséquence.** Un hôte qui réimplémente la vérification dans un autre langage peut juger
autrement la même opération : deux nœuds ne convergent plus.

**Piste.** Écrire la règle de vérification dans la spécification du format et ajouter les
vecteurs de l'errata aux tests de `mx-crypto`.

**Statut final (gel du format v1, 2026-12-08) : close** (D-083, D-095). `verify_strict` est
conservée, ZIP-215 écartée ; la règle est dans `docs/FORMAT.md` §6.4 et les vecteurs 100 à 111 de
l'errata de la RFC 8032 sont dans les tests de `mx-crypto`.

## L-9 : positionnement face à l'existant

**État de l'art.**

- Ditto : CRDT pair à pair sur BLE, Wi-Fi Aware et réseaux ad hoc ; produit fermé
  [DITTO-MESH]. Affirmations commerciales.

**Constat.** BLAKE3 ne figure dans aucun référentiel FIPS (R-9) ; il sert à l'`OpId` et au <!-- historique: D-087 -->
Merkle, donc en changer change tous les identifiants. Ed25519 figure dans FIPS 186-5
(connaissance générale, à vérifier pour le référentiel visé).

**Conséquence.** Le différenciateur crédible de mx est l'ouverture, le déterminisme rejouable
et des chiffres publiés ; il lui manque le chiffrement et un référentiel cryptographique
reconnu.

**Piste.** Décider avant le gel du format si l'`OpId` doit utiliser SHA-256 (ou SHA-3) pour
garder une voie FIPS sans changer de version plus tard.

**Statut final (gel du format v1, 2026-12-08) : traitée pour le format.** SHA-256 remplace BLAKE3 <!-- historique: D-087 -->
pour l'`OpId`, le Merkle et les empreintes (D-087), avant le gel : la voie FIPS reste ouverte sans
changer de version ; Ed25519 est dans FIPS 186-5. Le chiffrement, qui manquait aussi, est un
prérequis de déploiement (D-089, D-097) ; le référentiel visé reste à vérifier.

**Positionnement (D-124) :** l'usage visé est civil ; les références propres aux marchés de
défense ont été retirées de cette section.

## L-10 : `VerifiedOp::assume_verified` est publique

**Constat.** `crates/mx-core/src/lib.rs` : `VerifiedOp` est « le seul type admis dans le
`Store` » (D-025, D-041), mais son seul constructeur, `assume_verified`, est public et ne
vérifie rien.

**Conséquence.** La garantie repose sur la discipline, pas sur le compilateur : tout crate
peut fabriquer une opération « vérifiée ».

**Pistes.** Restreindre la construction à `mx-crypto` (jeton de capacité, type scellé, ou
déplacer `VerifiedOp` dans `mx-crypto`) ; à défaut, un contrôle `xtask` qui interdit l'appel
hors de `mx-crypto` et des tests.

**Statut.** Traitée par D-035, constat de D-114 : `xtask check-deps` (`xtask/src/calls.rs`) refuse
tout appel à `assume_verified` hors de `mx-crypto/src`, de `mx-store-redb/src` et du code de test.
`mx-store-redb` l'appelle à la relecture de son journal pour les opérations hors `_mx`, dont il ne
revérifie pas la signature (L-17). Le type scellé reste possible si ce contrôle se révèle
insuffisant.

## L-11 : un hook `PreToolUse` qui échoue laisse passer l'outil

**Constat.** Si `xtask guard-hook` échoue (compilation, délai de 60 s), Claude Code laisse
passer l'outil (comportement par défaut, gardé sur décision de l'utilisateur). **Conséquence.**
Seul le second filet, `permissions.deny` de `.claude/settings.json`, reste actif.

## L-12 : le filet de `guard-hook` ne voit pas un mot de fusion reconstruit par le shell

**Constat.** `xtask guard-hook` découpe la commande shell en segments (guillemets simples et
doubles respectés ; séparateurs `;`, `&&`, `||`, `|`, retours à la ligne), puis analyse les
jetons de chaque segment. Il bloque les écritures de fusion (`gh pr merge`, `gh api .../merge`
ou mutation GraphQL `mergePullRequest`, `git push` vers `main`) et les écritures sous
`docs/adr/`, y compris dans un wrapper, un alias ou une chaîne exécutée, sans bloquer les
lectures (`gh pr view` avec `mergedAt`/`mergeStateStatus`, `gh issue create` dont le titre ou
le corps cite `merge`, `gh pr list --search merge`) ni `git merge --ff-only`. Un mot construit
à l'exécution (variable, concaténation, base64) ou un contenu de fichier lu par un programme
(`--body-file`, `-F`, `--input`, heredoc écrit puis exécuté) échappe encore au filet ; un texte
cité dans une ligne mêlant commande de données et autre programme peut aussi être analysé.
**Conséquence.** `permissions.deny` et la relecture restent les autres filets.

## L-13 : la réponse à une demande de parents n'est pas plafonnée par voisin

**Constat.** Un nœud qui reçoit une demande de parents (FORMAT §11, D-123) parcourt son
journal pour chaque préfixe demandé et renvoie une trame par opération trouvée. Le coût
d'une demande est borné (8 références au plus), mais rien ne limite le nombre de demandes
qu'un voisin peut envoyer, ni le nombre de réponses émises vers lui. **Conséquence.** Un voisin
enrôlé mais défaillant ou hostile peut faire travailler un voisin et occuper le lien radio
en répétant ses demandes. Relevé à la relecture de #177 (#171). **Statut (revue post-T3,
2026-12-14) : planifiée en tranche 5** (passage par `mx-sched` avec budget/crédits par lien,
`docs/SECURITE.md` M-8).

**Statut (#289, D-163, 2026-12-20) : traitée.** Les demandes de parents et leurs réponses
passent par l'ordonnanceur du lien : la demande hérite de la priorité de l'opération qui
attend et bascule vers un autre lien direct ouvert après trois échecs par défaut sur le même
voisin (réglable par classe, sans multi-sauts) ; la file des réponses est bornée par lien
(capacité configurable par classe, excédent écarté et compté) et, pour un même lien, les
réponses émises sont plafonnées à un budget de trame par `Tick` (les réponses en excès
attendent le `Tick` suivant) ; les autres liens restent servis.

**Depuis `#488` (D-241).** Les demandes de parents d'un lien sont traitées au débit d'un seau. La
part d'un budget de trame par `Tick` vaut pour un lien qui a du crédit ; sur un lien sans crédit,
les réponses urgentes entrent toutes dans la file d'envoi sans l'attendre. Sans débit déclaré, les
réponses ne paient pas le seau d'octets (L-27).

---

## L-14 : une entité de registre à plus de 3 têtes concurrentes bloque l'opération d'administration finale

**Constat.** Une opération de registre admet au plus 3 parents (D-091). Quand une entité
`_mx` a plus de 3 têtes concurrentes, l'écriture locale de l'administrateur replie les têtes
par des opérations de fusion à contenu vide, que `fold_heads` produit hors de
`stage_registry` : elles sont insérées localement, mais `Registry::admit` les refuse chez les
pairs (contenu invalide), et l'opération d'administration finale y reste en attente de ses
parents. **Conséquence.** Panne de vivacité, pas de sûreté : aucune opération non autorisée
n'est admise, mais l'enrôlement ou la révocation visé n'arrive pas chez les pairs. Relevé à
la relecture de #189. **Statut (D-129, 2026-12-14) : traitée en pré-T4** (`#214` : `_mx`
émis avec `parents = []`, clés d'ancre dans `author_candidates`).

---

## L-15 : la réponse à une demande de nom parcourt tout le journal pour chaque nom demandé

**Constat.** Pour chaque identifiant de nom d'une demande de parents, `name_reply` appelle
`entity_ops`, qui parcourt tout le journal (le port `Store` n'a pas d'index par entité) et
lit chaque opération. Une demande peut porter jusqu'à `MAX_REQUEST_REFS` (8) noms.
**Conséquence.** Un pair enrôlé mais hostile obtient une amplification : une petite trame de
demande coûte à son voisin huit parcours complets du journal, répétés à volonté (voir
L-13, qui ne plafonne pas non plus le nombre de demandes). Relevé à la relecture de #195.
**Statut (D-129, 2026-12-14) : traitée en pré-T4** (`#213` : indexation `ops_by_prefix`,
`entity_ops`, `entities_by_author` dans `mx-ports::Store` via D-051 ; plafond de réponses `L-13`
livré en T5 via `mx-sched`, `#289`).

---

## L-16 : la révocation à horizon ne garde pas l'historique des `obs`

**Constat.** Le journal ne garde que la dernière `obs` par entité (D-007). Il enlève celle qu'une
révocation écarte (D-235), jamais celle qu'une règle d'accès écarte, qui peut être annulée.
**Conséquence.** (1) L'état final après révocation ne dépend de l'ordre d'arrivée
que pour les entités `state` : une `obs` honnête supplantée avant la révocation est perdue
(D-138), et la propriété de révocation ne porte pas sur `obs`. (2) Une `obs` admise sous une
`obs` écartée par une règle d'accès (retrait ACL) est appliquée à l'état et publiée, mais absente du
journal (`Ingestion::AppliedNotStored`) : elle n'est ni relayée, ni réconciliée, et disparaît au
redémarrage. Sous une `obs` écartée par une révocation, elle est rangée, relayée et réconciliée
(D-235). (3) ~~`recompute` charge dans le cache d'états toutes les entités de l'auteur
révoqué~~ : résolu par #239, `recompute` ne charge plus d'entité absente du cache, qui reste
borné. (4) ~~L'éviction d'une `obs` perd les `obs` appliquées mais non stockées~~ : résolu par #239,
le moteur retient, hors de la borne du cache, la dernière `obs` appliquée sans être stockée de
chaque entité, et l'état rechargé en part. Ces entrées n'existent qu'après un retrait par règle
d'accès ; la purge, après le MVP (D-221), les supprimera. **Statut
(D-156, 2026-12-17 ; D-235, 2026-12-28) : acceptée** ; le point (2) ne vaut plus que pour les
règles d'accès.

---

## L-17 : `mx` ne chiffre pas au repos (D-157)

**Constat.** Le journal persistant (`redb`) est stocké en clair sur disque ; un nœud physiquement
capturé révèle son journal ainsi que son état CRDT et son dictionnaire de noms en mémoire
(`docs/SECURITE.md` M-2). Ni le chiffrement de lien (D-134, transit) ni l'E2E (D-145, T15) ne
couvrent l'état au repos d'un nœud autorisé. **Conséquence.** Le chiffrement du support (système
de fichiers chiffré, FBE, LUKS, FileVault, trousseau OS) est un prérequis à la charge de l'hôte
(`docs/INTEGRATION.md` §9). Un intégrateur qui exige un chiffrement au repos côté bibliothèque
doit fournir une variante dédiée de `Store` (`mx-store-redb-encrypted`). **Statut (D-157,
2026-12-18 ; complétée par D-179, 2026-12-22) : risque accepté en v1** (responsabilité de l'hôte).
Le `Store` local est dans la frontière de confiance. `mx-store-redb` contrôle à l'ouverture un
CRC-32 par ligne, contre la corruption matérielle seulement, et ne revérifie que les signatures des
opérations `_mx` (D-217), contre un faux enrôlement écrit dans le fichier. Ne sont pas détectés :
une fausse valeur hors `_mx` écrite avec une somme juste (affichée localement, rejetée par les
pairs), une opération supprimée, un fichier remplacé par une ancienne copie.

---

## L-18 : le cœur requiert `alloc`, le *bare metal* sans *heap* est hors périmètre v1 (D-158)

**Constat.** Les 6 crates du cœur et `mx-crdt` compilent en `#![no_std]`, mais dépendent tous
d'`extern crate alloc` (D-129, D-131). **Conséquence.** Un microcontrôleur sans allocateur global
(Cortex-M0, RTOS statique sans `malloc`) ne peut pas intégrer `mx` en v1 (`docs/INTEGRATION.md`
§4). Un profil minimal `obs`-only sans `alloc` (émission signée sans DAG ni CRDT) est envisageable
en v2 si un intégrateur le demande. Par ailleurs, la tenue sur classe 0 n'est mesurée que sur
l'hôte, avec compilation croisée (`#241`) : elle reste à confirmer sur MCU réel. **Statut (D-158,
2026-12-18) : acceptée en v1.**

## L-19 : fenêtre de valeur périmée après une révocation (D-162)

**Constat.** En classe 0, le recalcul après révocation est étalé : au plus `max_recalc_per_tick`
entités par `Tick` (8 par défaut). **Conséquence.** Une entité de l'auteur révoqué qui n'a pas
encore été recalculée garde, chez l'hôte, la valeur déjà publiée, qui peut contenir une écriture
révoquée, pendant au plus `ceil(N / budget)` `Tick` (N : entités de l'auteur). Aucune écriture
révoquée n'est relayée pendant ce temps, et une entité touchée par un événement est recalculée
d'abord. Si l'auteur révoqué écrit d'avant son horizon pendant le parcours, un nœud à budget de
recalcul (classe 0) peut ne plus annoncer d'échéance alors qu'une `obs` révoquée reste à
recalculer : sans autre événement ni `Tick`, elle reste affichée (défaut antérieur à #592). #592
y ajoute une voie, limite acceptée (choix de l'utilisateur, 2026-12-29), suivie par #668 avec la
première : quand l'`obs` qu'un autre auteur avait sur une entité est enlevée
du journal, l'auteur révoqué peut y ranger une écriture plus ancienne, que son parcours ne compte
pas (essai à budget 8, hors dépôt ; `b742a18c` recalcule tout au premier `Tick`). Le
récit 19 du PRD #229 (« ne jamais afficher une valeur révoquée ») est amendé par
D-162. La durée réelle est une mesure de clôture de la tranche 5 : 8, 32 et 125 `Tick` pour 64,
256 et 1 000 entités avec un budget de 8 (`docs/RESULTATS.md`, tranche 5, #275). Le pic de tas
du recalcul reste d'environ 120 o par entité de l'auteur révoqué (121 Ko pour 1 000) jusqu'à
#298 ; depuis le parcours paginé du port `Store` (D-168), avec un store qui l'implémente
nativement (`mx-store-mem`), il ne dépend plus du nombre d'entités de l'auteur : 25,4, 25,7 et
25,0 Ko pour 64, 256 et 1 000 entités en classe 0 (`docs/RESULTATS.md`, tranche 5, #298), un
terme constant. Le repli par défaut du port, replié sur `entities_by_author`, matérialise la
liste complète des entités de l'auteur et retrouve un pic linéaire. **Statut (D-162,
2026-12-19) : acceptée.**

## L-20 : un gardien mort sans être révoqué compte encore (D-164)

**Constat.** La garde de la tranche 5 (`StaticPolicy`) ne détecte pas la mort d'un gardien : seul
`mx-link` (tranche 11) suit la vie des voisins. **Conséquence.** Un accusé reçu d'un gardien
détruit ensuite compte toujours : une opération peut être dite sécurisée alors qu'une seule copie
survit hors de l'auteur. Parade en v1 : l'opérateur révoque la clé du gardien perdu ; ses accusés
postérieurs à l'horizon tombent, l'opération redevient non sécurisée et l'auteur réémet vers les
gardiens restants (D-164). **Statut (D-164, 2026-12-20) : acceptée jusqu'à la tranche 11.**

## L-21 : refus local au plafond de têtes concurrentes (D-177)

**Constat.** Pour bloquer une bombe de branches d'une clé capturée (`#89`, L-3), le moteur rejette
localement (`Refusal::TooManyHeads`) toute opération `state` entrante qui porterait les têtes
concurrentes non fusionnées de son auteur sur une entité au-delà de `max_heads_per_author` (8 en
classe 0, 16 hors classe 0). **Conséquence.** Si un auteur équivoque massivement et que deux nœuds
reçoivent ses branches dans un ordre différent (ou qu'un nœud fusionne plus tôt qu'un autre), ils
peuvent ne pas retenir exactement les mêmes branches excédentaires tant que l'auteur n'est pas
révoqué. Un écrivain honnête ne maintient qu'une tête de sa propre clé ; l'anti-DoS prime ici sur
la convergence des branches excédentaires d'un auteur fautif. **Statut (D-177, 2026-12-21) :
acceptée.**

## L-22 : horloge locale en retard en mode *holdover* et liens ultra-étroits hors v1 (D-180, D-182)

**Constat.** (1) Le garde-fou d'horloge physique locale (D-182) privilégie la disponibilité en mode
diagnostic + *holdover* (`Action::ClockFault`) plutôt que le blocage des écritures locales : un
nœud isolé dont l'horloge reste durablement en retard continue d'émettre. (2) Les liens à charge
utile inférieure à une opération compressée (`LoRaWAN` DR0–DR3 `51 / 115 o`, `IEEE 802.15.4`
`~104 o`, et pire cas `197 o` sur `MeshCore` `184 o`) ne peuvent porter les opérations v1 sans
fragmentation ni format dédié (D-180). **Conséquence.** (1) Des écritures locales émises sous
horloge en retard perdent les arbitrages LWW sur `obs` et peuvent porter un HLC antérieur à un
horizon de révocation choisi sur l'horloge de l'administrateur (d'où la recommandation de calibrer
l'horizon sur le dernier HLC observé de la clé). (2) Les capteurs LoRaWAN SF9–SF12 et 802.15.4 pur
sont hors périmètre v1 (voie v2 ou fragmentation sous AEAD côté transport). (3) Deux cas ne sont
pas couverts par le garde-fou d'horloge (D-185, D-187) : un démarrage direct dans le futur, que ni
le plancher ni le monotone ne détectent, et un saut en avant de l'horloge murale survenu pendant un
*holdover* de démarrage (`BelowFloor`) : il n'émet aucun nouveau défaut, et l'horloge stable
au-dessus du plancher suffit pour en sortir, sur l'heure sautée, qu'aucun contrôle ne confronte
alors au temps monotone ; l'HLC local suit cette heure et reste monotone. (4) L'échéance des
réconciliations périodiques est datée en temps Unix (D-189) : après une correction de l'heure vers
le passé, une session notée dans le futur est traitée comme échue, donc la période repart de
l'heure corrigée ; sans cela le lien resterait muet jusqu'au `LinkUp` suivant. **Statut (D-180,
D-182, 2026-12-22) : acceptée en v1.**

## L-23 : le pilote de `NaiveHeads` ne plafonne pas les identifiants demandés (D-188)

**Constat.** Le pilote d'un échange de têtes demande les parents de chaque identifiant qu'il ne
détient pas, jusqu'aux opérations connues. Il ne demande jamais deux fois un identifiant et
abandonne une poursuite dont la réponse ne répond à rien, mais il n'a pas de plafond sur le nombre
d'identifiants d'une session. **Conséquence.** Un pair hostile peut répondre par des parents
toujours nouveaux et occuper le pilote, en mémoire (identifiants déjà demandés) et en messages.
`NaiveHeads` est une ligne de base de mesure, non câblée dans `mx-engine` : le risque ne touche pas
un nœud en production. Côté serveur, `heads_after` balaie le journal depuis le curseur sans
`WorkLimits` : une demande de têtes coûte un parcours du journal, et un pair qui en enchaîne peut
occuper le CPU du serveur, sans plafond comme en a `Range`.
**Statut (D-188, 2026-12-23) : acceptée.**

## L-24 : le renvoi d'une session ne couvre ni la première requête ni les opérations qui la suivent (D-190)

**Constat.** Le moteur renvoie la dernière requête de session sans réponse, mais seulement quand le
pair a déjà répondu à la session : la perte de la première requête est reprise par la période
(`sync_period`, 30 s par défaut). Les opérations que la fin d'une session fait envoyer (`to_send`)
voyagent dans des trames d'opération sans accusé : si la dernière est perdue, la session suivante,
une période plus tard, les renvoie. **Conséquence.** Une perte à ces deux endroits coûte une
période, pas la session entière. Une chaîne de `state` dépendants dont une opération n'arrive pas
(trame refusée par la file du transport, perdue) se rattrape par les demandes de parents, une
trame de réponse par demande : ce n'est pas « une opération par `Tick` ». Mesuré (`mx-sim`, deux
nœuds, 9,6 kbit/s, file de 4 096 o, 2 000 opérations d'une seule entité écrites d'un côté pendant
une coupure, D-192) : 3 640 s, soit 11 fois le transport (333 s) ; avec 10 entités, 580 s. La
cause est le trou créé par une trame refusée, pas la période. Dans un montage plus dur (#373 : trois
nœuds, une écriture toutes les 100 ms au lieu de 6 s), la même chaîne prend 11 520 s (médiane de
3 graines), soit environ 35 fois le transport d'un saut (`docs/RESULTATS.md`). Depuis #404, une
réponse de session plus courte laisse, dans la trame composite, la place d'une demande de
parents : si cette trame est perdue, le renvoi ne répète pas la demande, et les opérations qu'elle
**demandait**, comme celles qu'elle portait, peuvent attendre la session suivante.

**Constat simulé (`mx-sim`, `8c782971`, 2026-12-29).** Une opération `state` `Immediate` n'est
jamais relayée (`docs/INTEGRATION.md`, « Relais `Flash` ») : perdue, elle attend la réconciliation.
Cinq nœuds en maillage complet, liens de 10 Mbit/s, `sync_period` par défaut : délai médian de
6 ms, mais p99 de 16 s dès 5 % de pertes (pire de 3 graines) et de 48 s à 30 % (pire de
30 graines). Ce qui est urgent s'écrit en `Flash`, relais allumé ; à deux nœuds, le relais n'aide
pas.

**Ce que le renvoi des alertes ne couvre pas (D-272, #564).** Une alerte `Flash` repart deux fois,
3 s et 8 s après son premier envoi. **`mx-node` écrit en `Routine` tout ce qui vient de TAK** : il
n'y gagne rien, sa seule écriture `Flash` étant d'administration. Restent à la relance ou à la
réconciliation : les écritures `Immediate` et `Routine` ; une alerte écrite plus de 8 s avant la fin
d'une coupure ; au-delà de 32 alertes en attente sur un lien ; les trois envois perdus. Sur un lien
à crédit, un renvoi attend le crédit et les données `Flash` et `Immediate`.

**Ce que le renvoi coûte (D-272).** Mémoire calculée, le reste simulé.
- **Mémoire** : 80 o par alerte en attente, soit au pire 2 560 o par lien (32 alertes), hors réserve
  de la liste.
- **Lien lent sans crédit** : les renvois d'une rafale partent d'un bloc, devant les `Routine`
  (`docs/RESULTATS.md`, `#564`). Parades : `link_credit` ou `flash_repeat(id, false)`.
- **Relance (D-271)** : un renvoi reçu après un silence fait relancer l'échange par le voisin, qui
  émet plus de réconciliation.
- **Garde** : un gardien qui a accusé réception reçoit quand même les deux renvois, inutiles ; tant
  qu'il n'a pas accusé réception, la garde seule réémet.
- **Budget abaissé** : une alerte que la file écarte garde sa place jusqu'à ce que la file se vide.

**Statut (D-190, 2026-12-24, corrigé par D-192, 2026-12-25, complété par #404, 2026-12-26) :
acceptée.**

## L-25 : goulot possible, le rattrapage après une longue coupure (D-192)

**À relire avant toute mesure ou simulation de rattrapage.** Mesures de `mx-sim`, 200 o par trame,
9,6 kbit/s, file de 4 096 o, 2 000 opérations écrites d'un seul côté pendant une coupure. Le temps
de transport seul serait de 333 s ; les colonnes ne comparent pas la même topologie (deux nœuds sans
perte, trois nœuds avec les rafales de S2).

| Contenu du journal | Sans perte | 30 % de perte en rafales |
|---|---|---|
| 2 000 `obs` (2 000 entités) | 530 s | 8 200 et 10 000 s (graines 1 et 2) |
| 2 000 `state` sur 10 entités | 580 s | 6 660 s (médiane, 8 graines, relecture de #416) |
| 2 000 `state` sur une entité | 3 640 s | 33 100 et 22 300 s (graines 1 et 2) |

Mesures publiées depuis (#373, `docs/RESULTATS.md`, 10 000 opérations communes, rafales de 30 %,
`Range`) : 2 000 opérations indépendantes d'un seul côté, 10 300 s (médiane, 13 graines sur 13) ;
10 % d'écart éparpillé des deux côtés, 0 graine sur 13 en 6 h.

**Ce qui coûte.** (1) Sous perte, une seule requête est en vol par lien et chaque perte attend un
délai de renvoi ou la session suivante : c'est l'écart le plus grand avec le transport. (2) Une
opération `state` ne se lit pas sans ses parents : un trou dans une longue chaîne se comble par
demandes successives. (3) Sur un lien rapide, l'aller-retour limite, pas le débit : 5 000 `obs` en
100 s à 1 Mbit/s.

**Depuis #629 (2026-12-30, D-266).** L'attente de renvoi est plafonnée à 4 fois le délai tiré de
l'aller-retour mesuré et descend à 500 ms : à 30 % de perte en rafales, les rattrapages simulés de
2 000 écritures passent de 6 702 à 2 734 s (`obs`), de 7 362 à 4 242 s (10 entités) et de 32 048 à
21 328 s (une entité), médianes de 30 graines. Le goulot reste : une seule requête en vol par lien.
Montage, cas plus lents et trames refusées : `docs/RESULTATS.md`, « Attente de renvoi d'une requête
de réconciliation (#629) ». Le tableau ci-dessus date d'avant ce changement.

**Ce qui ne coûte pas.** Le journal ne garde qu'une `obs` par entité, la dernière (contrat de
`Store::insert`) : un nœud qui revient ne télécharge jamais d'anciennes observations. Un mode
« dernier état d'abord » pour les `obs` n'apporterait donc rien.

**Règle d'usage** (`docs/INTEGRATION.md` §8) : ce qui change souvent s'écrit en `obs` ; un objet,
une entité `state`. Le cas de 2 000 `state` sur une entité est un cas extrême retenu comme test de
robustesse, pas un usage attendu ; aucune fréquence de terrain n'est connue.

**Réglage dangereux.** Une période courte sur un lien très lent sature la file. Essai jetable de
`mx-sim`, non publié : à 1 kbit/s avec une file de 1 024 o, 0 graine sur 3 converge avec
`sync_period` à 1 s, 1 sur 3 à 2 s, 3 sur 3 à 5, 10 et 30 s (le défaut). Tant que le pair n'a pas
répondu, chaque période ouvre une nouvelle session. Règle dans `docs/INTEGRATION.md` §4.

**Double session.** Les deux bouts d'un lien ouvrent chacun leur session. Essai jetable où seul le
plus petit `NodeId` initie : S1 passe de 176 à 133 ko, la référence de 35 à 19 ko ; mais S2 passe de
443 s à 1 245 s (médiane, graines 13 à 60, 48/48 dans les deux cas). La seconde session sert de
redondance sous perte : ne pas la retirer sans autre protection.

**Cadrage T6b (2026-12-26)** : D-202 à D-204 retiennent le travail borné par unité de temps, les
réglages de `mx-sync` et une attente plus robuste ; Rateless IBLT est reporté (D-201) et le seau
d'octets écarté (D-202). **Pistes d'origine** : un seul réglage de débit en sortie (seau à
jetons, en octets par seconde) qui remplacerait plusieurs plafonds ; plusieurs requêtes en vol ;
réponse aux demandes de parents par lots ; fenêtre d'envoi réglée sur le lien au lieu d'être
fixe ; listes d'identifiants (#404) et Rateless IBLT (D-062) ; point de contrôle signé pour les
longues chaînes (après le MVP, L-5). **Ne pas sacrifier** : le travail par message, la mémoire par
lien, le nombre de renvois et le plafond d'envoi par fenêtre protègent contre un pair hostile et le
petit matériel (D-190 à D-192). **Statut (D-192, 2026-12-25) : acceptée en T6a par l'utilisateur, à
surveiller.**

## L-26 : l'empreinte de plage est une somme (D-181)

**Constat.** L'empreinte d'une plage est tirée de la somme modulo 2²⁵⁶ des `OpId` et de leur nombre
(`docs/FORMAT.md` §11). Deux ensembles différents de même somme et de même taille passent pour
égaux. Avec des `OpId` hachés, 0 cas sur 800 essais (essai jetable, non publié) ; avec des
identifiants linéaires, le défaut apparaît (72 sur 800) : un banc de test doit donc utiliser des
identifiants hachés. **Risque.** Un auteur enrôlé, qui choisit le contenu de nombreuses opérations
et dispose de très grands moyens de calcul, pourrait chercher de tels ensembles et cacher des
opérations à la réconciliation entre deux nœuds ; le coût exact n'a pas été évalué. **Statut
(2026-12-26, D-201) : une note chiffre
le coût de l'attaque ; décision avant le gel `format-v1.0`.**

## L-27 : les plafonds bornaient un `Tick`, pas un débit (D-190, D-191, D-202, D-241)

**Constat (avant `#487` et `#488`).** Les plafonds de réconciliation étaient remis à zéro à chaque
`Tick`, et un travail en attente demandait un `Tick` immédiat : ils bornaient la mémoire et le
travail d'un `Tick`, pas un débit, et un voisin qui répétait ses requêtes occupait le processeur et
le lien.

**Traité.** Le crédit d'octets en vol borne ce qui est poussé vers le transport (D-193), un seau
borne les vérifications de signature (`#487`), et des seaux par lien bornent par unité de temps les
messages de réconciliation, les demandes de parents, les octets des opérations que la
réconciliation envoie (avec dette) et les identifiants demandés (`#488`, D-202, D-241). Le moteur
n'annonce plus d'échéance immédiate pour ce que le crédit l'empêche d'émettre.

**Sous la façade `matrix`** (D-254) : le crédit s'active voisin par voisin
(`NodeBuilder::link_credit`) et reste coupé par défaut ; un voisin sans crédit garde donc la file
sans capacité ci-dessous. Activé sur un lien qui n'annonce pas ses octets
(`Transport::poll_released`), il bloque ce lien sans erreur. `next_deadline` n'annonce pas le retour
du crédit : un hôte qui ne rappelle `step` qu'à cette échéance laisse les trames en file.

**Ce qui est borné dans la file d'envoi d'un lien sans crédit.** Une opération n'y est qu'une fois.
Une réponse ou une demande de mêmes octets aussi. Les réponses de parents `Routine` n'y entrent
pas : elles attendent dans leur file bornée (`parents_answer_capacity`).

**Ce qui ne l'est pas, accepté pour le MVP** (choix de l'utilisateur, 2026-12-28). La file d'envoi
n'a pas de capacité. Un voisin fautif ou hostile qui annonce chaque fois des identifiants
différents, pendant que notre lien ne peut plus émettre, la fait grossir ; des réponses de
réconciliation différentes les unes des autres s'y accumulent aussi. **Simulé** : 677 Ko de
demandes de parents en 1 min et 3,4 Mo en 5 min ; en classe 0, 179 Ko puis 894 Ko, pour 128 à
512 Ko de RAM en tout (D-131) : la mémoire est pleine en moins de 5 min sur la cible mesurée
(256 Ko). **Suite prévue** : une vraie limite de taille de la file, après le MVP.

**Ce que le seau d'octets ne borne pas** (accepté, D-241). Sur un lien sans débit déclaré (crédit
désactivé), les réponses aux demandes de parents ne paient pas ce seau : un voisin fautif ou
hostile qui redemande sans cesse d'anciennes écritures peut faire envoyer plus que le quota
d'octets, dans les seules limites du nombre de travaux par `sync_refill` (débit arrondi au-dessus,
voir `docs/INTEGRATION.md`), des 8 références par demande et de la place de leur file.

**Aussi.** Les seaux et la dette d'un lien sont oubliés à sa fermeture : un lien rouvert repart
avec des seaux pleins, et le débit n'est alors plus borné.

## L-28 : dérive Flash et pile du monolithe classe 0 (#427)

**Constat.** Sur Renode v1.17.1 (`12×20`, `thumbv7em-none-eabihf`), la tête `8bab4d0` mesure
`.text` + vecteurs = **449 400 o** contre 499 168 o sur `main` `b16baa1`, **466 208 o** de Flash
hors corpus (contre 514 792 o) et un watermark de pile de **20 316 o** (contre 20 968 o). **La
cible d'alors (≤ 350 Ko de Flash, < 16 Ko de pile), remplacée par D-194, n'était pas atteinte.**
Les tailles varient d'environ 1 Ko selon le chemin de compilation (tableau, conditions et rejeu :
`docs/RESULTATS.md`). Sur `10129c6`, les principaux contributeurs identifiés par `readelf -sW`
étaient `sha2::sha512::compress512` (**26,6 Ko**), le monolithe `Engine` (**49,1 Ko** sur 6
fonctions + **4,4 Ko** de `drop_glue`, construit/passé par valeur sur la pile) et la forme 4 liée
bien que non émise en classe 0. Le harnais `tools/mesure-mcu` utilise `CountingSigner` (sans
signature), ce qui laisse LTO éliminer `ED25519_BASEPOINT_TABLE` (**30,7 Ko**). **Conséquence.** Un
vrai signataire Ed25519 porterait le firmware vers 497 Ko (estimation), avant toute pile BLE /
SoftDevice, et la pile dépasse déjà 16 Ko. **Pistes.** `opt-level = "z"` et `mx-crdt::prune` en
`O(M)` sont livrés (reste `O(R × M)` pour `R` éléments/clés distincts portant au moins un retrait
ou au moins deux `adds`). Restent, avant `#283` (carte physique) et `#342` (journal NOR Flash) :
feature-gating `leaf` / forme 4, audit `sha512`, `Box<Engine>` ou réduction des frames par valeur.
**Statut (2026-12-26) : ouverte, suivie pour T6b / pré-`#283` et `#342`.**

**Réglages de construction (#435, 2026-12-26).** `sha2` compact et `--icf=all` sont posés sur le
firmware de mesure : 467 160 → **426 280 o** de Flash hors corpus sur émulateur (−40 880 o), pile
inchangée (20 316 o), admission +0,25 % d'instructions (`docs/RESULTATS.md`, « Réglages de taille du
firmware de classe 0 »). Un intégrateur doit les poser lui-même (`docs/INTEGRATION.md`).

**Tri des envois (#428, 2026-12-26).** Le tri topologique ajoute **432 o** de Flash à `main`
`e0c34b0` (474 568 → 475 000 o, corpus compris), pile inchangée (`docs/RESULTATS.md`, #428). Une
première écriture sur `BTreeMap` et `BTreeSet` coûtait 8 868 o.

**Un seul tri compact (#446, 2026-12-26).** Les appels à `sort` des crates du cœur embarquées
passent par `mx_core::sort` (tri par tas), sur toutes les cibles : **−19 464 o** de Flash sur
émulateur (426 692 → 407 228 o hors corpus), pile et tas inchangés (`docs/RESULTATS.md`, #446). Les
tris de `core` restés alors dans l'image (le `due.sort()` de `mx-custody`, les `collect()` vers
`BTreeMap` ou `BTreeSet`) en sont sortis avec `#715` : `mesure-taille-classe0.sh` échoue si l'image
de classe 0 en contient un.

**Tables triées par lien (#503, D-208).** 16 tables rendent **38 336 o** de Flash (émulateur,
`docs/RESULTATS.md`, #503). En contrepartie, chacune tient en un bloc contigu qui grandit avec le
nombre de liens. `peers` reste une `BTreeMap`, ni purgée ni bornée.

**Propagation de `_mx` (#453, 2026-12-26).** Le relais et l'empreinte `05` périodique ajoutent
**+5 584 o** de Flash (405 488 → 411 072 o hors corpus, émulateur, une graine ; `docs/RESULTATS.md`,
#453).

**Cible en vigueur (D-194, 2026-12-26).** Avec la vraie signature, la taille du moteur est de
413 984 o à `1bf405d` (chaîne #454), soit 36 016 o sous les 450 000 o du contrat,
seuil d'alerte et non plus plafond bloquant (D-250) (`scripts/mesure-taille-classe0.sh`, D-207 ;
`docs/RESULTATS.md`, chaîne moteur). Pics de pile sous
les 24 Ko (émulateur) : 20 532 o sur la passe de classe 0, sans trame hostile ; 19 716 o au pire
des trames hostiles, sur un moteur presque vide. Aucun banc livré ne réunit moteur chargé,
signature réelle et trame hostile (les chiffres de #503 faits ainsi ne sont pas rejouables).

**Réconciliation bornée par lien (#488, 2026-12-28).** **+3 592 o** de Flash avec la vraie
signature (418 056 → 421 648 o, marge 28 352 o) ; pic de pile 21 428 o sur la passe de classe 0 et
20 308 o au pire des trames hostiles (émulateur ; `docs/RESULTATS.md`, #488).

## L-29 : l'HLC n'est pas un ordre causal (D-137, #428)

**Constat.** Aucune règle du format (`docs/FORMAT.md` §2.4) ni de l'ingestion n'impose
`HLC(enfant) > HLC(parent)`. Même un nœud honnête peut produire `HLC(enfant) < HLC(parent)` à cause
du plafond de tirage `max_clock_pull = 5 s` (D-137, `crates/mx-core/src/hlc.rs`), et imposer un
ordre HLC strict sur les parents ouvrirait un déni de service permanent en publiant une opération à
`HLC ≈ u64::MAX`. **Conséquence.** Tout composant qui repose sur la causalité (ordonnancement
d'émission en réconciliation, héritage de priorité) doit s'appuyer sur le DAG `parents` (tri
topologique) et jamais sur l'ordre HLC ; l'HLC reste réservé au départage LWW et à l'indexation
par plage de réconciliation. **Statut (2026-12-26) : acceptée et documentée avant le gel
`format-v1.0` (`#428`) ; tri topologique DAG en place dans `enqueue_sync_operations`.**

## L-30 : le suivi de garde grandit sans borne (#429)

**Constat.** Avec `k > 0`, `StaticPolicy::take_custody` (`crates/mx-custody/src/lib.rs`) ajoute à
`ops` une entrée par opération `state` qu'on lui présente, et rien ne la retire : une opération
`Secured` y reste, avec ses accusés. `CustodyState::reported`
(`crates/mx-engine/src/custody.rs`) garde l'identifiant de chaque opération signalée `Secured`, et
ne le retire que si la révocation d'un gardien la fait repasser sous `k`. La file `deferred` des
réémissions reportées n'a pas de croissance propre (elle est vidée puis reconstruite sans doublon à
chaque réémission), mais elle peut atteindre une entrée par couple (opération locale encore
`Active`, lien). **Conséquence.** La mémoire croît avec la durée de vie du processus, et la
révocation d'un gardien parcourt tout `ops`. Depuis #443 les accusés ne coûtent plus un nœud
d'arbre par opération `Active`, mais rien n'est retiré : sur émulateur, garde active et profil de
classe 0, la révocation d'un gardien manque encore de mémoire vers 180 opérations
(`docs/RESULTATS.md`, #443 ; #437). La croissance dans la durée n'est pas mesurée. **Statut
(2026-12-26) : ouverte.**

---

## L-31 : sous pertes, la réparation de `_mx` s'espace (D-195, D-200, #453)

**Constat.** Le moteur ne distingue pas un envoi de `_mx` perdu d'un écart qui ne peut pas se
résorber : tant que l'empreinte du voisin diffère, les trois premiers envois sont séparés d'une
`sync_period`, puis l'attente double jusqu'à `sync_period_max`. Une insertion `_mx` nouvelle ou une
empreinte égale remet le compte à zéro. **Conséquence.** Sous pertes, la queue du délai d'une
révocation sur plusieurs sauts s'allonge (mesures : `docs/RESULTATS.md`, `#453`) ; au-delà des
graines mesurées, elle n'est pas connue. Un nœud feuille répare de la même façon (D-270). Sur un
lien lent, le côté qui reçoit encore voit aussi un écart et
renvoie ce qu'il a déjà, un envoi à la fois : le trafic de retour peut dépasser un second registre
(à 1 kbit/s et 100 opérations `_mx`, relecture de la PR #466 : 17 397 o contre 16 440 o émis avec
une copie de retour). Une `sync_period` nulle ôte la borne d'un envoi par période : chaque empreinte
différente reçue fait partir `_mx` en entier, dès que la file du lien est vide. Au retour d'un
lien signalé par l'hôte (D-260), un envoi parti depuis moins d'une période fait attendre le
suivant : une révocation écrite pendant un second écart proche peut tarder jusqu'à une période.
Si un seul sens était coupé, elle peut tarder bien davantage, jusqu'à `sync_period_max` :
l'émetteur, qui recevait encore les `05`, a usé ses envois dans le vide et leur espacement s'est
allongé (mesuré en simulation : 30 s après 45 s de coupure, 390 s après 10 min, malgré l'appel)
(D-267).
Un nœud de classe 0 ne vérifie pas un registre de plus de quelques dizaines d'opérations envoyé
d'un trait : ce qui lui manque n'arrive qu'au deuxième renvoi, cadencé. Un nœud neuf reçoit ainsi
un registre de 50 ou 200 opérations en 320 s de médiane et 1 120 s au pire ; une révocation
manquante ne lui arrive en moins de 10 s que dans 94 passes sur 240, pire 430 s (simulé,
`docs/RESULTATS.md`, `#704`).
**Statut (2026-12-26) : acceptée (D-200).**

## L-32 : après une révocation, une écriture honnête peut ne pas atteindre un nœud coupé (#486, #521)

**Constat.** Un nœud écrit par-dessus une écriture que la révocation retire ensuite. Un nœud qui
était coupé, et qui n'a jamais reçu l'écriture retirée, n'obtenait jamais l'écriture honnête : son
parent n'était plus redonné ni admis (D-028, D-138). Simulé avant `#521` (S3, `docs/RESULTATS.md`,
`#486`) : 11 graines sur 30 convergeaient. Depuis, l'écriture retirée est redonnée sur demande et
rangée sans être appliquée (D-234) : les 30 graines de S3 convergent, et aucune écriture d'après
l'horizon ne reste visible. **Des cas restent.** (1) Plus de 12 écritures retirées à traverser :
l'écriture est bloquée, et l'hôte de ceux qui la détiennent est averti, pas celui à qui elle manque.
(2) Tant que deux voisins n'ont pas le même registre, l'écriture attend, sans avertissement. (3) Un
nœud feuille ne redonne pas l'écriture retirée d'un autre : seul voisin, il laisse sa propre
écriture posée dessus en attente. (4) Une écriture posée sur une écriture qu'exclut une règle
d'accès ou une expiration garde l'ancien défaut. (5) Un nœud d'une version antérieure refuse la
retirée qu'il a demandée et n'obtient toujours pas l'écriture ; le coût est borné (au plus 1,5 refus
et moins de 400 octets de plus par période de 30 s). (6) En mode feuille, un seul voisin peut
suffire : des écritures honnêtes peuvent ne jamais entrer, même celles faites après la révocation
(L-44). **Simulé** (`docs/RESULTATS.md`, `#521`, R3) : sans perte comme à 10 %, S3 converge sur ses
30 graines ; au-delà de 12 retirées, les écritures posées sur la pile avant la révocation
n'atteignent jamais un nœud qui ne les avait pas, coupé ou resté connecté. Sous la limite, l'accord
peut demander jusqu'à deux heures sur un lien à 2,4 kbit/s (8 entités, 12 retirées, 10 % de pertes,
tampon d'attente à 16 ; 26 minutes à 64). Au-delà, les journaux restent différents : sur une entité
le trafic reste proche du témoin ; avec plusieurs entités et de longues piles, il revient par
bouffées bien au-dessus. La réception et le redonner n'y changent rien ; avant le blocage (`#694`),
le trafic y était plus fort et continu. Cas voisin : une observation du nœud révoqué datée d'avant
l'horizon laissait 24 graines sur 30 en désaccord ; depuis que l'`obs` retirée est enlevée du
journal (D-235, `#592`), les 30 graines convergent, et aucun nœud ne la publie là où plus aucun ne
l'a. **Accepté par le mainteneur pour le MVP (2026-12-31)** : le critère de `#521` « le trafic
s'éteint » (piles de 20 et 60) n'est pas tenu sur plusieurs entités ; il l'est sur une seule
(simulé). **Statut (2026-12-31) : réduite par `#521`, ouverte.** `#521` bloque la tranche 9a ; tant
qu'il est ouvert, la révocation se présente « garantie hors partition simultanée » (D-246).

---

## L-33 : une clé révoquée peut être acceptée de nouveau (D-219, D-222, D-230, D-239)

**Constat.** (1) Les révocations signées par une clé retirée de l'ancre ne comptent pas au
redémarrage : une clé qu'elle avait révoquée, mais qu'une autre clé d'administration avait enrôlée,
redevient autorisée. De même après l'ajout d'une clé à l'ancre : une révocation signée par une seule
clé peut ne pas compter (dès 3 clés, le seuil par défaut passe de 1 à 2 signatures) si son horizon
est profond, si elle dépasse le quota ou si elle vise une clé d'administration. (2) Après une remise
à zéro ordonnée d'un journal abîmé, une révocation
illisible est oubliée jusqu'au rattrapage avec un voisin qui l'a dans son journal.
**Conséquence.** Le nœud
accepte ces opérations pendant ce temps. **Parades décidées** : le nœud liste les clés concernées
dans le premier cas ; dans le second, il donne le nombre d'opérations `_mx` récupérées et conseille
de joindre un voisin, et cet avertissement survit à une coupure jusqu'à sa confirmation par
l'hôte. **Livré pour le second cas** (`#543`) : `RedbStore::reset`. Il ne reprend
aucune opération si `redb` n'ouvre pas le fichier, et manque celles situées entre la première et la
dernière page illisible. Elle peut aussi n'en reprendre aucune (`docs/INTEGRATION.md` §10). La
remise à zéro n'ajoute aucune interdiction, mais les opérations `_mx` non reprises, enrôlements et
droits compris, sont oubliées jusqu'au rattrapage : le nœud peut ne plus pouvoir écrire hors `_mx`,
ou accepter de nouveau une clé révoquée que l'application a mise dans son `registry`
(`docs/INTEGRATION.md` §10). Un journal **supprimé** repart encore de zéro sans erreur ni
avertissement, comme un premier démarrage, de même qu'une base `redb` sans aucune table, que `open`
remplit ; un journal de 0 octet est refusé comme abîmé.
Une `obs` enlevée par une révocation (D-235) ne revient, après la réautorisation de la clé, que
d'un nœud qui l'a encore, retrait d'un administrateur compris. Une remise à zéro ne reprend aucune
`obs`, et l'ancien fichier conservé peut contenir celle qui avait été enlevée : aucun effacement des
octets n'est promis.
**Statut (2026-12-27) : acceptée** ; seul le premier cas reste à livrer avec la tranche 7a.

---

## L-35 : MVP sans purge du journal (D-221)

**Constat.** Les `state` et `_mx` s'accumulent sur disque et en mémoire, sans quota. Des `obs`,
seule la dernière de chaque entité est gardée (D-007), même une fois son `stale` passé : celles
d'entités déjà connues ne font pas grandir le journal, celles de noms toujours neufs s'accumulent
aussi (`#583`). D-221, qui dit que les `obs` ne s'accumulent pas, ne vaut que pour les premières.
**Mesuré** (essai jetable sur `main` à `f52237d`, `#583`) : 6 tours de 1 000 UID TAK à `stale` court
laissent 6 000 opérations dans le journal des deux nœuds, sans refus. Un serveur TAK autorisé peut
donc remplir le journal sans clé mx.

**Chiffres** par opération, mesurés sur PC (`docs/RESULTATS.md`, `#546`, `state` de 100 o) :
fichier d'un nœud en marche, 297 à 594 o (il grandit par paliers : 142,6 Mo à 240 000 opérations) ;
en mémoire, 867 o avec le journal en mémoire et 1 000 à 1 280 o avec `redb` rouvert (de 51 000 à
401 000 opérations), 1 501 o au pic de l'ouverture. Calculé à partir de là, pour tout le réseau :

| `state` et `_mx` par seconde | opérations par heure | fichier par heure | mémoire par heure |
|---|---:|---:|---:|
| 1 | 3 600 | 1,1 à 2,1 Mo | 3,1 à 4,6 Mo |
| 10 | 36 000 | 11 à 21 Mo | 31 à 46 Mo |

Pour les `obs`, **calculé, pas mesuré** (`#583`) : 100 noms neufs par seconde donneraient environ
107 à 214 Mo de fichier et 310 à 460 Mo de mémoire par heure. **Supposé** : une `obs` occupe autant
que les `state` mesurés ci-dessus.

**Conséquence.** Un disque plein arrête le nœud (D-220) ; la mémoire et le temps de démarrage
croissent avec le journal (D-214). D'ici la purge, l'hôte surveille la place libre et la mémoire.
`mx-node` le fait sous Linux et **prévient seulement** (`#583`), au démarrage puis toutes les 10 s :
place libre sous le plus grand de 64 Mio et de la taille du journal ; mémoire disponible sous le
plus grand de 128 Mio et d'un dixième du total ; 1,5 Ko par opération (mesuré sur PC) au-delà de la
moitié de la mémoire totale, risque au redémarrage. Seuils **supposés**, à vérifier sur une vraie
carte. L'avis ne voit pas : une limite de conteneur ou de service (cgroup), des inodes épuisés, une
carte SD en fin de vie, une montée plus rapide que 10 s ; et personne n'est prévenu si la sortie
d'erreur n'est pas lue.
**Statut (2026-12-28, validée par l'utilisateur) : acceptée** pour les `state` et `_mx` jusqu'à la
purge, après le MVP (L-5). La part des `obs` de noms neufs est **ouverte, suivie par `#583`** :
remèdes à comparer (limite de noms neufs par unité de temps, purge des `obs` CoT expirées).

---

## L-36 : un journal ancien ou amputé n'est pas détecté au démarrage (D-217)

**Constat.** Au démarrage, seules les signatures `_mx` sont revérifiées ; toutes les opérations ont
une somme de contrôle. Une opération supprimée, ou le fichier remplacé par une ancienne copie, ne
sont pas détectés (déjà dit en L-17). **Conséquence.** Un nœud restauré depuis une vieille
sauvegarde, ou capturé puis remis en service, peut repartir d'un état antérieur sans le signaler :
révocation oubliée, horodatages réutilisés (`docs/INTEGRATION.md` §9). La réconciliation lui rend
ce que ses voisins détiennent encore. **Parade** : l'hôte protège le support (D-157, D-179).
**Statut (2026-12-28, validée par l'utilisateur) : acceptée.**

---

## L-37 : après le retrait, un voisin non informé est sollicité à chaque échange (D-235)

**Constat.** Le nœud informé n'a plus l'`obs` retirée dans son journal. Il la redemande à un voisin
qui ignore la révocation, la refuse, et recommence à la réconciliation suivante.
**Conséquence.** Du débit perdu, sans alerte, jusqu'à ce que le voisin apprenne la révocation ; si
les registres diffèrent durablement, sans fin. **Simulé** (test
`an_uninformed_neighbour_is_asked_for_the_removed_obs_until_it_learns_the_revocation` : deux
moteurs en mémoire, sans perte, une entité, `Tick` toutes les 30 s pendant une heure) : 128 envois
refusés et 34 023 octets en tout pour un nœud informé au profil par défaut, 126 et 30 587 pour un
nœud informé de classe 0. La période ne s'allonge pas. Les demandes cessent quand le voisin apprend
la révocation. Aucun filtre des refus n'est posé. **Statut (2026-12-28, choix de l'utilisateur) :
acceptée.**

Une `obs` que plus aucun nœud n'a reste perdue (D-235).

Le retrait au démarrage n'a pas de limite (le nœud ne traite rien d'autre pendant ce temps) :
**acceptée** pour le MVP (utilisateur, 2026-12-29).

Au redémarrage, le premier événement parcourt toutes les entités des clés révoquées avant d'être
traité : ce travail grandit avec leur nombre, sans le budget par `Tick` de D-162. Depuis les
écritures groupées (#544), les retraits tiennent dans une seule validation, faite avec celle des
`obs` (à 30 s ou à l'arrêt ; refaits au démarrage suivant si le nœud meurt avant). Mesuré sur
l'hôte avec un journal `redb` sur SSD, machine chargée, pour 1 000 `obs` à enlever : premier pas
1,8 ms, puis validation 6,5 ms ; de l'ordre de 5,5 s quand chaque retrait validait seul
(`docs/RESULTATS.md`).

---

## L-41 : une `obs` perdue à la coupure fait reculer l'horloge locale (#544, D-225)

**Constat.** Une `obs` peut être envoyée avant d'être durable. Au démarrage, l'horloge locale
reprend au plus grand HLC des opérations du nœud **au journal** : une `obs` envoyée puis perdue n'y
est plus. Si l'horloge murale de l'hôte est juste, sans effet. Si elle retarde, les valeurs que le
nœud écrit ensuite sur la même entité sont plus anciennes que celle que ses voisins ont gardée, et
ils les ignorent. La réconciliation rend au nœud l'`obs` perdue, qui remplace alors la valeur écrite
depuis, et son horloge repasse devant. Une `obs` `Flash`, au journal dès la fin de son tour (D-259),
n'est concernée que si la coupure tombe entre son envoi et la validation de ce tour. **Portée.**
L'`obs` perdue a au plus 30 s, hors temps de veille de la machine ; le retard subi, au plus celui de
l'horloge de l'hôte. **Essayé**
(test `a_cut_node_with_a_late_clock_is_ignored_until_its_neighbor_gives_back_what_it_lost` : deux
nœuds, horloge en retard de 10 s) ; sans voisin qui ait gardé l'`obs`, non essayé. Le moteur est
inchangé. **Statut : ouverte.**

---

## Publication vers TAK : doublons et position plus ancienne (D-231, #183)

**Constat.** La mémoire contre les boucles est par client, par connexion, bornée et non gardée.
Le même UID au même `time` peut atteindre un serveur plusieurs fois : après un redémarrage, une
reconnexion, une coupure du réseau mx, quand deux nœuds publient vers lui, ou quand la mémoire
déborde. L'événement émis ne porte ni indicatif ni détails de la source.

**Conséquence.** Jamais de boucle sans fin, mais un doublon peut remplacer sur la carte
l'indicatif et les détails par l'UID, jusqu'à l'événement suivant de la source. Un nœud resté
coupé peut envoyer une position plus ancienne que celle du serveur. mx n'envoie pas de
suppression : un objet retiré de mx reste affiché jusqu'à son `stale` sur le serveur qui l'a reçu.
L'hôte doit le retirer de la sortie (`CotOutput::retract`) pour qu'il ne soit plus envoyé. Deux
serveurs fédérés hors de mx donnent les mêmes effets. Effet sur un ATAK réel inconnu.

**Objet absent après un redémarrage** (#591). Rien ne part avant le premier `step` du nœud, qui
ne republie que les valeurs admises. La borne des références (1 024 par défaut) compte aussi les
objets écartés, donc un objet admis peut manquer à ce démarrage (limite antérieure à #591) : après
une révocation, le nœud ayant enlevé leurs observations de son journal (retrait qui ne compte qu'une
fois validé sur disque), il part au démarrage suivant si la place suffit alors ; sous un retrait du
droit d'écriture ou une expiration d'enrôlement, elles y restent, et il peut manquer encore jusqu'à
leur `stale`.

Le journal ne garde qu'une `obs` par objet : une observation valide, plus ancienne qu'une autre
écartée et reçue après elle, n'y entre pas tant que l'écartée y reste. Sous un retrait du droit
d'écriture ou une expiration d'enrôlement, reçue une fois l'autre écartée, elle est publiée mais ne
vit qu'en mémoire, et se perd au redémarrage ; reçue avant, elle n'a été ni publiée ni gardée. Sous
une révocation, le nœud enlève l'écartée (D-235) : la plus ancienne, reçue avant cela, ne revient
que d'un voisin qui l'a encore. D'après ce que le nœud sait alors, rien d'écarté ne part, mais
l'objet reste absent jusqu'à sa prochaine observation.

**Contenu à l'UID d'un autre objet** (#588) : acceptée pour le MVP (utilisateur, 2026-12-28).
Publié sous un nom que son UID ne donne pas, un tel contenu est ignoré et la dernière valeur valide
reste à publier. Si son auteur est ensuite révoqué, ou perd son droit d'écriture, tant que ce
contenu couvre le nom, aucun `Retract` ne vient : l'objet est encore envoyé jusqu'à son `stale`.

**Pistes.** Transporter l'indicatif dans le contenu (décision et format à part) ; garder la
mémoire sur disque (une écriture par envoi).

**Statut.** Connue (D-231), acceptée (utilisateur, 2026-12-27).

---

## L-34 : une déclaration Zenoh perdue peut rendre un sens du lien muet (#476, #550)

**Constat.** Chaque bout d'un lien `mx-transport-zenoh` annonce son abonnement une seule fois, à
l'ouverture de la session. Si ce datagramme se perd, Zenoh 1.10.2 ne le répète pas : le voisin peut
ne plus rien envoyer vers ce bout tant que la session dure. Observé avec un seul datagramme perdu,
pendant 25 s, durée de l'observation ; la même perte n'a parfois aucun effet. **Conséquence.** Un
nœud peut ne plus rien recevoir d'un voisin qui se croit relié : `send` rend `Ok` et aucun compteur
ne bouge. Le risque croît avec les pertes, donc sur les liens dégradés. Le transport UDP
(`mx-transport-udp`) n'a pas cette déclaration. **Parade en attendant** : ne pas employer Zenoh sur
un lien qui perd des datagrammes. **Statut (2026-12-27) : ouverte, suivie par `#550` ; remède à
valider par l'utilisateur.**

---

## L-38 : sans réconciliation, un remplacement de session de lien perd la file d'envoi (#472)

**Constat.** En mode `noise`, l'hôte relaie tout remplacement de session de lien, hors
renouvellement, à son moteur en `LinkDown` puis `LinkUp` (`docs/INTEGRATION.md`). `LinkDown` jette
la file d'envoi du lien, comme à une coupure. Avec la réconciliation (défaut), tout est rattrapé.
Avec `reconcile = false` et sans garde, rien ne le rattrape : 30 écritures perdues sur 32 en file
dans l'essai (SIMULÉ, deux moteurs de classe 0, environ 10 kbit/s), que l'hôte relaie ou non.
**Parade** : garder `reconcile = true` sur un lien `noise`. **Statut (2026-12-28) : acceptée**
(choix de l'utilisateur). Un renouvellement (`Renewed`) n'est pas relayé en `LinkDown` : il ne jette
pas la file d'envoi.

---

## L-39 : sur un lien lent, les réponses de poignée de main peuvent retarder le trafic (#472)

**Constat.** En mode `noise`, sur un lien établi, chaque demande de poignée de main acceptée reçoit
une réponse de 193 o. Leur nombre n'est pas borné, elles ne comptent pas dans le crédit du moteur et
passent par la même file que les trames mx. Ces demandes n'exigent aucune clé : un tiers qui peut
faire passer ses trames pour celles du voisin peut les émettre. Sous des demandes répétées pendant
60 s, 10 écritures `Flash` de 200 o arrivent en 21,1 s au lieu de 2,8 s (SIMULÉ, deux moteurs de
classe 0, environ 10 kbit/s, file du fil sans borne). Seuls des essais SIMULÉS mesurent cette
limite : ni socket ni radio. Si la file du fil est bornée et jette ce qui dépasse, elle peut jeter
des trames `Flash` : le moteur les renvoie, le plus souvent après la fin des demandes. Délai médian
de 45,2 s avec une file de 6 000 o, au lieu de 0,3 s sans demandes ; maximum 81,3 s ; toutes
arrivent (SIMULÉ, 60 s de demandes ; 48 graines avec demandes, 12 sans). Les deux mesures n'ont pas
le même protocole : la première écrit 10 `Flash` d'un coup, la seconde en étale 30 par graine.
**Conséquence.** Le trafic,
`Flash` compris, peut prendre du retard sans erreur ni événement. **Parade** pour l'hôte :
surveiller `LinkStats::answered_requests`, qui monte aussi à une ouverture normale, et garder de la
marge sur un lien lent. **Statut (2026-12-28) : acceptée pour le MVP** (choix de l'utilisateur) ;
borne à étudier après le MVP (`#623`).

## L-40 : la mémoire anti-rejeu XChaCha20 est bornée à 68 ouvertures par clé (D-227, #471)

- **Constat** : par clé, le récepteur garde la fenêtre de 4 ouvertures du voisin et le plus haut
  compteur de 64 autres. Les préfixes, tirés au hasard, n'ont pas d'ordre entre eux : il ne peut
  pas reconnaître une ouverture qu'il a oubliée.
- **Conséquence** : une fois que le voisin a dépassé 68 ouvertures sous une même clé, ses trames
  enregistrées peuvent être acceptées de nouveau, et plus d'une fois, celles de l'ouverture en
  cours comprises. Ses trames neuves restent lues. Les opérations et les accusés de garde restent
  signés ; une trame de réconciliation rejouée peut provoquer des échanges inutiles (D-197).
- **Parade** : changer de clé avant d'en arriver là, ou dès qu'on le soupçonne : ajouter la clé
  neuve sur chaque nœud, puis **retirer** l'ancienne.
- **Écarté** : refuser les préfixes inconnus une fois la mémoire pleine, qui peut bloquer
  l'ouverture en cours après un redémarrage du récepteur.

---

## L-42 : une révocation signée ailleurs n'entre pas dans un nœud en marche (#599, #672)

**Constat.** `matrix::Node` n'a pas de méthode pour recevoir une opération de registre déjà signée
pendant qu'il tourne. Il reçoit en revanche celles qu'un voisin lui envoie. L'hôte ne peut révoquer
en marche, par une écriture sous `_mx` en priorité `Flash`, que si la clé du nœud est elle-même
une clé d'administration de l'ancre, et avec sa seule signature. Ce nœud ne peut pas être enrôlé et
ses écritures ordinaires sont refusées (`AccessDenied`). C'est déconseillé : un nœud volé est alors
une clé d'administration volée. **Conséquence.** Pour faire entrer dans le réseau une révocation
signée ailleurs, il faut arrêter un nœud, la ranger dans son journal persistant et l'assembler de
nouveau.
**Contournement** : `docs/INTEGRATION.md` §11.
**Statut (2026-12-29) : ouverte, suivie par `#672` (tranche 9 : exclure un nœud perdu sans
redémarrage) ; si une fonction publique est nécessaire, sa forme est soumise au responsable avant
le code.**

---

## L-43 : après une révocation, des écritures et des réceptions relisent l'historique (#521)

**Constat.** Pour ne plus citer une écriture retirée ou bloquée (D-234), le moteur retient, pour
chaque entité, ce qu'une écriture locale peut citer : 1 024 entités au plus par défaut, ou le nombre
réglé par `state_cache_capacity`. Une entité absente de cet état est relue en entier. Un nœud qui ne
connaît aucune révocation n'est pas concerné.

**Mesuré** (poste de travail, seul calcul en cours, trois séries, médianes ; `main` à `1dcd8a0d`) :

| Écriture locale, après une révocation connue | `main` | avec `#521` |
|---|---|---|
| première sur une entité de 10 000 écritures, une fois par entité | 43 à 56 µs | 3,1 à 9,8 ms |
| plus de 1 024 entités à tour de rôle, 100 écritures chacune | 41 µs | 88 à 95 µs (aucune retirée), 134 à 136 µs (une retirée) |
| plus de 1 024 entités à tour de rôle, 1 000 écritures chacune | 41 à 43 µs | 438 à 445 µs (aucune retirée), 1,02 à 1,04 ms (une retirée) |

**Conséquence.** Le coût suit la longueur de l'historique. Des réceptions le relisent aussi : un
ajout bloqué, une suppression qui en efface un, la première écriture d'une entité absente de l'état
retenu. Pendant un recalcul, ou jusqu'au redémarrage quand la liste des bloquées déborde, tout ajout
et toute suppression d'un ensemble ou d'un dictionnaire le relisent. La réponse à une demande
d'écriture retirée le relit aussi, une fois par entité et par événement, et de nouveau après chaque
écriture rangée pendant l'événement. Ces cas-là ne sont pas mesurés en temps. Sur un registre, hors
de ces cas, la première réception passe de 60 à 108 µs à 60 à 124 µs, et les suivantes restent entre
58 et 66 µs.

**Traitement.** Acceptée par le mainteneur le 2026-12-30. Un hôte qui écrit plus de 1 024 entités à
tour de rôle peut relever `state_cache_capacity`, au prix de la mémoire ; ce réglage borne aussi, au
même nombre, les états fusionnés gardés en mémoire.

## L-44 : l'antichambre a un nombre de places fixe (#521)

**Constat.** Les écritures retirées en attente de rangement partagent les places de l'antichambre
entre tous les voisins : 12 en mode feuille, 96 sinon. Le mode feuille (`leaf`) est le défaut de la
classe 0 et se règle dans toute classe : la limite suit le mode, pas la classe. Une chaîne n'est
rangée que si elle y tient entière le temps de sa réception. Quand plusieurs voisins en donnent en
même temps, chacun ne sachant répondre que pour la sienne, et que leur somme dépasse les places, il
arrive qu'aucune n'entre. Hors mode feuille, huit voisins y tiennent chacun une chaîne de 12.

**Simulé** (essai jetable) : en mode feuille, avec les réglages de la classe 0, deux voisins de 7
retirées chacun, simultanés, en forme canonique, à 200, 300 et 1 000 ms par trame : aucune en une
heure. La simulation redonne les écritures en attente en phase, toutes les 2 min.

**Un seul voisin peut suffire**, en mode feuille, quand plusieurs entités ont chacune une longue
chaîne retirée et qu'il les doit toutes à la fois : des écritures honnêtes peuvent ne jamais entrer,
même celles faites après la révocation, et les demandes peuvent ne pas s'arrêter. Hors mode feuille,
le même essai converge (essai de relecture, simulé).

Tant qu'aucun voisin n'occupe plus de 12 places, une retirée momentanément non atteinte par une
attente peut encore être ôtée.

**Conséquence.** Les écritures qui citent ces chaînes restent hors du journal. Un décalage entre les
voisins ou la forme compressée suffisent souvent, sans garantie. Une chaîne incomplète occupe ses
places jusqu'à ce que son attente soit abandonnée.

**Traitement.** Plusieurs voisins : acceptée par le mainteneur le 2026-12-31. Cas d'un seul voisin :
accepté par le mainteneur pour le MVP (2027-01-01), correction après le MVP.

---

## Ce qui résiste

- Pas d'attaque Sybil : il faut un enrôlement signé par l'ancre.
- Vérification stricte, sans `verify_batch` (D-079), conforme aux recommandations [EDDSA-TAMING].
- Arbre de Merkle à séparation de domaine, à l'abri de CVE-2012-2459 (D-020).
- DAG de hachages : convergence même avec des nœuds byzantins [BFT-CRDT].
- Zenoh : environ 5 o d'en-tête minimal annoncés [ZENOH-OVERHEAD] ; mesuré 10 à 65 o, trame de
  lien de 242 o pour le cas de référence (`docs/RESULTATS.md`, D-106).
- Les zones grises sont déjà documentées (R-1 à R-15) : ce document les complète.

## Veille : briques existantes par limite

Veille web du 2026-11-30 (extraits et pages, sans lecture du code des projets ; normes
récentes à confirmer sur leurs pages officielles).

| Limite | Brique | Verdict |
|---|---|---|
| L-1 | Compression de contexte à la façon de SCHC (RFC 8724), identifiants issus du registre | s'en inspirer (aucune crate Rust trouvée) |
| L-2 | AEAD par lien, tag court et nonce dérivé, comme OSCORE (RFC 8613) ou Meshtastic : ≈ 9 à 17 o par trame | s'en inspirer ; MLS, Noise, Reticulum inadaptés au budget |
| L-3 | FROST (RFC 9591, crate `frost-ed25519`) : signature à seuil qui reste une Ed25519 de 64 o | adopter pour la révocation d'une clé d'administration ; k signatures distinctes ne tiennent plus dès k = 3 |
| L-3 | Preuve d'équivoque transmissible (deux opérations signées de même prédécesseur) | s'en inspirer |
| L-4 | Preuve de mensonge chaînée de Roughtime | s'en inspirer ; le protocole (≈ 1 024 o par requête) ne tient pas |
| L-5 | Instantané « shallow » de Loro, comme point de contrôle signé | s'en inspirer |
| L-6 | FN-DSA 666 o, ML-DSA 2 420 o ; LMS/XMSS dangereux (état de clé copié sur un nœud capturé) | inadapté ; seule voie : signer la racine des lots |
| L-7 | Rateless IBLT : ≈ 1,35 × le nombre de différences, ≈ un demi aller-retour | ajouter comme ligne de base en tranche 6 |
| L-8 | ZIP-215 (seule règle entièrement spécifiée) | à étudier : accepte des encodages non canoniques, vérifier l'effet sur l'`OpId` |
| L-9 | SHA-256 pour l'`OpId` et le Merkle (même taille que BLAKE3 <!-- historique: D-087 -->) ; Ed25519 est dans FIPS 186-5 | adopter avant le gel si une voie FIPS est voulue |
| L-10 | Champ privé, constructeur dans le crate qui vérifie | adopter |

### Veille complémentaire du 2026-12-17 (D-151 à D-154)

Audit vérifié sur le Web et sur le code dans
[`docs/recherche/veille-axes-innovation-2026-12-17/`](https://github.com/Alex59270/mx-mesh/blob/archive-docs-2026-12/docs/recherche/veille-axes-innovation-2026-12-17/README.md).
Pistes **explicitement écartées du périmètre v1** (D-154) :

| Piste évaluée | Motif du rejet en v1 |
|---|---|
| Apprentissage par renforcement / fédéré | Incompatible avec le budget de 200 o, l'absence de traces avant T13 et l'auditabilité D-013 |
| Communication sémantique neuronale (auto-encodeurs / JSCC) | Reconstruction approximative incompatible avec l'intégrité bit-exacte SHA-256 / Ed25519 (D-081) |
| Accusations locales MANET entre nœuds terrain | Vecteur trivial de déni de service et de partitionnement logique par vote de voisinage |
| Signatures PQ à état (HSS-LMS / XMSS) | La capture, le clonage ou un crash flash brisent la sécurité (L-6, `FORMAT.md` §8) |
| Invariants à coordination sélective (LoRe) / pré-allocation escrow | Exigent un schéma connu du cœur ou une coordination incompatible avec les partitions (D-061) |
| Transactions atomiques multi-entités sur le fil | Bloquent sous réplication partielle (`AccessPolicy` T5b / `leaf`) ; cloisonnement par entité en v1 |
| Compression de contenu dynamique / dictionnaires de compression négociés | Coût CPU classe 0, fuites par taille sous AEAD (T8) et désynchronisation sous coupures (distincts de `NameDictionary` / `NameHint`, D-086, D-142) |
| IETF OMP (`draft-patel-omp-proximity-mesh-00`) | Draft `-00` sans groupe de travail, inclut du routage (D-144) et rejette le registre ancré (D-026) |
| Matter | Standard domotique IPv6/Thread hors cible DDIL ; la re-signature en passerelle casserait D-028 |

## Veille : projets concurrents

Dans les sources lues, aucun projet ouvert ne montre qu'il réunit : signature par opération avec
révocation hors ligne, opération courante sous ≈ 200 o, priorités, fusion CRDT après des jours de
partition, mesures rejouables, licence permissive (Apache 2.0). C'est la niche visée par mx ; elle
est fragile sur le budget (L-1) et sur le chiffrement (L-2). Peat est à vérifier dans son code avant
de s'appuyer sur ce constat. Une copie de son README, datée d'avril 2026, annonce des opérations
signées, une révocation et un pont TAK ; ses dépôts étant illisibles, rien n'a pu être vérifié.
Les outils comparés critère par critère sont dans le
[tableau des outils](recherche/concurrents-2026-12-29/README.md).

Les lignes datées « lu le 2026-12-28 » s'appuient sur les pages des éditeurs, sans essai ni lecture
complète du code ; les autres lignes datent des veilles précédentes. « Non trouvé » veut dire non
trouvé dans les pages lues.

| Projet | Ce qu'il couvre | Écart avec mx |
|---|---|---|
| p2panda (Rust) | opérations signées, groupes avec retrait de membre, chiffrement de groupe, liaisons Python, Go et Node.js expérimentales ([dépôt](https://github.com/p2panda/p2panda), version 0.8.3 du 2026-12-08, lu le 2026-12-29) | interfaces annoncées non stables avant la version 1.0 ; transport LoRa livré, priorité par message : non trouvé |
| Peat (Rust) | CRDT Automerge sur Iroh, Apache 2.0 ; un README copié en avril 2026 annonce opérations signées, révocation, pont TAK, adaptateur ROS 2 et liaisons mobiles ([copie](https://awesome.ecosyste.ms/projects/github.com%2Fdefenseunicorns%2Fpeat), lue le 2026-12-29) | dépôt officiel illisible (404, 2026-12-29) ; annonces non vérifiées ; effet de la révocation sur les données déjà écrites : non trouvé |
| Adyton (défense, vise les États-Unis) | « Atlas » : infrastructure sans serveur, pair à pair, plusieurs transports, SDK embarquable, intégration annoncée avec Lattice et l'écosystème TAK ([page produit](https://www.adyton.com/products/atlas-platform)) ; synchronisation pair à pair, autorisation hors ligne, LoRa cité parmi les transports ([article Atlas](https://www.adyton.com/post/atlas)) ; lus le 2026-12-28 | technologie présentée comme propriétaire ; recalcul de l'état après révocation, comportement à très bas débit, prix, termes de la licence du SDK : non trouvé |
| Adyton, plateforme AOK | stockage à base de CRDT, maillage pair à pair Bluetooth/Wi-Fi, règles de fusion par domaine, backend propriétaire ([article du 14/11/2025](https://www.adyton.com/post/the-adyton-solutions-platform), lu le 2026-12-28) ; l'article ne nomme pas Atlas pour ces points | propriétaire |
| iroh-docs, Willow / Meadowcap | entrées signées, réconciliation par plages, capacités | pas de révocation (capacités qui expirent) ; la réconciliation par plages n'est pas un apport de mx |
| Meshtastic | diffusion LoRa, signature des diffusions à partir de la version 2.8, encore en alpha ([annonce](https://meshtastic.org/blog/lets-talk-about-2-8/) du 2026-10-08, [versions publiées](https://github.com/meshtastic/firmware/releases), lues le 2026-12-29), 233 o de charge utile ; CoT compressé par le TAKPacket-SDK (GPL-3.0, plafond 225 o ; médiane de 93 o citée par la note N1, non confirmée sur la page du SDK, 2026-12-16) | pas d'état fusionné ; substitut direct du pilote 1 pour le CoT |
| Reticulum | maillage chiffré bas débit | « Reticulum License » à restrictions d'usage (pas d'usage nuisible, pas de jeux de données d'IA) ; `reticulum-rs` sous EPL-2.0 ou GPL-2.0+, interopérabilité non établie (vérifié le 2026-12-16) |
| Ditto | CRDT pair à pair, chiffrement (sources commerciales) ; [révocation](https://docs.ditto.live/cloud/revocations) créée par l'API de son serveur, signée par lui, puis propagée de pair à pair ; connexions correspondantes refusées ou coupées (lu le 2026-12-28) | fermé ; un pair entièrement hors ligne ne reçoit la révocation qu'à sa reconnexion au maillage ; effet sur les données déjà synchronisées : non trouvé |
| Zenoh | transport, contrôle d'accès par lien ; stockages répliqués en option : copies comparées, la valeur la plus récente est gardée ([configuration](https://github.com/eclipse-zenoh/zenoh/blob/1.10.2/DEFAULT_CONFIG.json5), [horodatage](https://zenoh.io/docs/manual/abstractions/), lus le 2026-12-29) | complète mx ; signature par message : non trouvé |
| MOCHA (KumarRobotics) | échange de données opportuniste entre robots, ROS 2, [BSD-3-Clause](https://github.com/KumarRobotics/MOCHA/blob/ros2/LICENSE) ([dépôt](https://github.com/KumarRobotics/MOCHA), lus le 2026-12-28) | authentification et chiffrement : non trouvé |
| Beechat | radio maillée Kaonic 1S, chiffrement de bout en bout annoncé ([site](https://beechat.network/)) ; dépôt [Reticulum-rs](https://github.com/BeechatNetworkSystemsLtd/Reticulum-rs) sous MIT (lus le 2026-12-28 ; rapport avec le `reticulum-rs` de la ligne Reticulum : non vérifié) | transport et matériel ; état fusionné : non trouvé |
| Green Communications | « Internet of Edges » : logiciel et boîtiers pour services locaux sans infrastructure existante ([site](https://www.green-communications.fr/), lu le 2026-12-28) | licence ouverte, signature par opération : non trouvé |
| Kinnami | AmiShare : données chiffrées en fragments, répliquées en maillage pair à pair, usage déconnecté ([page produit](https://www.kinnami.com/product), lu le 2026-12-28) | offre commerciale ; signature par opération, révocation hors ligne : non trouvé |
| Wayren (Estonie) | synchronisation décentralisée sur réseaux isolés, maillage hybride ([site](https://wayren.ee/), lu le 2026-12-28) | offre sous licences ; code ouvert, signature par opération : non trouvé |
| Immersive Wisdom | plateforme de collaboration annoncée utilisable hors ligne et à très bas débit ([site](https://www.immersivewisdom.com/), lu le 2026-12-28) | méthode de synchronisation, code ouvert : non trouvé |
| MAPS Messaging | serveur de messagerie multiprotocole (MQTT, AMQP, LoRa…), [Apache 2.0 avec Commons Clause](https://github.com/Maps-Messaging/mapsmessaging_server) (lu le 2026-12-28) | licence restreinte (Commons Clause) ; CRDT, signature des messages : non trouvé |
| SMAESH (Allemagne) | maillage multiradio pour drones, robots et équipes au sol ([site](https://smaesh.com/), lu le 2026-12-28) | réseau et non état fusionné ; code ouvert : non trouvé |

Positionnement suggéré : mx comme couche de confiance au-dessus de Zenoh, Meshtastic ou BPv7,
pas comme concurrent de ces transports ;
faire du surcoût par trame, comparé à Meshtastic signé et à iroh-docs, une mesure phare.

## Audit : questionnaire de Heilmeier (2026-11-30)

Verdict d'un examinateur (agent) : **continuer sous condition jusqu'au gel du format v1, puis
décision formelle** (condition levée au gel : cible D-080 atteinte, D-097) ; confiance moyenne.
Questions sans réponse : coût et durée ; aucun critère d'abandon. Si la mesure invalide la niche :
pivoter vers une spécification ouverte avec mesures publiées, ou contribuer à p2panda ou iroh-docs.

Questions ouvertes au porteur, à trancher au cadrage de la tranche 2 :

1. Project Q (HYDRIS) a-t-il exprimé un besoin ? Il conditionne les tranches 9 et 14.
2. Quel résultat, pour chacun des 4 chiffres clés (D-060), ferait arrêter ?
3. Chiffrement et voie FIPS : écartés par choix de recherche ou faute de besoin ?
4. Quel budget en temps, quelle date butoir ?
5. Si la niche « confiance par opération sous 200 o » ne tient pas après les leviers, que
   reste-t-il de la thèse ?

## Limites de cette analyse

Recherches faites sur des extraits et résumés, sans lecture intégrale des articles. L-9
s'appuie en partie sur des sources commerciales et des offres d'emploi. Les tailles et la
dérive d'horloge sont des estimations à confirmer par la mesure.

## Sources

- [BFT-CRDT] Kleppmann, *Making CRDTs Byzantine Fault Tolerant*, PaPoC 2022 —
  https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf
- [EQUIVOCATION] Jacob et al., *On CRDTs and Equivocation in Byzantine Setups* —
  https://arxiv.org/pdf/2109.10554
- [BLOCKLACE] Almeida, Shapiro, *The Blocklace* — https://arxiv.org/html/2402.08068v4
- [RBSR] Meyer, *Range-Based Set Reconciliation* — https://arxiv.org/abs/2212.13567
- [SET-UNION] IETF draft, *Set Union* — https://datatracker.ietf.org/doc/html/draft-summermatter-set-union-01
- [TRIHARD] *TriHaRd: Higher Resilience for TEE Trusted Time* — https://arxiv.org/html/2512.10732v1
- [DOUCEUR-HOWELL] Douceur, Howell, MSR-TR-2003-67 —
  https://microsoft.com/en-us/research/wp-content/uploads/2016/02/tr-2003-67.pdf
- [EDDSA-TAMING] Chalkias, Garillot, Nikolaenko, *Taming the many EdDSAs* —
  https://eprint.iacr.org/2020/1244
- [EDDSA-NIST] Présentation NIST — https://csrc.nist.gov/Presentations/2023/taming-the-many-eddsas
- [RFC8032-ERRATA] https://rfc-editor.org/errata/rfc8032
- [HALF-AGG] Chalkias et al., *Non-interactive half-aggregation of EdDSA* —
  https://eprint.iacr.org/2021/350
- [HALF-AGG-TIGHT] Chen, Zhao, 2022 — https://eprint.iacr.org/2022/222
- [CAUSAL-STABILITY] Bauwens, *From Causality to Stability* —
  https://soft.vub.ac.be/~jibauwen/publications/mplr20-from-causality-to-stability-jimbauwens.pdf
- [CONFLICTSYNC] *ConflictSync* — https://arxiv.org/pdf/2505.01144
- [DELTA-CRDT] Almeida et al., *Efficient State-based CRDTs by Delta-Mutation* —
  https://arxiv.org/pdf/1410.2803
- [CRDT-OVERVIEW] Preguiça, *CRDTs: An Overview* — https://arxiv.org/pdf/1806.10254
- [FN-DSA-COSE] IETF draft, *FN-DSA for JOSE and COSE* —
  https://www.ietf.org/archive/id/draft-ietf-cose-falcon-03.html
- [PQ-SIZES] https://guptadeepak.com/post-quantum-key-and-signature-sizes/
- [LORA-EU868] https://www.thethingsnetwork.org/docs/lorawan/regional-parameters/eu868/
- [LORA-LIM] https://www.thethingsnetwork.org/docs/lorawan/limitations/
- [ZENOH-OVERHEAD] https://zenoh.io/blog/2021-07-05-zenoh-overhead/
- [P25-BLAZE] https://mattblaze.org/blog/p25
- [P25-SCHNEIER] https://www.schneier.com/blog/archives/2011/08/security_flaws.html
- [TRAFFIC-ANALYSIS] https://en.wikipedia.org/wiki/Traffic_analysis
- [MANET-REVOCATION] *Revocation of User Certificates in a Military Ad Hoc Network* —
  https://enigma.unb.br/index.php/enigma/article/download/14/8
- [VCER] https://par.nsf.gov/servlets/purl/10386941
- [DITTO-MESH] https://www.ditto.com/solutions/peer-to-peer-mesh-networking
