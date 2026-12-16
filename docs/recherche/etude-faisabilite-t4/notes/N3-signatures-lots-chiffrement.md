> Note brute d'agent (étude de faisabilité du 2026-12-15, session Claude `79074c45`, commit `1418801`).
> **Ne décide rien.** Synthèse et arbitrages : [`../README.md`](../README.md).

# Note de faisabilité n° 2 : signatures, lots Merkle, chiffrement de lien et chiffrement de bout en bout

Commit de référence : `1418801aa72f8f41ae8ce07180f8e52dfb0d4a06`. L'étude est en lecture seule : aucun fichier modifié, aucune issue, branche ou commit.

Je marque chaque affirmation :
- **[dépôt]** : fait lu dans le dépôt ;
- **[mesuré]** : chiffre de `docs/RESULTATS.md` (PC x86_64, D-131) ;
- **[publié]** : source externe vérifiée ;
- **[estimation]** : mon calcul ;
- **[analyse]** : mon raisonnement ;
- **[non vérifié]** : hypothèse que je n'ai pas pu confirmer.

## 1. Périmètre examiné

**Document de synthèse** : §1.3 (« Pourquoi une signature Ed25519 coûte 64 octets »), attaque 4, attaque 8, pistes 3, 5 et 9, et le tableau des propriétés du §1.1. Le LaTeX s'arrête à la ligne 366 au milieu du tableau « Impact sur les trames ». Une éventuelle section sur le format par lots ou sur l'E2E, ou une bibliographie placée après, n'a donc pas pu être lue. En particulier, la source du seuil « < 30 o/op » n'apparaît nulle part.

**Spécification et décisions** :
- `docs/FORMAT.md` : §3 (formes 0 à 2), §4 (contextes et Merkle), §5 (formes compressées 3 à 5), §6 (vérification), §7 (borne de candidats), §8 (voie post-quantique), §9 (registre), §10 (gel) ;
- `docs/DECISIONS.md` : D-018, D-019, D-026 à D-028, D-054, D-087, D-089, D-094, D-108, D-130, D-131, D-134, D-135 ;
- `docs/SECURITE.md` : M-1 à M-12 ;
- `docs/LIMITES.md` : L-2, L-3, L-5, L-6 ;
- `docs/RESULTATS.md` : tailles et µs/op ;
- `docs/recherche/reflexion-post-t3.md` : §3.4 et §4 B4, B5.

**Code** :
- `crates/mx-crypto/src/` : `unit.rs`, `batch.rs`, `compressed_batch.rs`, `merkle.rs`, `signer.rs` ;
- `crates/mx-registry/src/lib.rs` : `is_authorized` l. 272, `admit` l. 229, `merge` l. 242.

**`mx-crypto-link` n'existe pas encore** : aucun crate dans `crates/`. D-134 le prévoit pour la tranche 8.

**Vérifié sur le Web** :
- DCGKA (CCS 2021, ePrint 2020/1281) ;
- BeeKEM / Keyhive (Ink & Switch, ePrint 2026/1434) ;
- `p2panda-encryption` ;
- comparaison BLS / Ed25519.

## 2. Résumé des conclusions

1. **Le coût d'Ed25519 est exact dans le document, mais incomplet.**
   - La signature fait 66 o avec la tête CBOR [dépôt, `FORMAT.md` §3.1]. C'est 41 % de l'`obs` de référence en forme 3 (161 o) [mesuré, calcul].
   - Le CPU, lui, est modeste sur PC : 18,7 µs à la signature et 47 µs à l'ouverture [mesuré].
   - Sur MCU, la vérification coûte 3 à 15 ms (D-131) : c'est **le CPU, pas l'octet, qui limite la classe 0**.
