# `xtask`

Outil de développement et de contrôle structurel du workspace **mx** : règles de dépendance du cœur, lints anti-panique, hygiène du code, garde-fous `PreToolUse`, évaluation du niveau de risque et cycle des tampons locaux.

`xtask` vit hors du cœur et hors de l'architecture livrée ; aucun crate du workspace ne dépend de lui. Ses seules dépendances sont `proc-macro2` (`span-locations`), `syn` (`full`, `visit`) et `serde_json`, sous `#![forbid(unsafe_code)]`.

Voir aussi : [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md), [docs/DECISIONS.md](../docs/DECISIONS.md), [docs/agents/rust.md](../docs/agents/rust.md), [GLOSSARY.md](../GLOSSARY.md).

## Inventaire des 9 sous-commandes

| Sous-commande | Usage exact | Rôle |
|---|---|---|
| `check-deps` | `cargo run -p xtask -- check-deps [--manifest-path <Cargo.toml>] [--require-core]` | Contrôle la règle de dépendance du cœur, la liste noire de `mx-sim` et les appelants de `VerifiedOp::assume_verified` |
| `check-core-lints` | `cargo run -p xtask -- check-core-lints [--manifest-path <Cargo.toml>] [--require-core]` | Contrôle le bloc anti-panique dans chaque crate du cœur et l'absence de `allow`/`warn` qui l'affaiblissent |
| `check-hygiene` | `cargo run -p xtask -- check-hygiene [--manifest-path <Cargo.toml>] [--require-core]` | Exécute les 5 contrôles d'hygiène du workspace |
| `guard-hook` | `cargo run -p xtask -- guard-hook` | Hook `PreToolUse` (lit le JSON sur `stdin`, rend la décision JSON sur `stdout`, code de sortie 0) |
| `status` | `cargo run -p xtask -- status` | Affiche la branche, le niveau de risque, l'état des tampons (CI et relecture) et la prochaine action attendue |
| `set-tier` | `cargo run -p xtask -- set-tier <low\|med\|high>` | Monte manuellement le niveau de risque de la branche courante (refuse toute baisse sous le niveau calculé) |
| `stamp-ci` | `cargo run -p xtask -- stamp-ci` | Écrit le tampon CI (`ci-stamp.json`) lié au SHA de `HEAD` et à la propreté de l'arbre |
| `stamp-review` | `cargo run -p xtask -- stamp-review --author <modèle> --reviewer <modèle> --tier <low\|med\|high>` | Écrit le tampon de relecture (`review-stamp.json`) après `APPROUVÉ` |
| `review-pack` | `cargo run -p xtask -- review-pack` | Produit l'en-tête `status` suivi du diff `origin/main...HEAD` (hors `Cargo.lock`) prêt à relire |

Sans `--manifest-path`, `check-deps`, `check-core-lints` et `check-hygiene` inspectent le workspace racine avec `--require-core` activé automatiquement.

## Contrôles structurels (CI)

### 1. `check-deps` (`src/rules.rs`, `src/calls.rs`, `src/metadata.rs`)

Vérifie d'abord la classification exhaustive de tous les membres du workspace entre **`CORE`** (10 crates : `mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-dag`, `mx-crdt`, `mx-sched`, `mx-custody`, `mx-sync`, `mx-engine`) et **`NON_CORE`** (9 crates : `matrix`, `mx-adapter-hydris`, `mx-fec`, `mx-sim`, `mx-store-mem`, `mx-store-redb`, `mx-transport-sim`, `mx-transport-zenoh`, `xtask`), puis applique 4 règles :

