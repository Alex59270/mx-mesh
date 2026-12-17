# Note N1 — Levier Benchmark DDIL ouvert, Coût de révocation & Simulation (`7.2` + `7.1`)

> **Date** : 2026-12-17 · **Commit audité** : `3c51011` (`main`, post-cadrage T4 `D-137` à `D-148`)  
> **Objet** : Audit du code réel et spécification technique/managériale directement exploitable pour `T4–T6`, `T8` et `T9a`.  
> **Règle de preuve (`D-146`)** : distinction stricte entre **Vérifié/Mesuré**, **Estimé** et **À mesurer / Non livré**.

---

## 1. État réel du code et les 3 trous de mesure

### 1.1 Inventaire vérifié du dépôt

| Composant | État réel (fichiers & symboles vérifiés) | Capacités effectives | Absences critiques pour `7.1`/`7.2` |
|---|---|---|---|
| **`mx-sim`** | `crates/mx-sim/src/lib.rs` (546 l.) : `Simulation`, `TraceEntry` (`Published`, `Sent`, `Lost`, `Delivered`, `Ingested`, `Ticked`), `START` (`l. 21`), `SplitMix64` (`l. 112`). Bancs `benches/insertion.rs` (817 l.), `anomalie.rs` (171 l.). 4 tests intégration (`two_nodes`, `lost_parents`, `name_eviction`, `captured_key`). | Exécuteur déterministe temps virtuel global `now: UnixMillis`, liens `connect`, `write`, `enrol`, `inject`, `tick`, `run_until`, `run_until_idle`. | Pas de lecture TOML (`D-016`/`D-055` en T6), pas d'horloge par nœud (`D-090`/`D-140`), pas de coupure/partition dynamique (`disconnect`), pas de métriques agrégées, aucune méthode `revoke` sur `Simulation`. |
| **`mx-transport-sim`** | `crates/mx-transport-sim/src/lib.rs` (127 l.) : `SimLink`, `LinkParams { latency: Millis, loss: Permille }` (`l. 69-72`), `Sent::{Queued, Lost}`. | Latence fixe et perte uniforme i.i.d. en ‰ via `Random` (`SplitMix64`). | Pas de débit (`rate_bps`), pas de file bornée/congestion, pas de rafales/jitter, pas de liens multiples ni fenêtres de disponibilité (`D-055` T6). |
| **`mx-metrics`** | **Absent du dépôt.** Non présent sous `crates/`, absent de `xtask/src/rules.rs` (`CORE` `l. 8-19` ne liste que 10 crates). | — | Prévu en **T6** (`D-057`, `docs/ARCHITECTURE.md:224`) : aucun compteur octets/classe/lien, réémissions, rejets ou file. |
| **`mx-engine`** | `crates/mx-engine/src/engine.rs` (803 l.), `frame.rs` (225 l.), `pending.rs` (591 l.), `emission.rs` (107 l.). `Engine<S, G>` (`l. 254-264`), `EngineConfig` (`l. 74-91`), `DEFAULT_PARENTS_RETRY_LIMIT = 3` (`l. 62`). | `handle(Event)` synchrone ; compteurs exposés : `next_deadline()`, `abandoned()`, `evicted()`, `deactivated()`, `equivocations(&PublicKey)` (`l. 296-325`). Opérations `_mx` validées par `stage_registry` (`l. 758-766`) puis `self.registry.apply` (`l. 372, 719`). | **Pas de `revoke()` / recalcul CRDT** (`mx-crdt/src/lib.rs` = squelette 19 l.) ; **`answer()` (`l. 484-510`) et `name_reply()` (`l. 512-532`) ne vérifient pas `registry.is_authorized`** (trou `D-138`) ; aucun compteur octets ni anomalie HLC (`D-137`) ; `emission.rs` n'émet jamais les formes lot 1 et 4 (`D-147` T6). |
| **`mx-store-mem` & `mx-registry`** | `crates/mx-store-mem/src/lib.rs` (238 l.), `crates/mx-registry/src/lib.rs` (462 l.). | Index `ops_by_prefix`, `entity_ops`, `entities_by_author` (`D-129`) ; `Registry::{validate, apply, merge, is_authorized, revocation}`. | `MemStore::heads` (`l. 118-127`) reste en **$O(K)$** par entité (filtre linéaire de `state_ops` contre `cited`, à corriger avant mesures T4 per `D-140`) ; `insert` détruit l'`obs` précédente (`l. 80`). |
| **`docs/RESULTATS.md`** | 1 147 l. + scripts `scripts/mesures-tranche-{1..3}.sh`, `mesures-etude-hlc.sh`, `pin-windows.ps1` (`0x5555`). | Mesures T1, T2 (`161 o` `obs`, `163 o` `state2`), essai Zenoh `D-048` (`+10` à `+65 o`), étude HLC `D-090` (1 000 graines), T3 + PR #225 (`17.4–18.4k` ops/s unitaire, `175k–232k` lot N=50, forme 3 store 10k `60.30 us` multi-entités vs `305.80 us` mono-entité). | Aucune mesure multi-nœuds bout en bout, aucune mesure réseau avec perte/partition, aucune mesure de révocation ou CRDT. |

