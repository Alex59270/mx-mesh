#!/usr/bin/env sh
# Compile le `mx-node` à livrer, pour l'architecture de la machine, dans l'image Debian 12
# « bookworm » (glibc 2.36) : le programme démarre ainsi sur Ubuntu 22.04 et après, ce que
# `verifier-glibc.sh` contrôle. Les chemins des sources et du registre sont remplacés dans le
# programme. Demande Docker.
# Commit : `MX_COMMIT`, sinon le `HEAD` de git. `MX_CONTENEUR` nomme le conteneur, `MX_CIBLE_DOCKER`
# un dossier qui garde la compilation d'un lancement à l'autre.
# Usage : sh scripts/compiler-paquet.sh <dossier de sortie>
set -eu

[ $# -eq 1 ] || { echo "usage : sh scripts/compiler-paquet.sh <dossier de sortie>" >&2; exit 2; }
# rust:1.101.0-slim-bookworm, index des architectures : x86_64 et arm64.
image=rust@sha256:caa025454039d15b7ee1b7b546feda744fd691614fb9a9299c92b33459e0d7de
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
commit=${MX_COMMIT:-$(git -C "$root" rev-parse HEAD)}
cache=${MX_CIBLE_DOCKER:-}
[ -z "$cache" ] || mkdir -p "$cache"

# `ring` compile du C : ses chemins se remplacent par `CFLAGS`.
docker run --rm --name "${MX_CONTENEUR:-mx-paquet-$$}" \
    -v "$root:/compilation:ro" -v "$out:/sortie" ${cache:+-v "$cache:/cible"} \
    -e MX_COMMIT="$commit" -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" \
    -e PROPRIETAIRE="$(id -u):$(id -g)" \
    -e CARGO_TARGET_DIR=/cible \
    -e RUSTFLAGS="--remap-path-prefix=/compilation=/mx --remap-path-prefix=/usr/local/cargo=/cargo" \
    -e CFLAGS="-ffile-prefix-map=/compilation=/mx -ffile-prefix-map=/usr/local/cargo=/cargo" \
    -w /compilation "$image" sh -ceu '
        cargo build --locked --release -p mx-node
        install -m 0755 /cible/release/mx-node /sortie/mx-node
        chown -R "$PROPRIETAIRE" /sortie /cible
    '
echo "$out/mx-node"
