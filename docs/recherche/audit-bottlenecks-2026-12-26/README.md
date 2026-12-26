# Audit des bottlenecks restants et débat contradictoire (2026-12-26)

> **Date** : 2026-12-26. **Base vérifiée** : `3f65b61` (`main`, post-T6a, post-`#443`, `#446`,
> `#452`, `#459`, `#460`).
> **Portée** : document d'audit et de préparation des cadrages. **Il ne décide rien.** Seules les
> décisions `D-NNN` de [`docs/DECISIONS.md`](../../DECISIONS.md) font foi.
> **Consigne pour les agents** : lire uniquement la fiche correspondant à la tranche en cours de
> cadrage (`/grill-with-docs`) ou de revue d'architecture, en complément de
> [`docs/LIMITES.md`](../../LIMITES.md).

## Méthode

Exploration exhaustive des 19 crates, de `tools/mesure-mcu`, `tools/mesure-alloc`, `fuzz/`,
`xtask/` et `.github/workflows/` par 6 sous-agents en lecture seule (Gemini), suivie d'un débat
contradictoire en 2 tours avec Claude Code (`--permission-mode plan`) et d'une vérification directe
dans le code et `docs/RESULTATS.md`.

## Routage : quelle fiche lire à quel moment ?

| Moment du projet | Fiche à lire | Sujets clés |
|---|---|---|
| Cadrage **T6b** & avant campagne Pareto | [`t6b-sync-garde-sim.md`](t6b-sync-garde-sim.md) | `FANOUT` + `extent` + `#404` ; mur `< 200 o` (Vague 1) ; `CustodyAck` adaptatif/groupé ; L-27 & spin-loops ; `Pending.unverified` ; fidélité `mx-sim` & `mx-metrics` |
| Cadrage **T7a** (`mx-store-redb`, purge, `#342`) | [`t7a-store-redb-purge.md`](t7a-store-redb-purge.md) | `#437` avant persistance garde ; `mx-ports::Store` (`insert_batch`, `obs` vs `state`, `contains`/`get_meta`) ; `sync_digest` buckets ; `assume_verified` dans `xtask` ; état au reboot ; coupe causale L-5 ; NOR Flash `#342` |
| Implémentation & relecture **T8** *(cadrage acté D-196 à D-199)* | [`t8-transports-crypto-link.md`](t8-transports-crypto-link.md) | Falaises MTU & `budget_mx_utile` (D-198) ; abonnements exacts Zenoh & runtime `tokio` interne (D-199) ; coupure révocation & 3 clés PSK (D-197) ; `LinkReady` UDP (D-196) |
| Pré-gel **`format-v1.0`** (**T9a**), `matrix` & **T11** | [`t9a-gel-format-v1-et-t11.md`](t9a-gel-format-v1-et-t11.md) | Constantes §11 calibrées pour 200 o (`MAX_CUSTODY_PREFIXES`, `MAX_REQUEST_REFS`, `MAX_COMPOSITE_ITEMS`) ; `MAX_NAME_LEN = 40` ; `matrix` ; scalabilité longue durée (`mx-registry`, `mx-crdt`, lots Forme 1/4) |

## Ce qui est déjà livré ou pris en charge (ne pas dupliquer)

Suite à cet audit et au débat, les points suivants ont déjà été tranchés, livrés ou mis en ticket
au 2026-12-26 :

- **Décisions actées** : **D-194** (contrat classe 0 : 1 copie interne, moteur ≤ 450 Ko avec vraie
  signature, `ed25519/fast` gardé jusqu'à `#283`, 32 Ko pile réservés / pic ≤ 24 Ko), **D-195**
  (propagation `_mx` sur liens stables par relais + `05` périodique corrigé ; relais `Flash`
  réglable par lien, éteint par défaut), et **D-196 à D-199** (cadrage T8 : `mx-transport-udp`,
  `mx-crypto-link`, `budget_mx_utile` / 1 232 o IP, `mx-transport-zenoh` + job CI séparé).
- **Déjà livrés sur `main`** : `#443` (PR `#450`, accusés de garde compacts), `#446` (PR `#451`,
  tri par tas unique), `#459` (PR `#464`, purge `mx-crdt` par `reached`, streaming `key_covered`,
  suppression cellules vides), `#460` (PR `#465`, clé canonique `y < p` sans recompression).
- **Tickets déjà ouverts (chaîne sûreté & quick wins)** : `#453` (`_mx`), `#454` (relais `Flash`),
  `#455` (profondeur CBOR par appelant), `#456` (plafond vérifs par élément/accusé), `#457` (3
  coûts chauds `mx-engine` : filtre `note_equivocation`, curseur fantôme `remaining == 0`,
  `on_frame_sent`), `#458` (fuzz `Engine::handle`), `#461` (`agreement()` `mx-sim`).
- **Piste mesurée et écartée** : `#462` (cache shards `mutants` CI) fermée `NOT_PLANNED` (aucun
  gain net mesuré : rien n'est changé).

## Faux bons plans à ne pas relancer sans nouvelle mesure

Le débat contradictoire a explicitement écarté les pistes suivantes (coût/risque élevé pour un gain
faible ou prématuré) :

1. **Retirer `minicbor` ou réécrire un décodeur CBOR à pile explicite** : borner la profondeur par
   appelant (`#455`) ferme le risque de débordement de pile MCU sans risque de dérive RFC 8949.
2. **Fusionner les 18 `BTreeMap<LinkId, T>` en `LinkState` pour la Flash** : 6 partagent déjà un
   layout `usize` fusionné par `--icf=all` ; ne pas lancer sans prototype mesuré (et l'étude
   `exp/flash-classe0` a déjà chiffré l'alternative tables plates hybrides à −80,5 Ko en réserve).
3. **Retirer `ed25519/fast` avant `#283`** : économise ~38 Ko Flash mais multiplie `sign` par 2,6,
   ralentit `verify` de 7 % et **augmente** la pile de 1,7 Ko (D-194).
4. **Refaire `mx-sched` sans mesure préalable** : la priorité stricte (D-013) et le délai d'au plus
   une trame sur `Flash` (D-169) sont voulus ; ne corriger `debt` ou le packing que si T6b mesure
   un impact réel.
5. **Modifier `Burst::advance_to` dans `mx-transport-sim`** : casserait la reproductibilité exacte
   des graines existantes.
6. **Relever `MAX_NAME_LEN = 40`** : D-125 prévoit déjà un identifiant dérivé de l'UID CoT.
7. **Changer `linked_list_allocator` dans `tools/mesure-mcu` pour le produit** : c'est un harnais
   de mesure (en revanche, en production nRF52840 avec SoftDevice BLE, un intégrateur ne doit pas
   utiliser un allocateur `O(F)` sous `interrupt::free` — à documenter avant `#283`/`#342`).