2. **Les alternatives écartées par le document le sont à juste titre**, pour des raisons plus fortes que la taille :
   - un MAC partagé casse l'horizon de révocation (D-028), la preuve d'équivoque (#89) et les accusés de garde signés (D-054) ;
   - BLS économiserait 16 o mais sort de la voie FIPS (D-087, R-9) ;
   - le post-quantique est déjà traité par L-6 et `FORMAT.md` §8.
3. **« 64/N o par op » est trompeur.** Seule la signature s'amortit. D-094 refuse de mettre l'auteur en facteur, donc chaque entrée garde nom, empreinte, HLC et parents.
   - Mesuré : 36 o/op de surcoût pour un lot compressé de 10 `obs` (1 000 o), contre 97 o en unitaire forme 3.
   - Un lot de 10 ne tient que dans le palier 3 (1 200 o).
4. **Un format « lot-first » est inutile et nuisible comme format.**
   - Les formes 1, 2, 4 et 5 existent déjà ; en faire le mode par défaut est une **politique d'émission**, pas un format v2.
   - Comme règle générale, il casse le relais vers le palier 1 : la forme 5 mesurée à N = 10 fait 301 o, plus que 200 o.
   - Il retarde les `Flash` (D-013).
   - Il n'aide pas les relais : un lot est mono-auteur (D-019) et un relais ne re-signe pas.
   - C'est déjà l'orientation retenue : lots réservés au palier ≥ 1 000-1 200 o (D-130, B4).
5. **Le chiffrement de lien (D-134) est bien conçu contre l'observateur externe, avec trois angles morts :**
   - il ne protège **rien contre un relais**, car la session se termine chez lui ;
   - le mode `aead_psk` est une clé de groupe sans confidentialité persistante (FS) : un nœud capturé lit tout le trafic enregistré sous cette clé ;
   - **le surcoût n'entre pas dans le palier 1 en mode XChaCha** : 161 + 42 + 4 = 207 o, plus que 200 o [estimation].
6. **E2E de groupe dès la v1 : incompatible en l'état.**
   - Il contredit le calendrier décidé : T15 (D-064, D-108, D-134), enveloppe v2 (D-108).
   - Il est **structurellement en tension avec la fusion CRDT par les relais et les gardiens** : fusion, compaction et recalcul D-028 exigent de lire le contenu.
   - Il entre en conflit avec la confidentialité persistante pour les nœuds hors ligne plusieurs jours.
7. **Le critère « < 30 o/op suffit » est faux comme critère de décision.**
   - Le plan de données coûterait environ 17 à 24 o/op [estimation] : il passerait le seuil.
   - Mais ce critère ignore le plan de contrôle : O(n) messages par changement de membre en DCGKA, O(log n) à O(n) en BeeKEM, des messages qui dépassent 200 o, et le cumul avec le chiffrement de lien (181 + 28 + 4 = 213 o au palier 1).
   - Il ignore aussi le stockage des clés d'époque, la récupération après partition et les fonctions perdues par les relais.

## 3. Modèle de menace par adversaire

| | Relais curieux (honnête, lit) | Relais compromis (actif) | Nœud capturé (clé de nœud et secrets locaux) | Groupe partitionné |
|---|---|---|---|---|
| **Ce qu'il voit** | Tout : la session Noise ou PSK s'arrête chez lui. Avec un E2E sur le seul contenu, il voit encore nom ou identifiant court, empreinte d'auteur, classe, priorité, HLC, parents et taille [analyse] | Comme le relais curieux | Tout ce qu'il a stocké (journal, dictionnaire M-2) ; en `aead_psk`, tout le trafic enregistré sous les clés PSK connues (pas de FS) ; en E2E, toutes les époques dont il a la clé | Sans objet |
| **Ce qu'il peut faire** | Rien d'actif | Retenir ou retarder sélectivement, par exemple les `Flash` (la garde k = 2 atténue, D-054) ; mentir dans les signes de vie (M-7) ; amplifier des requêtes (M-8) ; rejouer (absorbé par l'idempotence d'`OpId`). **Il ne peut forger** ni opération, ni accusé de garde (signés) | Écrire sous sa clé jusqu'à l'horizon (D-028) ; antidater sous l'horizon ; créer de l'équivoque (M-10) ; injecter au niveau lien en mode PSK ; continuer à recevoir les nouvelles clés E2E jusqu'à son exclusion | La révocation et l'exclusion du groupe ne traversent pas la partition (L-3 point 3). Le nœud capturé reste accepté de l'autre côté. Des rotations PSK divergentes empêchent la reconnexion au niveau lien si la partition dure plus que la fenêtre de 2 à 3 clés actives (D-134) |
| **Ce que v1 protège déjà** | L'intégrité et l'authenticité, par la signature par opération | La non-falsification, la convergence et la garde k | L'horizon de révocation, la détection d'équivoque (T3) et son plafond (T5), le seuil administrateur (D-135) | La convergence à la reconnexion (DAG et CRDT) |
| **Apport de l'E2E sur le contenu** | La confidentialité du contenu seulement | La même ; aucune contre la rétention | **Aucun sur le passé** déjà déchiffrable. La sécurité post-compromission (PCS) ne commence qu'**après** une mise à jour ou une exclusion propagée | Exclusions et mises à jour concurrentes : DCGKA les gère, BeeKEM revendique une « cross-fork security » [publié] ; mais la PCS n'agit pas tant que la partition dure |
| **Apport du chiffrement de lien (D-134)** | **Aucun** | Aucun contre le relais lui-même ; il empêche l'injection par un tiers | Noise : FS pour les sessions passées des autres. PSK : **aucune FS** | Risque de « split » au niveau lien après une rotation PSK |

**Point manquant dans D-134** [analyse] : l'attestation X25519 de 96 o est signée par la clé de nœud. Aucune décision ne dit qu'une session Noise ouverte est **coupée quand cette clé de nœud est révoquée**. Il faudrait un contrôle `Registry::is_authorized` à l'ouverture et à chaque révocation reçue. Je le signale comme point à cadrer en T8.

## 4. Coût complet comparé

| Option | Données (o/op) | Contrôle | CPU | Stockage | Allers-retours | Récupération après partition |
|---|---|---|---|---|---|---|
| **A. v1 décidée** : Ed25519 par op, forme 3, chiffrement de lien | 161 o (`obs` 64 o) ; 97 o de surcoût [mesuré] ; + 25 à 29 o par **trame** (Noise) ou + 24 à 28 / + 42 o (PSK) [dépôt, D-134] | Poignée de main Noise_XX : 3 messages, le 2ᵉ ≈ 192 o avec l'attestation [estimation] | 18,7 µs à la signature, 47 µs à l'ouverture sur PC ; 3 à 15 ms à la vérification sur MCU | Signature conservée par op (D-018) | Noise : 1,5 aller-retour par établissement de lien ; PSK : 0 | Nouvelle poignée de main Noise à chaque `LinkUp` : 3 à 7,5 s pour un aller-retour de 2 à 5 s avant la première trame [estimation] ; la réconciliation reprend sans coût cryptographique supplémentaire |
| **B. Lot par défaut, palier 3** | 36 o/op à N = 10 (lot compressé, 1 000 o) [mesuré] | Aucun | Ouverture d'un lot entier : 2,4 µs/op à N = 50 ; **scellement d'une preuve : 100 à 144 µs** à N = 50 [mesuré] | Preuve par op conservée pour le relais (D-018) | Aucun | Une trame perdue perd **N ops d'un coup** ; une op isolée se renvoie en forme 5 (301 o à N = 10) ou par renvoi du lot entier |
| **B'. Lot sur le palier 2** (256-400 o) | ≈ 3 `obs` de 64 o ≈ 350 o, soit ≈ 117 o/op [estimation] | Aucun | Une vérification pour 3 ops : gain réel sur MCU | Idem | Aucun | Relais vers le palier 1 impossible sans forme 5 ≥ 200 o |
| **C. E2E du contenu, DCGKA** | + AEAD 16 o + époque 1 à 4 o, nonce dérivé de l'`OpId` ou de l'HLC : ≈ 17 à 20 o [estimation] | Par mise à jour, ajout ou exclusion : un secret chiffré par membre, soit O(n). Le protocole prévoit aussi des acquittements de membres [publié pour le O(n) ; **acquittements à confirmer dans le texte**]. À n = 20 et ≈ 80 o par destinataire : ≈ 1,6 Ko par événement, soit plus de 8 trames de 200 o, chacune signée (+64 o) [estimation] | X25519 par destinataire ; sur MCU, quelques ms par multiplication scalaire [non vérifié] | Clés de chaque époque à garder pour déchiffrer l'historique, ce qui contredit la FS | 0 en ligne, mais une livraison causale est exigée (le DAG mx la fournit, en sa faveur) | Le nœud hors ligne doit rejouer tous les messages de contrôle dans l'ordre causal ; sans les clés d'époque, ses données de la période sont illisibles |
| **D. E2E du contenu, BeeKEM** | Idem C | O(log n) dans le cas courant, O(n) au pire [publié, ePrint 2026/1434]. À n = 32, ≈ 5 nœuds × ≈ 96 o ≈ 480 o par mise à jour, plus que 200 o [estimation] | Idem C | Arbre de clés par groupe | Idem C | Idem C ; dégradation au pire cas après forte concurrence (partitions) |
| **E. Chiffrement d'en-tête, enveloppe v2 (D-108)** | Masque nom, priorité et auteur | Idem C ou D | Idem | Idem | Idem | **Les relais ne peuvent plus ordonnancer** (priorité), **ni appliquer `AccessPolicy`** (préfixe, T5), ni l'horizon (auteur + HLC), ni détecter l'équivoque, ni réconcilier (`SyncKey (Hlc, OpId)`) [analyse] |

## 5. Évaluation des propositions

| Proposition | État actuel | Statut | Dépendances | Risques | Prochaine expérience utile |
|---|---|---|---|---|---|
| Ed25519 par op (64 o, « limite mathématique ») | Forme 0 et formes compressées, `verify_strict` une à une (FORMAT §6.4, D-079, D-083) | **Déjà décidé** | — | Coût CPU sur MCU (D-131) | Mesurer µs/vérification sur une cible classe 0 réelle (« profil cible contrainte » prévu en T4, D-131) |
| MAC symétrique à 16 o | Écarté implicitement par D-026 à D-028 | **Incompatible en l'état** | — | Tout membre forge pour tous ; plus d'horizon, plus de preuve d'équivoque, plus d'accusé de garde | Aucune |
| BLS à 48 o, « 20 à 50 fois plus lent » | Absent | **Insuffisamment étayé**, et en conflit avec D-087 (FIPS). Taille correcte pour la variante à signature minimale, clé publique de 96 o [publié partiellement] ; facteur de lenteur non mesuré | — | Hors FIPS ; gain de 16 o seulement | Banc `blst` contre `ed25519-dalek` si le sujet revient |
| Post-quantique hors budget | L-6 close, FORMAT §8 | **Déjà décidé** | — | — | Aucune |
| Amortissement 64/N par lot Merkle | Formes 1, 2, 4, 5 livrées ; « unitaire par défaut tant qu'une mesure ne justifie pas autre chose » (D-018) ; lots au palier ≥ 1 000 o (D-130) | **Déjà décidé** (principe) ; **faisable sous conditions** (politique d'émission sur le palier 3) | `mx-sched` (T5) | Pertes corrélées, `Flash` retardé, preuves coûteuses (100 à 144 µs) | En T5 ou T6 dans `mx-sim` : unitaire contre lot sur le palier 3, à 5-50 % de perte, avec octets par op **livrée** |
| Format v2 « lot-first » (lot de 1 à 12, Merkle) | — | **Incompatible en l'état** comme format (gel `v1-rc`, D-130 ; D-097) ; c'est un réglage d'ordonnanceur | T5 | Relais vers 200 o cassé (forme 5 = 301 o) ; mono-auteur (D-019) ; aucun gain pour un relais | Idem |
| Chiffrement de lien à 3 modes (D-134) | Décidé, non implémenté (pas de crate) | **Déjà décidé** (T8) ; **faisable sous conditions** sur le palier 1 | T8, `Signer` (`mx-ports`, `signer.rs`) | XChaCha ne tient pas en 200 o avec la forme 3 de référence ; PSK sans FS ; révocation non reliée aux sessions | Vérifier en T8 : taille par mode × palier ; coupure de session sur révocation ; split après rotation PSK en `mx-sim` |
| E2E de groupe DCGKA ou BeeKEM dès v1 | Reporté en T15 (D-064, D-108, D-134, M-1) | **Incompatible en l'état** pour v1 ; **à différer** | Enveloppe v2 (D-108), CRDT T4, garde T5, `AccessPolicy` T5 | Perte de la fusion et de la compaction par les relais ; FS contre hors ligne ; plan de contrôle plus grand que 200 o ; maturité (prototype DCGKA « not for production », `p2panda-encryption` en « early research demo » avec messages de contrôle non chiffrés) [publié] | Prototype jetable **hors dépôt** sur `p2panda-encryption` ou BeeKEM : octets de contrôle par événement de groupe, n = 5 à 50 |
| « < 30 o/op suffit pour intégrer l'E2E en v1 » | — | **Insuffisamment étayé** : source absente du LaTeX, critère partiel | — | Accepter l'E2E sur un critère qui omet le contrôle, le palier 1 et les fonctions des relais | Remplacer par un critère de coût complet (§4) mesuré dans `mx-sim` |
| Rotation de clé, révocation, hors ligne | Révocation à horizon (D-028), seuil administrateur (D-135) ; aucune rotation de clé de nœud (révocation définitive, nouvelle clé, D-026) | **Faisable à étudier** pour la rotation PSK et le lien Noise ↔ registre en T8 | T8 | Fenêtre PSK plus courte que la partition, d'où un split | Scénario `mx-sim` : partition de 7 jours avec rotation PSK d'un côté |