1. **Liste blanche des dépendances directes** (normales et de construction) par crate du cœur, incluant le contrôle explicite des features (`ed25519-dalek` doit conserver `default-features = false` et uniquement `fast`, `zeroize`).
2. **Liste blanche des dépendances de test** : `proptest` partout dans le cœur, `criterion` dans `mx-crypto` uniquement.
3. **Liste noire sur l'arbre complet** : interdit `tokio`, `async-std`, `redb`, `sled`, `rocksdb`, `getrandom`, `zenoh*` et `*hydris*` dans tout l'arbre transitif du cœur ; pour `mx-sim`, ajoute l'interdiction de `matrix`, `mx-transport-zenoh`, `mx-store-redb` et `mx-adapter-hydris`.
4. **Restriction de `VerifiedOp::assume_verified`** : appels autorisés uniquement dans `mx-crypto/src` et le code de test (`tests/`, `benches/`, `#[cfg(test)]`, `#[test]`). Dans les crates du cœur, interdit également hors tests tout mécanisme contournant la lecture des sources (`#[path]`, `include!`, cible ou `mod` pointant hors des fichiers contrôlés).

### 2. `check-core-lints` (`src/core_lints.rs`)

Exige dans `src/lib.rs` de chaque crate `CORE` un attribut `#![cfg_attr(not(test), deny(...))]` (ou `forbid`) couvrant les 9 lints anti-panique (`clippy::unwrap_used`, `clippy::expect_used`, `clippy::panic`, `clippy::todo`, `clippy::unimplemented`, `clippy::unreachable`, `clippy::indexing_slicing`, `clippy::arithmetic_side_effects`, `clippy::as_conversions`), et rejette tout `allow`/`warn` sur ces lints ou sur les groupes `warnings`, `clippy::all`, `clippy::restriction` dans `src/` (`#[expect(..., reason = "...")]` reste la seule exception admise).

### 3. Les 5 contrôles de `check-hygiene` (`src/hygiene.rs`)

1. **Lints de workspace et absence d'`unsafe`** : `[lints] workspace = true` dans chaque `Cargo.toml` et `#![forbid(unsafe_code)]` dans chaque racine de crate.
2. **Sans-I/O, sans horloge et sans API système** (dans `src/` hors tests) : interdit `std::{fs, net, time, thread, process, env}` dans le cœur et `std::{time, thread, process, net}` dans `mx-sim`.
3. **Invariant `OrderHandler`** : le trait `OrderHandler` doit rester vide et aucune implémentation (`impl OrderHandler`) ne doit exister dans les crates du dépôt.
4. **Commentaires interdits dans les crates** : rejette dans les `.rs` des crates les références `D-NNN`, les mentions `Statut :` et les bandeaux décoratifs (`----`, `====`, `****`, `____`).
5. **Erreurs typées des bibliothèques** (hors `matrix`, `mx-sim`, `xtask`) : interdit `Box<dyn Error>` / `dyn Error` dans les retours publics et enums `*Error`, ainsi que `String` dans les enums `*Error` (hors exceptions explicites `StoreError::Backend`, `RegistryError::ForeignTheatre` et `RegistryError::MismatchedTheatre`).

## Garde-fou `guard-hook`, niveau de risque et tampons

### Interdits permanents (`src/guard_hook.rs`)

Branché en `PreToolUse` côté Claude Code (`.claude/settings.json`) et Gemini/Antigravity (`.agents/hooks.json`), `guard-hook` détecte automatiquement le format JSON d'entrée et bloque en permanence :

- toute fusion de PR (`gh pr merge`, `gh api .../merge` ou `.../merges`) ;
- tout `git push` vers `main` (explicite, implicite sur branche courante, ou via refspec) ;
- un filet de sécurité lexical sur les commandes combinant `gh` + `*merge*` ou `git` + `push` + `main` ;
- toute écriture ou redirection shell sous `docs/adr/` (les décisions vivent dans [docs/DECISIONS.md](../docs/DECISIONS.md)) ;
- les contournements via wrappers (`env`, `sudo`, `command`, variables d'environnement) ou sous-shells (`sh -c`, `powershell -Command`, etc., jusqu'à profondeur 4).

### Porte optionnelle `XTASK_GATE=1` (`src/gate.rs`)

Lorsque la variable d'environnement `XTASK_GATE=1` est positionnée, `guard-hook` applique en plus la porte brouillon / prêt :

