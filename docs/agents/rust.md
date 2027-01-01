# Règles d'écriture Rust

S'appliquent à tout le code du dépôt. Quand une règle est vérifiée par un lint, le lint fait
foi ; le texte ne sert qu'à en donner la raison. Une exception à un lint s'écrit
`#[expect(lint, reason = "...")]` et le relecteur vérifie la raison dans le code.

Sources : Rust API Guidelines (rust-lang.github.io/api-guidelines), catalogue des lints
Clippy, rustdoc book (« How to write documentation »), Rust Book ch. 9 (erreurs),
A. King, « Parse, don't validate ».

## 1. Commentaires

- Un `///` sur un élément public dit ce que la signature ne dit pas : invariant, unité,
  erreurs renvoyées, cas de panique. S'il n'y a rien de tel, pas de `///`.
- Un `//` explique un *pourquoi* non évident. Rare.
- Interdit : paraphrase du nom ou du code (`/// Contenu de la trame.` sur `bytes`),
  référence D-NNN, ligne « Statut », bandeau `// ----`, justification qui remplace un test.
  Le raisonnement vit dans `docs/DECISIONS.md`, la preuve dans les tests.
- **Un commentaire est une affirmation, jamais une preuve.** Le relecteur lit la logique
  avant les commentaires et vérifie chaque affirmation contre le code. Un commentaire faux,
  périmé, paraphrasant ou servant d'excuse est un problème **important**.

Raison : un commentaire qui justifie le code oriente la relecture (« c'est bon, le
commentaire le dit ») et se périme sans que rien n'échoue.

## 2. Pas de panique dans le cœur

Crates du cœur (`mx-core`, `mx-ports`, `mx-crypto`, `mx-registry` puis les suivants),
hors tests : interdits par lint `deny` :

| Lint Clippy | À la place |
|---|---|
| `unwrap_used`, `expect_used` | `?`, `ok_or(...)`, ou un type qui rend le cas impossible |
| `panic`, `todo`, `unimplemented`, `unreachable` | une variante d'erreur |
| `indexing_slicing` | `get(..)`, motifs de tranche (`let [a, b, c] = ...`), itérateurs |
| `arithmetic_side_effects` | `checked_*`, `saturating_*`, `wrapping_*` explicites |
| `as_conversions` | `From` / `TryFrom` |

Raison : le cœur décode des octets reçus du réseau. Une panique sur une trame hostile
arrête le nœud. Un « ça ne peut pas arriver » doit être porté par les types, pas par un
commentaire à côté d'un `expect`.

## 3. Conception par les types

1. **Parse, don't validate.** Un type qui a un invariant a des champs privés et un
   constructeur faillible (`TryFrom`, `parse`, `new -> Result`). Une valeur invalide ne peut
   pas exister ; le code qui la reçoit ne revérifie pas.
2. **Un newtype par unité ou par sens.** Jamais un `u64` nu dans une API publique pour un
   temps, un identifiant ou une taille qui a un sens propre.
3. **Erreurs** : un `enum` `thiserror` par crate, ou par module quand les erreurs diffèrent
   nettement. Pas de `String`, pas de `Box<dyn Error>` dans une bibliothèque. Chaque variante
   dit ce qui ne va pas et porte la valeur fautive utile au diagnostic.
4. **Nommage (API Guidelines C-CONV)** : `as_` emprunt bon marché, `to_` conversion
   coûteuse, `into_` consomme, `try_` faillible. `#[must_use]` sur les fonctions pures dont
   on peut oublier le résultat (vérifications, calculs).
5. Énumérations publiques susceptibles de grandir : `#[non_exhaustive]`.

## 4. Lints du workspace

Fixés dans `[workspace.lints]` de `Cargo.toml` et `clippy.toml`, `-D warnings` en CI :

- rustc : `unsafe_code = "forbid"`, `unreachable_pub`, `missing_debug_implementations`,
  `unused_qualifications`. Pas de `missing_docs` (il force la paraphrase, §1).
- Clippy : `all`, plus `allow_attributes`, `allow_attributes_without_reason`,
  `cast_possible_truncation`, `dbg_macro`, `exit`, `mem_forget`, `missing_errors_doc`,
  `missing_panics_doc`, `return_self_not_must_use`, `semicolon_if_nothing_returned`,
  `todo`, `unimplemented`. Pas de `pedantic` en bloc : trop de bruit, réécritures mécaniques.
