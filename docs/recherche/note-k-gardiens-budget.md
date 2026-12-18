# Note de cadrage — Garde par *k* gardiens et budget de trame de 196 o (P1)

> **Date** : 2026-12-18 · **Base vérifiée** : `origin/main` (`1722324`) · **Décisions liées** : `D-028`, `D-039`, `D-047`, `D-054`, `D-130`, `D-133`, `D-138`, `D-156`  
> **Portée** : note préparatoire au cadrage de la tranche 5 (`mx-custody`). **Ne décide rien seule.**

---

## 1. Clarification mécanique indispensable (correction de la critique externe)

La critique externe suppose qu'une preuve *k*-gardiens devrait embarquer *k* signatures dans une seule trame de 196 o. **Ce n'est pas le modèle de `D-054` ni du port `mx_ports::CustodyPolicy`.**

Dans `D-054` et `crates/mx-ports/src/lib.rs:337` (`on_ack(&mut self, op: &OpId, by: &NodeId)`), **chaque gardien émet son propre accusé de garde signé individuellement** (1 signature Ed25519 = 64 o). Un nœud considère une opération `state` ou `_mx` comme **« sécurisée »** dès qu'il a reçu et vérifié les accusés distincts de **`k` gardiens** (`k = 2` par défaut).

Conséquence : le plafond de **196 o utiles** (`D-047`, palier 1 de `D-130`) ne borne **pas** le nombre de gardiens `k` ; il borne le **nombre d'opérations groupées dans l'accusé d'un gardien** (un accusé par gardien, donc *k* trames d'accusés distinctes sur le réseau pour *k* gardiens).

---

## 2. Combien de gardiens minimum pour que « garanti » ait un sens ?

| Valeur de `k` | Ce que garantit la garde | Défaillance qui fait perdre une `state` / `_mx` |
|---:|---|---|
| **`k = 0`** | Aucune garde (classe `obs`, `D-007`) | Perte du paquet ou du nœud émetteur |
| **`k = 1`** | Tolère la perte de l'émetteur (si l'auteur ne compte pas dans `k`) | Perte simultanée de l'émetteur + du seul gardien (ou gardien capturé/silencieux) |
| **`k = 2`** *(défaut `D-054`)* | Tolère la perte définitive de l'émetteur **et** d'un gardien (ou un gardien défaillant/hostile qui refuse de relayer) | Perte simultanée de l'émetteur et des 2 gardiens |
| **`k = 3`** | Tolère 2 gardiens perdus ou compromis (cohérent avec un quorum byzantin minimal sur 3 gardiens) | Coût radio ×1,5 par rapport à `k = 2` |

- **Point ouvert de `D-054` pour le cadrage T5** : *l'auteur compte-t-il dans `k` ?* Si l'auteur compte dans `k = 2`, il n'y a qu'**1 seul gardien externe** (ce qui retombe sur la vulnérabilité de `k = 1` si ce gardien tombe ou refuse de propager). Pour que « aucun `state` perdu sur perte d'un nœud terrain » et résilience à 1 gardien défaillant tiennent, il faut **`k >= 2` gardiens hors auteur** (ou `k = 2` incluant l'auteur uniquement si l'objectif est la simple tolérance à 1 crash).

---

## 3. Décompte octet par octet d'un accusé de garde signé (Palier 1 vs Paliers 2 et 3)

Un accusé de garde émis par **un** gardien (`D-054` point 1) transporte en CBOR canonique :
- En-tête trame (`frame.rs`, hors budget 196 o : 1 à 4 o) + cadre CBOR accusé (~4 o) ;
- Identifiant du gardien : **4 o** (empreinte 32 bits `D-085`, résolue par `mx-registry`, +2 o en-tête = **6 o**) OU **32 o** (clé publique complète, +2 o = **34 o**) ;
- Horodatage / séquence anti-rejeu éventuel (~5–9 o) ;
- Signature Ed25519 sur contexte dédié (`mx/v1/sig-custody`, `D-039` / `D-054`) : **66 o** (`58 40` + 64 o).
- **Coût fixe d'un accusé signé** : **~80 o** (gardien par empreinte 4 o) à **~108 o** (clé publique complète 32 o).

