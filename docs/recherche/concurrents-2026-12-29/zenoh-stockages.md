# Zenoh à stockages répliqués : ce que disent les sources (lu le 2026-12-29)

Rien n'a été lancé. **doc** : page officielle. **code** : lu dans le code de la version 1.10.2.
**déduit** : notre conclusion. La réplication est documentée dans le fichier de configuration et
les commentaires du code.

## Réponse

Bien réglé, Zenoh annonce déjà l'accord entre copies, le relais par un tiers et la reprise après un
redémarrage. **mx ne peut donc pas revendiquer ces points comme des avantages sans essai.** Nous
n'avons trouvé ni signature par donnée ni retrait des écritures passées d'un participant.

| Question | Réponse | Nature | Source |
|---|---|---|---|
| Actif par défaut ? | Non : bloc `replication` identique sur toutes les copies, et données horodatées. | doc | 1 |
| Deux côtés écrivent la même clé ? | La plus récente gagne selon l'horodatage de Zenoh ; l'autre disparaît, sans fusion ni avertissement. Une alerte doit avoir sa propre clé. | doc, code | 2, 3, 4 |
| En combien de temps ? | Un résumé est publié toutes les 10 s par défaut, réglable. | doc | 1, 5 |
| La source disparaît ? | Toute copie qui a reçu la donnée peut la donner aux autres. | code, déduit | 6 |
| Après un redémarrage ? | Stockage `memory` : perdu puis redemandé à une copie joignable. RocksDB ou fichiers : relu puis aligné. Coupure de courant non vérifiée. | code | 7, 8, 9 |
| Qui peut écrire ? | Par défaut tout participant relié. Le contrôle d'accès filtre par certificat, utilisateur ou interface, et par clé ; il s'applique au voisin, pas à l'auteur d'une donnée relayée. | doc, déduit | 10 |
| Exclure un participant ? | Changer la règle demande un redémarrage de l'instance. Ce qu'il a écrit reste (aucun mécanisme trouvé). | doc, déduit | 10 |
| Horloge en avance ? | Une écriture à plus de 500 ms dans le futur est ré-horodatée. Un ticket du 2026-12-22 signale qu'une suppression dans ce cas peut bloquer une clé longtemps (signalé sur 1.10.1, sans réponse à la lecture). | code, ticket | 4, 11 |

## Reste à essayer

- Aucun de ces points n'a été vérifié en marche.
- Un nœud ROS 2 relit-il seul un stockage au retour ? Non vérifié.
- Suppressions après un redémarrage avec RocksDB : les entrées sont rechargées comme des
  écritures ; effet non vérifié.

## MOCHA (branche `ros2`, dernier commit du 2026-04-03)

Code lu, rien lancé. Chaque robot garde les messages reçus, rangés par robot d'origine, et les
échange avec le robot rencontré : un tiers peut relayer. Les messages prioritaires passent d'abord.
La base est en mémoire, perdue au redémarrage (déduit). Deux robots n'écrivent jamais la même
case : l'accord sur une information partagée reste à l'application (déduit). Signature,
chiffrement, retrait : non trouvés dans les fichiers lus.
[Code](https://github.com/KumarRobotics/MOCHA/tree/ros2/mocha_core),
[article](https://arxiv.org/abs/2309.15975).

## Sources

1. https://github.com/eclipse-zenoh/zenoh/blob/1.10.2/DEFAULT_CONFIG.json5 (`storage_manager`)
2. https://zenoh.io/docs/manual/abstractions/
3. https://github.com/eclipse-zenoh/zenoh/blob/1.10.2/plugins/zenoh-plugin-storage-manager/src/storages_mgt/service.rs
4. https://github.com/eclipse-zenoh/zenoh/blob/1.10.2/zenoh/src/net/routing/dispatcher/pubsub.rs et https://github.com/atolab/uhlc-rs
5. https://github.com/eclipse-zenoh/zenoh/blob/1.10.2/plugins/zenoh-backend-traits/src/config.rs
6. https://github.com/eclipse-zenoh/zenoh/tree/1.10.2/plugins/zenoh-plugin-storage-manager/src/replication
7. https://github.com/eclipse-zenoh/zenoh/blob/1.10.2/plugins/zenoh-plugin-storage-manager/src/memory_backend/mod.rs
8. https://github.com/eclipse-zenoh/zenoh-backend-rocksdb/tree/1.10.2
9. https://github.com/eclipse-zenoh/zenoh-backend-filesystem/tree/1.10.2
10. https://zenoh.io/docs/manual/access-control/
11. https://github.com/eclipse-zenoh/zenoh/issues/3001
