# Fiche T8 : transports réels (`udp`, `zenoh`) et chiffrement de lien (`mx-crypto-link`)

> **Date** : 2026-12-26. **À lire** : à l'implémentation et la relecture de la **Tranche 8**
> (le cadrage T8 est acté dans **D-196 à D-199** ; cette fiche rassemble le tableau des falaises
> MTU et les points de vigilance à contrôler en code et en mesure).
> **Portée** : constats vérifiés ; **ne décide rien** (`docs/DECISIONS.md` fait foi).

## 1. Falaises MTU et contrôle de `budget_mx_utile` (D-198)

D-198 fixe `budget_mx_utile = MTU_lien − en-têtes de transport − surcoût de chiffrement`, calculé
à l'ouverture du lien et transmis au moteur, avec **refus d'ouvrir le lien sous 200 o** quel que
soit le mode, et **1 232 o** par défaut sur IP (IPv6 MTU `1 280 − 48`). Le tableau ci-dessous
résume les cas limites à vérifier lors des mesures T8 :

| Lien / profil | MTU utile | Surcoût crypto (`mx-crypto-link`) | Surcoût transport | `budget_mx_utile` restant | Comportement attendu (D-198) |
|---|---:|---:|---:|---:|---|
| MeshCore (`184 o`) | 184 o | +25–29 o (`Noise_XX`) / +24–42 o (`AEAD-PSK`) | 0 o | **142 – 159 o** | **Refusé à l'ouverture (< 200 o)** ; reste hors périmètre v1 (D-180, D-198) |
| Meshtastic (`233 o`) | 233 o | +29 o (`Noise_XX`) / +42 o (`XChaCha20`) | 0 o | **191 – 204 o** | Passe sous `Noise_XX` (`204 o`) ; **refusé à l'ouverture** sous `XChaCha20` (`191 o < 200 o`) |
| LoRaWAN DR4–5 (`242 o`) | 242 o | +42 o (`XChaCha20`) | 0 o | **200 o** | Juste au seuil de 200 o (un retrait ACL nom complet à 201 o ne tient pas) |
| Zenoh UDP (`batch_size=214`) | 214 o | +29 o (`Noise_XX`) | +10 à +65 o Zenoh (+28 o UDP/IPv4) | — | Toute trame 200 o chiffrée atteint `239–294 o` côté Zenoh → `batch_size` doit suivre le MTU réel |
| **IPv6 MTU min (`1 280 o`)** | 1 232 o (hors IPv6+UDP 48 o) | +25–42 o | +10 à +65 o Zenoh | **1 125 – 1 197 o** | Tient sur UDP + `Noise_XX` (`~1 207 o`) ; sous Zenoh, budget utile ramené sous 1 200 o sans fragmentation IPv6 |

- **Point de contrôle `LinkReady` (D-198)** : les octets rendus par `Event::LinkReady` doivent être
  ceux des trames `mx` **surcoûts déduits**, sinon le crédit d'octets en vol du moteur (D-193)
  dérive.

## 2. Points de vigilance `mx-transport-udp` et `mx-transport-zenoh` (D-196, D-199)

1. **`mx-transport-udp` (D-196)** : une instance et une socket synchrone non bloquante par lien,
   sans `tokio`. Si un débit est déclaré, un seau à jetons rend les octets par `LinkReady` (sinon
   `link_credit_frames = None`). Vérifier que les datagrammes d'une source inconnue sont ignorés et
   comptés.
2. **Abonnements exacts Zenoh (D-048, D-199)** : une expression de clé exacte, courte et neutre par
   lien (sans nom d'entité, jamais de motif `**` qui ajoute +29 à +55 o/trame selon `RESULTATS.md`).
3. **Réglages Zenoh (D-048, D-058, D-199)** : `timestamping` désactivé (économie de 11 à
   26 o/trame), `Reliability::BestEffort`, `CongestionControl::Drop`, une session par lien,
   **priorité Zenoh unique** (ne pas exposer les `Flash`, M-1), et **multilink désactivé et non
   compilé**.

## 3. Points de vigilance `mx-crypto-link` (D-134, D-147, D-197, D-199)

- **Empilement (D-199)** : `mx-crypto-link` enveloppe `mx-transport-zenoh` comme
  `mx-transport-udp` (`External` avec `reason` reste utilisable si Zenoh tourne en TLS/QUIC).
- **Coupure immédiate à la révocation (D-197)** : `mx-engine` expose une lecture d'autorisation et
  l'appelant ferme la session et émet `LinkDown` sans attendre un timeout.
- **Rotation AEAD-PSK sous partition (D-197)** : au plus **3 clés actives** simultanément
  (tolérance de 2 rotations manquées). En AES-GCM, ne jamais réutiliser un nonce après restauration
  d'une ancienne sauvegarde.
- **Impact Flash classe 0 (D-194, D-197)** : la marge sous les 450 Ko de D-194 est d'environ 7 Ko
  après `#446` ; le coût Flash de `mx-crypto-link` sur Cortex-M4F doit être mesuré en fin de T8.

## 4. Runtime `tokio` interne et séparation CI (D-199)

- **Isolation `Engine` (D-199)** : `mx-transport-zenoh` porte son propre runtime `tokio` interne
  relié au moteur synchrone par deux files bornées (file pleine = trame perdue et comptée).
  `Engine` ne tourne jamais sur un thread `tokio`, et `tokio` n'apparaît pas dans l'API publique.
- **CI (D-199)** : `scripts/ci.sh` exclut `mx-transport-zenoh` (qui reste dans le workspace) ; un
  job CI dédié le vérifie quand une PR touche ce crate, `mx-ports`, `mx-core` ou `Cargo.lock` (et
  toujours sur `main`). Les jobs `mutants` (limités au cœur et à `mx-store-mem`) ne compilent pas
  Zenoh. En T9a, veiller à ce que les features par défaut de `matrix` ne ramènent pas Zenoh dans le
  build par défaut.
