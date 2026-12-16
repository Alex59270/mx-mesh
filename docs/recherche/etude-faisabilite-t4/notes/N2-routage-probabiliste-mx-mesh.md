> Note brute d'agent (étude de faisabilité du 2026-12-15, session Claude `79074c45`, commit `1418801`).
> **Ne décide rien.** Synthèse et arbitrages : [`../README.md`](../README.md).

# Note de faisabilité : routage probabiliste, processus stochastiques et `mx-mesh`

**Commit relu** : `1418801aa72f8f41ae8ce07180f8e52dfb0d4a06` (branche `Alex59270/Refactor-tranche-4`). Je n'ai modifié aucun fichier et créé ni issue, ni branche, ni commit.

**Marqueurs** : **[dépôt]** fait vérifié dans le dépôt · **[publié]** résultat publié et vérifié en ligne · **[estimation]** ordre de grandeur de ma part · **[analyse]** mon raisonnement · **[non vérifié]** hypothèse que je n'ai pas pu vérifier.

## 1. Périmètre examiné

- **Document de synthèse** : `deepseek_latex_20261214_ada5f7.tex`. Je l'ai lu en entier : attaque 5 (l. 189-190), § `mx-mesh` (l. 280-321), § « Processus stochastiques et routage probabiliste » (l. 324-366).
- **Le LaTeX est tronqué** à la ligne 366, au milieu du tableau « Impact sur les trames » : « Si les métadonnées sont intégrées : 161 o → ». Il manque :
  - la fin de l'impact sur la charge utile du palier 1 ;
  - les éventuelles sections suivantes (conclusion, recommandations, bibliographie) et `\end{document}`.

  Je n'ai donc pas pu évaluer l'impact chiffré sur les trames, ni la bibliographie exacte des chiffres de coût.
- **Dépôt** :
  - documents : `CLAUDE.md`, `GLOSSARY.md`, `docs/PLAN.md`, `docs/DECISIONS.md` (D-013, D-053 à D-056, D-067, D-069, D-114 à D-116, D-126, D-130 à D-133, D-136), `docs/ARCHITECTURE.md` §1-2, `docs/LIMITES.md` (synthèse et veille), `docs/recherche/reflexion-post-t3.md` §3.4, §4, §6, §7 ;
  - code : `crates/mx-engine/src/engine.rs`, `crates/mx-sim/src/lib.rs`, `crates/mx-transport-sim/src/lib.rs`, `crates/mx-ports/src/lib.rs`, et les ébauches `mx-sched` et `mx-custody`.
- **Web** : dépôt `scgraph` (README GitHub), RUCoP, l'article POMDP (arXiv 2511.20241), RFC 6693 (PRoPHET), le tutoriel CGR et SABR, les licences MeshCore et Reticulum. Le dépôt canonique `gitlab.inria.fr/jfraire/scgraph` est bloqué par une page anti-robots : non lu.

## 2. Résumé des conclusions

1. **Problème mal posé pour mx** [analyse].
   - Les travaux cités (CGR, SCG, RUCoP, POMDP) routent un *bundle* vers *une destination* avant une échéance.
   - mx ne fait pas cela. Il **réplique des entités nommées vers tous les nœuds** et les fait converger par réconciliation : `Reconciler` et `NaiveHeads` (D-056), réconciliation par plages (D-066).
   - Le dépôt l'écrit explicitement : « _À éviter_ : routage (mx ne route pas) » (`GLOSSARY.md:474`, entrée « Choix du lien », D-053).
   - La seule transposition utile est une **contrainte d'échéance sur un `Flash` vers un nœud désigné** (par exemple un poste de commandement). Elle relève de l'**ordonnancement par contact** (quoi envoyer, sur quel lien, maintenant ou au prochain contact) et du **choix des gardiens** (`ScoredPolicy`, D-054 et D-133), pas d'une table de transfert.
2. **Les chiffres de coût du document ne sont pas traçables.**
   - Le README de `scgraph` ne contient ni « 30 ms à 1,27 s », ni « 0,79 ms », ni « 33 ms à 1,31 s », ni « < 1 µs », ni « 0,14 ms », ni « 138 à 486 o ».
   - Il donne en revanche :
     - 1,3 s de sélection de route sur le plus grand plan (14 640 contacts) ;
     - 0,75 à 0,76 ms par route évaluée pour 2 000 tirages ;
     - le tout mesuré en Python sur un Apple M3 Pro.
   - Il précise lui-même : « the millisecond values carry no claim ». Seule la forme des courbes est revendiquée [publié].
