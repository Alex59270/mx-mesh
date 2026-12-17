# Note N4 — Sécurité Zero Trust, Réalité PQC, Interopérabilité & Positionnement Valeur (`2.1` + `2.2` + `2.3` + `6.1` + `6.2`)

> **Date** : 2026-12-17 · **Commit audité** : `3c51011` (`main`, post-cadrage T4 `D-137` à `D-148`)  
> **Objet** : Audit chiffré et stratégique des axes `2.1` (Post-Quantique), `2.2` (Zero Trust hors ligne), `2.3` (Révocation), `6.1` (Maillage multi-radio) et `6.2` (Interopérabilité) face au code réel (`mx-registry`, `mx-crypto`, `mx-core`), à `docs/FORMAT.md`, `docs/SECURITE.md` et `docs/recherche/pack-business-model-mx.md`.  
> **Portée** : Document d'aide à la décision — **ne décide rien seul** (seules les `D-NNN` dans `docs/DECISIONS.md` font foi).

---

## 1. Micro-levier T5 : expiration optionnelle `expires_at: Option<Hlc>` dans `_mx` (`2.2` / `2.3`)

### 1.1 Constat dans le code réel (`mx-registry` & `FORMAT.md §9`)

Dans `crates/mx-registry/src/lib.rs` (vérifié octet par octet par `crates/mx-registry/tests/registry/vector.rs`) :
- Un enrôlement `_mx` est une opération ordinaire (`classe = State`, `priorité = Flash`, `parents = []` depuis `D-129`, nom `/{théâtre}/_mx/state/key/{empreinte_16_hex}` ≤ 40 o, `MAX_THEATRE_LEN = 8`).
- Son contenu (`enrolment_payload`, l. 409–416) est une map CBOR canonique à **2 entrées** : `{0: 0, 2: target}` (`target: bstr(32)`), encodée en **38 o** (`a2 00 00 02 58 20 <32 o>`).
- Une révocation (`revocation_payload`, l. 423–431) est une map CBOR à **3 entrées** : `{0: 1, 1: horizon, 2: target}`, encodée en **48 o** (`a3 00 01 01 1b <8 o> 02 58 20 <32 o>`).
- `check_content` (l. 357–378) exige `map.len() == 2` pour un enrôlement (`RegistryError::UnknownContent` sinon).
- L'état interne stocke `enrolments: BTreeMap<PublicKey, BTreeSet<(PublicKey, Hlc)>>` (l. 96) ; `merge` (l. 249–271) est une pure union ensembliste CRDT.

### 1.2 Coût exact en octets CBOR

Extension proposée : clé CBOR `3` dans `enrolment_payload` pour `expires_at: Option<Hlc>` (évite toute confusion avec la clé `1` de `horizon`) :

| Champ / Enveloppe | Sans `expires_at` (`None`) | Avec `expires_at: Some(hlc)` (post-1970) | Delta exact |
|---|---|---|---|
| En-tête de map CBOR | `a2` (1 o, map(2)) | `a3` (1 o, map(3)) | **0 o** |
| Clé de map (`0x03`) | absent | `03` (1 o) | **+1 o** |
| Valeur `Hlc` (`uint` > 2³² − 1) | absent | `1b` + 8 o BE (`uint64`) | **+9 o** |
| En-tête `bstr` du `payload` | `58 26` (2 o, 38 o) | `58 30` (2 o, 48 o) | **0 o** |
| **Total contenu `payload`** | **38 o** | **48 o** | **+10 o** |
| Enveloppe Forme 0 (réf. `t1`, `parents=[]`) | **193 o** *(≤ 196 o)* | **203 o** *(> 196 o)* | +10 o |
| Enveloppe Forme 3 nom complet (`t1`, 34 o) | **162 o** | **172 o** *(24 o de marge ≤ 196 o)* | +10 o |
| Enveloppe Forme 3 nom complet max (`MAX_THEATRE_LEN=8`, 40 o) | **168 o** | **178 o** *(18 o de marge ≤ 196 o)* | +10 o |
| Enveloppe Forme 3 nom court (8 o) | **135 o** | **145 o** *(51 o de marge ≤ 196 o)* | +10 o |

**Bilan taille** : **0 o** quand absent (byte-for-byte identique aux vecteurs actuels), **+10 o** quand présent. En Forme 3 (émission nominale), l'enrôlement tient en **172–178 o**, confortablement sous 196 o (`D-047`, `D-130`).

