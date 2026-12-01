# Cours : les technologies de mx

Suite de [COMPRENDRE.md](../../COMPRENDRE.md). Chaque chapitre explique une technologie, puis
montre où elle vit dans le code et quels tests la prouvent. Le cours vulgarise ; il ne
décide rien : en cas d'écart, `docs/DECISIONS.md` et le code font foi.

| # | Chapitre | Technologie | Code |
|---|---|---|---|
| 1 | [Un cœur sans fils](01-architecture-hexagonale.md) | architecture hexagonale, ports | `mx-ports` |
| 2 | [Une horloge qui ne ment pas trop](02-hlc.md) | HLC | `mx-core/src/hlc.rs` |
| 3 | [Une seule façon d'écrire une opération](03-operation-et-cbor-canonique.md) | CBOR canonique | `mx-core/src/operation.rs`, `value.rs` |
| 4 | [Empreinte, signature, arbre de Merkle](04-signature-empreinte-merkle.md) | hachage, Ed25519, Merkle | `mx-crypto` |

Chapitres à écrire quand le code existera : journal causal (DAG, tranche 3), CRDT
(tranche 4), priorités et garde (tranche 5), réconciliation par plages et simulation
déterministe (tranche 6), fuzzing et tests de mutation.

## Carte des crates

La règle d'écriture du code (`docs/agents/rust.md` §1) interdit les bandeaux d'état dans
les sources : l'état de chaque crate vit ici.

| Crate | Rôle | État | Tranche |
|---|---|---|---|
| `mx-core` | types, noms, HLC, forme canonique | implémenté | 1, 2 |
| `mx-crypto` | empreinte, signature, Merkle, lots | implémenté | 1, 2 |
| `mx-registry` | clés autorisées, révocation | implémenté | 1 |
| `mx-ports` | contrats (traits) du cœur | contrats seuls | 0, 1 |
| `mx-dag` | journal causal par entité | squelette | 3 |
| `mx-store-mem` | `Store` en mémoire | squelette | 3 |
| `mx-engine` | machine à états du nœud | squelette | 3 |
| `mx-crdt` | fusion sans conflit | squelette | 4 |
| `mx-sched` | priorités, choix du lien | squelette | 5, 11 |
| `mx-custody` | garde par k gardiens | squelette | 5 à 7 |
| `mx-sync` | réconciliation par plages | squelette | 6 |
| `mx-transport-sim` | transport simulé | squelette | 6 |
| `mx-sim` | simulateur déterministe | squelette | 6 |
| `mx-store-redb` | `Store` persistant | squelette | 7 |
| `mx-transport-zenoh` | transport Zenoh | squelette | 8 |
| `matrix` | façade : configuration, assemblage | squelette | 9 |
| `mx-adapter-hydris` | intégration HYDRIS | squelette | 9 |
| `mx-fec` | correction d'erreurs (conditionnelle) | squelette | 10 |

Tranche 11 : `mx-link` (supervision des liens), pas encore créé.

## Tenue

Mis à jour en fin de tranche (étape 9 du cycle, `CLAUDE.md`) : carte des crates, chapitre
de chaque technologie livrée.