- `clippy.toml` : `ed25519_dalek::verify_batch` interdit partout (vérifier avec `verify_strict`).
- Cargo : `unused_dependencies = "deny"`.
- Crates du cœur : les neuf lints du §2, contrôlés par `xtask check-core-lints` (qui refuse
  aussi tout `allow`/`warn` de ces lints, de `warnings`, `clippy::all` ou `clippy::restriction`).
- Contrôles structurels `xtask` (en CI) :
  - `xtask check-deps` : listes blanches/noires du cœur (sans la feature `batch` de
    `ed25519-dalek`), liste noire de `mx-sim`, classification explicite de tous les crates du
    workspace, et restriction des appelants de `VerifiedOp::assume_verified` (`mx-crypto`,
    `mx-store-redb`, code de test).
  - `xtask check-hygiene` : `[lints] workspace = true` et `#![forbid(unsafe_code)]` partout ;
    interdiction de `std::{fs, net, time, thread, process, env}` dans le cœur et de
    `std::{time, thread, process, net}` dans `mx-sim` (hors tests) ; `OrderHandler` vide sans
    implémentation ; absence de commentaires `D-NNN`, `Statut :` ou bandeaux `// ----` dans
    `crates/` ; absence de `Box<dyn Error>` et de `String` dans les `pub enum *Error` des
    bibliothèques (sauf les exceptions nommées `StoreError::Backend`, `RegistryError::ForeignTheatre`
    et `RegistryError::MismatchedTheatre`).

## 5. Tests qui attrapent vraiment les bogues

- proptest pour les invariants (déjà la règle de `dev-tdd`).
- **Durée** : un test qui enchaîne des graines ou des cas indépendants se découpe en plusieurs
  `#[test]`, ou répartit ses graines sur les cœurs si l'assertion les compare entre elles.
  `scripts/ci.sh` lance les tests avec nextest s'il est installé (`cargo install --locked
  cargo-nextest`), sinon avec `cargo test`, plus lent.
- **Fuzzing** : chaque décodeur d'octets reçus (opération, enveloppe, valeurs génériques,
  lots) a une cible `cargo-fuzz` (toolchain nightly à côté de la stable épinglée, pour le
  fuzzing seulement). Critère : aucune panique après une campagne courte en local.
- **Mutation par PR** : le job `mutants` de la CI lance `cargo mutants --in-diff` sur le
  diff de la PR, limité aux crates mutés (`sh scripts/mutants-diff.sh`, réparti sur 8 jobs) :
  `CORE` plus `mx-store-mem`, `mx-store-redb` et `matrix`, et `mx-node` pour ce job seulement,
  liste unique `cargo run -p xtask -- mutated-packages --diff`. Un mutant survivant fait échouer le
  job. Un mutant
  équivalent s'exclut par une entrée nommée et commentée de `.cargo/mutants.toml`, relue en
  code-review.
- **Mutation** : `cargo mutants` complet sur les crates mutés en fin de tranche
  (`sh scripts/mutants-full.sh [--jobs N] [--output DOSSIER]`, même liste que `mutants-diff.sh`,
  sorties sous `target/mutants-full-<date>/` par défaut). Un crate à la fois ; relancer avec le même
  `--output` reprend après une coupure. Chaque mutant survivant devient une issue (test manquant) ou
  est justifié dans le résumé de tranche. Un dépassement de temps se justifie aussi : boucle sans fin
  créée par le mutant, ou test déjà en échec dans son journal.

## 6. Version de `rustc` et taille en classe 0

`rustc` est fixé à une version exacte : la taille Flash du moteur en dépend. Pour en changer :

1. `channel` dans `rust-toolchain.toml` (les workspaces hors racine le suivent) ;
2. chaque `dtolnay/rust-toolchain@<version>` de `.github/workflows/`
   (`cargo test -p xtask --test ci_toolchain` échoue si l'un diffère) ;
3. `sh scripts/ci.sh`, puis une nouvelle mesure de taille : `sh scripts/mesure-taille-classe0.sh`.
   Reporter dans la PR la taille et la marge, avant et après, sur la même machine.

La nightly de `scripts/fuzz.sh` n'est pas concernée.

La mesure de taille (vraie signature, corpus `12x20` de graine 1, hors corpus) est informative :
au-dessus du plafond écrit dans le script, le job `mesure-taille-classe0` avertit et reste vert.
Jamais à cause de la taille, il échoue si les tests de `mcu-gen` échouent, si le firmware ne se
construit pas, si l'ELF est illisible, ou si le corpus ou la signature y manque. Elle échoue aussi
si l'image embarque un tri de `core`, ou si sa table des symboles ne contient aucune fonction. La
taille dépend aussi de la machine (chemins des sources dans le binaire) : comparer des mesures
faites au même endroit.