3. **Le calcul n'est pas le goulot pour mx ; la bande passante et la confiance le sont** [analyse et estimation].
   - Avec 5 à 50 nœuds civils, le calcul d'un plan est négligeable devant le coût **sur le fil** de la distribution du plan et des métadonnées de contact.
   - Une trame de table de 200 à 500 o occupe la radio 1,6 à 4 s à 1 kbit/s, et dépasse le palier 1 de 200 o (D-130).
   - La vérification Ed25519 coûte 3 à 15 ms par opération sur un MCU (D-131) : elle domine largement un accès de table en moins d'une microseconde.
4. **Les estimations de contact sont manipulables.**
   - Les signes de vie et les sondes ne sont pas authentifiés en v1 (D-053 point 3, R-14).
   - Une politique fondée sur les rencontres, à la PRoPHET, peut être attirée vers un nœud hostile qui gonfle ses rencontres (trou noir). C'est une analyse : je n'ai pas vérifié de source sur cette attaque précise.
   - Les dégâts restent bornés à la **disponibilité et au délai**, pas à l'intégrité : signature par opération, garde k, repli épidémique.
5. **`mx-mesh` comme nouvelle pile de routage est incompatible en l'état** avec le périmètre (`ARCHITECTURE.md` §1) et `GLOSSARY.md:474`.
   - La voie « adaptateur vers un transport existant » est **déjà le point d'accroche décidé** pour BPv7 et les mules : « un `Transport` de plus ; la mule est un gardien » (D-069).
   - Elle rejoint le positionnement de `LIMITES.md` (« couche de confiance au-dessus de Zenoh, Meshtastic ou BPv7 »).
   - Le volet « conscience sémantique » du document existe déjà en grande partie dans le moteur et l'ordonnanceur prévu :
     - priorité et héritage de priorité par les parents (D-013) ;
     - demande ciblée des parents manquants (D-116, D-123) ;
     - refus d'un auteur révoqué au contrôle du registre.
6. **Moment de l'étude** : pas avant la tranche 6.
   - `mx-sim` n'a encore ni fenêtres de disponibilité ni plusieurs liens par paire (D-055, tranche 6).
   - Le moteur ne relaie pas (D-114, D-126).
   - Seul un prototype jetable **hors dépôt** pourrait se faire avant.

## 3. Tableau d'évaluation

