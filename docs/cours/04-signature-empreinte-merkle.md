# 4. Empreinte, signature, arbre de Merkle

## L'empreinte (OpId)

Une **fonction de hachage** transforme n'importe quelles données en 32 octets ; changer un
seul bit de l'entrée change toute la sortie, et on ne sait pas fabriquer deux entrées de
même empreinte.

L'**OpId** est l'empreinte de la forme canonique de l'opération (chapitre 3). Il n'est
**jamais transmis** : chaque nœud le recalcule. Un identifiant transmis pourrait mentir ;
un identifiant recalculé, non.

**Séparation de domaine** : on hache avec un contexte différent selon l'usage
(`mx/v1/op-id`, `mx/v1/merkle-leaf`, `mx/v1/merkle-node`). Une empreinte calculée pour un
usage ne peut pas être rejouée comme une empreinte d'un autre usage.

Fonction utilisée : BLAKE3 en tranche 1 ; **SHA-256** à partir de la tranche 2 (D-087), pour
rester dans les référentiels de type FIPS. Même taille, donc aucun coût sur le fil.

## La signature Ed25519

Chaque auteur a une paire de clés : la **clé privée** signe, la **clé publique** (32 o)
vérifie. Une signature Ed25519 fait 64 o.

mx signe `"mx/v1/sig-op" ‖ OpId`. Vérifier prouve deux choses : l'opération n'a pas été
modifiée, et elle vient bien du détenteur de la clé.

**`verify_strict`** : la vérification rejette aussi les clés « faibles » et certaines
signatures malléables que d'autres bibliothèques acceptent. Les bibliothèques Ed25519 ne
s'accordent pas toutes sur ces cas limites (*Taming the many EdDSAs*, 2020) : mx écrit sa
règle dans la spécification et la teste avec les vecteurs de l'errata de la RFC 8032
(D-083). mx n'utilise pas la vérification groupée (`verify_batch`), qui ne fait pas ces
contrôles (D-079).

## Le lot et l'arbre de Merkle

64 o de signature, c'est un tiers d'une trame. Pour N opérations d'un même auteur, on peut
signer **une seule fois** la racine d'un **arbre de Merkle** :

```
                 racine  ← signée une fois : "mx/v1/sig-batch-root" ‖ N ‖ racine
                /      \
             h(AB)     h(CD)          nœud  = H("merkle-node", gauche ‖ droite)
             /  \       /  \
           A    B     C    D          feuille = H("merkle-leaf", OpId)
```

Pour prouver qu'une opération C fait partie du lot sans renvoyer tout le lot, il suffit de
ses **frères** sur le chemin (D, puis h(AB)) : c'est la **preuve d'inclusion**. Elle permet
de relayer une opération seule sans la signer à nouveau.

**Détail qui compte** : avec un nombre impair de feuilles, mx suit la RFC 9162 (découpage à
la plus grande puissance de 2 inférieure à N) au lieu de **dupliquer** la dernière feuille.
La duplication, utilisée par Bitcoin, permettait de fabriquer deux lots différents de même
racine (CVE-2012-2459).

## Dans le code

- `crates/mx-crypto/src/unit.rs` : `op_id`, `seal` (signer), `open` (vérifier, rend un
  `VerifiedOp`), `open_all`.
- `crates/mx-crypto/src/batch.rs` : `seal_batch`, `open_batch` (de 1 à 1 024 opérations, un
  seul auteur, sans doublon).
- `crates/mx-crypto/src/merkle.rs` : arbre, chemins, recalcul de la racine depuis une preuve.
- `crates/mx-crypto/src/signer.rs` : `Ed25519Signer`, construit depuis une graine (aucun aléa
  dans le cœur).
- Preuves : `crates/mx-crypto/tests/` — vecteurs RFC 8032 (`signer.rs`), vecteurs de lots
  (`batch_vectors.rs`), altérations détectées (`batch.rs`), clés faibles et signatures
  malléables refusées (`open.rs`, `open_all.rs`).

## Pour aller plus loin

- D-005 (OpId recalculé), D-018 (trois formes de signature), D-020 (Merkle RFC 9162), D-087.
- RFC 8032 (EdDSA), RFC 9162 §2.1 (arbre de Merkle).
