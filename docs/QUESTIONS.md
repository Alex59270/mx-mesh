# Questions qu'un utilisateur peut poser

Réponses courtes, état au 2026-12-29. Pour décider vite : [CHOISIR-MX.md](CHOISIR-MX.md). Le détail
est dans [LIMITES.md](LIMITES.md), [SECURITE.md](SECURITE.md), [RESULTATS.md](RESULTATS.md) et
[INTEGRATION.md](INTEGRATION.md).

## Intégration

**1. Y a-t-il un paquet ROS 2, un pont DDS ou une liaison C++ ou Python ?**
Non. La seule intégration est un `Adapter` écrit en Rust ; pont et liaison C++ ne seront cadrés
qu'après le MVP, sur besoin constaté (D-258).

**2. Cela tourne-t-il sur un calculateur ARM (Raspberry Pi, Jetson) ?**
Pas encore essayé. Les mesures viennent d'un PC x86, d'un émulateur de microcontrôleur et de
simulations.

**3. Combien de nœuds dans la maille ?**
Le programme livré relie deux nœuds, un seul voisin chacun. La bibliothèque en accepte davantage,
mais aucune taille maximale n'est établie.

**4. Puis-je utiliser Zenoh ?**
Un transport Zenoh existe, à brancher par l'hôte. Ne l'employez pas sur un lien qui perd des
datagrammes : un sens peut rester muet toute la session, sans erreur (L-34).

**5. Y a-t-il un pilote LoRa (Meshtastic, par exemple) ?**
Non. La radio est à fournir par l'hôte ; les profils Meshtastic ne sont que simulés.

**6. Et LoRaWAN ?**
Non : les charges de 51 à 115 o sont hors périmètre (L-22). mx demande des trames d'au moins 200 o.

**7. L'API est-elle stable, et la version 1.0, c'est quand ?**
Le format v1 de l'opération et de l'enveloppe est gelé (tag `format-v1`), les trames ne le sont
pas (D-275). Le tag `format-v1.0` n'est pas posé et l'API peut changer. Aucune date n'est annoncée.

## Performance et matériel

**8. Quel délai pour un message urgent ?**
En simulation à 9,6 kbit/s, deux nœuds, sans perte, 650 ms au p99 sous saturation. Aucun chiffre
sur une vraie radio, et le relais des messages `Flash` entre voisins se règle lien par lien.

**9. Après une coupure, combien de temps pour se remettre à jour ?**
En simulation, de 10 à 36 s sur IP à 10 Mbit/s, mais environ 2 heures pour 2 000 opérations à
9,6 kbit/s avec pertes en rafales. C'est le point faible connu (L-25).

**10. Puis-je envoyer des images ou de gros fichiers ?**
Non : mx n'est pas fait pour transférer des objets volumineux. Une opération courante doit tenir
dans une trame.

**11. Cela tient-il sur un microcontrôleur ?**
Le moteur occupe environ 428 Ko de Flash, plus une pile d'environ 22 Ko et un allocateur, mesurés
sur émulateur nRF52840. Une puce à 256 Ko de Flash est trop petite.

**12. L'avez-vous essayé sur une vraie carte et mesuré l'autonomie ?**
Non, ni l'un ni l'autre. Seuls des compteurs d'octets, de trames et de signatures existent.

**13. La mémoire se remplit-elle au bout de six mois ?**
Oui, c'est possible : le journal n'est pas purgé (L-35). Un voisin fautif peut aussi remplir la
mémoire d'une petite cible en quelques minutes, en simulation (L-27).

**14. Que se passe-t-il après un redémarrage ?**
Le journal sur disque est relu et les révocations qu'il contient sont reprises. Les valeurs du
journal sont republiées à l'application au premier événement traité avec succès, sauf celles
écartées par une révocation, un retrait de droit ou un enrôlement expiré, et sauf contenu
illisible.

## Sécurité

**15. Les liens sont-ils chiffrés par défaut ?**
Non pour la bibliothèque : un hôte qui n'enveloppe pas son transport émet en clair, sans
avertissement. `mx-node` impose de choisir : clé partagée ou protection déclarée assurée ailleurs.

**16. Les clés de lien tournent-elles ?**
Dans la bibliothèque, la clé partagée se change sans rouvrir le lien, à la demande de l'hôte
(D-227), et le mode `noise` est livré, sans essai sur radio ni sur petite carte. `mx-node` ne
propose ni l'un ni l'autre ; la façade `matrix` emploie `noise` par `session_transport`, sans
qu'une révocation ferme le lien (`#473`). En
mode à clé partagée, une ancienne trame peut être acceptée une seconde fois après un redémarrage du
récepteur.

**17. Un appareil capturé et révoqué est-il vraiment dehors ?**
Pas pour la lecture : la révocation porte seulement sur ce qu'il écrit. Son lien reste ouvert, il
continue de recevoir les données et, en mode à clé partagée, détient encore la clé : changez-la sur
les autres appareils. Ce qu'il a déjà reçu reste chez lui.

Ses écritures datées après la date choisie sont rejetées, avec une « révocation garantie hors
partition simultanée » (L-32, L-33) ; il peut en antidater qui restent valides, choisissez donc une
date prudente, avant la mission.

**18. Les données sont-elles chiffrées sur le disque ?**
Non : le journal est en clair, le chiffrement du support revient à l'hôte (L-17). Une ancienne
copie remise en place n'est pas détectée (L-36).

**19. Qui détient la clé d'administration, et si on la vole ?**
C'est à vous de la garder hors ligne ; qui la détient peut tout ouvrir quand il n'y en a qu'une ou
deux. À partir de trois clés, les actions les plus lourdes demandent deux signatures.

**20. Y a-t-il eu un audit externe, et où signaler une faille ?**
Pas encore d'audit externe. Signalez une faille en privé comme le dit [SECURITY.md](../SECURITY.md) ;
aucun délai de correction n'est promis.

**21. FIPS, CRA, SBOM, post-quantique ?**
Aucune certification ni SBOM. Pas de cryptographie post-quantique : le risque est accepté et décrit
(M-12).

## Comparaison et projet

**22. Pourquoi pas Zenoh, Ditto ou NATS ?**
Ils couvrent une partie du besoin et sont peut-être le bon choix ; mx mise sur le retrait des
écritures d'un participant révoqué, la signature seule existant ailleurs. Aucun essai face à face
avec mx, voir le
[tableau des outils](recherche/concurrents-2026-12-29/README.md).

**23. D'autres projets font-ils la même chose ?**
En partie : p2panda et iroh-docs signent les écritures, et Peat annonçait en avril 2026 signature et
révocation, mais son dépôt était introuvable le 2026-12-29. Voir « Veille » dans
[LIMITES.md](LIMITES.md).

**24. Puis-je le voir marcher vite ?**
Un exemple UDP à deux nœuds et un essai à deux nœuds avec TAK existent. La démonstration Docker à
cinq nœuds n'est pas faite.

**25. Qui maintient mx, et avec quel support ?**
Le code est écrit avec des agents IA et fusionné par le seul responsable du projet. Il n'y a ni
équipe de support ni engagement de service ; la licence est Apache 2.0.