### 1.2 Les 3 trous de mesure précis

1. **Coût de révocation `D-028` non instrumenté** : aucun banc ne mesure le coût CPU du recalcul DAG/CRDT à la baisse d'horizon, le surcoût filaire des trames `_mx` (`parents = []`, ~174 o estimés en forme 3 par `D-129`), ni le délai/taux d'arrêt du relais `answer` (`D-138`).
2. **Délai de reconvergence `t_converge` et efficacité filaire sous perte/partition absents** : sans `mx-metrics`, `mx-sched` (T5), `mx-custody` (T5), `mx-sync` (T6) et extension de `mx-transport-sim` (`rate_bps`, fenêtres `D-055`), il est impossible de mesurer `t_converge` (p50/p99) ou le ratio octets utiles / transmis sur la grille 5–50 % (`D-060`, `D-067`).
3. **Absence de comparatifs chiffrés face aux substituts (`L-9`, `D-143`, `D-146`)** : aucune trace comparative reproductible face à Meshtastic + TAKPacket-SDK (51 fixtures CoT publiques à rejouer en T9a) ou Zenoh seul sous coupure.

---

## 2. Spécification du protocole de benchmark DDIL ouvert `mx-bench-ddil` (T4–T6)

### 2.1 Métriques phares, formules exactes et unités

Toutes les campagnes multi-nœuds utilisent **$\ge 30$ graines** déterministes (`SplitMix64` / `rand_chacha`, `D-140`) et rapportent **médiane (`p50`) et `p99`** (`CLAUDE.md` §7), en profil release épinglé (`pin-windows.ps1` ou Linux isolé).

#### (a) Coût de révocation rétroactive `D-028` (T4 puis T6)

1. **Temps de recalcul DAG/CRDT local ($T_{\text{recalc}}$, en $\mu\text{s}$ et $\text{ms}$, `p50`/`p99`)** :
   Mesuré sur journaux pré-remplis de $N \in \{10^3, 10^4, 10^5\}$ opérations et fraction révoquée $\alpha \in \{1\%, 10\%, 50\%\}$ des écritures d'un auteur $a$ (sur classe 2 hôte et profil classe 0 `D-131`/`D-142` à cache LRU minimal) :
   $$T_{\text{recalc}}(N, \alpha) = T_{\text{index}}(a) + \sum_{e \in E_a} T_{\text{rebuild}}\!\left(e,\, \text{ops}(e) \setminus \{o \mid \text{author}(o)=a \land \text{hlc}(o) > h_{\text{rev}}\}\right)$$
   où $E_a$ est obtenu via `Store::entities_by_author(&a)` (`D-129`). Mesure complémentaire en `T4` : écart maximal de latence de `Engine::handle` pour décider si le recalcul étalé sur `Tick` (`D-138`) est nécessaire en classe 0.

