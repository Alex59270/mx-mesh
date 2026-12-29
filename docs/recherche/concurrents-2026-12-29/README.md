# Outils voisins de mx (2026-12-29)

## Résumé

- Après une coupure de 10 min, les outils ROS 2 bien réglés rendent la dernière position et les
  alertes, tant que rien ne redémarre ([essai](essai-ros2.md), mesuré en conteneurs, sans mx).
- Zenoh à stockages répliqués annonce déjà l'accord entre copies et la reprise après redémarrage
  ([lecture](zenoh-stockages.md), rien lancé).
- Nous n'avons trouvé ni signature par donnée ni retrait des écritures passées dans ce que nous
  avons lu des outils ci-dessous. Cela ne prouve pas leur absence.
- Aucun essai ne compare mx à ces outils : le [protocole](protocole-flotte.md) est écrit, les
  résultats sont à venir.

## Tableau

Nature de chaque case : **mesuré** (essai lancé), **simulé** (`mx-sim`), **documenté** (lu dans la
documentation ou le code, non essayé), **non vérifié** (y compris « déduit »).

| Outil | Coupure | Deux écritures | Relais par un tiers | Auteur vérifiable | Exclusion |
|---|---|---|---|---|---|
| mx | simulé : rattrapage, lent à bas débit (L-25) | simulé : même valeur partout, pas forcément la plus récente | simulé | documenté (code) : signature par opération ; l'hôte ne reçoit pas l'auteur | simulé : retrait par date, incomplet sous coupure (L-32) |
| Zenoh, stockages répliqués | documenté : alignement entre copies | documenté : la plus récente gagne | non vérifié (déduit du code) | non vérifié : signature par donnée non trouvée | documenté : règle d'accès, redémarrage requis ; effet sur le passé non vérifié |
| `zenoh-bridge-ros2dds` | mesuré : 20 alertes sur 20 avec QoS réglée, 0 par défaut | mesuré : désaccord après 10 min | non vérifié | mesuré avec TLS : intrus rejeté, participant autorisé compromis accepté | non vérifié |
| `rmw_zenoh` | mesuré : comme ci-dessus | mesuré : désaccord après 10 min | non vérifié | mesuré avec SROS2 : intrus rejeté, participant autorisé compromis accepté | non vérifié |
| NATS JetStream | documenté : reprise entre serveurs | non vérifié | non vérifié | non vérifié | non vérifié |
| MQTT, Mosquitto | documenté : pont persistant | non vérifié (déduit : dernier reçu) | non vérifié | non vérifié | non vérifié |
| MOCHA | documenté (code) : reprise à la rencontre | non vérifié (déduit : sans objet) | documenté (code) | non vérifié : non trouvé | non vérifié : non trouvé |
| Ditto | documenté : CRDT pair à pair | documenté : fusion CRDT | non vérifié | non vérifié | documenté : révocation créée par son serveur ; effet sur les données déjà reçues non trouvé |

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

D'autres projets voisins sont recensés dans `docs/LIMITES.md`, « Veille : projets concurrents ».