| Proposition | État actuel | Faisabilité | Dépendances | Risques | Prochaine expérience utile |
|---|---|---|---|---|---|
| Graphes de contact stochastiques et livraison avant échéance sous contrainte de probabilité | **[dépôt]** rien. Fenêtres de disponibilité déterministes prévues en T6 (D-055). **[publié]** `scgraph` : loi jointe (début, fin, capacité) par contact ; contacts **indépendants** par hypothèse (A4), corrélation latente seulement dans le cas UC3 ; scénarios satellite et sol-air-espace ; statut de publication incertain (README « accepted 9 Nov 2026 » mais aussi « Reject-Resubmit » du 2026-10-12, DOI provisoire) | **Insuffisamment étayé** pour les scénarios civils, **faisable à étudier** en simulation | D-055 (fenêtres), T6 (réconciliation comme ligne de base), sémantique d'échéance à définir | L'indépendance A4 est fausse dans les scénarios civils (une équipe se déplace ensemble, la météo frappe une zone) : la probabilité de livraison est surestimée | Générer des plans stochastiques à graine dans `mx-sim`, avec des variantes indépendante et corrélée (voir §3 bis) |
| CGR déterministe (SABR, CCSDS 734.3-B-1) | **[dépôt]** rien. **[publié]** routes calculées quand le plan change, puis mises en cache ; problèmes de passage à l'échelle de SABR reconnus | **Faisable à étudier**, comme **référence** dans le harnais de simulation, hors cœur | Plan de contacts connu, fenêtres D-055 | Inadapté aux contacts opportunistes du scénario « secours » (D-136, scénario 1) | Politique B1 de l'expérience |
| Génération de routes candidates et évaluation Monte-Carlo | **[publié]** environ 0,75 ms par route (2 000 tirages, Python, M3 Pro), 1,3 s sur 14 640 contacts ; « no claim » sur les millisecondes | **Faisable sous conditions** : hors ligne sur une classe 2 (D-131), jamais sur MCU | Plan à jour, distribution du plan signée | Le temps d'un article en Python ne se transpose pas ; la fraîcheur du plan compte plus que le temps de calcul | Mesurer le temps et les octets **du plan distribué** dans `mx-sim` |
| POMDP / MDP (BRUF, RUCoP) | **[publié]** RUCoP : MDP à copies multiples, borne supérieure en vue globale, CGR-UCoP jusqu'à +25 % en satellite (Ad Hoc Networks 123, 2021). POMDP : pannes dépendantes modélisées en CTMC, JuliaPOMDP et DtnSim, STINT'25 | **À différer** | Modèle de pannes calibré sur des données réelles qui n'existent pas | Coût de modélisation élevé, données absentes, hypothèses satellitaires | Aucune avant d'avoir des traces de contact réelles (banc T13, D-059) |
| PRoPHET (RFC 6693, Experimental, 2012) | **[dépôt]** rien ; ETX et phi accrual prévus dans `mx-link` en T11 (D-053) | **Faisable sous conditions** : estimation en ligne peu coûteuse, mais manipulable (signes de vie non signés) | T11 (`mx-link`) | Trou noir par prédictibilité gonflée [analyse, non vérifié sur source] ; ne gère pas d'échéance | Politique S2 de l'expérience, avec sa variante manipulée |
| Plan hors ligne et table de transfert en ligne | **[dépôt]** rien ; nouveau type de trame seulement par décision dans la réserve de 4 o d'étiquette (D-047, D-115) | **Incompatible en l'état** au palier 1 de 200 o ; **faisable sous conditions** aux paliers 2 et 3 (D-130) | Format de trame, signature du plan (+64 o), cellule de gouvernance `_mx` (D-029) | Plan périmé, plan forgé si non signé | Mesurer les octets et la fréquence de redistribution nécessaires |
| Coûts annoncés (30 ms à 1,27 s ; 0,79 ms ; 33 ms à 1,31 s ; < 1 µs ; 0,14 ms ; 138 à 486 o) | **[publié]** aucun ne figure dans le README `scgraph` | **Insuffisamment étayé** | Source primaire (article) introuvable ou non lisible | Chiffres repris sans contexte (matériel, taille du plan) | Demander la source de chaque chiffre, sinon l'écarter |
| Métadonnées de contact dans les trames de données (+8 à 16 o) | **[dépôt]** enveloppe v1 en gel de travail `v1-rc` (D-130) ; cible 196 o (D-080) | **Incompatible en l'état** | Gel du format, D-080 | Casse la cible de compacité | Aucune ; les passer en `obs` d'état de lien (D-053 point 1) |
| Nouvelle pile `mx-mesh` (routage multi-sauts propre à mx) | **[dépôt]** « mx ne route pas » (`GLOSSARY.md:474`) ; le périmètre se limite au choix du lien (`ARCHITECTURE.md` §1, D-053) | **Incompatible en l'état** | Une décision de périmètre de l'utilisateur | Réimplémenter MeshCore ou Reticulum ; dérive hors de la proposition de valeur | Aucune |
| Adaptateur vers un transport existant (BPv7 `hardy`, Meshtastic, MeshCore) | **[dépôt]** point d'accroche D-069 ; `hardy-bpv7` cité comme « futur adaptateur DTN » (`reflexion-post-t3.md` §6) ; Reticulum écarté en dépendance pour sa licence | **Déjà décidé** pour le principe ; **faisable à étudier** pour le choix du transport | T8 (UDP, `mx-crypto-link`), port `Transport` (`mx-ports`) | Licence Reticulum (clause « no harm », état actuel incertain) ; MeshCore MIT mais des binaires fermés sont signalés ; double réémission (R-6) | Lire le code de l'adaptateur visé et mesurer l'en-tête ajouté, comme l'essai Zenoh (D-048, D-106) |
| Routage « conscient de la sémantique » (priorité, causalité, révocation) | **[dépôt]** priorité stricte et héritage par les parents (D-013, `mx-sched` en T5) ; demande de parents (D-116, D-123) ; refus des auteurs révoqués à l'ingestion | **Déjà décidé** dans l'ordonnanceur et le moteur, sans routage | T5 | Doublon avec `mx-sched` si on le refait dans une couche réseau | Aucune ; vérifier en T5 et T6 |
| Expérience `mx-sim` déterministe contre stochastique | **[dépôt]** liens à latence fixe et perte en pour mille, graine SplitMix64 (`mx-transport-sim/src/lib.rs:1,45,70-71,100-106`) ; aucune fenêtre ni partition dans `mx-sim` | **Faisable à étudier** après T6 | D-055, T5, T6 | Biais du harnais si la politique est codée dans le cœur | Voir §3 bis |

