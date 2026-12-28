# Versions de mx pour microcontrôleurs : ce qu'elles coûtent, ce qu'elles perdent

Étude jetable du 2026-12-27, base `59ed8db`, archivée le 2026-12-28. Elle ne décide rien.
**[M]** mesuré (Renode nRF52840 ou taille d'image), **[C]** calculé, **[S]** supposé, **[L]** lu
(constructeur).
Émulateur, jamais de carte. Instructions, pas cycles. Cible unique : `thumbv7em-none-eabihf`,
`opt-level="z"`, LTO, ICF.

## 0. Recommandation

1. **Ne rien construire maintenant** (D-209 : Linux d'abord) et garder **un seul firmware** pour les
   puces de 512 Ko et plus.
2. **Pas de V2 à options** : 55 Ko au mieux (13 %), aucune classe de puce gagnée (356 Ko > 256 Ko),
   RAM inchangée dans le banc, et des pertes graves.
3. Si une puce de 64 à 256 Ko devient un besoin (LoRa STM32WL), **V0 seule** est le candidat :
   petite, compatible si enrôlée et à l'heure. Après le gel du format (T9a) et le choix de
   chiffrement des liens (T8), avec des vecteurs de conformité rejoués contre le moteur.
4. **V1 déconseillée** : elle n'apprend pas les révocations. Si un récepteur léger est exigé, partir
   de V1r (registre), qui reste partiel.

## 1. Tableau

| | V0 balise | V1 écoute (liste) | V1r écoute (registre) | V2 feuille, 3 coupes | V3 complète |
|---|---:|---:|---:|---:|---:|
| Flash, `fast` [M] | **72 496** | **130 420** | 186 112 | **355 560** | **410 424** |
| Flash, sans `fast` [M] | 42 156 | 91 872 | 147 432 | 315 832 | 372 040 |
| RAM statique hors tas [M] | ≈ 40 o | ≈ 40 o | ≈ 40 o | ≈ 50 o | ≈ 50 o |
| Tas, pic / stable [M] | 1 086 / 22 | 15 086 / 12 848 ¹ | 37 924 / 35 686 ¹ | 207 868 / 192 384 ² | 207 868 / 192 384 ² |
| Pile, pic [M] | 4 936 | 8 620 | 10 300 | 20 708 | 20 552 ³ |
| Envoi, instructions [M] | 738 k | 739 k | 739 k | ≈ V3 [S] | 785 k (789 k Flash) |
| Envoi sans `fast` [M] | 1,95 M | 1,95 M | 1,95 M | n. m. | 2,00 M |
| Réception, instructions [M] | aucune | 2,06 M / 2,22 M ⁴ | 2,06 M / 2,23 M ⁴ | ≈ V3 [S] | 2,07 M ⁵ |

- Flash : image ELF, corpus exclu, vraie signature. V0 et V1 comprennent le même harnais que le banc
  (démarrage, UART, allocateur, panique : 5 240 o à vide [M]). V3 = 410 424 o ici contre 410 304 o
  sur le banc de référence (+120 o, chemins différents [S]).
- ¹ 64 entités de 16 o, 32 émetteurs. ≈ 200 o par entité [C] ; registre ≈ 710 o par clé enrôlée [C].
- ² 240 opérations reçues et gardées au journal (magasin mémoire du banc), sans lien ouvert.
- ³ `docs/RESULTATS.md` (#453, D-195) donne 20 044 o ; le banc rejoué ici, 20 536 à 20 552 o. Écart
  non expliqué.
- ⁴ Trame canonique (158 o) / compressée (127 o). Flash d'alerte et `obs` de routine coûtent pareil.
- ⁵ Une réception plus un `Tick`, journal presque vide. Moyenne sur 240 admissions : 2,67 M.
- À 64 MHz et 1 à 1,5 cycle par instruction [S] : envoi 12 à 17 ms, réception 32 à 50 ms. Sans
  `fast` : envoi 30 à 46 ms.
- « Coût d'envoi » : signature et encodage, sans radio. Le moteur n'ajoute qu'environ 50 k à la
  balise.

## 2. Où partent les 410 Ko de V3 [M, symboles ; regroupement C]

| Poste | Octets |
|---|---:|
| `mx-engine` (avec ses instances génériques) | 114 100 |
| `BTreeMap`/`BTreeSet` instanciés sur des types `mx-core` et autres (hors moteur) | 85 400 |
| Signature et hachage (`curve25519-dalek` 46 k dont table de 30 720, `mx-crypto`, `sha2`) | 57 500 |
| `mx-core` hors arbres (dont tri 8 k) | 36 800 |
| `mx-registry` | 20 800 |
| Harnais du banc (magasin mémoire, `main`) | 18 800 |
| `mx-sync` | 13 700 |
| `mx-crdt` | 9 900 (+ 6 900 compté dans les arbres) |
| `core`/`alloc` génériques et runtime | 12 600 |
| ports, `minicbor`, `mx-custody`, `mx-sched`, `mx-dag` | 7 100 |
| Petits symboles (< 500 o par groupe) | 17 500 |
| Données sans symbole (chaînes, tables) | 16 200 |

Dans `mx-engine`, par fonction après inlining : fusion 13,9 k, `dispatch` 10,6 k, `tick` 10,5 k,
`open_body` 9,4 k, `ingest` 7,2 k, trames 5,4 k, `on_sync` 4,7 k, garde 4,4 k, garde-fou d'horloge
3,1 k. L'attribution d'une instance générique suit le type, pas l'appelant.

### RAM de V3

| Part | Octets |
|---|---:|
| Journal : 240 opérations [M] | 179 524 (748 o par opération), 86 % du pic de tas |
| Moteur et registre hors journal [M] | 12 860 |
| Transitoire [M] | 15 484 |
| Dictionnaire de 64 noms (mesuré seul) [M] | 5 040 |
| Garde : écritures `state` propres, gardiens déclarés [C] | ≈ 200 o par opération, en plus du journal |
| Pile réservée / pic [M] | 32 768 / 20 552 |

La garde vaut 0 dans le banc (`k = 0`). La pente vient du scénario de garde (12 puis 120 écritures :
54 098 puis 156 654 o vivants) ; à 240 écritures il manque de mémoire à la 191e.

## 3. V2 : ce que rapportent les coupes [M, Flash contre 410 424]

| Coupe (à la compilation, sites d'appel neutralisés) | Gain | Perte |
|---|---:|---|
| Réconciliation | 30 912 | Ce qui est manqué pendant une coupure n'est plus rattrapé par la feuille |
| Garde (moteur + politique vide) | 19 200 (dont 15 192 de politique) | **Plus d'accusés ni de « sécurisée »** pour ses propres écritures |
| Réponses et relais | 4 264 | **La feuille ne sert plus les parents de ses propres opérations** : à ne pas faire |
| Garde-fou d'horloge | 2 728 | Plancher au démarrage, maintien, quorum de pairs |
| Fusion `state` (coupe simple) | 364 | Coupe inefficace : le code reste atteint ailleurs. Plafond ≈ 30 k [C], refonte nécessaire |
| Les trois premières ensemble | **54 864** | Cumul des trois |

Le mode feuille est déjà un réglage actif dans V3 : **V2 sans coupe = V3**, zéro octet gagné. Coupes
non testées en comportement (seule la passe du banc, sans lien, réussit). La taille du code de
`mx-metrics` n'a pas été coupée (≈ 3 k [C]).

## 4. Compatibilité avec un moteur complet (tests sur PC) [M]

| Essai | Résultat |
|---|---|
| Trame V0 vers moteur (défaut et classe 0), clé enrôlée | Acceptée telle quelle et publiée |
| Clé non enrôlée | Mise en attente (auteur inconnu), rien de publié |
| Balise redémarrée avec une heure de retard | **Aucune publication** (vue comme « déjà présente ») : panne silencieuse |
| Balise avec un jour d'avance | Refusée (dérive maximale 600 s) |
| Moteur vers V1 ne lisant que la forme canonique | **0 `obs` sur 4** |
| Moteur vers V1 lisant aussi la forme compressée | 4 sur 4 (avec et sans voisin qui parle ; sans, après le délai d'amorçage, non chronométré) |

- **Le moteur émet les `obs` sous forme compressée** (125 o, auteur sur 4 octets), même quand la
  canonique tient. La première V1 écrite ici était sourde : le risque d'incompatibilité est concret.
- V0 a besoin d'une heure fiable (GNSS, RTC sauvegardée) ou d'un HLC persisté (usure Flash). Elle
  doit aussi être enrôlée par l'administrateur ; elle n'a pas à connaître le registre pour émettre.
- V1 ne lit pas les identifiants courts de nom (utilisés quand le nom complet ne tient pas dans le
  budget).

## 5. Ce que chaque version perd

| Version | Perd |
|---|---|
| V0 | Toute réception, garde, accusé, reprise, `state`, ACL. Ne sait pas si elle est entendue ni si elle est révoquée (les autres la refusent, elle continue d'émettre) |
| V1 | V0, plus : **n'apprend jamais une révocation** (la liste ne change que par reconfiguration) ; pas d'ACL, pas de `_mx`, pas de noms courts, pas de demande de ce qui manque. Table en RAM : après redémarrage, une vieille `obs` rejouée est acceptée |
| V1r | N'apprend une révocation **que si la trame `_mx` passe à portée** : elle n'annonce pas d'empreinte de registre, donc personne ne la lui renvoie. Perdue au redémarrage sans persistance. Pas d'ACL (non appliquée ici) |
| V2 | Voir §3 |
| V3 feuille | Ne garde ni ne relaie pour les autres |

Pour V1r, la révocation d'un émetteur a retiré ses 2 entrées de la table (2,35 M instructions) [M].
Aucune version ne chiffre : la signature authentifie, elle ne cache rien.

## 6. Puces

| Puce | Flash / RAM [L] | V0 | V1 | V1r | V3 / V2 |
|---|---|---|---|---|---|
| nRF52810, 52811, 52805 | 192 / 24 Ko | oui | non (RAM ≈ 24 Ko sans marge) | non | non |
| nRF52820 | 256 / 32 Ko | oui | juste | non | non |
| nRF52832 | 256 ou 512 / 32 ou 64 Ko | oui | oui | 512/64 seulement | non (RAM) |
| nRF52833 | 512 / 128 Ko | oui | oui | oui | Flash juste ; ≈ 80 à 90 opérations au journal [C] |
| nRF52840 | 1 024 / 256 Ko | oui | oui | oui | oui (≈ 240 opérations) |
| STM32WLE5 (radio LoRa) | jusqu'à 256 / 64 Ko | oui | oui | oui, RAM juste | **non** |
| STM32L072 (Cortex-M0+) | 192 / 20 Ko | taille oui, **non compilé** | non | non | non |
| ESP32-C3 (RISC-V) | Flash à part ou en boîtier / 400 Ko SRAM | non mesuré | non mesuré | non mesuré | non mesuré |

Verdicts **[C]** : ni pile radio (Bluetooth, LoRa), ni chargeur, ni application, ni chiffrement ne
sont comptés ; ils peuvent renverser un « oui ». Les tailles en o et en Ko ne sont pas la même unité
(1 Ko = 1 024 o).

Sources [L] : [Nordic, nRF52832 et tableau de la
série](https://www.nordicsemi.com/Products/nRF52832) (page lue) ; [ST,
STM32WLE5](https://www.st.com/en/microcontrollers-microprocessors/stm32wle5jc.html), [ST,
STM32L072CZ](https://www.st.com/en/product/STM32L072CZ), [Espressif, fiche
ESP32-C3](https://documentation.espressif.com/esp32-c3_datasheet_en.html) (lues par le résumé d'un
moteur de recherche, pages non ouvertes).

## 7. Contre l'idée

- **Maintenance** : V0 et V1 font environ 170 lignes qui recopient des règles du moteur (HLC, formes
  sur le fil, dérive, ordre de fusion, autorisation). Chaque évolution du format ou des règles est à
  répliquer, avec ses vecteurs, son fuzzing et sa relecture.
- **Chiffrement (T8)** : sur un lien chiffré, une balise doit sceller aussi. Noise impose de
  recevoir (poignée de main), donc V0 n'existe plus ; en PSK il lui faut un compteur ou une clé de
  session durable. Coût non mesuré ici (une autre étude jetable, hors du dépôt, l'évalue
  pour le moteur).
- **Sécurité** : une liste de clés par nœud est une seconde source d'autorité, à côté du registre
  signé.
- **D-209** propose deux profils « sans options libres » : V2 à options va contre.
- **Levier indépendant** : retirer `ed25519/fast` rend 30 à 39 Ko dans toutes les versions, pour 2,6
  fois plus d'instructions par signature (D-194 attend la carte).

## 8. Non établi

Carte réelle (cycles, énergie, durée) ; Cortex-M0+ et RISC-V ; pile radio ; persistance (HLC,
révocations, journal en Flash) ; RAM des liens et de la réconciliation (le banc n'ouvre aucun
lien) ; comportement des coupes de V2 ; fragmentation du tas ; robustesse de V0/V1 aux trames
hostiles (ni fuzzing ni pile au pire cas).

## 9. Refaire

Le banc jetable n'est pas dans le dépôt : ces chiffres ne sont donc pas rejouables depuis lui.