2. **Coût filaire `_mx` et économie de relais ($B_{\_mx}$, $\sigma_{\_mx}$, $B_{\text{évités}}$, en octets et %)** :
   - $B_{\_mx}^{\text{unit}}$ : taille exacte sur le fil de l'enveloppe de révocation `/{theatre}/_mx/state/key/{fp16}` (`parents = []`, `D-098`, `D-129`) en forme 0 (canonique) et forme 3 (compressée) — **à vérifier < 196 o**.
   - Part de contrôle révocation : $\sigma_{\_mx} = \frac{\sum_{\text{tx} \in \text{Sent}(\_mx)} |\text{frame}|}{\sum_{\text{tx} \in \text{Sent}} |\text{frame}|} \times 100\ (\%)$.
   - Octets économisés par le filtre `answer` (`D-138`) vs témoin sans filtre : $B_{\text{évités}} = \sum_{o \in \text{replied\_without\_filter} \cap \text{revoked}} |\text{frame}(o)|$.

3. **Temps d'arrêt du relais `answer` ($\Delta t_{\text{stop}}$, en $\text{ms}$) et taux de fuite ($\rho_{\text{leak}}$, en %)** :
   Soit $t_{\text{emit}}$ l'instant virtuel d'écriture `_mx` de la révocation par l'administrateur, et $t_{\text{admit}}(v)$ l'instant où le nœud relais $v$ admet la révocation (`Ingestion::Inserted` sous `_mx`).
   - Délai de propagation de coupure : $\Delta t_{\text{stop}}(v) = t_{\text{admit}}(v) - t_{\text{emit}}$ (`p50`/`p99` sur tous $v \in V \setminus \{\text{admin}\}$).
   - **Invariant dur `D-138`** : après $t_{\text{admit}}(v)$, le nombre d'opérations $o$ invalidées par $h_{\text{rev}}$ émises par $v$ dans `answer` (ou tout autre chemin de relais/réconciliation) doit vérifier $\rho_{\text{leak}} = \frac{N_{\text{relayed\_after\_admit}}}{N_{\text{requests}}} = 0\%$.

#### (b) Délai de reconvergence `t_converge` et efficacité filaire (T6)

1. **Délai total de reconvergence ($t_{\text{converge}}$, en $\text{ms}$ ou $\text{s}$, `p50`/`p99`)** :
   Sur l'ensemble des nœuds vivants $V_{\text{alive}}$ et l'ensemble des entités actives $E_{\text{active}}$, après fin de perturbation $t_{\text{heal}}$ (fin de partition ou fin de rafale ; sous perte continue, $t_{\text{ref}} = t_{\text{last\_write}}$) :
   $$t_{\text{converge}} = \max_{v \in V_{\text{alive}}} \left( \inf \{ t \ge t_{\text{ref}} \mid \forall u, v \in V_{\text{alive}},\, \forall e \in E_{\text{active}} : \text{State}_u(e, t) = \text{State}_v(e, t) \land \text{Heads}_u(e, t) = \text{Heads}_v(e, t) \} \right) - t_{\text{ref}}$$
   où $\text{State}_v(e, t)$ exclut toute opération révoquée au-delà de $h_{\text{rev}}$ (`D-028`) et vaut $\bot$ pour une `obs` retirée sans valeur (`D-138`).

2. **Ratio octets utiles / octets transmis ($\eta_{\text{wire}}$, sans dimension / %)** :
   $$\eta_{\text{wire}} = \frac{\sum_{o \in W_{\text{honest}} \cap \text{Converged}} |\text{payload}(o)|}{\sum_{f \in \text{TraceEntry::Sent}} |\text{frame}(f)|} \quad\text{et}\quad \eta_{\text{goodput\_net}} = \frac{\sum |\text{payload}(o)|}{\sum_{f \in \text{Sent}} (|\text{frame}(f)| + H_{\text{transport}})}$$
   Décomposition obligatoire du dénominateur dans `mx-metrics` (`D-057`) :
   $$B_{\text{Sent}} = B_{\text{payload}} + B_{\text{overhead\_v1}} + B_{\text{ctrl\_sync}} + B_{\text{ctrl\_parents}} + B_{\text{ctrl\_custody}} + B_{\text{ctrl\_mx}} + B_{\text{retransmit\_or\_dup}}$$
   Permet de trancher automatiquement le critère conditionnel **FEC `D-067`** : $\frac{B_{\text{retransmit\_or\_dup}}}{B_{\text{payload}}} > 0{,}50$ à $30\%$ de perte, ou taux de convergence $< 100\%$ à $50\%$ de perte.

