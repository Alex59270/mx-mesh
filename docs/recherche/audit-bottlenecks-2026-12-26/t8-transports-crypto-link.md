# Fiche T8 : transports réels (`udp`, `zenoh`) et chiffrement de lien (`mx-crypto-link`)

> **Date** : 2026-12-26. **À lire** : à l'implémentation et la relecture de la **Tranche 8**
> (le cadrage T8 a été acté dans **D-196 à D-199** ; cette fiche conserve le tableau des falaises
> MTU et la liste des points de vigilance à contrôler en code et en mesure).
> **Portée** : constats vérifiés ; **ne décide rien** (`docs/DECISIONS.md` fait foi).

## 1. Falaises MTU et propagation de `budget_mx_utile`

Dès que `mx-crypto-link` (D-134) et `mx-transport-zenoh` (D-048, D-058) s'empilent sur le lien,
l'écart entre le MTU réseau et le budget vu par le moteur devient critique :

| Lien / profil | MTU utile | Surcoût crypto (`mx-crypto-link`) | Surcoût transport | `budget_mx_utile` restant | Risque identifié |
|---|---:|---:|---:|---:|---|
| MeshCore (`184 o`) | 184 o | +25–29 o (`Noise_XX`) / +24–42 o (`AEAD-PSK`) | 0 o | **142 – 159 o** | Déjà hors v1 au pire cas (D-180) ; sous 168 o, `CustodyAck` (5 préfixes) et `mx-sync` (`160 o`) sont droppés silencieusement |
| Meshtastic (`233 o`) | 233 o | +29 o (`Noise_XX`) / +42 o (`XChaCha20`) | 0 o | **191 – 204 o** | Sous `XChaCha20`, `191 o < 197 o` (pire cas palier 1) et `< 201 o` (retrait ACL nom complet) |
| LoRaWAN DR4–5 (`242 o`) | 242 o | +42 o (`XChaCha20`) | 0 o | **200 o** | Marge de 3 o seulement (retrait ACL nom complet 201 o casse) |
| Zenoh UDP (`batch_size=214`) | 214 o | +29 o (`Noise_XX`) | +10 à +65 o Zenoh (+28 o UDP/IPv4) | — | Toute trame 200 o chiffrée atteint `239–294 o` côté Zenoh → **100 % fragmentée** si `batch_size` reste calibré sur 214 o |
| **IPv6 MTU min (`1 280 o`)** | 1 232 o (hors IPv6+UDP 48 o) | +25–42 o | +10 à +65 o Zenoh | **1 125 – 1 197 o** | **Palier 3 fixé à `1 200 o` brut fragmente chaque composite pleine** sous IPv6 + AEAD + Zenoh |

- **Règle d'architecture recommandée au cadrage T8** :
  - Exposer le surcoût maximal (ou `max_payload_bytes()`) sur chaque transport et décorateur, afin
    de calculer `budget_mx_utile = MTU_lien − surcoût_transport − surcoût_crypto` au montage
    (`NodeBuilder` / `matrix`) ;
  - Ne pas fixer en dur le Palier 3 avant mesure T8 : poser `budget_mx_utile = 1 232 − surcoûts
    mesurés` pour garantir 0 fragmentation IPv6 ;
  - Refuser au démarrage (`D-046`) tout lien dont la trame chiffrée + en-tête de transport
    dépasserait le MTU sans fragmentation.

## 2. `mx-transport-zenoh` : contraintes mesurées en D-048

L'essai D-048 (`docs/RESULTATS.md:486-586`) impose quatre règles strictes à vérifier dès le cadrage
et les tests T8 :

1. **Abonnements exacts obligatoires** : s'abonner par motif générique (`mx/**`) force Zenoh à
   renvoyer l'expression de clé en texte à chaque paquet (**+29 à +55 o/trame**, soit 39–65 o au
   lieu de 10 o). Déclarer l'expression de clé côté publieur seul ne change rien : c'est
   l'abonnement exact côté récepteur qui active l'identifiant court.
2. **`timestamping` désactivé** (`false`, économie de 11 à 26 o/trame).
3. **`Reliability::BestEffort` + `CongestionControl::Drop` + 1 session par lien** (D-058) : évite
   d'empiler la réémission Zenoh sur `mx-custody` (R-6).
4. **Remontée `Event::LinkReady` (D-193)** : vérifier comment `mx-transport-udp` et
   `mx-transport-zenoh` signalent la libération des octets en vol pour conserver la contre-pression
   par crédit (`#425`).

## 3. `mx-crypto-link` : sécurité & cycle de vie des sessions (D-134, D-147)

- **3 modes opt-out** : `Noise_XX` par défaut (clé X25519 attestée par `Signer`), `AEAD-PSK` 0-RTT
  (AES-256-GCM / XChaCha20 sur MCU), `External` avec `reason` obligatoire.
- **Coupure immédiate à la révocation** : un nœud révoqué dans `Registry` doit voir sa session de
  lien `Noise_XX` coupée sans attendre un timeout ; définir le signal ou le couplage entre `Engine`
  et `mx-crypto-link`.
- **Rotation PSK sous partition** (D-147) : prévoir une fenêtre de chevauchement (clé courante +
  clé précédente) pour ne pas couper un lien qui revient après une partition.
- **Ordre d'empilement avec Zenoh / FEC** : clarifier si `mx-crypto-link` s'applique au-dessus de
  `mx-transport-udp` seul, au-dessus de `mx-transport-zenoh`, ou si Zenoh porte son propre TLS/QUIC
  (avec `External`).

## 4. Isolation `Engine` hors `tokio` et impact CI (`R-13`)

- **Ne jamais bloquer les workers `tokio`** : `Engine::handle()` est synchrone (D-002) et combine
  Ed25519, `recompute` et I/O `redb` (1 à 50+ ms). L'appeler directement sur un thread `tokio`
  gèlerait les keepalives et pings Zenoh. Isoler `Engine` sur un `std::thread` dédié relié aux
  transports asynchrones par canaux bornés (zéro changement dans le cœur).
- **Impact CI (`--workspace --all-features`)** : l'entrée de `zenoh` + `tokio` (~300 crates) dans
  le workspace alourdira fortement `scripts/ci.sh`, `cargo doc` et les 8 shards `mutants`
  (+25–40 min estimées sans cache). Garder `zenoh`/`tokio` strictement confinés à
  `mx-transport-zenoh` (et derrière une feature Cargo de `matrix`, R-13) et vérifier que `#462`
  (cache shards `mutants`) est en place avant l'ajout de `zenoh`.
