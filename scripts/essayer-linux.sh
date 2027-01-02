#!/usr/bin/env sh
# Le programme livré crée un essai puis le contrôle sur les plus anciens Linux annoncés
# (Ubuntu 22.04, Debian 12) ; sur Ubuntu 20.04, sous le plancher, il ne doit pas démarrer.
# Demande Docker ; sans émulateur, l'architecture est celle de la machine.
# Usage : sh scripts/essayer-linux.sh <programme>
set -eu

[ $# -eq 1 ] || { echo "usage : sh scripts/essayer-linux.sh <programme>" >&2; exit 2; }
[ -x "$1" ] || { echo "essai : $1 n'est pas un programme" >&2; exit 1; }
program=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")

run() {
    docker run --rm --name "${MX_CONTENEUR:-mx-paquet-$$}" --network none \
        -v "$program:/mx-node:ro" "$1" sh -c \
        '/mx-node create /tmp/essai t1 c1 && /mx-node check /tmp/essai/a/node.toml' 2>&1
}

for image in \
    ubuntu@sha256:f8094bc50f643efc04935a4bc01e4050c7e117cfaefc6653c8215aa876f7762f \
    debian@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c; do
    echo "== $image"
    run "$image" || { echo "essai : échec sur $image" >&2; exit 1; }
done

# ubuntu:20.04
old=ubuntu@sha256:8feb4d8ca5354def3d8fce243717141ce31e2c428701f6682bd2fafe15388214
echo "== $old (sous le plancher : l'échec est attendu)"
if output=$(run "$old"); then
    printf '%s\n' "$output"
    echo "essai : le programme démarre sur Ubuntu 20.04, le plancher annoncé est à revoir" >&2
    exit 1
fi
printf '%s\n' "$output"
case "$output" in
    *GLIBC_*) ;;
    *) echo "essai : échec sur Ubuntu 20.04 pour une autre raison que la glibc" >&2; exit 1 ;;
esac
