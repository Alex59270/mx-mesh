# Étude : pont ROS 2 et liaison C++ (lecture seule, 2026-12-29)

Étude de conception sur `main` à `b13bcfe` : rien compilé ni exécuté. Elle ne décide rien ; la
décision est D-258. **lu** : source ou dépôt ; **déduit** ; **supposé**.

## Réponse

Un pont est faisable, sous la forme d'un programme à part qui est lui-même un nœud mx (`matrix` et
un adaptateur ROS 2), en Rust avec `r2r`, hors du workspace du cœur. Il n'aurait d'intérêt que pour
de longues coupures, des données signées ou un état fusionné. Pour seulement voir un robot à
distance sur un réseau correct, `zenoh-bridge-ros2dds` ou `rmw_zenoh` suffisent.

`mx-transport-zenoh` n'est pas un pont ROS 2 : il porte des trames mx sous une clé exacte, sans
routeur ni découverte, et ne parle pas ROS (lu).

## Ce que le pont relierait (supposé)

| Sujet, dans l'ordre | Type standard | mx | Priorité |
|---|---|---|---|
| position | `sensor_msgs/NavSatFix` | `obs` | `Routine` |
| batterie | `sensor_msgs/BatteryState` | `obs` | `Routine` |
| santé, sur changement | `diagnostic_msgs/DiagnosticStatus` | `state` registre | `Immediate` |
| alertes actives | idem, niveau `ERROR` | `state` ensemble ou table | `Flash` |

- Exclus au début : poses locales, odométrie, TF, images, services, actions, toute commande.
- **Taille** (déduit) : à 200 o de trame il reste environ 50 o utiles en `obs` ; un `NavSatFix` brut
  dépasse 100 o. Encodage compact obligatoire.
- **Cadence** : chaque écriture est signée, enregistrée, émise ; limiter à 1 Hz (supposé). `state`
  n'est pas purgé (L-35).
- **Pertes** : de ROS vers mx, valeurs intermédiaires et champs non encodés ; de mx vers ROS,
  auteur, priorité, historique, et aucun équivalent standard du retrait après révocation.
- **Écho** : `publish` est aussi appelé pour les écritures locales (lu). Sorties sous un préfixe
  jamais relu, un pont par domaine.
- **Horloge** : l'heure ROS peut être simulée, figée ou reculer. L'heure du moteur vient de l'hôte,
  jamais de ROS.
- **Sécurité** : par défaut, un participant ROS joignable publie une fausse position que le pont
  signerait. SROS2 en `Enforce`, découverte limitée à la machine, liste de sujets.

## Où le mettre, et avec quoi

| Choix | Pour | Contre |
|---|---|---|
| Dans `matrix` | un processus | ROS entre dans la compilation et la CI de tous |
| Nœud ROS parlant au nœud existant | isolation, langage libre | interface locale à créer et protéger |
| Programme à part, nœud mx à lui seul | rien de neuf côté cœur | une clé de plus ; TAK et ROS ensemble demandent un adaptateur composé |

Conseil : le troisième, en deux morceaux : un crate de correspondance sans dépendance ROS et un
programme mince.

| Bibliothèque | Version lue | ROS pour compiler |
|---|---|---|
| `rclrs` | 0.8.0 | oui |
| `r2r` | 0.9.7 | oui, `cargo build` suffit |
| `ros2-client` (Rust pur) | 0.12.1 | non (déduit) |
| `rclcpp` | 33.3.0 | oui, C++ |
| `rclpy` | 11.1.1 | à l'exécution, Python |

Conseil : `r2r` (déduit), avec un travail de CI séparé en conteneur ROS. Viser Jazzy et Lyrical.

## Ce que d'autres font déjà

`rmw_zenoh`, `zenoh-plugin-ros2dds`, `domain_bridge` et SROS2 couvrent la visualisation, la
téléopération, la séparation de domaines et l'authentification du lien. Apport propre d'un pont mx
(déduit) : longues coupures, relais par un tiers, auteur vérifiable, fusion, petites trames.

## Tickets envisagés (non ouverts)

Cadrage ; essai `r2r` ; contenu compact ; correspondance (noms, cadence, priorités, QoS) ; écho et
horloge ; santé et alertes ; programme du nœud ; CI sans robot ; sécurité et guide.

## Liaison C de `matrix` (étude, rien compilé)

Plus légère que le pont pour le projet, pas pour l'intégrateur : elle lui donne le moteur, pas la
correspondance ROS.

- Fonctions minimales : créer, détruire, écrire, avancer (`step`), prochaine échéance, lire les
  mises à jour et les avis, arrêter, dernière erreur. Au début `obs` seulement.
- La boucle reste à l'hôte : `Node::step` ne bloque pas et ne crée aucun fil.
- Poignée opaque, tampons fournis par l'appelant, codes d'erreur ; une panique est rattrapée à la
  frontière.
- **`unsafe`** : `unsafe_code = "forbid"` au workspace et `check-hygiene` l'exige sur chaque membre
  (`docs/agents/rust.md` §4) : une décision est nécessaire, et le plus simple est un crate exclu du
  workspace, avec son travail de CI.
- En-tête produit par `cbindgen`, versionné et comparé en CI ; essai C++ sous ASan.
- Reste à l'intégrateur : le nœud ROS entier, la boucle, la distribution des clés et des droits.

## Non vérifié

Ponts Zenoh après coupure (voir l'[essai](essai-ros2.md), fait depuis, en conteneurs) ;
`ros2-client` sans ROS et sous Windows ; `r2r` sous Windows ; tailles CDR exactes ; maintenance de
ces bibliothèques.

## Sources (lues le 2026-12-29)

- https://github.com/ros2/common_interfaces
- https://github.com/eclipse-zenoh/zenoh-plugin-ros2dds
- https://github.com/ros2/rmw_zenoh
- https://github.com/ros2/domain_bridge
- https://design.ros2.org/articles/clock_and_time.html
- https://crates.io/crates/rclrs, https://crates.io/crates/r2r, https://crates.io/crates/ros2-client
- https://github.com/ros2/rclcpp, https://github.com/ros2/rclpy
- https://github.com/ros2/ros2_documentation (QoS, sécurité, distributions)
