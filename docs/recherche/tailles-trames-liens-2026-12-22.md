# Tailles de trames sur liens radio et autres — référentiel externe et pistes pour la tranche 6 (2026-12-22)

> **Date** : 2026-12-22
> **Base** : `origin/main` `144859b` (fin de la tranche 5b, D-178 ; la tranche 6 n'est pas cadrée).
> **Portée** : note de recherche datée — **ne décide rien**. Matière à développer pendant le
> `/grill-with-docs` de la tranche 6 ; les décisions restent à l'utilisateur, en `D-NNN` dans
> [`docs/DECISIONS.md`](../DECISIONS.md). Les sources externes ont été consultées le 2026-12-22.

## 1. Objet et résumé

Le 22 décembre 2026, la question a été posée : existe-t-il un référentiel externe des tailles de
trames sur les liens radio, hors de nos propres décisions ? Aucune note du dépôt ne le
rassemblait. Cette note le fait et en tire des pistes pour la tranche 6.

Cinq constats :

1. **« 200 o » n'est ni une taille radio ni un standard.** C'est une convention de projet, bien
   placée entre MeshCore (184 o de charge utile) et Meshtastic (233 o), sous LoRa brute (255 o),
   AX.25 (256 o) et Reticulum (MTU 500 o).
2. **Les plafonds réels sont un continuum** — 51, 115, 184, 233, 242, 255, 256, 340, 383, 464,
   500, 1232, 1472, 1500 o — pas un seul chiffre. La grille T6 doit utiliser ces points réels.
3. **Nos opérations de référence tiennent presque partout, mais pas au-delà de 184 o** : une
   trame simple de forme 3 nom court fait 162 o (`obs` 64 o) ou 164 o (`state` 32 o, 2 parents) ;
   le pire cas du palier 1 fait 197 o. 162/164 tiennent dans MeshCore 184, pas 197.
   LoRaWAN SF9/SF10–12 (115/51 o) ne porte **aucune** de nos opérations de référence sans
   fragmentation ou autre format ; 802.15.4 non plus (PSDU 127 o).
4. **Un format adaptatif n'exige pas forcément un nouveau format** : un budget par lien et un
   profil d'émission (nom court/long, composite 1–8, lots, chiffrement) suffisent d'abord. Mais
   le moteur passe aujourd'hui le même `config.frame_budget` à tous les liens
   (`crates/mx-engine/src/engine.rs:1488` et `:1507` sur cette base).
5. **L'atout commercial éventuel n'est pas « adaptatif » en soi** — Reticulum découvre son MTU,
   BLE négocie son ATT MTU, IP a son MTU. C'est la **carte mesurée et publiée** de ce qui tient,
   par lien × charge × perte, pour des **opérations signées et convergentes**, qui serait
   nouvelle. C'est une hypothèse à valider, pas un fait acquis.

## 2. Référentiel externe : charge utile par paquet

Les valeurs ci-dessous sont des **charges utiles de la couche indiquée**, pas la trame
physique sur l'air : préambules, en-têtes PHY/MAC, signatures et compression internes des piles
citées s'ajoutent ou se répartissent différemment. Elles dépendent aussi de la version du
firmware, du réglage et de la région radio.

| Lien / technologie | Charge utile de référence | Précisions | Source |
|---|---|---|---|
| **LoRa brute** (SX1262/SX1276) | **255 o max** par paquet | payload LoRa ; le préambule, l'en-tête et le CRC viennent hors de ces 255 o | [Semtech SX1262](https://www.semtech.com/products/wireless-rf/lora-connect/sx1262) |
| **LoRaWAN EU868** | **51 o** (DR0–DR2, SF12–SF10), **115 o** (DR3, SF9), **242 o** (DR4–DR5, SF8–SF7) | charge utile applicative N hors FOpts ; ~13 o de MAC/MIC sur l'air en plus ; dépend de la région et du *duty-cycle* | [RP002-1.0.3 §2.4.6](https://lora-alliance.org/wp-content/uploads/2021/05/RP002-1.0.3-FINAL-1.pdf), [table RAK](https://docs.rakwireless.com/product-categories/software-apis-and-libraries/rui3/appendix/) |
| **Meshtastic** | **233 o** de payload | `DATA_PAYLOAD_LEN` vérifié côté SDK ; le SDK TAKPacket note que « signing alone costs 66 » | [SDK `send`](https://meshtastic.github.io/meshtastic-sdk/core/org.meshtastic.sdk/-radio-client/send.html), [TAKPacket-SDK `maxFrameBytes`](https://meshtastic.github.io/TAKPacket-SDK/kotlin/-t-a-k-packet--s-d-k/org.meshtastic.tak/-tak-fragment/max-frame-bytes.html) |
| **MeshCore v1.12** | **184 o** max (`MAX_PACKET_PAYLOAD`) | hors en-tête (1 o), codes de transport (4 o optionnels), longueur et chemin (≤ 64 o) ; la v1.12 rejette > 184 | [packet_format.md](https://github.com/meshcore-dev/MeshCore/blob/main/docs/packet_format.md) |
| **Reticulum** | **MTU 500 o** par défaut ; **MDU 464 o en clair / 383 o chiffré** | MTU identique pour tous les pairs par défaut (le changer casse la compatibilité) ; `LINK_MTU_DISCOVERY = True` par défaut | [reference.md](https://github.com/markqvist/Reticulum/blob/master/docs/markdown/reference.md) |
| **AX.25 v2.2** (packet radio VHF) | champ information **≤ 256 o** ; trame ≈ 329–330 o | la trame complète comprend l'en-tête et la queue ; APRS vit au-dessus d'AX.25 | [AX.25 v2.2 §2.2.5](http://www.vic.wicen.org.au/wp-content/uploads/2012/05/ax25.htm), [aprs-specs](https://github.com/hessu/aprs-specs/blob/29efe7c749f34d5718cd2cf1c8bddc699493cf9b/AX25-KISS-BLE.md) |
| **BLE** | **20 o utiles** par notification au MTU ATT 23 par défaut ; **251 o** de payload LL avec Data Length Extension ; ATT MTU jusqu'à 517 | l'ATT MTU est **négocié par connexion** ; sans DLE/MTU négocié, une trame mx ne passe pas | [Silicon Labs, Data Length Extension](https://docs.silabs.com/wiseconnect/4.1.2/ble-gap/data-length-extension) |
| **IEEE 802.15.4 / Thread** | PSDU **127 o** ; charge MAC ~ **104 o** au mieux (adressage long) ; avec sécurité, ~81 o | IPv6 1280 o passe par **fragmentation 6LoWPAN** en plusieurs fragments de 127 o | [présentation IEEE P802.15](https://www.ieee802.org/1/files/public/docs2026/liaison-IEEE802-15-802-15-4-and-6lowpan-frame-header-compression-0426.pdf), [Thread Group, 6LoWPAN](https://threadgroup.org/Portals/0/documents/support/6LoWPANUsage_632_2.pdf) |
| **IP / UDP** | Ethernet 1500 o → **1472 o** utiles en UDP/IPv4 (1452 en IPv6) ; MTU minimum IPv6 **1280 o** → 1232 o utiles | pas de petite limite radio : c'est l'MTU IP qui s'applique, réglable sur un chemin donné | [RFC 8200 §5](https://datatracker.ietf.org/doc/html/rfc8200#section-5) |
| **Iridium SBD** (satellite) | **340 o** par message | service court-burst, facturé à l'octet ; ce n'est pas de l'IP | [IEEE, 2024](https://ieeexplore.ieee.org/document/10754406) |
| **Radios MANET IP** (ex. Doodle Labs RM‑2250) | interface hôte **Ethernet** ; la limite vue par l'application est l'MTU IP (réglable, ~1500) | la radio est un pont/routeur IP ; il n'y a pas de « petite trame » applicative propre | [datasheet Doodle Labs RM‑2250](https://doodlelabs.com/wp-content/uploads/Doodle-Labs-Smart-Radio-RM2250-Datasheet_Pos.pdf) |

Références internes qui donnent le cadre mx : [D-046](../DECISIONS.md) (le budget
`transport.frame_bytes` ne compte que les octets mx, hors en-têtes de transport) ; [D-047](../DECISIONS.md)
(4 o réservés, une enveloppe « tient » à ≤ 196 o pour 200 o de budget) ; [D-130](../DECISIONS.md)
(200 o = objectif et minimum configuré, paliers 200 / 256–400 / 1 200 o). L'orientation du
22 décembre (à convertir en `D-NNN`, voir § 6.1) est que les valeurs 200 / 400 / 1 200 o et
leurs enveloppes utiles 196 / 396 / 1 196 o ne sont plus tenues pour définitives : elles
deviennent les **points de départ** d'une grille de benchmark.

## 3. Confrontation aux tailles mx mesurées

### 3.1 Ce qui est mesuré (forme 3, nom court, régime établi)

- `obs` de 64 o de contenu : **161 o** d'enveloppe, **162 o** en trame simple avec l'étiquette `00` ;
- `state` de 32 o avec 2 parents : **163 o** d'enveloppe, **164 o** en trame simple ;
- plafond du palier 1 : enveloppe **196 o** (D-047) → trame **197 o** avec l'étiquette réelle de 1 o
  ([FORMAT §11](../FORMAT.md)) ;
- exception mesurée en 5b : un retrait ACL en nom complet (théâtre de 8 o, préfixe de 20 o)
  fait **200 o** d'enveloppe ; il ne tient pas dans 196 o. En `ShortNameId`, il fait **167 o**
  ([RESULTATS.md](../RESULTATS.md), tranche 5b ; [D-174](../DECISIONS.md)).

Les tailles T2 sont dans [RESULTATS.md](../RESULTATS.md) (tranche 2). La forme canonique (206 / 245 o)
ne part pas sur le fil : seule la forme compressée est émise.

### 3.2 Capacité de cargaison d'une enveloppe (estimations à partir des surcoûts T2)

Contenu CBOR maximal, une seule opération en forme 3, **hors** trame composite (chaque élément
d'une composite paie en plus `1 + 2 + longueur`) :

| Palier (enveloppe) | `obs`, nom court | `state` 2 parents, nom court | `obs`, nom complet 40 o | `state` 2 parents, nom complet 40 o |
|---|---|---|---|---|
| **P1 — 196 o** | ≈ **99 o** | ≈ **65 o** | ≈ 66 o | ≈ 32 o |
| **P2 — 396 o** | ≈ **299 o** | ≈ **265 o** | ≈ 266 o | ≈ 232 o |
| **P3 — 1 196 o** | ≈ **1 099 o** | ≈ **1 065 o** | ≈ 1 066 o | ≈ 1 032 o |

Lecture : au palier 1, la « cargaison » est un petit état ou une position, pas un message CoT
complet. C'est la raison de fond des paliers 2 et 3.

### 3.3 Ce qui tient dans quel lien (transport opaque, hors en-têtes du transport)

| Plafond du lien | op. de référence (trame 162–164 o) | pire cas palier 1 (trame 197 o) |
|---|---|---|
| 51 o (LoRaWAN DR0–DR2) | non | non |
| 115 o (LoRaWAN DR3) | non | non |
| 184 o (MeshCore) | oui | **non** |
| 233 o (Meshtastic) | oui | oui |
| 242 o (LoRaWAN DR4–DR5) | oui | oui |
| 255 o (LoRa brute) / 256 o (AX.25) | oui | oui |
| 340 o (Iridium SBD) | oui | oui |
| 383 o (Reticulum chiffré) / 464 o (clair) | oui | oui |
| 1232 / 1472 / 1500 o (IP) | oui | oui |
| 127 o PSDU / ~104 o MAC (802.15.4) | non (fragmentation 6LoWPAN nécessaire) | non |
| BLE, MTU ATT 23 par défaut (20 o utiles) | non | non ; oui après négociation d'un MTU ≥ ~201 o (247–512 o) |

Hypothèses : le transport porte la trame mx comme charge utile opaque (pont série/Ethernet),
et les en-têtes propres du transport s'ajoutent par-dessus (D-046). Les tailles de charge utile
du tableau § 2 sont celles du protocole cité ; par exemple LoRaWAN ajoute ~13 o de MAC/MIC
sur l'air.

Points saillants :

- **200 o n'est pas un plafond radio** : c'est une convention de projet. Elle tombe bien pour
  MeshCore/Meshtastic/LoRa brute/AX.25/Reticulum/IP.
- **MeshCore (184 o) est le premier plafond qui mord** : les opérations de référence passent,
  pas le pire cas à 197 o. C'est un argument direct pour un budget par lien.
- **LoRaWAN lent (51 / 115 o) est un autre monde** : aucune de nos opérations de référence n'y
  tient. Cela demande un autre format (« minuscule ») ou une fragmentation au niveau du
  transport — un choix distinct, pas un effet automatique du budget.
- **BLE et 802.15.4** demandent une négociation de MTU (BLE) ou de la fragmentation (6LoWPAN) ;
  sans cela, même 162 o ne passe pas.
- LoRa brute 255 o, Meshtastic 233 o, LoRaWAN DR4–5 242 o, AX.25 256 o couvrent tous 197 o.
- Un test réel sur les Heltec ESP32‑S3 + SX1262 déjà détenues (déclaration du 20 décembre, nombre
  et bande à confirmer) n'est possible qu'avec un prototype d'adaptateur de transport LoRa
  (D-148, après T6) ou un montage opaque hors dépôt : mx n'a pas de transport LoRa, et le
  budget d'une trame mx ne dit rien du temps d'antenne ni du *duty-cycle*.

## 4. Le cas ACL long : nom court ciblé plutôt que palier 2

Mesure 5b : 39 tailles filaires sur 40 tiennent dans 196 o ; la seule exception est le retrait
ACL en nom complet avec un théâtre de 8 o et un préfixe de 20 o → **200 o** (marge −4). En nom
court, il fait **167 o** (marge +29) → **−33 o**.

- **Ce que le nom court ne coûte pas** : rien en sécurité. L'`OpId` et la signature portent
  toujours sur la forme canonique avec le nom complet ; le récepteur reconstruit puis vérifie
  ([FORMAT §5.5](../FORMAT.md)). Un mauvais nom candidat échoue à la signature. Deux noms pour
  le même identifiant court → conflit → nom complet exigé (D-086).
- **Ce qu'il coûte** : le récepteur doit connaître le nom. Le dictionnaire est un cache borné
  (64 noms en classe 0, 1 024 par défaut), l'éviction est possible après inactivité, et un
  conflit impose le nom complet (D-092, D-093). Sans le nom, l'opération part dans `unverified`
  (16 places) et le nœud demande le nom (D-123) : un aller-retour pendant lequel le retrait
  n'est pas appliqué. La réponse doit être une opération de l'entité qui tienne en nom complet
  (pour ce cas, l'octroi à 190 o au pire peut servir) ; s'il n'y en a pas, l'impasse est réelle.
- **Filet manquant aujourd'hui** : la réception de `NameHint` existe (D-163), mais son
  **émission** est le ticket `#312`, toujours ouvert, reporté en T6.
- **Orientation du 22 décembre** : **nom court ciblé**. Nom complet par défaut ; `ShortNameId`
  seulement quand le nom complet ne tient pas ; émission `NameHint` (#312) comme dépendance T6 ;
  repli palier 2 si le lien le permet. Pas de généralisation du nom court à toutes les opérations
  `_mx`.

## 5. « Un format qui s'adapte au lien » : ce qui existe, ce qui manque

### 5.1 Ce qui existe déjà sans changer le format

- `Scheduler::next_frame(budget_bytes)` prend un budget **par appel** ;
- le choix **nom court / nom complet** est par opération (D-092) : le moteur ne prend le nom court
  que si son propre dictionnaire le résout explicitement
  (`short_name_suffices`, `crates/mx-engine/src/names.rs`) ;
- les **trames composites** (`02`, 1–8 éléments, D-163, D-169) remplissent un budget d'octets ;
- les **lots** sont réservés au rattrapage en masse sur le palier 3 (D-147) ;
- le contrat `transport.frame_bytes` est documenté (défaut 200, bornes provisoires 200–65 535,
  [INTEGRATION.md](../INTEGRATION.md)) mais aucun transport réel ni `matrix` ne l'implémente
  encore.

### 5.2 Ce qui manque

- Le moteur passe **le même `config.frame_budget` à tous les liens** :
  `crates/mx-engine/src/engine.rs:1488` et `:1507` sur cette base appellent
  `scheduler.next_frame(self.config.frame_budget.0)`. Un moteur = un budget aujourd'hui.
- Pas de `matrix`, pas de transport réel, pas de découverte de MTU, pas de profil par lien.
- Pas de fragmentation dans le cœur (D-130).
- `transport.frame_bytes` n'est qu'un contrat écrit ; les bornes 200–65 535 sont provisoires.

### 5.3 Trois niveaux d'adaptation (esquisse, à trancher)

1. **Budget par lien, format inchangé.** Chaque lien expose sa charge utile maximale
   (configuration, ou déclaration du transport, plus tard découverte). L'ordonnanceur reçoit ce
   budget pour ce lien. **Rien ne change au format, à l'`OpId` ni à la signature.**
2. **Profil d'émission par lien, même format.** En plus du budget : nom court autorisé ou non,
   nombre max d'éléments composites, lots autorisés ou non, chiffrement de lien (T8), politique
   de fragmentation (hors cœur). Chaque profil est un ensemble de **réglages** ; une seule
   enveloppe v1‑rc.
3. **Profil « minuscule » / fragmentation pour 51–115 o.** Si l'on veut supporter LoRaWAN
   SF9–SF12, il faut un changement de format (nouvelle forme ?) ou une fragmentation sous
   l'AEAD dans le transport. Aucune décision prise ; à ne pas laisser croire couvert par
   « budget par lien ».

Précédents : Reticulum a `LINK_MTU_DISCOVERY = True` et un MTU par lien ; BLE négocie son ATT
MTU ; IP fait du *path MTU discovery*. L'adaptation par lien est la pratique normale, pas une
hérésie. Le président à garder : **le budget est une propriété du lien, pas une propriété du
format**. Une baisse de budget ne doit jamais changer la validité sémantique d'une opération.

## 6. Grille de benchmark de la tranche 6

### 6.1 Orientations exprimées le 22 décembre (à convertir en `D-NNN` si confirmées)

- **Porte D-166** : la franchir par une `D-NNN` d'outrepassement (aucun entretien compté dans
  le registre à cette date), risque assumé comme en T5.
- **Paliers** : 200 / 400 / 1 200 o (enveloppes 196 / 396 / 1 196 o) deviennent **provisoires** ;
  `D-130` serait amendée pour que les seuils définitifs soient fixés **après les mesures T6**,
  avant T9a.
- **Format** : mesurer d'abord à format constant ; un ajustement v1‑rc seulement si un **gain
  mesuré** le justifie, par `D-NNN` avant T9a.
- **Retrait ACL long** : nom court ciblé (voir § 4), `NameHint` (#312) en dépendance T6, repli
  palier 2 si le lien le permet.
- **Chiffrement au palier 1** : aucune promesse de « 200 o chiffré » avant T8 (D-147) ; T6
  mesure en clair.
- **Méthode** : **deux vagues** (large, puis resserrée autour des meilleurs points) ; sortie =
  **frontière de Pareto par profil** + défaut recommandé par profil, pas un gagnant unique.
- **Calendrier** : **mesures de clôture T6**, résultats dans `docs/RESULTATS.md`, décision des
  tailles en fin de T6.
- **Cargaison** : pas une taille cible unique ; une **série de configurations** pour identifier
  les cas optimaux, avec émulateur et matériel.

Ces orientations sont des réponses d'écran de grill, pas des décisions au sens de
`docs/DECISIONS.md` tant qu'elles n'ont pas été rédigées en `D-NNN`.

### 6.2 La grille proposée

**Points de mesure externes à ajouter** (plafonds de charge utile utiles) : 51, 115, 184, 233,
242, 255, 256, 340, 383, 464, 500, 1232, 1472, 1500 o.

- **Vague 1 — balayage large** : `frame_bytes` de 200 à 1 500 o par pas de 100 o, et les
  points externes ci-dessus ; tailles de cargaison de 16 à 1 024 o, dont les tailles annoncées
  CoT/TAK (193–225 o) et HYDRIS (176–251 o), à vérifier par la mesure ; une `obs` sans parent et
  un `state` à 2 parents en forme 3 nom court ; 1 et 9,6 kbit/s ; 0 et 30 % de perte.
- **Vague 2 — autour des meilleurs points** : composite 1–8, nom court/long, lots N = 10/50,
  perte 0–50 %, débit 1–50 kbit/s, proxy énergétique à 4 compteurs, RAM et instructions sur
  Renode, puis carte réelle quand #283 est faite.
- **Grandeurs à rapporter** : contenu utile max, octets sur le fil par octet utile, trames par
  opération, délai à débit fixé, réémissions, convergence, coût mémoire/CPU.
- **Sortie** : frontière de Pareto par profil (débit, perte, classe de nœud, cargaison) et un
  réglage recommandé par profil ; aucune taille ne devient un dogme sans un cas mesuré qui la
  gagne.
- **Limites** : Renode mesure CPU/RAM, pas la radio ; le débit sous perte vient de `mx-sim` ;
  la vraie radio et l'énergie restent T13 ; #283 (carte nRF52840 physique) est ouverte. Les
  cartes Heltec SX1262 détenues servent de radio d'essai après un prototype d'adaptateur LoRa
  (D-148, après T6) ou un montage hors dépôt.

### 6.3 Questions restant ouvertes

1. Le balayage descend-il **sous 200 o** (128, 160 o) pour les très petites `obs`, ou
   commence-t-il à 200 ?
2. Quel **seuil** fait un « gain clair » justifiant un changement de format (par exemple ≥ 5 %
   sur un profil, au-delà des écarts inter-séances, 30 graines) ?
3. **Budget par lien** : accepte-t-on un profil par lien (et comment le transport le déclare-t-il :
   configuration, méthode du port, découverte) plutôt qu'un budget global au moteur ?
4. **LoRaWAN lent (51 / 115 o)** : hors périmètre v1 documenté, ou exigence d'un profil
   « minuscule » / de fragmentation ? (Recommandation à ce stade : hors périmètre v1, sans
   fermer la porte.)
5. **Cargaison réelle** : quelles fixtures d'abord — CoT/TAK (pire cas 193 o, médiane 93 o à
   vérifier), HYDRIS 176–251 o, ou tailles synthétiques ?
6. **Quand et qui** exécute #283 sur la carte nRF52840 physique ?

## 7. Lecture commerciale (hypothèse à challenger)

La recherche ne permet pas d'écrire « aucun concurrent ne fait X » : plusieurs piles
négocient ou découvrent déjà la taille de leur lien (Reticulum, BLE, IP). Ce que la veille
interne nous disait déjà (à dater et re-vérifier avant toute affirmation publique) :

- **Meshtastic** : 233 o de charge utile, messages signés, mais **pas d'état fusionné** ni de
  réconciliation ; c'est le substitut direct du pilote CoT.
- **Reticulum** : maillage chiffré générique, MTU 500 et découverte de MTU de lien, mais **pas
  de CRDT ni de journal d'opérations signé**.
- **MeshCore** : maillage LoRa, 184 o de charge utile, **pas de CRDT**.
- **TAK / CoT nu** : *fire-and-forget* sans convergence.
- **Ditto** : CRDT et transports multiples, propriétaire, aucun benchmark public à 1 kbit/s /
  200 o à notre connaissance (à vérifier avant de le dire).
- **Zenoh / NATS / Iroh** : transports ou piles P2P, pas de journal signé avec révocation
  à horizon.

Le créneau défendable serait donc moins « nous sommes les seuls à être adaptatifs » que
**« nous publions une carte reproductible de ce qui tient où pour des opérations signées et
convergentes — de 51 à 1500 o — et nous en tirons un budget par lien »**. Conditions pour en
faire un atout réel :

1. que le benchmark soit exécuté et publié dans `docs/RESULTATS.md` avec scripts, graines et
   matériel ;
2. que la comparaison soit faite face aux substituts réels (CoT nu, Meshtastic signé, etc.),
   pas seulement contre nous-mêmes ;
3. que la formulation reste factuelle et datée — pas de superlatif sans source.

## 8. Sources

Documents externes consultés le 2026-12-22 :

- Semtech, produit SX1261/SX1262 (datasheet liée à la page) :
  <https://www.semtech.com/products/wireless-rf/lora-connect/sx1262>
- LoRa Alliance, RP002-1.0.3 Regional Parameters, § 2.4.6 EU863-870 :
  <https://lora-alliance.org/wp-content/uploads/2021/05/RP002-1.0.3-FINAL-1.pdf>
- RAKwireless, Appendix — Maximum Transmission Load by Region :
  <https://docs.rakwireless.com/product-categories/software-apis-and-libraries/rui3/appendix/>
- Meshtastic SDK, `RadioClient.send` (DATA_PAYLOAD_LEN = 233) :
  <https://meshtastic.github.io/meshtastic-sdk/core/org.meshtastic.sdk/-radio-client/send.html>
- Meshtastic, TAKPacket-SDK, `maxFrameBytes` :
  <https://meshtastic.github.io/TAKPacket-SDK/kotlin/-t-a-k-packet--s-d-k/org.meshtastic.tak/-tak-fragment/max-frame-bytes.html>
- MeshCore, `docs/packet_format.md` (MAX_PACKET_PAYLOAD = 184) :
  <https://github.com/meshcore-dev/MeshCore/blob/main/docs/packet_format.md>
- Reticulum, `docs/markdown/reference.md` (MTU 500, MDU, LINK_MTU_DISCOVERY) :
  <https://github.com/markqvist/Reticulum/blob/master/docs/markdown/reference.md>
- AX.25 v2.2, § 2.2.5 (champ information ≤ 256 octets) :
  <http://www.vic.wicen.org.au/wp-content/uploads/2012/05/ax25.htm>
- aprs-specs, AX.25 frame size 329 octets :
  <https://github.com/hessu/aprs-specs/blob/29efe7c749f34d5718cd2cf1c8bddc699493cf9b/AX25-KISS-BLE.md>
- Silicon Labs, WiSeConnect — Data Length Extension :
  <https://docs.silabs.com/wiseconnect/4.1.2/ble-gap/data-length-extension>
- IEEE P802.15 liaison, 802.15.4 and 6LoWPAN frame header compression (PSDU 127, MAC 104) :
  <https://www.ieee802.org/1/files/public/docs2026/liaison-IEEE802-15-802-15-4-and-6lowpan-frame-header-compression-0426.pdf>
- Thread Group, 6LoWPAN usage (IPv6 1280 sur fragments 802.15.4) :
  <https://threadgroup.org/Portals/0/documents/support/6LoWPANUsage_632_2.pdf>
- IETF, RFC 8200 § 5 (MTU minimum IPv6 1280) :
  <https://datatracker.ietf.org/doc/html/rfc8200#section-5>
- IEEE xplore, Iridium SBD limité à 340 octets :
  <https://ieeexplore.ieee.org/document/10754406>
- Doodle Labs, Smart Radio RM‑2250 datasheet (interfaces hôte Ethernet) :
  <https://doodlelabs.com/wp-content/uploads/Doodle-Labs-Smart-Radio-RM2250-Datasheet_Pos.pdf>

Sources internes : [RESULTATS.md](../RESULTATS.md) (tranches 2, 5 et 5b), [FORMAT.md](../FORMAT.md)
(§ 5 et § 11), [DECISIONS.md](../DECISIONS.md) (D-046, D-047, D-086, D-092, D-093, D-123,
D-130, D-147, D-148, D-163, D-164, D-169, D-174), [INTEGRATION.md](../INTEGRATION.md),
[ARCHITECTURE.md](../ARCHITECTURE.md), `crates/mx-engine/src/engine.rs` et
`crates/mx-engine/src/names.rs` (base `144859b`).
