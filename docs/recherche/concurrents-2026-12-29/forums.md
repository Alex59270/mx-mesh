# Ce que disent les forums : partager un état entre machines différentes (2026-12-29)

Lecture de forums et de tickets publics, liens relus le 2026-12-29. Rien n'a été essayé. Presque
tout vient de personnes qui ont un problème : c'est le biais normal d'un forum. Un « fil » est une
discussion distincte, pas une mesure de marché. **[E]** : page non lue en entier par la recherche
de départ (extrait ou titre). **[D]** : déduit par nous.

## En bref

- La douleur la plus fréquente dans les fils trouvés est le lien radio lui-même (réglage, débit,
  stabilité), pas la synchronisation. Une bibliothèque ne la guérit pas [D].
- Viennent ensuite ROS 2 en Wi-Fi, l'installation, TAK sur Meshtastic, puis l'identité et le
  retrait d'un appareil.
- L'idée d'un lien commun entre toutes les machines est plausible mais non prouvée : on trouve des
  ponts deux à deux, et aucun fil lu ne demande un lien unique entre MAVLink, TAK, LoRa et
  automates.
- Aucun fil lu ne demande « des données signées qui convergent ». On y demande de retirer un
  téléphone perdu, de savoir si une position est fraîche, de reprendre après une coupure.
- ArduPilot a une proposition ouverte depuis juillet 2026 : une table d'état entre drones, sans
  station au sol. Pour une flotte entièrement ArduPilot, elle couvre une partie de ce que mx vise.

## Les douleurs, classées par nombre de fils

L'ordre des lignes 2 à 7 est approximatif : plusieurs ont des nombres voisins.