### 3 bis. Expérience minimale dans `mx-sim` (après T6)

**Principe** : les politiques vivent **dans le harnais de simulation**. Elles filtrent les `Action::Send` rendus par le moteur, ou pilotent `LinkUp` et `LinkDown`. Elles ne touchent ni le cœur ni le format.

**Données de contact requises.** Pour chaque paire de nœuds et chaque lien :
- probabilité d'existence p ;
- début (loi normale tronquée) et durée ;
- capacité en octets (loi log-normale), comme dans le modèle SCG ;
- débit, latence et perte de la fenêtre, au format des scénarios de D-055.

**Variantes, sur les mêmes graines (au moins 10)** :
1. contacts indépendants ;
2. contacts **corrélés** par un facteur latent commun (tempête, déplacement d'équipe) ;
3. contacts **mal estimés** : le planificateur voit μ décalé et p surestimé ;
4. contacts **obsolètes** : le plan est calculé à t₀, puis un nœud disparaît à t₁ ;
5. contacts **manipulés** : un nœud annonce de fausses rencontres ou de faux signes de vie (D-053 point 3).

**Scénarios** : les trois scénarios pilotes de D-136, de 5 à 8 nœuds. Le scénario « maritime et capteurs » a des contacts périodiques et convient bien à CGR ; le scénario « secours » a des contacts opportunistes et y convient mal.

**Politiques comparées** :
- **B0** : comportement actuel, émission sur tous les liens plus réconciliation T6 (épidémique) ;
- **B1** : CGR déterministe sur le plan moyen ;
- **S1** : sélection Monte-Carlo sous contrainte de probabilité, avec un budget de k copies ;
- **S2** : estimation en ligne à la PRoPHET ;
- **Oracle** : connaissance parfaite, comme borne supérieure.

**Métriques** (médiane et p99, comme à l'étape 7 de `CLAUDE.md`) :
- probabilité qu'un `Flash` atteigne le nœud désigné avant l'échéance ;
- délai p50 et p99 ;
- délai de convergence de toute la cellule ;
- octets émis par opération livrée, **trames de contrôle et plan compris** ;
- nombre de copies ;
- coût énergétique approché par octets émis par nœud et nombre de vérifications Ed25519.

**Coût de maintien du plan** :
- octets du plan × fréquence de redistribution ;
- +64 o si le plan est signé ;
- temps de calcul hors ligne, mesuré sur une classe 2 et non transposé ;
- taille réelle de la table encodée.

**Repli si le plan est périmé** :
- le plan porte un horizon de validité ;
- un contact attendu non observé dans la tolérance, ou un plan au-delà de son horizon, fait basculer les flux concernés vers B0 ;
- on mesure le temps de détection et le « regret » par rapport à B0.

**Critère de décision** : sur le modèle de D-067, l'étude n'est poursuivie que si S1 ou S2 bat B0 en livraison avant échéance à octets égaux ou moindres, sur au moins deux scénarios, sans se dégrader sous la variante manipulée. Les seuils reviennent à l'utilisateur.

### 3 ter. Frontière des responsabilités [analyse]

| Couche | Rôle |
|---|---|
| Transport | Atteindre un voisin ou un nœud par sauts. C'est la place de MeshCore, de BPv7 ou d'un futur `mx-mesh` en adaptateur. |
| Ordonnanceur | Quoi envoyer et quand, sur un contact donné : priorité, contre-pression, « attendre un meilleur contact » (D-013, D-053). C'est là qu'une politique stochastique serait le plus utile. |
| Causalité | Déjà gérée de bout en bout par la demande de parents (D-116, D-123). Un routeur n'a pas à la connaître. |
| Garde | Choisir où répliquer, via `ScoredPolicy` en T11. Les probabilités de contact y seraient une entrée naturelle. |
| Révocation | Appliquée à l'ingestion par tout nœud mx. Un relais non-mx sous-jacent transporte aveuglément le trafic d'un auteur révoqué : cela coûte de la bande passante, pas de l'intégrité. |

**Contraintes MCU** :
- la classe 0 est en mode feuille avec `relay = false` (D-131) : elle n'a besoin d'**aucune** table de transfert ;
- l'objection de l'attaque 5 sur la mémoire des MCU porte donc à faux ;
- la vraie contrainte est l'occupation radio et l'énergie, pas les 138 à 486 o de RAM.

## 4. Conflits avec les décisions ou le calendrier du dépôt

1. **`GLOSSARY.md:474`, `ARCHITECTURE.md` §1, D-053** : « mx ne route pas », le périmètre s'arrête au choix du lien. Une pile `mx-mesh` de routage est en conflit direct.
2. **D-069** : BPv7 et les mules passent par « un `Transport` de plus », la mule étant un gardien. La voie adaptateur est déjà le point d'accroche décidé.
3. **D-130** : pas de fragmentation dans le cœur. Une trame de table de 200 à 500 o ne tient pas au palier 1.
4. **D-080, D-130** (gel `v1-rc`) : ajouter 8 à 16 o aux trames de données casse la cible de 196 o.
5. **D-053 point 3, R-14** : les signes de vie et les sondes ne sont pas authentifiés. Toute estimation de contact qui en dépend hérite de ce risque accepté.
6. **D-131** : la classe 0 ne relaie pas. La prémisse « table de transfert sur MCU » du document ne correspond pas au profil décidé.
7. **Calendrier D-133** : `mx-link` (T11) est au palier 2, après T9a, avec une discipline anti-dispersion pendant T4 à T6 (esprit de D-110). Les quatre chiffres clés (D-060, D-132) n'incluent aucun routage. Une étude de routage avant T9a déborderait ce cadre.
8. **D-055** : les fenêtres de disponibilité n'arrivent qu'en T6. L'expérience ne peut pas tourner dans `mx-sim` avant.
9. **Licence** : le document recommande Reticulum comme base de transport. `reflexion-post-t3.md` §6 et `LIMITES.md` l'écartent en dépendance (clause « no harm »). L'état actuel de cette licence est incertain : un diff de miroir montre un passage au MIT dont je n'ai pas pu confirmer la fusion.
10. **Collision de nom** : le dépôt GitHub s'appelle déjà `Alex59270/mx-mesh` (`docs/agents/issue-tracker.md:3`), et des documents l'emploient pour le projet entier (`docs/recherche/t3-p2panda-willow.md`). Une « brique `mx-mesh` » créerait une ambiguïté.

## 5. Questions qui exigent un arbitrage de l'utilisateur

1. **Périmètre**. Options :
   - (a) maintenir « mx ne route pas », avec des politiques stochastiques seulement dans l'ordonnancement et la garde ;
   - (b) ajouter un adaptateur de transport multi-sauts existant ;
   - (c) rouvrir le périmètre pour une pile `mx-mesh`, ce qui remet en cause `GLOSSARY.md:474` et `ARCHITECTURE.md` §1.
2. **Moment**. Options :
   - (a) rien avant T6, expérience proposée au cadrage de T6 ou à la revue d'architecture qui suit T6 ;
   - (b) au cadrage de T11, avec `mx-link` ;
   - (c) un prototype jetable hors dépôt dès maintenant (`scgraph` sur des plans civils synthétiques), sans coût pour le cœur ;
   - (d) après la v1.
3. **Sémantique d'échéance** : vise-t-on un `Flash` vers un nœud désigné, ou la convergence de la cellule entière ? Le choix fixe les métriques.
4. **Critère de déclenchement** à la manière de D-067 : quels seuils (gain en livraison avant échéance, surcoût en octets admis) ?
5. **Confiance dans les métadonnées de contact** : accepter des estimations non signées (risque R-14), ou exiger un plan signé (+64 o par plan) ?
6. **Transport à étudier en premier pour l'adaptateur** : BPv7 `hardy`, Meshtastic ou MeshCore. Les contraintes de licence pèsent sur ce choix.

## 6. Recommandation sur le périmètre et le moment

- **Périmètre** : étudier le stochastique comme **entrée de l'ordonnanceur** (envoyer maintenant ou attendre un meilleur contact) et de la **garde** (choix des gardiens), jamais comme routage dans le cœur. Le multi-sauts passe par un **adaptateur de transport existant**, conformément à D-069.
- **Moment** :
  - aucune étude dans le dépôt avant T6 ;
  - l'expérience du §3 bis peut être proposée au cadrage qui suit T6, quand fenêtres, réconciliation et ligne de base `NaiveHeads` existent ;
  - l'estimation en ligne (PRoPHET, ETX) se rattache à T11.
- **D'ici là** : écarter les chiffres de coût du document tant que leur source primaire n'est pas produite.

## 7. Hypothèses non vérifiées

- Le texte intégral de l'article SCG : seul le README a pu être lu, le dépôt GitLab canonique étant bloqué.
- L'origine des chiffres 30 ms à 1,27 s, 0,79 ms, 33 ms à 1,31 s, < 1 µs, 0,14 ms et 138 à 486 o.
- `verified-sabr` (Lean 4) : introuvable.
- BRUF, LSS et la variante Q-learning : non vérifiés.
- La vulnérabilité de PRoPHET aux prédictibilités gonflées : analyse sans source consultée.
- La licence actuelle de Reticulum.
- Les détails expérimentaux de l'article POMDP : seuls le résumé, l'introduction et la conclusion ont été lus.

## 8. Sources

**Dépôt** :
- `GLOSSARY.md:474` ; `docs/ARCHITECTURE.md` §1-2 ; `docs/PLAN.md` §1 et R-6, R-14 ;
- `docs/DECISIONS.md` : D-013, D-047, D-053 à D-056, D-060, D-067, D-069, D-080, D-114 à D-116, D-123, D-126, D-130 à D-133, D-136 ;
- `docs/LIMITES.md` (synthèse, veille des projets concurrents) ;
- `docs/recherche/reflexion-post-t3.md` §3.4, §4 (B2, B4), §6, §7 ;
- `docs/agents/issue-tracker.md:3` ;
- `crates/mx-engine/src/engine.rs` (événements et `handle`, émission sur tous les liens dans `local_write`) ;
- `crates/mx-transport-sim/src/lib.rs:1,45,70-71,100-106` ;
- `crates/mx-sim/src/lib.rs` ;
- `crates/mx-ports/src/lib.rs:382-396`.

**Web** :
- [scgraph (README GitHub)](https://github.com/juanfraire/scgraph)
- [Raverta et al., RUCoP, arXiv 2108.07092](https://arxiv.org/pdf/2108.07092) · [HAL](https://hal.archives-ouvertes.fr/hal-03494116)
- [Stock, Haberl, Fraire, Hermanns, POMDP DTN, arXiv 2511.20241](https://arxiv.org/abs/2511.20241v1)
- [RFC 6693, PRoPHET](https://www.rfc-editor.org/rfc/rfc6693)
- [Fraire, De Jonckère, Burleigh, tutoriel CGR (CONICET)](https://ri.conicet.gov.ar/bitstream/11336/150016/2/CONICET_Digital_Nro.09505a15-45c5-4cfe-b3ff-cdbeca89293c_A.pdf) · [IETF 116, histoire de CGR](https://datatracker.ietf.org/meeting/116/materials/slides-116-tvr-a-brief-history-of-contact-graph-routing-00) · [Scalabilité de CGR (TU Dresden)](https://fis.tu-dresden.de/portal/files/36971242/_Juan_Olivier_CGR_Yen_s_Scalability_Analysis.pdf)
- [Probabilistic Deadline Guarantees in capacity-constrained DTNs (ScienceDirect)](https://www.sciencedirect.com/science/article/abs/pii/S157087052600288X) · [Deadline-constrained routing (ScienceDirect)](https://www.sciencedirect.com/science/article/abs/pii/S0140366424003852)
- [MeshCore README](https://raw.githubusercontent.com/meshcore-dev/MeshCore/main/README.md) · [FAQ MeshCore](https://docs.meshcore.io/faq/?h=ota) · [CNX Software sur MeshCore](https://www.cnx-software.com/2025/07/19/meshcore-lightweight-alternative-to-meshtastic-for-lora-based-off-grid-messaging/)
- [Licence Reticulum (miroir)](https://git.hackliberty.org/Git-Mirrors/Reticulum/src/branch/master/docs/source/license.rst) · [FOSDEM 2026, Reticulum](https://fosdem.org/2026/events/attachments/9NCWUR-reticulum_community_meetup_implementations_migration_and_future/slides/262533/reticulum_dimz1j8.pdf) · [diff de licence (miroir)](https://git.hackliberty.org/Git-Mirrors/Reticulum/compare/5dc8cdc6dc..d558134549.diff)