### 1.3 Compatibilité `v1-rc` et règle `is_authorized(author, hlc)`

- **Sur le fil (`mx-core`/`mx-crypto`)** : **100 % compatible** (`payload` opaque). L'introduction en **T5** (en même temps que `AccessPolicy`, `#89`, `#90`) permet de figer définitivement `FORMAT.md §9` avant le tag immuable **`format-v1.0` en T9a** (`D-147`).
- **Règle d'autorisation** : `enrolments` devient `BTreeMap<PublicKey, BTreeSet<(PublicKey, Hlc, Option<Hlc>)>>` (CRDT croissant intact) avec test `expires_at.is_none_or(|exp| hlc <= exp)` :
  1. **Inégalité inclusive `hlc <= exp`** (même convention que `D-028`).
  2. **TTL long obligatoire (semaines/mois, ex. 30–180 j)** : une dérive quartz ±50 ppm sur 60 jours (~4,3 min) est négligeable devant un TTL long, évitant les faux rejets `L-4` des jetons courts.
  3. **Renouvellement sans révocation** : un nouvel enrôlement avec `expires_at` ultérieur prolonge la clé automatiquement (contrairement à une révocation irréversible `D-026`).
  4. **Hygiène, pas substitut à `D-028`** : un attaquant peut antidater sous `expires_at` tant qu'aucune révocation n'est reçue ; `expires_at` borne surtout la durée de vie des clés oubliées et facilite la déclaration de nœud mort en T7a (`N3`).

---

## 2. Tableau quantitatif PQC vs Paliers `mx` (`D-130`) (`2.1`)

Référence : `obs` 64 o en Forme 3 = **161 o** (dont 66 o de signature Ed25519 + 95 o fixes ; enveloppe PQ unitaire estimée = $98 + S$ o). Seuils utiles : Palier 1 = **196 o**, Palier 2 = **396 o**, Palier 3 = **1 196 o** (`D-047`, `D-130`).  
*(Corrige les deux erreurs de `source-veille-deepseek-2026-12-17.md` : ML-KEM-768 pk = **1 184 o**, ML-DSA-44 sig = **2 420 o**.)*

