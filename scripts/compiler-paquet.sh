#!/usr/bin/env sh
# Compile le `mx-node` à livrer, pour l'architecture de la machine, dans l'image Debian 12
# « bookworm » (glibc 2.36) : le programme démarre ainsi sur Ubuntu 22.04 et après, ce que
# `verifier-glibc.sh` contrôle. Les chemins des sources et du registre sont remplacés dans le
# programme. Demande Docker.
# Écrit aussi `LICENCES-TIERS.txt` (`xtask licences`), depuis la même image : la bibliothèque
# standard dont il recopie les licences est celle qui est liée au programme.
# Commit : `HEAD`, voir `commit-des-sources.sh` pour les refus ; hors d'un dépôt git, refus.
# `MX_CONTENEUR` nomme le conteneur, `MX_CIBLE_DOCKER` un dossier qui garde la compilation d'un
# lancement à l'autre ; dans le dépôt, le mettre sous `target/`.
# Usage : sh scripts/compiler-paquet.sh <dossier de sortie>
set -eu

[ $# -eq 1 ] || { echo "usage : sh scripts/compiler-paquet.sh <dossier de sortie>" >&2; exit 2; }
# rust:1.101.0-slim-bookworm, index des architectures : x86_64 et arm64.
image=rust@sha256:caa025454039d15b7ee1b7b546feda744fd691614fb9a9299c92b33459e0d7de
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
commit=$(sh "$root/scripts/commit-des-sources.sh" \
    "$out/mx-node" "$out/LICENCES-TIERS.txt" "$out"/mx-node-*.tar.gz "$out/SHA256SUMS")
[ -n "$commit" ] || { echo "compilation : $root n'est pas un dépôt git" >&2; exit 1; }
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
        # Le conteneur écrit en `root` : rendre les fichiers, même après un échec.
        mkdir -p /cible
        rendre() {
            chown -R "$PROPRIETAIRE" /cible
            for fichier in /sortie/mx-node /sortie/LICENCES-TIERS.txt; do
                [ ! -e "$fichier" ] || chown "$PROPRIETAIRE" "$fichier"
            done
        }
        trap rendre EXIT
        cargo build --locked --release -p mx-node
        install -m 0755 /cible/release/mx-node /sortie/mx-node
        cible=$(rustc -vV | sed -n "s/^host: //p")
        cargo run --locked -p xtask -- licences --target "$cible" --out /sortie/LICENCES-TIERS.txt
    '
echo "$out/mx-node"
