# Outils voisins de mx (2026-12-29)

## Résumé

- Après une coupure de 10 min, les outils ROS 2 bien réglés rendent la dernière position et les
  alertes, tant que rien ne redémarre ([essai](essai-ros2.md), mesuré en conteneurs, sans mx).
- Zenoh à stockages répliqués annonce déjà l'accord entre copies et la reprise après redémarrage
  ([lecture](zenoh-stockages.md), rien lancé).
- Signer les écritures n'est pas propre à mx : p2panda et iroh-docs le font, Peat l'annonçait
  (voir « Veille » dans les [limites](../../LIMITES.md)).
- Nous n'avons trouvé le retrait des écritures passées d'un exclu dans aucune des pages lues pour
  le tableau. Cela ne prouve pas son absence.
- Des [forums et tickets publics](forums.md) disent ce qui gêne, et ce qui contredit l'idée d'un
  lien commun entre machines différentes.
- Aucun essai ne compare mx à ces outils : le [protocole](protocole-flotte.md) est écrit, les
  résultats sont à venir.

## Tableau

Nature de chaque case : **mesuré** (essai lancé), **simulé** (`mx-sim`), **documenté** (lu dans la
documentation ou le code, non essayé), **non vérifié** (y compris « déduit »).

| Outil | Coupure | Deux écritures | Relais par un tiers | Auteur vérifiable | Exclusion |
|---|---|---|---|---|---|
| mx | simulé : rattrapage, lent à bas débit (L-25) | simulé : même valeur partout, pas forcément la plus récente | simulé | documenté (code) : signature par opération ; l'hôte ne reçoit pas l'auteur | simulé : retrait des écritures par date, incomplet sous coupure (L-32) ; l'exclu reçoit toujours les données |
| Zenoh, stockages répliqués | documenté : alignement entre copies | documenté : la plus récente gagne | non vérifié (déduit du code) | non vérifié : signature par donnée non trouvée | documenté : règle d'accès, redémarrage requis ; effet sur le passé non vérifié |
| `zenoh-bridge-ros2dds` | mesuré : 20 alertes sur 20 avec QoS réglée, 0 par défaut | mesuré : désaccord après 10 min | non vérifié | mesuré avec TLS : intrus rejeté, participant autorisé compromis accepté | non vérifié |
| `rmw_zenoh` | mesuré : comme ci-dessus | mesuré : désaccord après 10 min | non vérifié | mesuré avec SROS2 : intrus rejeté, participant autorisé compromis accepté | non vérifié |
| NATS JetStream | documenté : reprise entre serveurs | non vérifié | documenté : flux recopié sur un autre serveur | non vérifié | non vérifié |
| MQTT, Mosquitto | documenté : ponts entre courtiers ; file gardée sur disque en option | non vérifié (déduit : dernier reçu) | non vérifié | non vérifié : signature par message non trouvée | non vérifié |
| MOCHA | documenté (code) : reprise à la rencontre | non vérifié (déduit : sans objet) | documenté (code) | non vérifié : non trouvé | non vérifié : non trouvé |
| Ditto | documenté : CRDT pair à pair | documenté : fusion CRDT | non vérifié | non vérifié | documenté : révocation créée par son serveur ; effet sur les données déjà reçues non trouvé |
| ROS 2 (DDS) avec SROS2 | non vérifié (DDS seul non essayé entre les deux côtés) | non vérifié | non vérifié | documenté : authentification des participants | documenté : listes de révocation de certificats, non essayé ; effet sur les données déjà reçues non trouvé |
| Fast DDS, persistance SQLite | documenté : historique d'un émetteur ou d'un lecteur relu après redémarrage | non vérifié : état fusionné non trouvé | non vérifié | non vérifié | non vérifié |
| Automerge, Keyhive | documenté : protocole de synchronisation, réseau à fournir | documenté : même valeur choisie partout | non vérifié | non vérifié | documenté : certificats de révocation (Keyhive, annoncé « pre-alpha ») |
| Couchbase Lite | documenté : maillage Wi-Fi et Bluetooth sur mobile | non vérifié | documenté : la donnée passe par d'autres pairs | documenté : certificat par pair ; signature par écriture non trouvée | non vérifié |
| ObjectBox Mesh Sync (bêta) | documenté : synchronisation directe, Android et Apple | non vérifié | non vérifié | non vérifié : signature par écriture non trouvée | non vérifié : non trouvé |
| BPv7 : Hardy, µD3TN, ION | documenté : garde et transmission de paquets | non vérifié (transport : pas d'état fusionné) | documenté : un nœud garde puis transmet | documenté (Hardy) : protection BPSec | non vérifié |
| MeshCore (radio LoRa, MIT) | non vérifié | non vérifié (transport : pas d'état fusionné) | documenté : routage à plusieurs sauts | non vérifié | non vérifié |
| OpenTAKServer | non vérifié (serveur central ; fédération annoncée comme prévue) | non vérifié | documenté : le serveur central | non vérifié | non vérifié |
| AP_SwarmMesh (ArduPilot, brouillon non fusionné) | documenté : table d'état relue après un redémarrage, depuis des copies périodiques | non vérifié : arbitrage non trouvé | documenté : routage entre drones, sans station au sol | non vérifié | non vérifié : retrait d'un participant non trouvé |
| Adyton : Atlas et AOK (non essayé par nous) | documenté (Atlas) : synchronisation pair à pair annoncée | documenté (AOK) : CRDT, règles de fusion par domaine | non vérifié | non vérifié : non trouvé | non vérifié : autorisation hors ligne annoncée (Atlas) ; recalcul de l'état après révocation non trouvé |

## Sources et dates

| Outil | Lu ou essayé le | Liens |
|---|---|---|
| mx | 2026-12-29 | [résultats](../../RESULTATS.md), [limites](../../LIMITES.md), [décisions](../../DECISIONS.md) |
| Zenoh | 2026-12-29 | [configuration](https://github.com/eclipse-zenoh/zenoh/blob/1.10.2/DEFAULT_CONFIG.json5), [contrôle d'accès](https://zenoh.io/docs/manual/access-control/) |
| ROS 2 | 2026-12-29 | [essai](essai-ros2.md) |
| NATS | 2026-12-29 | [nœuds feuilles](https://docs.nats.io/running-a-nats-service/configuration/leafnodes/jetstream_leafnodes), [`source` et `mirror`](https://docs.nats.io/nats-concepts/jetstream/source_and_mirror) |
| MQTT | 2026-12-29 | [`mosquitto.conf`](https://mosquitto.org/man/mosquitto-conf-5.html) |
| MOCHA | 2026-12-29 | [dépôt](https://github.com/KumarRobotics/MOCHA/tree/ros2/mocha_core) |
| Ditto | 2026-12-28 | [révocations](https://docs.ditto.live/cloud/revocations) |
| ROS 2, SROS2 | 2026-12-29 | [guide](https://github.com/ros2/sros2/blob/rolling/SROS2_Linux.md) |
| Fast DDS | 2026-12-29 | [persistance](https://fast-dds.docs.eprosima.com/en/latest/fastdds/persistence/persistence.html) |
| Automerge, Keyhive | 2026-12-29 | [Automerge](https://github.com/automerge/automerge), [conflits](https://automerge.org/docs/reference/documents/conflicts/), [Keyhive](https://github.com/inkandswitch/keyhive) |
| Couchbase Lite | 2026-12-29 | [maillage, version 3.4](https://docs.couchbase.com/couchbase-lite/3.4/objc/p2psync-multipeer.html) |
| ObjectBox | 2026-12-29 | [Mesh Sync](https://sync.objectbox.io/mesh-sync) |
| BPv7 | 2026-12-29 | [Hardy](https://github.com/ricktaylor/hardy), [µD3TN](https://gitlab.com/d3tn/ud3tn), [ION](https://github.com/nasa-jpl/ION-DTN) |
| MeshCore | 2026-12-29 | [dépôt](https://github.com/meshcore-dev/MeshCore) |
| OpenTAKServer | 2026-12-29 | [dépôt](https://github.com/brian7704/OpenTAKServer) |
| AP_SwarmMesh | 2026-12-29 | [PR 33881](https://github.com/ArduPilot/ardupilot/pull/33881) |
| Adyton | 2026-12-28 | [page produit Atlas](https://www.adyton.com/products/atlas-platform), [article Atlas](https://www.adyton.com/post/atlas), [article AOK du 14/11/2025](https://www.adyton.com/post/the-adyton-solutions-platform) |

D'autres projets voisins, dont p2panda, Peat et iroh-docs, sont dans [LIMITES.md](../../LIMITES.md),
« Veille : projets concurrents ».