| # | Douleur | Qui | Fils | Sources | Ce qui sert aujourd'hui |
|---|---|---|---|---|---|
| 1 | Radio maillée difficile à régler, instable ou trop lente | pilotes ArduPilot et PX4 | 8 | [radios, 2025](https://discuss.ardupilot.org/t/132402) : « Meshtastic is too slow to be useful for Mavlink » ; [essaim, 04-2026](https://discuss.ardupilot.org/t/143501) : la télémétrie est « the most difficult part » ; [AP_SwarmMesh, 2026](https://discuss.ardupilot.org/t/144105) ; [ESP32, 2024](https://discuss.ardupilot.org/t/119632) ; [433 MHz et Wi-Fi, 07-2026](https://discuss.ardupilot.org/t/144580) ; PX4 [2018](https://discuss.px4.io/t/7411), [2019](https://discuss.px4.io/t/14399), [2025](https://discuss.px4.io/t/43506) | DroneBridge, radios RFD900x, radios IP (jugées très chères dans le premier fil), 4G avec VPN |
| 2 | ROS 2 (DDS) fragile en Wi-Fi, pannes sans message | équipes ROS, dont des professionnels | 5 | [2025](https://discourse.openrobotics.org/t/49145) ; [2024](https://discourse.openrobotics.org/t/36769) : « completely unusable for our projects » ; [drones, 2022](https://discourse.openrobotics.org/t/28516) ; [Hacker News, 2024](https://news.ycombinator.com/item?id=39339972) ; [un fournisseur, 2026](https://discourse.openrobotics.org/t/55581), qui dit avoir recensé 349 plaintes (non vérifié) | Zenoh, Discovery Server, meilleur routeur |
| 3 | Installer, configurer, comprendre | débutants et experts | 5, dont 4 déjà comptés | [2024](https://discourse.openrobotics.org/t/36769) : plus de 3 h, puis abandon faute de documentation (« insufficient documentation ») ; [2022](https://discourse.openrobotics.org/t/28516) : deux semaines sur Zenoh sans succès ; [mavlink-router, 2025](https://discuss.ardupilot.org/t/137529) : « Can you "dumb" it down for me » ; fils [132402](https://discuss.ardupilot.org/t/132402) et [143501](https://discuss.ardupilot.org/t/143501) | aide sur les forums |
| 4 | Position TAK sur Meshtastic : arrêts, intervalles non respectés, repères non transmis | utilisateurs d'ATAK | 4, et 3 [E] | [08-2026](https://github.com/meshtastic/firmware/issues/11607) ; [2025](https://github.com/meshtastic/firmware/issues/7911) ; [repères, 08-2026](https://github.com/meshtastic/Meshtastic-Android/issues/6583) ; [demande à OpenTAKServer, 09-2026](https://github.com/brian7704/OpenTAKServer/issues/401) : sans les repères, la carte « will be out of date almost immediately » ; [E] [forum 13314](https://meshtastic.discourse.group/t/13314) et [forum 12403](https://meshtastic.discourse.group/t/12403) (**non vérifiés**), [ticket 9101](https://github.com/meshtastic/firmware/issues/9101) | tout charger avant de partir, puis les positions seules |
| 5 | Identité : ajouter vite, retirer vraiment | secours, événements, flottes Zenoh | 4 | [OpenTAKServer, 10-2026](https://github.com/brian7704/OpenTAKServer/issues/427) : « A lost or stolen phone can't be cut off » ; [OpenTAKServer, 05-2026](https://github.com/brian7704/OpenTAKServer/issues/313), équipe de secours ; Zenoh [2024](https://github.com/eclipse-zenoh/zenoh/issues/1432) et [07-2026](https://github.com/eclipse-zenoh/zenoh/issues/2659) | certificats de longue durée, listes fixes, redémarrage |
| 6 | Travailler hors ligne, puis se resynchroniser | Open-RMF, TAK, robots en exploitation | 4 | [Open-RMF, 08-2026](https://discourse.openrobotics.org/t/57782), sans réponse au 2026-12-29 ; [OpenTAKServer 401](https://github.com/brian7704/OpenTAKServer/issues/401) ; [maintenance de robots, 03-2026](https://discourse.openrobotics.org/t/52899) : robots « intermittently offline » ; [annonce d'emploi, 12-2026](https://news.ycombinator.com/item?id=50724935) : robots hors ligne « for hours at a time » | code maison |
| 7 | Chaque marque a son interface | intégrateurs | 4 | [VDA5050, 08-2026](https://github.com/VDA5050/VDA5050/issues/647) : pour une flotte mixte, la mise en service est « the most expensive part of integration » ; [Open-RMF, 04-2026](https://discourse.openrobotics.org/t/54057) ; [feuille de route Open-RMF](https://discourse.openrobotics.org/t/53820) ; [Hacker News, 04-2026](https://news.ycombinator.com/item?id=47896975) (auteur d'un produit) | un adaptateur par marque |
| 8 | Après une coupure ou un redémarrage, lien rétabli mais échanges ou état faux | Zenoh, ArduPilot | 3, et 3 [E] | [Zenoh, 09-2026](https://github.com/eclipse-zenoh/zenoh/issues/2806) : panne observée « 7+ days in the field » ; [Zenoh, 07-2026](https://github.com/eclipse-zenoh/zenoh/issues/2675) (fermeture de session bloquée sous pertes) ; [AP_SwarmMesh, 07-2026](https://discuss.ardupilot.org/t/144105) : sous forte charge, un pair reste marqué frais avec une position vieille de dizaines de secondes ; [E] Zenoh [2926](https://github.com/eclipse-zenoh/zenoh/issues/2926), [2874](https://github.com/eclipse-zenoh/zenoh/issues/2874), [2767](https://github.com/eclipse-zenoh/zenoh/issues/2767) | redémarrer |
| 9 | Signature MAVLink gênante | ArduPilot | 2 | [2019](https://github.com/ArduPilot/ardupilot/issues/12077) : « almost unusable » avec la signature ; [2024](https://github.com/ArduPilot/ardupilot/issues/28736) | ne pas l'activer |
| 10 | Qui a vu quoi, et preuve après coup | air et sol, sûreté | 2 | [10-2026](https://discourse.openrobotics.org/t/58681) (un fournisseur) : deux observations contraires, sans que l'une écrase l'autre ; [05-2026](https://discourse.openrobotics.org/t/54841) : journal signé ; un responsable d'Open Robotics répond que journal et tableur ne sont ni bons ni extensibles, mais pas faux (« not wrong ») | rosbag et tableur |
| 11 | Doublons quand il y a deux liens | MAVLink | 2 | [2020](https://github.com/mavlink-router/mavlink-router/issues/240) ; [2024](https://discuss.ardupilot.org/t/119632) | filtre dans le routeur |

**Pourquoi des personnes abandonnent.** Le mieux étayé : configuration, documentation, panne sans
message (lignes 2 et 3). Vu une ou deux fois : débit LoRa, signature qui ralentit, prix des radios
IP, messages de licence d'un produit DDS ([fil](https://discourse.openrobotics.org/t/36769)). Rien
trouvé sur la batterie, ni sur le langage Rust comme cause d'abandon.

## Cinq solutions voisines

1. **AP_SwarmMesh** ([fil](https://discuss.ardupilot.org/t/144105),
   [PR 33881](https://github.com/ArduPilot/ardupilot/pull/33881), brouillon non fusionné). D'après
   le fil, au 2026-08-24 : fraîcheur réglée par type de message, flux coupés par défaut, un port
   série qui recopie les trames des voisins vers l'ordinateur de bord, essais en simulation jusqu'à
   254 drones et vols sur de petits drones. Son auteur estime qu'à 57 600 bauds le débit manque vers
   dix véhicules à 2 Hz.
2. **DroneBridge ESP32** : une personne le juge « much easier to run » que les radios RFD qu'elle a
   essayées ([fil](https://discuss.ardupilot.org/t/132402), 2025).
3. **OpenTAKServer avec enrôlement par QR** ([ticket 313](https://github.com/brian7704/OpenTAKServer/issues/313), 05-2026) : une
   équipe de secours vise moins d'une minute par personne, sans rien taper. Il s'agit d'un serveur
   central.
4. **Zenoh** : un fil recommande son pont pour ROS 2, « It's awesome »
   ([2024](https://discourse.openrobotics.org/t/36769)). Voir aussi les lignes 5 et 8.
5. **MOCHA** ([dépôt](https://github.com/KumarRobotics/MOCHA)) : échange de données entre robots
   ROS quand ils se rencontrent, l'idée la plus proche de celle de mx parmi ces cinq [D]. Trois
   tickets trouvés (hors PR), dont une demande de démonstration.

VDA5050 et Open-RMF ne sont à lire que pour l'état partagé : leur cœur est fait d'ordres et de
trafic, que mx ne traite pas.

## Ce qui contredit l'idée d'un lien commun

- **Un message simple suffit souvent.** À la question « quelles données partager dans un essaim ? »,
  un développeur d'ArduPilot répond par un seul message, `FOLLOW_TARGET`, avec un script
  ([fil](https://discuss.ardupilot.org/t/143501)).
- **Une flotte d'une seule famille se sert chez elle.** ArduPilot construit sa propre table d'état
  (AP_SwarmMesh, ci-dessus).
- **DDS réglé peut marcher.** Une personne dit l'exploiter sur des radios à 2 400 bit/s, avec des
  greffons de transport adaptés, et juge 2 Mbit/s largement suffisants
  ([fil](https://discourse.openrobotics.org/t/49145) ; d'autres messages du fil sont plus
  réservés).
- **La sécurité n'est pas demandée par tous.** Une personne veut pour ROS un transport simple, qui
  « doesn't need to be highly secure » ([fil](https://discourse.openrobotics.org/t/36769)).
- **En entrepôt, un serveur central est normal** : VDA5050 passe par un courtier MQTT. Le besoin
  sans serveur y est sans doute faible [D].
- **Le manque de standard est contesté** : « there is, it's called ROS » ; le blocage viendrait des
  fabricants qui n'ouvrent pas leurs robots
  ([Hacker News](https://news.ycombinator.com/item?id=47896975)).
- **Des robots différents ont coopéré avec les seuls outils ROS** : domaines séparés, pont, envoi
  sans garantie pour les capteurs, pilotes en ROS 1 et ROS 2
  ([essai de terrain, arXiv, 01-2026](https://arxiv.org/html/2601.23038v1), lu en partie).
- **Silence** : le plus proche d'un lien unique trouvé est une proposition de capteur Modbus
  générique dans [un ticket Meshtastic](https://github.com/meshtastic/firmware/issues/10997)
  (07-2026). Ne rien avoir trouvé ne prouve pas que la demande n'existe pas.

## Ce qui n'a pas pu être lu ou vérifié

- **Reddit** : lecture refusée. r/ROS, r/ATAK, r/meshtastic et r/diydrones ne sont pas couverts ;
  c'est le plus gros trou.
- **Forum Meshtastic** : site injoignable ; les deux liens de la ligne 4 sont non vérifiés.
- **Robotics Stack Exchange** : rien d'utile remonté. **DIY Drones et Lobsters** : non consultés.
- Recherches sans résultat, donc non concluantes : `rmw_zenoh`, `free_fleet` et FreeTAKServer sur
  GitHub.
- Non étudiés : MassRobotics, JAUS, STANAG 4586, SOSA, Foxglove, maritime, automates.
- Les chiffres cités (349 plaintes, 254 drones, 2 400 bit/s) sont ceux de leurs auteurs, dont des
  fournisseurs. Aucun n'a été reproduit.
- Les tickets et les fils n'ont pas tous été relus en entier. Ils disent rarement la taille des
  flottes ou le budget.