| Algorithme | Usage | Clé pub. (o) | Sig / Chiffré (o) | Enveloppe est. `obs` 64 o | Trames Palier 1 (`200 o`) | Trames Palier 2 (`400 o`) | Trames Palier 3 (`1 200 o`) | Classe 0 sans FPU (`D-131`) | Statut `mx` |
|---|---|---:|---:|---:|---:|---:|---:|---|---|
| **Ed25519 + X25519** *(actuel)* | Sig op (`T1`) + Lien `Noise_XX` (`T8`) | **32** + **32** | **64** *(sig)* ; +25..29 o/trame (`Noise`) | **161 o** *(mesuré T2)* | **1** *(190 o AES-GCM ; XChaCha 204 o dépasse)* | **1** | **1** *(lot N=10 = 1 000 o)* | **Oui** — entiers purs ; 3–15 ms/vérif MCU | **Actif v1** (`D-083`, `D-134`) |
| **FN-DSA-512** *(FIPS 206 draft)* | Signature | **897** | **666** *(jusqu'à 690)* | **764 o** *(enrôl. ~1 660 o)* | **4** *(enrôl. : 9)* | **2** *(enrôl. : 5)* | **1** *(enrôl. : 2)* | **Non / Critique** — FFT `f64` temps constant risqué sans FPU (`L-6`) | **Écarté v1** (`FORMAT §8`) |
| **ML-DSA-44** *(FIPS 204)* | Signature | **1 312** | **2 420** | **2 518 o** *(enrôl. ~3 830 o)* | **13** *(enrôl. : 20)* | **7** *(enrôl. : 10)* | **3** *(enrôl. : 4)* | **NTT entier OK, RAM critique** vs 60–90 Ko Classe 0 | **Candidat v2 lots Merkle** (`FORMAT §8`) |
| **SLH-DSA-128s** *(FIPS 205)* | Signature hachage sans état | **32** | **7 856** | **7 954 o** | **41** *(~64 s à 1 kbit/s !)* | **21** | **7** | **CPU & radio prohibitifs** | **Écarté** |
| **ML-KEM-768** *(FIPS 203, hybride X25519)* | Handshake lien (`mx-crypto-link`) | **1 184** | **1 088** *(0 o/op après handshake)* | **0 o/op** *(handshake ~1 216 + 1 120 o)* | **7 + 6–7** *(ingérable à 30 % perte)* | **4 + 3** | **2 + 1–2** *(1+1 sur MTU 1 500 o)* | **NTT entier OK**, RAM ~10–20 Ko (Palier 3) | **Trait ouvert T8 → T15 Palier 3** (`M-12`) |
| **HSS-LMS / XMSS** *(RFC 8554 / 8391)* | Signature hachage à état | **56 / 64** | **1 116–2 820** | **1 215–2 918 o** | **7 à 15** | **4 à 8** | **2 à 3** | **REJETÉ CRITIQUE** — réutilisation d'état sur crash/clonage brise la sécurité | **Rejeté définitivement** (`FORMAT §8`) |

**Trajectoire pragmatique `v1 → T8 → T15 / v2` :**
1. **v1 (`T1–T9a`)** : cœur 100 % Ed25519 + SHA-256 (`D-087` déjà résistant 128 bits Grover + AES-256/XChaCha20 T8).
2. **T8 (`mx-crypto-link`)** : concevoir un trait de handshake interne ouvert (sans supposer des messages de 32 o / 1 trame) tout en livrant `Noise_XX` / `AEAD-PSK` / `External`, et fermer les 3 angles morts `D-147`.
3. **T15 / v2** : activer l'hybridation `X25519 + ML-KEM-768` sur **Palier 3 (`≥ 1 200 o`)** contre *harvest now, decrypt later* (`M-12`), et n'appliquer `ML-DSA-44` qu'aux **racines de lots Merkle** (amorti sur $N = 50..1\,024$ ops → 2,4–48 o/op).

---

## 3. Cartographie Interopérabilité & Gap Découverte Proximité (`6.1` + `6.2`)

### 3.1 Rejet motivé d'IETF OMP et Matter

- **IETF OMP (`draft-patel-omp-proximity-mesh-00`)** : draft individuel `-00` sans standardisation ni écosystème, qui contredit `mx` sur deux invariants (`D-144` : *mx ne route pas* ; `D-026` : identité ancrée dans `_mx`, non sans registre).
- **Matter** : domotique IPv6/Thread sur secteur. De plus, toute passerelle sémantique qui *re-signe* les données détruit l'authenticité bout-en-bout (`OpId`) et `D-028` : dans `mx`, l'adaptation reste en bordure (`mx-adapter-cot` T9a, JSON/KV T9a, future ABI C/UniFFI). La fédération multi-ancres `_mx` est différée post-T15.

### 3.2 Adaptateur MeshCore (MIT) post-T6 (`D-148`)

- **Choix licence vérifié** : **MeshCore** est sous **MIT** (compatible Apache 2.0), tandis que **Reticulum** porte une licence non-OSI à restrictions d'usage et `reticulum-rs` est en EPL-2.0/GPL-2.0+.
- **Architecture** : implémentation hors cœur de `mx_ports::Transport` au-dessus de l'interface série/compagnon MeshCore. Prototype jetable post-T6 (`D-148`) mesurant en-tête ajouté (`MAX_PATH_SIZE` jusqu'à 64 o), fragmentation sur 161–196 o, taux de livraison et temps d'antenne LoRa EU868 1 % (`L-1`).

### 3.3 Coûts / Bénéfices du gap Découverte Proximité (BLE / Wi-Fi Direct) vs Ditto

- **Diagnostic** : Ditto embarque un multiplexeur zéro-config BLE + Wi-Fi Direct + AWDL + LAN sur smartphones. À T9a, `mx` n'a que UDP/Zenoh sur IP.
- **Placement** : 100 % hors cœur (`mx_ports::Transport` alimentant `LinkUp`/`LinkDown` dans `matrix`), zéro impact `FORMAT.md`. BLE 5 (MTU GATT 247–512 o) colle aux Paliers 1–2 `mx`.
- **Coût élevé** : API fragmentées Android (`WifiP2pManager`/BLE) vs iOS (`CoreBluetooth`/AWDL propriétaire), exige un bridge **UniFFI / C ABI** absent du MVP T9a, et les contacts fugitifs BLE compliquent `Noise_XX` (1,5 RTT) sans `aead_psk`.
- **Porte de décision (`D-143`)** : ne rien coder avant T9a ; poser explicitement la question aux 3–5 opérateurs en entretiens avant T6 pour savoir s'ils opèrent smartphone-à-smartphone sans boîtier/passerelle radio.

---

## 4. Scorecard Proposition de Valeur & Positionnement Open-Core (`mx` vs 4 substituts)

