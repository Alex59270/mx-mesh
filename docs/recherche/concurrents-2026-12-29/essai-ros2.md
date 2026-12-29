# Essai ROS 2 après une coupure de 10 min (2026-12-29)

Question : sans écrire de code produit, que rendent les outils ROS 2 existants après la coupure, et
que manque-t-il que mx apporterait ? Les scripts et journaux ne sont pas publiés dans ce dépôt.

## Réponse

Par défaut, les deux outils essayés perdent presque tout ce qui a été émis pendant la coupure. Avec
un réglage QoS documenté (`reliable` et `transient local` ; profondeur 1 pour la position, 100 pour
les alertes), ils rendent la dernière position et **toutes les alertes**, tant que rien ne
redémarre. Manquent : les alertes d'avant un redémarrage à bord, l'accord entre les deux côtés
après des écritures concurrentes, et le refus de ce qu'écrit un participant autorisé puis compromis.

## Montage

Une machine, conteneurs Docker : A (drone) et B (poste) sur deux réseaux séparés, reliés par un
routeur qui jette les paquets sans prévenir (`iptables FORWARD DROP`).
Messages `std_msgs/String` numérotés et datés : position à 10 Hz, alerte toutes les 30 s ; 60 s
avant, 600 s de coupure, 300 s après.

- ROS 2 Jazzy (image `ros:jazzy-ros-base`).
- **O1** : `eclipse/zenoh-bridge-ros2dds` 1.10.2 avec `rmw_cyclonedds_cpp` 2.2.4.
- **O2** : `rmw_zenoh_cpp` 0.2.13, un `rmw_zenohd` par côté.

Réglages :

- **défaut** : `reliable`, `volatile`, `keep last 10` ;
- **sobre** : `reliable` et `transient local`, `keep last` 1 (position, information partagée) et
  100 (alertes) ;
- **complet** : de même avec `keep last 10000` ; en O1 s'ajoute `queries_timeout: 30 s`.

