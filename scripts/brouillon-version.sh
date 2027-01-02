#!/usr/bin/env sh
# Crée le brouillon d'une version d'essai avec les deux paquets. Ne publie rien et ne crée pas
# d'étiquette : le mainteneur relit le brouillon puis le publie lui-même.
# Refus si une version, même en brouillon, existe déjà sous cette étiquette, ou si un paquet
# manque ou ne correspond pas à sa somme. Demande `gh`, avec le droit d'écrire les versions.
# Usage : sh scripts/brouillon-version.sh <étiquette> <dossier des paquets>
# Le dossier contient `x86_64/` et `aarch64/`, sorties de `paquet.sh`.
set -eu
export LC_ALL=C

[ $# -eq 2 ] || { echo "usage : sh scripts/brouillon-version.sh <étiquette> <dossier>" >&2; exit 2; }
tag=$1
version=${tag#v}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# La liste montre aussi les brouillons à qui peut écrire.
existing=$(gh api --paginate 'repos/{owner}/{repo}/releases' --jq '.[].tag_name') ||
    { echo "brouillon : liste des versions illisible" >&2; exit 1; }
if printf '%s\n' "$existing" | grep -qxF -- "$tag"; then
    echo "brouillon : la version $tag existe déjà" >&2
    exit 1
fi

for arch in x86_64 aarch64; do
    folder=$2/$arch
    file=mx-node-$version-$arch-unknown-linux-gnu.tar.gz
    { [ -f "$folder/$file" ] &&
        (cd "$folder" && sha256sum --status --strict -c SHA256SUMS) &&
        grep "[ *]$file\$" "$folder/SHA256SUMS" >>"$work/SHA256SUMS"; } ||
        { echo "brouillon : paquet $arch absent ou différent de sa somme" >&2; exit 1; }
    cp "$folder/$file" "$work/$file"
done

cat >"$work/notes" <<FIN
Ceci est une version d'essai. Ne pas compter sur elle pour l'urgence. Un journal écrit par une
version d'essai peut ne pas être relu par une version suivante.

Linux seulement : Ubuntu 22.04, Debian 12 ou plus récent. Pas essayé sur Raspberry Pi.

Après téléchargement :

    sha256sum -c --ignore-missing SHA256SUMS

La somme vérifie le téléchargement.
FIN

gh release create "$tag" --draft --prerelease --verify-tag --title "mx-node $version" \
    --notes-file "$work/notes" "$work"/mx-node-*.tar.gz "$work/SHA256SUMS"
