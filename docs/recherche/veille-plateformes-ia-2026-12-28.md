# Veille : plateformes embarquées, radios et IA (2026-12-28)

**Ce document ne décide rien.** C'est une veille au 2026-12-28, faite sur sources publiques. Un
point retenu ne vaut qu'après une décision `D-NNN` dans `docs/DECISIONS.md`.

Lecture des tableaux : « constr. » = dit par le constructeur ; « tiers » = dit ou mesuré par un
autre (presse, article, distributeur). « Disponible » = vendu ou en production selon la source, pas
vérifié par une commande. Rien ici n'a été mesuré sur `mx`.

Rappel `mx` (D-131, D-194, D-205, D-209, #487) : moteur classe 0 de 418 176 o de Flash, 208 444 o
de tas et 21 028 o de pile à 240 opérations (émulateur) ; lien refusé sous 200 o utiles (D-198) ;
Linux d'abord, microcontrôleurs ensuite.

## 1. Modules Linux et SoM

| Produit | Statut | Avantage | Limite | Applicabilité à mx |
|---|---|---|---|---|
| Jetson T4000, 64 Go ([STH][sth]) | disponible | nœud complet avec calcul IA | 1 999 → 2 999 $ par 1 000 unités en juillet 2026 ([CNX][jetson]) | Linux, D-209 |
| Jetson T3000 (32 Go), T2000 (16 Go) ([STH][sth]) | annoncés, T1 2027 (constr.) | gamme plus basse | prix non annoncé | idem |
| Tria, i.MX 95 en OSM et SMARC ([LinuxGizmos][tria]) | annoncés début 2026 ; vente non vérifiée | Cortex-A55 + M33/M7 | maison mère américaine (Avnet) | Linux |
| SECO SOM-SMARC-MX95 ([ECD][seco]) | présenté en 2026 | siège italien | volume non vérifié | Linux |
| Solectrix OSM i.MX 95 ([communiqué][solx]) | présenté en mars 2026 | très petit (30 × 45 mm, constr.) | fait pour un client médical ; vente non établie | Linux |
| Phytec phyCORE-i.MX 95 ([flyer][phy]) | annoncé ; état actuel non vérifié | siège allemand | pas de mesure tierce | Linux |

### Offre européenne : trois choses à ne pas confondre

| Fournisseur | Siège | Conception | Fabrication |
|---|---|---|---|
| Tria | Allemagne (groupe américain) | Europe, Amérique du Nord, Asie (constr.) | Allemagne et Malte, plus sous-traitants ([eeNews][triaceo], date non établie) |
| SECO | Italie | Italie | « tout le cycle en Italie » ([distributeur][secoarrow]) ; pas vérifié par produit |
| Solectrix | Allemagne (Fürth) | Solectrix (constr.) | non établie |
| Phytec | Allemagne | Allemagne (constr.) | « made in Germany » pour la gamme ([brochure][phybro]), pas vérifié pour ce module |

Aucune source trouvée ne certifie un de ces produits comme « souverain ». La puce i.MX 95 vient de
NXP ([page][imx95]) ; son lieu de fabrication n'a pas été cherché.

## 2. Accélérateurs IA embarqués

| Produit | Statut | Avantage | Limite | Applicabilité à mx |
|---|---|---|---|---|
| Hailo-10H sur Raspberry Pi AI HAT+ 2 ([CNX][hat]) | disponible | 40 TOPS, 8 Go ; libère le CPU | un tiers mesure des modèles de langage plus lents que sur le CPU ([essai][hattest]) | aucune directe |
| Axelera Metis M.2 ([distributeurs][metis]) | disponible | société néerlandaise | la version « M.2 Max » a eu des délais ([forum][metisf]) | aucune directe |
| Axelera Europa, carte Edge 232p ([StorageReview][europa]) | livrée dans des serveurs validés | jusqu'à 629 TOPS INT8 (constr., [annonce][europac]) | vise d'abord les serveurs | aucune directe |

Microchip a finalisé le rachat de Hailo (société israélienne) fin septembre 2026
([communiqué][hailo]) et dit vouloir maintenir les produits.

## 3. Microcontrôleurs récents

| Produit | Statut | Avantage | Limite | Applicabilité à mx |
|---|---|---|---|---|
| nRF54LM20B, Cortex-M33, NPU Axon ([Nordic][nrf], [CNX][nrfcnx]) | lancé en mars 2026 ; volume prévu au T2 2026 | 2 Mo de NVM, 512 Ko de RAM, radio 2,4 GHz | démarrage du volume non confirmé | candidat classe 0 |
| STM32N6, Cortex-M55, NPU sur les N6x7 ([DS14791 Rev 12][n6]) | en production (constr.) | 4,2 Mo de SRAM | démarre sur mémoire externe | RAM large ; voir D-194 |
| STM32U3B5/C5, sans NPU ([CNX][u3]) | annoncé en mars 2026 ; date de vente non établie | 2 Mo de Flash, 640 Ko de SRAM | pas de radio citée par la source | candidat classe 0 |

Calculé : 208 444 + 21 028 = 229 472 o, donc le pic mesuré tient dans 512 Ko, avant la pile radio,
l'application et les autres tampons. Les mesures `mx` sont sur Cortex-M4F émulé (nRF52840) : rien
n'est établi sur M33 ou M55.

## 4. Modules radio

| Produit | Statut | Avantage | Limite | Applicabilité à mx |
|---|---|---|---|---|
| Semtech SX1262 ([Semtech][sx1262]) | « Active », en stock ([distributeur][sx1262dk]) | sensibilité jusqu'à −148 dBm (constr.) | LoRa jusqu'à 62,5 kbit/s (constr.) ; charge utile maximale non confirmée | D-205 |
| Semtech LR2021 ([Semtech][lr2021]) | achetable | FLRC jusqu'à 2,6 Mbit/s ; sub-GHz, 2,4 GHz, bande S | LoRa : 125 kbit/s (Semtech), 200 (CNX, [2025][lrcnx]) | plus de débit ; pilote à écrire |
| Semtech LR2022 ([Semtech][lr2022]) | achetable | LoRa 125 kbit/s, BLE | FLRC non cité sur la page | idem, sans FLRC établi |
| HaLow MM8108 ([communiqué][mm8108]) | en production depuis le 23/09/2025 | jusqu'à 43,3 Mbit/s à 8 MHz ([CNX][fgh]) | débit physique, pas mesuré | lien IP |
| Quectel FGH200M, sur MM8108 ([Morse][fghce]) | certifié FCC, IC, CE, RCM | module prêt | portée et débit réels non mesurés | lien IP |
| HaLow MM8102, pour l'Europe ([Morse][mm8102]) | annoncé en mars 2025 | réglé pour les règles EMEA | environ 867 kbit/s moyens à 10 % d'émission (constr.) | lien IP |

## 5. IA embarquée et données à synchroniser

| Produit ou travail | Statut | Avantage | Limite | Applicabilité à mx |
|---|---|---|---|---|
| Étude [arXiv 2603.02271][a1] | prépublication | MolmoAct-7B : la génération d'action prend jusqu'à 75 % du temps (auteurs) | une partie est simulée | matériel du nœud, pas `mx` |
| LiteVLA-Edge, [arXiv 2603.03380][a2] | prototype | 150,5 ms sur Jetson Orin, hors réseau (auteurs) | modèle de 256 M ; le texte dit AGX Orin puis Orin NX | idem |
| Gemini Robotics On-Device 2 ([Google][gem]) | réservé à des testeurs | tourne sur le robot | pas de vente générale | aucune aujourd'hui |

**Déduction (non sourcée)** : si la décision se prend à bord, les images et les poids des modèles
restent hors de `mx`. Seraient à partager des résultats courts : objets vus, positions, état de la
tâche, version du modèle. Leur fréquence pourrait peser plus que leur taille (débit, quota radio,
croissance du journal). Aucune source ne donne ces volumes.

## Ce que cela change pour D-209, T7a, T8, T9a, T10

- **D-209** : faits, les modules Linux existent chez plusieurs fournisseurs, dont européens ; des
  microcontrôleurs offrent 512 Ko de RAM ou plus. Rien trouvé n'oblige à changer l'ordre.
  Question : le prix des Jetson change-t-il le matériel Linux de référence ?
- **T7a** : aucun fait nouveau sur la tenue des mémoires à l'écriture ou aux coupures. Question :
  sur quel support (eMMC, carte SD, NVMe) mesurer les octets écrits ?
- **T8** : fait, HaLow se présente comme un lien IP ; LR2021 non. Déduction : le transport UDP
  devrait servir sur HaLow. Questions : quelle MTU réelle ? quel débit déclarer à `LinkReady` sous
  10 % d'émission ?
- **D-194 (classe 0)** : fait, le STM32N6 démarre sur mémoire externe. Question : la règle « une
  copie en Flash interne » doit-elle couvrir ce cas, ou ces puces restent-elles hors cible ?
- **T9a** : rien trouvé qui touche le format. Question : les résultats d'un modèle embarqué
  (déduction ci-dessus) entrent-ils dans les classes actuelles, sans champ nouveau ?
- **T10** : aucune de ces sources ne donne de taux de perte mesuré pour LR2021 ou HaLow. La FEC
  reste conditionnelle (D-067) et se juge sur nos mesures.

## Non établi

- Prix et stock actuels de la plupart des produits ; aucune commande ni carte essayée.
- Fabrication européenne produit par produit, et origine des composants.
- Débit LoRa maximal du LR2021 (125 ou 200 kbit/s) ; charge utile maximale par paquet des LR202x ;
  FLRC sur LR2022.
- Portée, pertes et débit réels de HaLow ; état de production du MM8102.
- Démarrage effectif du volume du nRF54LM20B.
- SX1262 : charge utile maximale par paquet (255 o suggérés par le titre d'une note d'application,
  fiche technique non lue).
- Matériel exact de la mesure à 150,5 ms.

## Sources

Consultées le 2026-12-28, en partie par les seuls extraits du moteur de recherche.

- Modules : [sth], [jetson], [tria], [triaceo], [seco], [secoarrow], [solx], [phy], [phybro],
  [imx95].
- Accélérateurs : [hat], [hattest], [metis], [metisf], [europa], [europac], [hailo].
- Microcontrôleurs : [nrf], [nrfcnx], [n6], [u3].
- Radios : [sx1262], [sx1262dk], [lr2021], [lrcnx], [lr2022], [mm8108], [fgh], [fghce], [mm8102].
- IA embarquée : [a1], [a2], [gem].

[sth]: https://www.servethehome.com/nvidia-announces-expanded-jetson-thor-lineup-with-mid-range-t3000-and-t2000-modules/
[jetson]: https://www.cnx-software.com/2026/07/22/nvidia-increases-the-price-of-jetson-modules-and-devkits-by-up-to-101/
[tria]: https://linuxgizmos.com/tria-launches-linux-ready-osm-lf-imx95-45-x-45-mm-module/
[triaceo]: https://www.eenewseurope.com/en/ceo-interview-thomas-staudinger-of-tria-technologies
[seco]: https://embeddedcomputing.com/application/industrial/industrial-computing/seco-features-nxp-imx-95-based-edge-ai-solutions-at-embedded-world-germany-2026
[secoarrow]: https://www.arrow.com/de/manufacturers/s/seco-srl.html
[solx]: https://www.pressebox.com/pressrelease/solectrix-gmbh/solectrix-presents-the-worlds-smallest-ready-to-use-osm-module-with-nxp-i-mx-95-applications-processor/boxid/1288943
[phy]: https://www.phytec.de/fileadmin/phytec_base/pdfs/flyer/Flyer_phyCORE-i.MX-95_FPSC_de_v2.0_2024-10_web.pdf
[phybro]: https://www.phytec.de/pl/fileadmin/phytec_base/pdfs/PHYTEC-System-on-Modules.pdf
[imx95]: https://nxp.com/iMX95
[hat]: https://www.cnx-software.com/2026/01/15/raspberry-pi-ai-hat-2-targets-generative-ai-llm-vlm-with-hailo-10h-accelerator/
[hattest]: https://www.cnx-software.com/2026/01/20/raspberry-pi-ai-hat-2-review-a-40-tops-ai-accelerator-tested-with-computer-vision-llm-and-vlm-workloads/
[metis]: https://www.mouser.com/c/embedded-solutions/memory-data-storage/memory-modules-memory-cards/system-memory-accelerators/
[metisf]: https://community.axelera.ai/metis-m-2-3/m-2-max-ai-inference-acceleration-card-1228
[europa]: https://www.storagereview.com/news/axelera-europa-ships-629-tops-at-45w-per-aipu-in-validated-dell-xe5-and-supermicro-servers
[europac]: https://axelera.ai/news/axelera-launches-europa-aipu-setting-new-industry-benchmark-for-ai-accelerator-performance-power-efficiency-and-affordability
[hailo]: https://www.morningstar.com/news/globe-newswire/9830195/microchip-technology-completes-acquisition-of-hailo
[nrf]: https://www.nordicsemi.com/Nordic-news/2026/03/Nordic-Semiconductor-strengthens-nRF54L-Series-leadership-in-ultra-low-power-edge-AI
[nrfcnx]: https://www.cnx-software.com/2026/01/07/nordic-semi-nrf54lm20b-wireless-soc-integrates-128-mhz-axon-npu-for-edge-ai-workloads/
[n6]: https://www.st.com/resource/en/datasheet/stm32n645i0.pdf
[u3]: https://www.cnx-software.com/2026/03/06/stm32u3b5-c5-ultra-low-power-mcu-features-640-kb-ram-2-mb-flash-and-hsp-accelerator-to-run-ai-without-batteries/
[sx1262]: https://www.semtech.com/products/wireless-rf/lora-connect/sx1262
[sx1262dk]: https://www.digikey.com/en/products/detail/semtech-corporation/SX1262IMLTRT/8564369
[lr2021]: https://www.semtech.com/products/wireless-rf/lora-plus/lr2021
[lrcnx]: https://www.cnx-software.com/2025/03/13/semtech-lr2021-lora-plus-transceiver-supports-lora-gen-4-amazon-sidewalk-meshtastic-wm-bus-wi-sun-fsk-and-z-wave/
[lr2022]: https://www.semtech.com/products/wireless-rf/lora-plus/lr2022
[mm8108]: https://www.eejournal.com/industry_news/morse-micro-announces-mass-production-of-mm8108-wi-fi-halow-soc-modules-evaluation-kit-and-halowlink-2/
[fgh]: https://www.cnx-software.com/2026/03/04/upgraded-fgh200m-wi-fi-halow-module-features-morse-micro-mm8108-soc-handles-up-to-8191-iot-devices/
[fghce]: https://morsemicro.com/news/quectels-fgh200m-wi-fi-halow-module-built-on-morse-micros-mm8108-now-fcc-ic-ce-rcm-certified-for-mass-production
[mm8102]: https://morsemicro.com/news/morse-micro-powers-the-next-wave-of-iot-in-europe-with-the-launch-of-its-mm8102-wi-fi-halow-chip
[a1]: https://arxiv.org/abs/2603.02271
[a2]: https://arxiv.org/abs/2603.03380
[gem]: https://deepmind.google/models/model-cards/gemini-robotics-on-device-2/