Documentation : [QoS de ROS 2](https://docs.ros.org/en/jazzy/Concepts/Intermediate/About-Quality-of-Service-Settings.html),
[QoS de rmw_zenoh](https://github.com/ros2/rmw_zenoh/blob/jazzy/docs/design.md#quality-of-service),
[configuration du pont](https://github.com/eclipse-zenoh/zenoh-plugin-ros2dds/blob/main/DEFAULT_CONFIG.json5).

## Résultats

**Témoin sans coupure** (90 s), réglages défaut et complet : tout arrive après la découverte. Le
réglage sobre n'a pas eu son témoin.

### Coupure de 10 min

| Outil, réglage | Alertes de la coupure | Positions de la coupure | 1re position neuve | Octets du retour à +300 s | Passages |
|---|---|---|---|---|---|
| O1 sobre | 20 / 20 | la dernière | 5,3 s | 0,72 Mo | 1 |
| O2 sobre | 20 / 20 | la dernière | 1,3 s | 0,98 Mo | 1 |
| O1 complet | 20/20 à chaque passage | 6016/6016, 6018/6018, 6023/6023 | 14,6 à 23,1 s | 1,7 Mo | 3 |
| O2 complet | 20/20, 20/20 | 6023/6023, 6019/6019 | 30,3 et 31,6 s | 3,1 Mo | 2 |
| O1 défaut | 0/20, 0/20 | 5/6023, 5/6014 | 4,7 et 5,0 s | 0,72 Mo | 2 |
| O2 défaut | 0 / 20 | 4 / 6017 | 27,3 s (alerte : 56 s) | 0,74 Mo | 1 |

En « complet », l'arriéré passe avant la position courante et tout le cache est renvoyé. L'effet
sur un lien étroit n'est pas mesuré.

### Redémarrage pendant la coupure (à +5 min)

| Outil, réglage | Drone redémarré : émis avant / après | Poste redémarré : émis pendant la coupure |
|---|---|---|
| O1 complet | 5/3009 positions, 0/10 alertes / 2961/2962, 9/9 | tout (6064/6064, 20/20) |
| O2 complet | 4/3012 positions, 0/10 alertes / 2923/2923, 9/9 | tout (6015/6015, 20/20) |
| O1 et O2 défaut | rien / rien | rien |

Le cache est en mémoire : ce que le drone a émis avant de redémarrer est perdu. Réglage sobre non
essayé.

### Deux écritures sur la même information (A à +2 min, B à +4 min)

| Outil, réglage | Au retour, A garde / B garde | D'accord ? | Vu |
|---|---|---|---|
| O1 et O2 défaut | A / B | non | O1 2 fois, O2 1 fois |
| O1 complet ou sobre | A / B | non | 4 fois sur 4 |
| O2 complet ou sobre | B / A (échangées) | non | 4 fois sur 4 |

Aucun des deux n'arbitre : l'application garde la dernière valeur reçue. **Précision sur les
coupures courtes** : après 30 s, les côtés finissent parfois d'accord sur la valeur de A (2 fois sur
4 pour les réglages défaut et complet, dont O2 défaut). Le désaccord est constant après 10 min sans
redémarrage (10 passages sur 10), pas après 30 s.

**Anomalie observée avec O1** : après une coupure, sur ce sujet publié et lu des deux côtés, une
écriture de A faite après le retour n'atteint plus B, alors que les positions passent : 8 essais
sur 8 sans redémarrage du drone ; 2 sur 2 passent quand le drone a redémarré ; O2 passe. Cause non
établie, rien signalé au projet amont.

### 10 % de pertes dans les deux sens, 5 min (`tc netem`)

O1 défaut 3012/3012, O1 complet 3016/3016, O2 complet 3014/3014, O2 défaut 3005/3012 ; alertes
10/10 partout. Délai des positions : médiane 0 à 1 ms, p99 342 à 557 ms. Un passage, lien en TCP.

### Fausse position envoyée par un intrus (150 envois chacun)

| Intrus | O1 défaut | O1 TLS mutuel | O2 défaut | O2 SROS2 et `zenoh_security_tools` |
|---|---|---|---|---|
| Sur le lien, sans certificat | affichée | rejetée | affichée | rejetée |
| Certificats d'une autre autorité | | rejetée | | rejetée |
| Autorisé à s'abonner seulement | | non essayé | | rejetée |
| Drone autorisé puis compromis | | affichée | | affichée |
| Réseau local du poste, en DDS | affichée | affichée | non essayé | non essayé |

Le TLS du pont ne protège pas le DDS local : son
[README](https://github.com/eclipse-zenoh/zenoh-plugin-ros2dds#usage) conseille de limiter la
découverte à la machine (non essayé). Le retrait d'une clé compromise n'a pas été essayé.
Voir [TLS de Zenoh](https://zenoh.io/docs/manual/tls/) et
[`zenoh_security_tools`](https://github.com/ros2/rmw_zenoh/tree/jazzy/zenoh_security_tools).

## Face à mx

**mx n'a pas été lancé dans cet essai.** Il ne garde qu'une position par objet : lui non plus ne
rend pas les 6 000 positions. `mx-node` écrit les objets reçus en `Routine` et ne transmet aucune
alerte.

| Ce qui compte | Existant essayé | mx | Écart |
|---|---|---|---|
| Dernière position au retour | oui | convergence après 10 min de coupure à 1 kbit/s, 12/12 graines, simulé | aucun |
| Alertes de la coupure | oui, réglé | `mx-node` : aucune ; délai `Flash` seulement simulé, sans coupure | l'existant devant aujourd'hui |
| Historique des positions | oui, si demandé | non : dernière `obs` seule | l'existant devant |
| Après un redémarrage à bord | perdu | journal sur disque relu, non mesuré ici ; à la date de l'essai, avant #669, l'état n'était pas réaffiché d'emblée à l'hôte | mx |
| Accord des deux côtés | non | même valeur partout, pas forcément la plus récente, simulé | mx |
| Auteur vérifiable | certificat du lien | opération signée, auteur non transmis à l'hôte | mx, à moitié |
| Participant compromis | accepté ; retrait non essayé | écritures acceptées jusqu'à la révocation (L-3, L-32, L-33), non mesuré ; la révocation ne coupe pas sa lecture | mx |
| 10 % de pertes | tout ou presque | S2, 30 % en rafales, 12/12, simulé ; lenteur possible (L-25) | aucun montré |

Une solution simple, non essayée : enregistrer à bord avec `rosbag2` et rejouer au retour. Elle
survit à un redémarrage, mais sans accord ni signature.

## Non prouvé

- Vraie radio, vrai drone, vidéo sur le même lien, débit limité, horloges différentes, UDP ou QUIC.
- Types réels (`NavSatFix`), nœuds C++, ROS 2 Lyrical, plusieurs drones, coupures répétées.
- Redémarrage d'un conteneur, pas d'une machine.
- Réglage sobre et O2 défaut : un seul passage. Trop peu de passages pour une médiane ou un p99.