3. **Proxy énergétique (`5.1`, en T6)** : par nœud $v$, couple $(B_{\text{TX}}(v)\ [\text{o}],\ N_{\text{verify\_strict}}(v)\ [\text{appels}])$ permettant d'estimer le temps d'antenne LoRa et le budget CPU Classe 0 (`D-131`).

---

### 2.2 Quatre scénarios TOML standards reproductibles (format `mx-sim` T6)

Emplacement cible : `crates/mx-sim/scenarios/bench/` (conformes `D-016`, `D-055`, `D-136`). Schéma commun étendant `mx-transport-sim` (`rate_bps`, `queue_bytes`, `windows`, `clock_drift_ppm` par nœud) :

| ID Scénario | Topologie & Liens | Perturbation / Charge | Métriques phares extraites |
|---|---|---|---|
| **`S1-partition-10m-1kbps.toml`** | 5 nœuds (1 admin/base, 1 relais, 3 terrain), maillage partiel, liens **1 000 bit/s**, `frame_bytes = 200` (Palier 1), latence `150 ms`, dérives horloge `±20 ppm` (`D-137`, `L-4`). | Partition complète entre `{base, relais}` et `{3 terrain}` pendant **600 000 ms (10 min)** ; écritures `obs` (0,1 Hz) + `state` (OR-map) des deux côtés. | `t_converge` (p50/p99), $\eta_{\text{wire}}$, taux de faux rejets `obs` vs `0` faux rejet `state` (`D-137`), octets `mx-sync` vs `NaiveHeads` (`D-056`). |
| **`S2-perte-30pct-burst.toml`** | 5 nœuds, 1 lien **10 000 bit/s**, `frame_bytes = 200`, grille perte moyenne **5 / 10 / 20 / 30 / 50 %** avec modèle rafales (*burst* ON/OFF 2 s / 6 s pour 30 % effectif). | Charge mixte : flux `Routine` saturant (85 % du débit) + `Immediate` + rafale `Flash` (10 alertes). `parents_retry_limit = 8` (`D-141`). | `t_converge` (p50/p99), $\eta_{\text{wire}}$, part de réémissions $B_{\text{retransmit}}/B_{\text{payload}}$ (seuil FEC `D-067`), délai `Flash` sur 1 lien. |
| **`S3-compromission-revocation.toml`** | 5 nœuds (1 admin, 1 relais, 3 honnêtes dont 1 clé capturée), liens **2 400 bit/s**, perte 10 %, `frame_bytes = 200`. | Phase 1 : écritures honnêtes ; Phase 2 : partition + $M \in \{50, 500\}$ écritures malveillantes (`obs`, `state`, équivoques `#89`) ; Phase 3 : admin émet révocation `_mx` ($h_{\text{rev}}$) et reconnexion. | $T_{\text{recalc}}$ (p50/p99), $B_{\_mx}$, $\Delta t_{\text{stop}}$ de `answer`, $\rho_{\text{leak}}$ (= 0 %, `D-138`), retrait effectif des `obs`/`state` post-horizon. |
| **`S4-perte-noeud-custody.toml`** | 5 nœuds (2 gardiens statiques `k=2`, 3 terrain), 2 liens hétérogènes par paire (`1 000 bit/s` + `50 000 bit/s`, fenêtres `D-055` ON 30 s / OFF 90 s). | Nœud terrain 4 écrit 20 `state`, atteint la sécurisation $k \in \{1, 2, 3\}$ (`D-054`), puis crash définitif (`kill` permanent avant reconnexion globale). | Taux de perte `state` après sécurisation (**0 % attendu**), surcoût octets des accusés `mx-custody` signés selon $k$, `t_converge`, proxy énergie $(B_{\text{TX}}, N_{\text{verify}})$. |

Exemple de descripteur TOML normalisé (`S1-partition-10m-1kbps.toml`, schéma T6 proposé) :

