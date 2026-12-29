#!/usr/bin/env sh
# CI locale : formatage, lints, tests, règle de dépendance, documentation.
# Même séquence que .github/workflows/ci.yml, qui appelle ce script.
# Usage : sh scripts/ci.sh
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

step() {
    printf '\n==> %s\n' "$*"
    "$@"
}

export RUSTDOCFLAGS="-D warnings"

# `mx-transport-zenoh` n'est pas compilé ici : scripts/ci-zenoh.sh le vérifie.
step cargo fmt --all --check
step cargo fmt --manifest-path fuzz/Cargo.toml --all --check
step cargo clippy --workspace --exclude mx-transport-zenoh --all-targets --all-features -- -D warnings
step cargo check -p mx-core -p mx-ports -p mx-crypto -p mx-registry -p mx-dag -p mx-crdt -p mx-metrics -p mx-engine -p mx-crypto-link --no-default-features
step cargo check --manifest-path tools/mesure-alloc/Cargo.toml --locked
step cargo test --manifest-path tools/mesure-alloc/Cargo.toml --locked
# Les tests de la page lancent un Chrome ou un Edge sans fenêtre (tools/mx-console/README.md).
step cargo fmt --manifest-path tools/mx-console/Cargo.toml --check
step cargo clippy --manifest-path tools/mx-console/Cargo.toml --all-targets --locked -- -D warnings
step cargo test --manifest-path tools/mx-console/Cargo.toml --locked
step cargo check --manifest-path fuzz/Cargo.toml --bins --locked
# nextest lance les binaires de test en parallèle, mais pas les tests de documentation.
if command -v cargo-nextest >/dev/null 2>&1; then
    step cargo nextest run --workspace --exclude mx-transport-zenoh --all-features --no-fail-fast
    step cargo test --workspace --exclude mx-transport-zenoh --all-features --doc
else
    step cargo test --workspace --exclude mx-transport-zenoh --all-features
fi
# Le banc d'insertion va au bout : une mesure par cas, temps non jugés.
step env MX_RUNS=1 MX_MEASURES=1 MX_FORM3_MEASURES=1 \
    cargo test --workspace --exclude mx-transport-zenoh --all-features --bench insertion
step cargo run -p xtask -- check-deps
step cargo run -p xtask -- check-core-lints
step cargo run -p xtask -- check-hygiene
step cargo run -p xtask -- check-docs
step cargo doc --workspace --exclude mx-transport-zenoh --no-deps --all-features
step cargo run -p xtask -- stamp-ci

printf '\nCI locale : OK\n'