- **`gh pr create`** : exige `--draft`, refuse `--head`, exige le label exact `risk:<niveau>` correspondant à la branche et un tampon CI à jour.
- **`gh pr ready`** (hors `--undo`) : refuse une cible positionnelle, exige un tampon CI à jour, un tampon de relecture à jour de niveau au moins égal au niveau requis, et deux modèles distincts (auteur ≠ relecteur) aux niveaux `med` et `high`.
- **`gh api`** : bloque les contournements de création ou de passage en prête (`POST .../pulls`, mutations GraphQL `createPullRequest` / `markPullRequestReadyForReview`).

### Matrice de niveau de risque et tampons (`src/risk.rs`, `src/stamps.rs`)

| Niveau de risque | Déclencheurs | Relecteur exigé |
|---|---|---|
| `low` | Fichiers sous `docs/` uniquement (hors fichiers `high`), diff ≤ 400 lignes | Rapide |
| `med` | Tout autre fichier hors `CORE` / `high` (ou branche sans diff), diff ≤ 400 lignes | Équilibré, modèle distinct de l'auteur |
| `high` | Tout fichier dans un crate `CORE`, ou fichier sensible (`Cargo.toml`, `.agents/hooks.json`, `.claude/settings.json`, `clippy.toml`, `deny.toml`, `docs/DECISIONS.md`, `docs/ARCHITECTURE.md`, `.github/workflows/*`, `rust-toolchain*`), ou diff > 400 lignes (hors `Cargo.lock`) | Fort, modèle distinct de l'auteur |

L'état local vit dans le dossier git du worktree (`workflow-state.json`, `ci-stamp.json`, `review-stamp.json`). Un tampon est **à jour** uniquement si l'arbre de travail est propre (`git status --porcelain` vide) et que son SHA correspond à `HEAD` ; tout nouveau commit ou modification locale le rend **périmé**.

## Pipeline CI, hook et cycle des tampons

```mermaid
flowchart TD
    subgraph CI["CI locale (scripts/ci.sh ou scripts/ci.ps1)"]
        S1["cargo fmt --check (workspace + fuzz)"] --> S2["cargo clippy --all-targets -D warnings"]
        S2 --> S3["cargo test --workspace --all-features"]
        S3 --> S4["xtask check-deps"]
        S4 --> S5["xtask check-core-lints"]
        S5 --> S6["xtask check-hygiene"]
        S6 --> S7["cargo doc (RUSTDOCFLAGS=-D warnings)"]
        S7 --> S8["xtask stamp-ci → ci-stamp.json"]
    end

    subgraph Review["Cycle de relecture et tampons"]
        S8 --> Pack["xtask review-pack → code-review"]
        Pack -- "APPROUVÉ" --> StampRev["xtask stamp-review → review-stamp.json"]
        StampRev --> Stat["xtask status (niveau + fraîcheur des tampons)"]
    end

    subgraph Hook["PreToolUse (xtask guard-hook)"]
        Tool["Appel outil agent (Write/Edit/Shell)"] --> Perm["Interdits permanents (merge, push main, docs/adr/)"]
        Perm -- "Bloqué" --> Deny["Decision::Deny (JSON)"]
        Perm -- "Autorisé" --> Gate{"XTASK_GATE=1 sur gh pr create / ready / api ?"}
        Gate -- "Non" --> Allow["Decision::Allow (JSON)"]
        Gate -- "Oui" --> CheckStamps["Vérification ci-stamp.json + review-stamp.json + risk:niveau"]
        CheckStamps -- "OK" --> Allow
        CheckStamps -- "Incomplet ou périmé" --> Deny
    end

    Stat -. "PR prête" .-> Tool
```

## Tests

Les 7 suites sous `xtask/tests/` (`check_deps.rs`, `check_core_lints.rs`, `check_hygiene.rs`, `guard_hook.rs`, `gate.rs`, `stamps.rs`, `status.rs`) testent chaque contrôle et chaque cas limite sur des workspaces et dépôts git temporaires.
