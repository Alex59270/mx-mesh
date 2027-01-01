# Choisir mx, ou autre chose

Une page et demie pour décider vite. mx est un **prototype de recherche** sous licence Apache 2.0 :
pas de version 1.0, pas d'offre de support, aucun déploiement de terrain publié. État au
2027-01-01 ; les sources sont en fin de page.

## Ce que mx fait, et pour qui

mx synchronise des données entre des machines reliées par un réseau maillé mauvais : lent, souvent
coupé, sans serveur central, où un appareil peut être perdu ou pris. Chaque écriture est signée,
les écritures concurrentes sont fusionnées de la même façon partout, l'urgent part en premier et
les écarts sont rattrapés après une coupure.

Il vise des usages civils : secours hors couverture, robotique d'inspection, maritime, capteurs
isolés, pour un intégrateur qui écrit du Rust ou relie deux nœuds à un serveur TAK.

## Ce qu'il ne fait pas

- Il ne commande aucun équipement.
- Le programme prêt à lancer (`mx-node`) relie **deux à cinq nœuds en chaîne**. Avec un serveur
  TAK, il ne transmet que des positions : ni alerte, ni dessin, ni itinéraire ; son mode texte porte
  de courtes écritures d'un programme. **Ne pas compter dessus pour l'urgence.**
- Pas de paquet ROS 2, pas de liaison C++ ou Python, pas de pilote radio LoRa.
- Ni vidéo ni gros fichiers. LoRaWAN lent est hors périmètre.
- Pas de purge du journal, pas de chiffrement au repos.
- Le transport Zenoh peut rester muet dans un sens, sans erreur, si un datagramme se perd : ne pas
  l'employer sur un lien à pertes.

## Quand prendre autre chose

| Votre besoin | Prenez plutôt | Ce que nous en savons |
|---|---|---|
| Seulement revoir votre drone après une coupure | ROS 2 bien réglé (QoS) | essayé en conteneurs, sans mx : dernière position et alertes rendues, tant que rien ne redémarre |
| Enregistrer, puis renvoyer au retour | une file MQTT, NATS, ou `rosbag` | non essayé par nous |
| LoRaWAN | une pile LoRaWAN | mx ne tient pas dans ses trames les plus courtes |
| Vidéo | un outil vidéo | mx n'en fait pas |
| Un produit avec support | un produit commercial | mx n'en propose pas |

mx se place au-dessus d'un transport (D-144). Il ne remplace pas Zenoh : un transport, à brancher
par l'hôte, passe par lui (hors liens à pertes). Il ne remplace pas non plus ROS 2, et n'a pas de
paquet pour lui. Les stockages répliqués de Zenoh, eux, recouvrent une partie de ce que fait mx.

## Ce qui marche, ce qui est simulé, ce qui n'est pas essayé

- **Marche (code et tests sur PC)** : signature et vérification, fusion, journal sur disque relu au
  démarrage, lien UDP chiffré à clé partagée, client d'un serveur TAK. Au redémarrage, les valeurs
  du journal sont republiées à l'application hôte, sauf celles écartées par une révocation, un
  retrait de droit ou un enrôlement expiré, et sauf contenu illisible.
- **Simulé** : coupures, pertes, débits lents, révocation, profils radio Meshtastic.
- **Pas essayé** : carte réelle (microcontrôleur, Raspberry Pi), vraie radio, consommation
  d'énergie, essai de terrain.

## Cinq chiffres

| Chiffre | Nature | Source dans les résultats |
|---|---|---|
| Une position de 64 o, signée et compressée, fait 161 o | mesuré sur PC | « Tranche 2 : surcoût après les leviers » |
| Moteur pour petit microcontrôleur : environ 434 Ko de Flash | mesuré sur le binaire, **émulateur, pas de carte** | « Classe 0 : état actuel » |
| Message urgent sur un lien saturé à 9,6 kbit/s : 650 ms au p99 (deux nœuds, sans perte) | simulé | « Pré-T6b : sortie moteur » |
| Rattraper 2 000 écritures à 9,6 kbit/s avec pertes en rafales : environ 2 heures | simulé | « Réconciliation bornée par unité de temps » |
| Révocation pendant qu'un nœud est coupé, scénario S3 : 30 essais sur 30 finissent d'accord ; d'autres cas restent (L-32) | simulé | « Redonner une écriture retirée : séries et mesures » |

## Ce qui distingue mx, d'après notre lecture

- **Le retrait du droit d'écrire d'un participant, et de ses écritures** à partir d'une date
  choisie, y compris celles déjà reçues. La formule exacte est « révocation garantie hors partition
  simultanée » : si un nœud était coupé pendant la révocation, il peut ne pas recevoir une écriture
  honnête posée sur une écriture retirée, et garder une ancienne valeur. En mode feuille, des
  écritures faites après la révocation peuvent aussi lui manquer (L-44).
- **La date de retrait ne protège pas contre l'antidatage** : qui détient la clé volée peut dater
  une écriture avant cette date, et elle reste valide. Choisissez une date prudente, par exemple
  antérieure au départ de la mission ou du vol.
- **Ce retrait ne l'empêche pas de lire** : il porte sur ce qu'il écrit. Tant que son lien reste
  ouvert, le participant retiré continue de recevoir les données, et il garde celles qu'il a déjà.
- Autres limites de ce retrait : le lien chiffré du participant retiré n'est pas fermé, en mode à
  clé partagée il garde la clé du lien, et une clé révoquée peut être acceptée de nouveau dans des
  cas précis (retrait d'une clé d'administration, remise à zéro d'un journal abîmé).
- **La base technique : un auteur signé sur chaque donnée.** D'autres outils signent aussi les
  écritures. Le nœud vérifie l'auteur et le droit d'écrire, même d'une donnée relayée ; c'est
  une limite de l'API que l'application n'en reçoive pas le nom.

Nous n'avons comparé ces points qu'en lisant des documentations : mx n'a été essayé face à aucun
autre outil. Voir le [tableau des outils](recherche/concurrents-2026-12-29/README.md).

## Pour vérifier

- [Questions fréquentes](QUESTIONS.md)
- [Résultats des mesures](RESULTATS.md)
- [Limites connues](LIMITES.md), dont L-32 (révocation et coupure), L-33 (clé acceptée de nouveau),
  L-25 (rattrapage lent) et L-34 (lien Zenoh muet, `#550`)
- [Menaces](SECURITE.md), [guide d'intégration](INTEGRATION.md),
  [programme `mx-node`](../crates/mx-node/README.md)
- [Essai ROS 2](recherche/concurrents-2026-12-29/essai-ros2.md)