> **Transparence `D-146`** : la colonne `mx` note la **cible MVP Palier 1 (`T9a`)**. Fin T3, seuls ~10/30 sont livrés et prouvés (format, crypto, registre, DAG/sim minimal) ; les notes CRDT et Révocation dépendent de la livraison effective de `T4–T8`.

| Axe (`/5`) | `mx` *(cible T9a)* | `Ditto` | `Zenoh seul` | `Meshtastic + TAKPacket` | `Reticulum` | Justification factuelle |
|---|---:|---:|---:|---:|---:|---|
| **1. Convergence CRDT** | **4** | **5** | **1** | **1** | **1** | `mx` : hybride DAG + OR-Map/OR-Set + RBSR + `redb` (−1 : pas de tx multi-entités, Conflict Inbox différé). Ditto : CRDT DQL très mûr (sans `D-028`). Autres : stateless / pub-sub. |
| **2. Révocation hors ligne** | **5** | **3** | **2** | **1** | **2** | `mx` : registre CRDT, horizon rétroactif `D-028`, seuil `#90`, équivoque `#89`, `AccessPolicy` T5, coupure `Noise` T8. Ditto : boîte noire sans recalcul rétroactif. Meshtastic : PSK vulnérable au vol. |
| **3. Budget ≤ 200 o** | **4** | **1** | **3** | **4** | **4** | `mx` : **161/163 o** Forme 3 mesurés (−1 : Forme 0 > 200 o, XChaCha 204 o, SF12 51 o exclu). Meshtastic : ≤ 225 o. Reticulum : ≤ 500 o. Ditto : conçu Wi-Fi/LAN en MiB. |
| **4. Auditabilité / Déterminisme** | **5** | **1** | **3** | **2** | **3** | `mx` : `no_std`, `forbid(unsafe_code)`, 0 panique, `proptest`, fuzzing, `cargo mutants`, `mx-sim` déterministe + console `#144`. Ditto : binaire fermé. |
| **5. Découverte Mobile** | **1** | **5** | **2** | **4** | **2** | **Angle mort assumé de `mx` en T9a** (IP/LAN uniquement, pas de BLE/Wi-Fi Direct). Ditto : zéro-config complet. Meshtastic : BLE compagnon ATAK mûr. |
| **6. Licence / Souveraineté** | **5** | **1** | **5** | **3** | **2** | `mx` : **Apache 2.0**, Rust pur souverain, voie FIPS/ANSSI (`D-087`). Zenoh : EPL/Apache-2.0. Meshtastic : GPL-3.0. Reticulum : non-OSI à restrictions. Ditto : propriétaire US. |
| **Total (/30)** | **24 / 30** | **16 / 30** | **16 / 30** | **15 / 30** | **14 / 30** | Avantage massif hors découverte mobile, à concrétiser par la livraison `T4–T9a`. |

### Conséquences pour *Why mx* (`D-146`), le modèle Open-Core et les entretiens (`D-143`)

1. **Discours *Why mx* (`D-144`, `D-146`)** : positionner `mx` comme **la brique Apache 2.0 de confiance hors ligne et de convergence CRDT au-dessus des radios/middlewares existants** — jamais comme un remplaçant radio. Ne publier que le livré/mesuré et assumer le `1/5` mobile.
2. **Modèle Open-Core (`pack-business-model-mx.md`)** : cœur + `matrix` + transports de base + `FORMAT.md` en **Apache 2.0** (zéro friction d'adoption) ; monétisation hors cœur sur (a) **console de supervision/rejeu de flotte** (`#144` pro), (b) **plan de contrôle PKI/HSM/gouvernance `AccessPolicy`**, (c) **SDK OEM / UniFFI mobile + proximité BLE/Wi-Fi Direct** (si validé), (d) **qualification FIPS/ANSSI & SLA**.
3. **4 questions décisives pour les entretiens opérateurs (`D-143`)** :
   - Besoin réel d'appairage direct smartphone-à-smartphone BLE/Wi-Fi Direct (déclenche ou écarte l'adaptateur proximité post-T9a) ;
   - Fréquence de perte/vol de terminaux et coût actuel de re-keying PSK (valide `D-028` et `expires_at`) ;
   - Incidents documentés de perte de situation CoT *stateless* après coupure (justifie `mx` face à Meshtastic gratuit) ;
   - MTU réelle terrain (Palier 1 vs 2 vs 3), cible matérielle (Classe 0 vs 1) et contrainte licence GPL-3.0 vs Apache 2.0.