## 6. E2E et fusion CRDT : les incompatibilités

[analyse, sur les décisions citées]

1. **Fusion et `Publish`.** Un nœud sans clé de groupe ne peut pas matérialiser l'état CRDT (`mx-crdt`, T4) ni publier à l'hôte. D-069 le note déjà : « un relais stocke et relaie sans lire, mais ne peut plus fusionner le CRDT ».
2. **Recalcul de révocation (D-028).** Retirer les écritures d'un auteur au-delà de son horizon exige de refusionner le contenu. Seuls les membres le peuvent : les gardiens non membres gardent des opérations qu'ils ne savent pas évaluer.
3. **Compaction (L-5).** Les instantanés signés et la purge (T7a) supposent de lire l'état : impossible sur les relais, à concentrer chez les membres.
4. **Ce qui reste possible sans clé** : vérifier la signature (l'`OpId` hache le chiffré), insérer dans le DAG, ordonnancer, réconcilier, garder. **À condition** que nom, priorité, HLC, auteur et parents restent en clair, c'est-à-dire que les métadonnées restent visibles au relais (M-1 n'est couverte que contre l'observateur externe).
5. **FS contre partitions de plusieurs jours** : effacer les clés d'époque rend illisibles les opérations qu'un nœud récupère en retard. Les garder annule la FS et livre l'historique au premier nœud capturé.
6. **Un nouveau membre** ne lit pas l'historique chiffré sous des époques antérieures, sauf instantané rechiffré par un membre. C'est une opération coûteuse en octets, et elle contredit un rattrapage autonome par réconciliation.

## 7. Conflits avec les décisions ou le calendrier

- **Piste 5 « E2E dès la v1 »** contre D-089 (pas de chiffrement dans l'enveloppe v1), D-108 (en-tête en enveloppe v2), D-134 et D-064 (E2E en T15), et le calendrier D-133 (palier MVP sans E2E).
- **Piste 3 « format v2 lot-first »** contre D-130 (gel `v1-rc`, ajustements chirurgicaux seulement ; lots réservés au palier ≥ 1 000-1 200 o), D-018 (unitaire par défaut sauf mesure), D-019 (lot mono-auteur), et B4 (relais forme 3 vers le terrain).
- **« Chiffrement de lien par défaut » dans la propriété 2 du §1.1** : il est conforme à D-134, mais présenté comme acquis alors qu'il n'est **pas implémenté** (pas de crate).
- **Attaque 4 « zéro confiance contredit »** : le dépôt ne revendique « zéro confiance » que « sur le tuyau » (`docs/recherche/pack-business-model-mx.md:22`), pour l'intégrité. `SECURITE.md` M-1 dit explicitement que l'E2E face à un relais compromis est reporté. L'attaque est juste sur la communication, pas sur une contradiction de décision.
- **Écart d'estimation interne** : D-089 et `LIMITES.md` L-2 prévoyaient 9 à 17 o par trame ; D-134 retient 24 à 42 o. Je n'ai trouvé aucune décision qui recalcule l'effet sur le palier 1 (voir §2 point 5).
- **D-134 ne relie pas les sessions Noise à la révocation du registre** (point à cadrer, pas un conflit).

## 8. Questions qui exigent un arbitrage de l'utilisateur

1. **E2E** :
   - (a) maintenir T15 et l'enveloppe v2 ;
   - (b) prototype de mesure hors dépôt avant la revue post-T6 ;
   - (c) rouvrir pour la v1, avec pour conséquences : relais non fusionneurs, enveloppe v2 avant le gel `format-v1.0`, et le palier 1 incompatible avec E2E + lien.
2. **Métadonnées visibles aux relais** : accepter qu'un E2E futur ne chiffre que le contenu, ou exiger un en-tête chiffré, au prix de l'ordonnancement, de l'`AccessPolicy` et de la réconciliation par les relais ?
3. **FS contre rattrapage** : quelle priorité pour les nœuds hors ligne plusieurs jours, garder les clés d'époque ou effacer ?
4. **Palier 1 et chiffrement de lien** : réserver une marge dans le budget (par exemple enveloppe ≤ 168 o), interdire XChaCha au palier 1, ou accepter qu'un lien de 200 o strict porte moins que la forme 3 de référence ?
5. **Lots** : confirmer qu'ils restent une politique d'émission de `mx-sched` sur le palier 3, mesurée en T5 et T6, sans format v2.
6. **T8** : exiger qu'une révocation coupe les sessions Noise de la clé révoquée, et fixer la durée maximale de partition tolérée par la rotation PSK.

## 9. Recommandation

- Garder Ed25519 par opération et le chiffrement de lien de D-134.
- Traiter les lots comme un réglage d'ordonnanceur mesuré sur le palier 3, en T5 ou T6.
- Ajouter au cadrage T8 trois contrôles :
  - la taille par mode et par palier ;
  - la coupure de session sur révocation ;
  - la rotation PSK sous partition.
- Laisser l'E2E de groupe en T15, précédé au plus tôt après T6 d'un prototype jetable mesurant le **coût complet**. Le seuil « < 30 o/op » n'est pas un critère valable.
- Aucune de ces pistes ne demande de toucher au cœur maintenant.

## 10. Hypothèses non vérifiées

- La présence et la taille exacte des acquittements de DCGKA ; l'ordre de grandeur de 80 o par destinataire.
- La taille d'une mise à jour BeeKEM en octets.
- Le facteur de lenteur BLS / Ed25519.
- Le coût X25519 sur MCU.
- Le statut actuel de FIPS 206 (FN-DSA).
- La source du seuil « < 30 o/op » et de « 175k-226k ops/s » du document. Le second correspond à `RESULTATS.md` l. 828 (173 000 à 226 000 ops/s en lot de 50), mais c'est un débit d'insertion sur PC, non transposable.

## 11. Sources

**Dépôt** :
- `docs/FORMAT.md` §3-§10 ;
- `docs/DECISIONS.md` : D-018, D-019, D-026 à D-028, D-054, D-069, D-087, D-089, D-094, D-108, D-130, D-131, D-133, D-134, D-135 ;
- `docs/SECURITE.md` M-1 à M-12 ;
- `docs/LIMITES.md` L-2, L-3, L-5, L-6 ;
- `docs/RESULTATS.md` l. 40-163, 261-305, 823-862 ;
- `docs/recherche/reflexion-post-t3.md` §3.4, §4 B4, B5 ;
- `docs/recherche/pack-business-model-mx.md:22` ;
- `crates/mx-crypto/src/signer.rs`, `crates/mx-registry/src/lib.rs:229-301`.

**Web** :
- [Weidner et al., DCGKA, ePrint 2020/1281](https://eprint.iacr.org/2020/1281) · [PDF CCS 2021](https://www.cl.cam.ac.uk/~arb33/papers/WeidnerEtAl-DecentralisedGroupKeyAgreement-CCS2021.pdf) · [prototype trvedata/key-agreement](https://github.com/trvedata/key-agreement) · [billet de M. Kleppmann](https://martin.kleppmann.com/2021/11/17/decentralized-key-agreement.html)
- [Keyhive, Ink & Switch](https://www.inkandswitch.com/project/keyhive/) · [carnet Keyhive 02](https://www.inkandswitch.com/keyhive/notebook/02/) · [ePrint 2026/1434, BeeKEM](https://eprint.iacr.org/2026/1434) · [CoCoA, ePrint 2022/251](https://eprint.iacr.org/2022/251)
- [`p2panda-encryption` 0.5.1](https://docs.rs/crate/p2panda-encryption/0.5.1) · [NLnet, P2Panda groups](https://nlnet.nl/project/P2Panda-groups/)
- [Chia, choix de BLS](https://www.chia.net/2025/11/25/crypto-signatures-and-why-chia-chose-bls/) · [arXiv 2302.00418](https://arxiv.org/pdf/2302.00418.pdf) · [arXiv 2108.05236](https://arxiv.org/pdf/2108.05236) · [fastcrypto, BLS agrégé](https://mystenlabs.github.io/fastcrypto/benchmarks/criterion/reports/Verify%20batch/BLS12381MinSig_aggregated/64/index.html) · [Medium, « One Signature to Verify Them All »](https://medium.com/coinmonks/one-signature-to-verify-them-all-053db04eb253)