Espace restant pour désigner les opérations acquittées :

| Format de désignation des opérations | Taille par unité | Capacité Palier 1 (**196 o**) | Capacité Palier 2 (**396 o**) | Capacité Palier 3 (**1 196 o**) | Arbitrage technique |
|---|---:|---:|---:|---:|---|
| **Liste d'`OpId` complets (32 o)** | 34 o | **2 à 3 ops** *(88–116 o restants)* | **8 à 9 ops** | **32 à 33 ops** | Simple, zéro collision, mais très peu groupé au palier 1 (~30–40 o de contrôle/op par gardien) |
| **Liste de préfixes `OpId` (16 o, `D-084`)** | 18 o | **4 à 6 ops** | **16 à 17 ops** | **60 à 62 ops** | Marge collision 128 bits identique aux parents `D-084` ; double la densité au palier 1 |
| **Racine de Merkle (32 o, `D-020`)** | 34 o (fixe) | **1 lot entier (N ops)** | **1 lot entier** | **1 lot entier** | Ne fonctionne que si émetteur et gardien partagent exactement le même lot (utile en rattrapage T6, pas sur ops unitaires isolées) |

**Verdict sur le budget 196 o :**
- **Le budget 196 o tient mécaniquement** (un accusé signé tient confortablement dans 196 o pour `k` quelconque, car chaque gardien signe son propre accusé).
- **En revanche, au palier 1 (`196 o`), le coût de contrôle par opération est élevé** avec `OpId` complets (2–3 ops/accusé → pour `k = 2`, ~2 trames d'accusé pour 2–3 `state`, soit +65 à +100 % de trames). Le groupage en **préfixes de 16 o** (4–6 ops/accusé) et la **racine de lot** (rattrapage palier 3) divisent ce surcoût sans changer le budget de 196 o.

---

## 4. Lien avec la révocation à horizon (`D-028`, `D-138`, `D-156`)

- **Dans le code actuel (T4)** : la révocation livrée (`#233`, `#238`) est **déterministe localement** dès réception de l'opération `_mx`, mais **sa propagation reste *best-effort*** jusqu'à la livraison de `mx-custody` (T5, `k = 2` pour `_mx`, `D-054`) et `mx-sync` (T6). Même après T5/T6, une révocation ne traverse jamais une coupure physique tant qu'aucun contact n'a lieu — ce caractère *best-effort* sous partition est **déjà documenté** dans `docs/LIMITES.md` §L-3 point 3.
- **Vrai écart de récit à surveiller** : tant que `mx-custody` et `mx-sync` ne sont pas livrés, toute formulation présentant la révocation comme « garantie » sur le réseau doit préciser : **convergence garantie à réception (`D-028`), propagation *best-effort* jusqu'à T5 (`mx-custody`) et T6 (`mx-sync`), et toujours bornée par la connectivité physique (`L-3`)**.

---

## 5. Propositions de cadrage pour la tranche 5 (à trancher par l'utilisateur)

1. **Option A (Recommandée) — Conserver le palier 1 (`196 o`) et retenir des accusés individuels groupés par préfixes 16 o (`D-084`) + empreinte gardien 4 o (`D-085`), avec option racine de lot en T6** : 5 à 6 ops/accusé au palier 1, 16–17 au palier 2, zéro changement de `FORMAT.md` §2–§6.
2. **Option B — `OpId` complets 32 o uniquement** : plus simple, mais limité à 2–3 ops/accusé au palier 1 (surcoût radio fort pour `k = 2`).
3. **Option C — Trancher explicitement « auteur hors `k` »** : exiger `k = 2` gardiens **distincts de l'auteur** pour l'état « sécurisé » (sinon un seul gardien hostile/perdu suffit à perdre une `state` ou une révocation `_mx`).