```toml
[simulation]
name = "S1-partition-10m-1kbps"
theatre = "t1"
seeds = { start = 1, count = 30 }
duration_ms = 900_000 # 15 min (2 min nominal + 10 min coupure + 3 min reconvergence)

[engine_defaults]
frame_budget = 200
max_drift_obs_ms = 600_000 # D-137
max_clock_pull_ms = 5_000  # D-137
parents_retry_limit = 8    # D-141

[[nodes]]
id = 0
role = "administrator"
clock_drift_ppm = 0

[[nodes]]
id = 1
role = "relay"
clock_drift_ppm = 15

[[nodes]]
id = 2
role = "field"
clock_drift_ppm = -20

[[links]]
a = 0
b = 1
rate_bps = 1000
latency_ms = 150
loss_permille = 0
windows = [{ start_ms = 0, end_ms = 900_000 }]

[[links]]
a = 1
b = 2
rate_bps = 1000
latency_ms = 150
loss_permille = 50
# Coupure de 10 min : [120_000, 720_000)
windows = [
  { start_ms = 0, end_ms = 120_000 },
  { start_ms = 720_000, end_ms = 900_000 },
]

[[workloads]]
node = 2
entity = "/t1/c42/state/track/n2"
class = "state"
priority = "Immediate"
payload_bytes = 32
interval_ms = 15_000
start_ms = 10_000
end_ms = 700_000

[metrics]
collect = ["t_converge", "eta_wire", "sync_bytes_vs_naive", "hlc_false_rejects", "tx_bytes", "ed25519_verifs"]
```

---

## 3. Matrice comparative factuelle (ce que MX peut prouver face aux substituts)

Légende : **`[M]`** = Mesuré/Vérifié dans le dépôt ou doc officielle · **`[E]`** = Estimé / déduit · **`[ÀM]`** = À mesurer (`T4–T9a`).

