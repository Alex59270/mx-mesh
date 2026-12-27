#!/usr/bin/env sh
# Vérification de `mx-transport-zenoh`, que scripts/ci.sh exclut : lints, tests (doctests compris),
# documentation. Le job `zenoh-check` de .github/workflows/ci.yml appelle ce script.
# Usage : sh scripts/ci-zenoh.sh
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

step cargo clippy -p mx-transport-zenoh --all-targets --all-features -- -D warnings
step cargo test -p mx-transport-zenoh --all-features
step cargo doc -p mx-transport-zenoh --no-deps --all-features

printf '\nCI Zenoh : OK\n'
