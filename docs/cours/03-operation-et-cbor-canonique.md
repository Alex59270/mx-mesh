# 3. Une seule façon d'écrire une opération : CBOR canonique

## Le problème

Une opération est identifiée par l'**empreinte** de ses octets (chapitre 4). Si deux nœuds
pouvaient encoder la même opération de deux façons (un entier sur 1 ou sur 8 octets, des
clés dans un autre ordre), ils calculeraient deux empreintes différentes : la même écriture
aurait deux identités, et les signatures ne se vérifieraient plus.

Il faut donc **une seule** façon d'écrire chaque opération : une **forme canonique**.

## CBOR, et sa forme canonique

**CBOR** (RFC 8949) est un format binaire compact, cousin binaire de JSON. Sa forme
canonique (« deterministic encoding », §4.2) impose notamment :

- chaque entier et chaque longueur sur le plus petit nombre d'octets possible ;
- pas de longueur « indéfinie » ;
- des clés de map triées et sans doublon.

mx va plus loin : ni nombres à virgule flottante ni *tags* ; profondeur d'imbrication
bornée à 32 (un décodeur récursif ne doit pas déborder sa pile sur une entrée hostile).

**Le décodeur vérifie la canonicité de la façon la plus sûre** : il décode, réencode, et
compare aux octets reçus. Toute différence = rejet.

## L'opération : un tableau de 8 champs

Plutôt qu'une map (clés nommées), l'opération est un **tableau positionnel**, plus court et
sans ambiguïté d'ordre :

```
[ version, nom, parents, hlc, auteur, classe, priorité, contenu ]
   1        "/t1/c42/obs/track/7f3a"  []   …    32 o   0  1   octets
```

Règles portées par le constructeur `Operation::new` (une opération invalide ne peut pas
exister, D-077) :

- les parents sont triés et dédoublonnés ;
- une `obs` n'a jamais de parent (elle est hors du journal causal) ;
- la classe doit concorder avec le troisième segment du nom.

En tranche 2 s'ajoutent : au plus 3 parents (D-091), nom d'au plus 40 octets (D-092).

## Taille : le vrai enjeu

Une `obs` de 64 o fait **206 o** sur le fil en tranche 1, au-dessus des 196 o qui tiennent
dans une trame (`docs/RESULTATS.md`). La tranche 2 garde cette forme canonique pour signer,
mais **compresse le fil** : auteur, parents et nom abrégés, reconstruits par le récepteur
avant vérification (D-081 à D-086 ; décompte dans `docs/LIMITES.md` L-1).

## Dans le code

- `crates/mx-core/src/value.rs` : la valeur CBOR générique et ses règles de canonicité.
- `crates/mx-core/src/operation.rs` : l'opération, `encode`, `decode`.
- `crates/mx-core/src/envelope.rs` : l'enveloppe `[version, forme, …]` qui transporte une
  opération ou un lot avec sa signature.
- Preuves : `crates/mx-core/tests/value.rs` (formes non canoniques refusées),
  `tests/operation.rs` (vecteurs figés octet par octet, aller-retour), cibles de fuzzing
  `fuzz/fuzz_targets/decode_*.rs`.

## Pour aller plus loin

- D-004 (tableau positionnel, `minicbor`), D-021 et D-050 (canonicité, profondeur).
- RFC 8949, §4.2 *Deterministically Encoded CBOR*.