| Critère | `mx` (état T3 → cible T6/T9a) | `Meshtastic` + `TAKPacket-SDK` | `Ditto` | `Zenoh` seul | `iroh-docs` (Willow) | `Reticulum` / `reticulum-rs` |
|---|---|---|---|---|---|---|
| **Licence** | **Apache-2.0** `[M]` (`Cargo.toml:11`) | **GPL-3.0** (`TAKPacket-SDK` / plugin ATAK) `[M]` | **Propriétaire / Commercial** `[M]` (`LIMITES.md:506`) | **EPL-2.0 / Apache-2.0** `[M]` | **Apache-2.0 / MIT** `[M]` | **Reticulum License** (restrictions d'usage) / **EPL-2.0 ou GPL-2.0+** (`reticulum-rs`) `[M]` (`etude-faisabilite-t4/README.md §I`) |
| **Budget trame / surcoût filaire** | **161 o** (`obs` 64 o) / **163 o** (`state2` 32 o) ; surcoût **97 o / 131 o** `[M]` (`RESULTATS.md:288,300`). Lots N=10 : **36 o/op** (`obs`) `[M]` | MTU **225 o** SDK (`233 o` LoRa Meshtastic) ; pire cas CoT **193 o** `[M]` (médiane 93 o non confirmée sur la page SDK `[M]`) | Document max **5 MiB** (pas de format trame 200 o) `[M]` (`N1:188`) | **+10 à +65 o** (+28 o UDP/IPv4 = **38–93 o**) `[M]` (`RESULTATS.md:488-493`) ; aucune auth/sig par op | QUIC/IP requis (**> 1 200 o** MTU IP, lourd sur 1 kbit/s) `[E]` | Paquets **≤ 500 o** (MTU Reticulum) `[M]` ; pas de compression CRDT/DAG |
| **Convergence après coupure longue** | `OR-map`/`OR-set` + DAG + RBSR `mx-sync` (`T4/T6`) `[ÀM]` ; HLC sans plafond sur `state`/`_mx` (`D-137`) `[M]` | **Aucune** (stateless, perte si hors portée) `[M]` (`D-144`) | **Oui** (CRDT P2P BLE/Wi-Fi Aware/IP) `[M]` | **Non** (pub/sub temps réel ; stockage/query sans CRDT ni DAG) `[M]` | **Oui** (RBSR / Willow, horodatage auteur) `[M]` | **Non** (transport/routage DTN LXMF sans CRDT d'état) `[M]` |
| **Confiance & révocation hors ligne** | Ed25519 `verify_strict` par op (`18,5 µs` sig / `50,9 µs` vérif `[M]`) + horizon rétroactif `D-028` + seuil `#90` `[ÀM]` | Chiffrement canal PSK / PKC point-à-point ; **pas de révocation rétroactive D-028** `[M]` | ACL / certificats fermés (boîte noire) `[M]` | Auth/ACL par **session/lien** seulement, **0 sig par op** `[M]` (`LIMITES.md:507`) | Entrées signées, capacités **à expiration** (pas d'horizon rétroactif `D-028`) `[M]` (`LIMITES.md:503`) | Identité cryptographique par nœud/lien, **pas de registre à horizon D-028** `[M]` |
| **Chiffrement lien / E2E** | Lien `mx-crypto-link` en **T8** (`Noise_XX` +25–29 o, `AEAD-PSK` +24–28 o `[E]`, `D-134`) ; E2E en **T15** | AES-256 CTR / PKC natif `[M]` | TLS / BLE chiffré natif `[M]` | TLS / QUIC / ACL `[M]` | QUIC (TLS 1.3) natif `[M]` | Chiffrement bout-en-bout / lien natif (`X25519`/`Ed25519`/Fernet) `[M]` |
| **Déterminisme & rejouabilité** | Cœur `no_std` sans-IO + `mx-sim` trace par graine `[M]` ; `t_converge` & `T_recalc` `[ÀM]` | Aucun simulateur protocole déterministe unifié par graine | Fermé, non auditable `[M]` | Async `tokio` non déterministe par défaut `[M]` | Async `tokio` / iroh `[M]` | Async / threads Python ou Rust `[M]` |
| **Comparatif direct à produire (`D-143`/`D-146`)** | — | **51 fixtures CoT** publiques dans encodeur `mx` (`T9a`) `[ÀM]` + scénario coupure 10 min CoT nu vs `mx` | Différenciateur : **auditable + Apache-2.0 + coût `D-028`** | `mx` au-dessus de Zenoh (`D-058`) vs Zenoh seul sur `S1` | `mx-sync` RBSR sur trame 200 o vs QUIC 1 200 o à 1 kbit/s `[ÀM]` | Prototype hors-IP **MeshCore (MIT)** post-T6 (`D-148`) `[ÀM]` |

---

## 4. Évaluation ciblée de `turmoil` en T8

### 4.1 Frontière exacte : ce que `mx-sim` couvre vs ne couvre pas

- **Couvert par `mx-sim` (cœur synchrone sans-IO)** : machine à états `mx-engine`, causalité `mx-dag`, fusion `mx-crdt`, registre `mx-registry`, ordonnancement `mx-sched`, garde `mx-custody`, réconciliation `mx-sync`, horloges virtuelles `UnixMillis`, pertes/latence/fenêtres `mx-transport-sim`.
- **Non couvert par `mx-sim` (couche I/O & async T8–T9a)** :
  1. **Boucle async de `matrix` (`Node::run().await`, `INTEGRATION.md:191-195`)** et adaptateur **`mx-transport-zenoh`** (runtime `tokio`, sessions UDP/TCP/QUIC, reconnexions, backpressure asynchrone).
  2. **Coupure de session `Noise_XX` à la révocation (`D-147`) et rotation PSK sous partition dans `mx-crypto-link`** : entrelacements temporels entre le handshake 1,5-RTT, des datagrammes en vol, une révocation `_mx` arrivant sur un autre lien, et la fermeture effective du canal `Transport` / session.
  3. **Sockets et temporisations `mx-transport-udp`** — **point architectural critique vérifié dans `docs/ARCHITECTURE.md:228`** : `mx-transport-udp` est explicitement prévu **« minimal sans `tokio` (Palier 1 MVP, D-133) »**. Or `turmoil` ne simule que `tokio::net::{UdpSocket, TcpListener, TcpStream}` et le temps `tokio` sur un exécuteur mono-thread à graine.
     - Conséquence directe : `turmoil` couvre nativement **`mx-transport-zenoh`**, **`matrix` (mode B `node.run().await`)** et tout wrapper async de `mx-crypto-link`, **mais ne couvre pas un `mx-transport-udp` purement `std::net`** sans abstraction de socket ou adaptateur async dédié.

### 4.2 Compatibilité `xtask` (`xtask/src/rules.rs`)

Vérifié dans `xtask/src/rules.rs` :
- `blacklisted` (`l. 80-86`) interdit `tokio` dans l'arbre normal/build des 10 crates `CORE` (`l. 8-19`), et `sim_blacklisted` (`l. 89-95`) interdit `tokio`, `matrix`, `mx-transport-zenoh` dans `mx-sim`.
- En revanche, `matrix`, `mx-transport-zenoh`, et les futurs `mx-transport-udp` / `mx-crypto-link` appartiennent à `NON_CORE` (`l. 22-32`). Ajouter `turmoil` en **`[dev-dependencies]`** de `matrix` (et/ou `mx-crypto-link` sous feature de test) ne déclenche **aucune violation** de `xtask check-deps` ni `check-core-lints`.

### 4.3 Effort estimé et verdict Go / No-Go

| Option | Périmètre | Effort estimé | Risque | Verdict |
|---|---|---|---|---|
| **Option A (Recommandée)** : `turmoil` en `[dev-dependencies]` de `matrix` (+ feature test sur `mx-crypto-link` si async) | Tests déterministes à graine de `Node::run().await`, coupure `Noise_XX` à la révocation (`D-147`), rotation PSK sous partition, reconnexion `mx-transport-zenoh` | **3 à 5 jours-homme** (~450–700 lignes : abstraction `NetSocket` ou pont UDP mock dans `matrix`, 4–6 scénarios `turmoil`) | Faible ; dépendance confinée aux `dev-dependencies` hors cœur (`D-035`) | **GO conditionnel en T8** |
| **Option B (Écartée)** : convertir `mx-transport-udp` en `tokio` pour utiliser `turmoil::net::UdpSocket` | `mx-transport-udp` | +2–3 j et casse « sans `tokio` » (`ARCHITECTURE.md:228`, `INTEGRATION.md:38`) | Tire `tokio` pour un client qui veut le mode A sans runtime | **NO-GO** |
| **Option C (Complément T8)** : double synchrone `LoopbackDatagram` / trait socket minimal dans `mx-transport-udp` | Tests déterministes de `mx-transport-udp` + `mx-crypto-link` en mode A (`node.step(now)`) | **1 à 1,5 jour-homme** (~150–250 lignes dans `mx-transport-udp`) | Nul ; 100 % cohérent `D-133` sans `tokio` | **GO en T8** |

**Recommandation finale `turmoil` (T8)** : **GO ciblé** uniquement en `dev-dependency` dans `matrix` (et `mx-transport-zenoh` si ses sockets sont mockables/encapsulés) pour éprouver les entrelacements async `D-147` (`Noise_XX` + révocation + boucle `Node::run()`), combiné à un **double de socket synchrone** dans `mx-transport-udp` pour garder ce dernier sans `tokio`. **NO-GO absolu** dans `mx-sim` et les crates du cœur.

---

## 5. Plan d'action chiffré par tranche et risques

| Tranche | Livrables `7.2` + `7.1` | Effort estimé | Critère de sortie chiffré |
|---|---|---|---|
| **T4** *(en cours)* | 1. Corriger `MemStore::heads` en $O(1)$/`O(heads)` (`D-140`).<br>2. Implémenter filtre `answer` (`D-138`) + recalcul `mx-crdt` (`D-028`).<br>3. Ajouter micro-banc `crates/mx-sim/benches/revocation.rs` mesurant $T_{\text{recalc}}(1\text{k}/10\text{k}/100\text{k},\, \alpha)$, $B_{\_mx}$, $B_{\text{évités}}$, $\rho_{\text{leak}} = 0\%$. | **2–3 j** (~350 l. banc + tests) | `RESULTATS.md` complété : $T_{\text{recalc}}$ p50/p99 hôte + classe 0 (`D-142`), $\rho_{\text{leak}} = 0\%$, taille `_mx` < 196 o vérifiée. |
| **T6** | 1. Créer `mx-metrics` (`D-057`, décomposition $B_{\text{Sent}}$, $\eta_{\text{wire}}$, proxy énergie `5.1` TX + `verify_strict`).<br>2. Étendre `mx-transport-sim` (`rate_bps`, file, burst, multi-liens, fenêtres `D-055`) et `mx-sim` (horloges par nœud, lecture TOML, `disconnect`, export NDJSON `#144` Phase 1).<br>3. Livrer les **4 scénarios TOML** `S1`–`S4` dans `crates/mx-sim/scenarios/bench/` sur 30 graines. | **6–8 j** (~1 200 l. dont `mx-metrics` + extension `mx-sim` + 4 TOML) | `RESULTATS.md` : `t_converge` p50/p99, $\eta_{\text{wire}}$, RBSR vs `NaiveHeads` (`D-056`), décision FEC `D-067`, comparatif `S1` Zenoh/horloge. |
| **T8** | 1. Double synchrone `mx-transport-udp` (test `mx-crypto-link` 3 modes sans `tokio`).<br>2. Évaluation + suite `turmoil` (`[dev-dependencies]` de `matrix`) : coupure session `Noise_XX` à la révocation (`D-147`), rotation PSK sous partition, boucle `Node::run().await`. | **4–5 j** (~600 l. tests) | Zéro fuite de trame après révocation sur session `Noise_XX` établie sous 100 graines `turmoil` ; surcoût réel mesuré par palier/mode. |
| **T9a** | 1. Rejouer les **51 fixtures publiques CoT** (`TAKPacket-SDK`) dans l'encodeur `mx` (`mx-adapter-cot`, tailles réelles Palier 1 vs 2).<br>2. Exporter automatiquement le rapport `mx-bench-ddil` (`--format json/md`) depuis la console `#144` Phase 2 sur le banc Docker 5 nœuds (proxy chaos UDP, `D-136`) : CoT nu vs CoT+`mx` sur `S1`. | **3–4 j** (~400 l.) | Tableau comparatif factuel `mx` vs `Meshtastic/TAK` publié dans `RESULTATS.md`, conforme `D-146`. |

### Risques et limites méthodologiques à verrouiller

1. **Artefact de mesure `MemStore::heads`** (`RESULTATS.md:1058-1062`) : sans index incrémental des têtes avant les mesures T4 (`D-140`), tout banc `T_recalc` sur une entité unique sera faussé d'un facteur $\times 5+$ par le filtrage linéaire de `heads`.
2. **Bruit CPU et affinité hybride (`RESULTATS.md:240-247, 869-881`)** : les micro-bancs `T_recalc` doivent rester épinglés (`pin-windows.ps1` `0x5555`) sur 5 graines avec contrôle témoin `anomalie` pour éviter les marches x5 sur cœurs E.
3. **Écart `mx-sim` vs réseau réel (`D-059`, T13)** : `mx-transport-sim` ne modélise ni la contention MAC radio (CSMA/LoRa 1 % duty-cycle) ni la latence disque `redb` (`R-11`) ; les chiffres T6 doivent être qualifiés « simulation déterministe » jusqu'au recalage Docker T9a / `bench/` T13.
4. **Hétérogénéité Zenoh / `turmoil`** : `zenoh` 1.10 possède sa propre gestion de transport interne (`tokio` + sockets) ; si `mx-transport-zenoh` ne permet pas d'injecter un transport/socket mock compatible `turmoil`, le périmètre `turmoil` T8 devra se limiter au chemin `matrix` + `mx-crypto-link` + pont UDP async de test (ce qui couvre déjà l'essentiel de `D-147`).
5. **Hygiène commerciale (`D-143`, `D-146`)** : aucune comparaison concurrentielle ne doit extrapoler des métriques non mesurées sur le code livré ; publier les scripts/TOML `mx-bench-ddil` dès T6 garantit la reproductibilité externe sans surpromesse.
