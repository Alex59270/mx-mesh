# Plan par tranches

Chaque tranche se termine par : tests verts, `cargo fmt --check` et
`cargo clippy --all-targets -- -D warnings` propres, un commit, un résumé en 5 lignes
(fait / reste / chiffres mesurés / risques / décision à valider), puis un arrêt pour
validation.

| # | Tranche | Livrable | Mesures |
|---|---|---|---|
| 0 | Fondations | `ARCHITECTURE.md`, `DECISIONS.md`, ce plan, squelette du workspace, CI | aucune |
| 1 | Modèle et codec | `mx-model` (`EntityName`, `Hlc`, `Operation`…), `mx-ports`, `mx-codec-cbor` ; vecteurs de référence ; proptest (aller-retour, rejet du non-canonique, monotonie HLC) ; test de règle de dépendance | taille encodée d'une op type |
| 2 | Crypto | `mx-crypto` : identité, signature d'op, lot Merkle, vérification stricte et par lot | µs/op signature et vérification, octets par mode |
| 3 | Journal | `mx-dag` + `mx-store-mem` : insertion causale, têtes, parents manquants ; proptest : même DAG quel que soit l'ordre d'arrivée | ops/s insertion |
| 4 | CRDT | `mx-crdt` : LWW pour `obs`, deltas pour `state` (registre, OR-Set, compteur, map) ; proptest : commutativité, associativité, idempotence | taille des deltas |
| 5 | Priorités et garde | `mx-sched`, `mx-custody`, proposition `AccessPolicy` (Q-1) | délai `Flash` sous saturation `Routine` |
| 6 | Réconciliation et simulateur | `mx-sync`, `mx-transport-sim` (perte, latence, partitions, débit), `mx-sim` (format des scénarios, exécuteur, collecte des mesures ; D-016) | octets et allers-retours pour converger, convergence à 10/30/50 % de perte |
| 7 | Stockage persistant | `mx-store-redb` | débit d'écriture, reprise après crash |
| 8 | Transport Zenoh | `mx-transport-zenoh` | latence et surcoût réels sur boucle locale |
| 9 | Façade et intégration | `matrix`, exemple de bout en bout, `mx-adapter-hydris` (selon Q-2b) | scénario de démonstration |
