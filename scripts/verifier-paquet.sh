#!/usr/bin/env sh
# Contrôle d'un paquet de `mx-node`, sur une liste fermée : quatre fichiers ordinaires, leurs
# noms, leurs modes et leur propriétaire 0/0 ; `LICENSE` identique à celle de ce dépôt ; aucun
# certificat ni clé privée en PEM ; aucun chemin d'une machine de compilation dans le programme.
# Sont cherchés dans le programme : `/home/`, `/Users/`, `/root/`, le dossier personnel, la racine
# de ce dépôt et les dossiers donnés en plus.
# Usage : sh scripts/verifier-paquet.sh <paquet> [dossier absent du programme…]
set -eu
export LC_ALL=C

[ $# -ge 1 ] || { echo "usage : sh scripts/verifier-paquet.sh <paquet> [dossier…]" >&2; exit 2; }
package=$1
shift
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

refuse() {
    echo "paquet refusé : $1" >&2
    failed=1
}
failed=0

# Les noms d'abord : rien n'est extrait avant que la liste soit exactement celle attendue.
if ! tar -tzf "$package" -i >"$work/noms" 2>/dev/null ||
    ! tar -tvzf "$package" -i --numeric-owner >"$work/liste" 2>/dev/null; then
    refuse "$package n'est pas une archive tar.gz lisible"
    exit 1
fi
folder=$(sed -n '1s|/.*||p' "$work/noms")
case "$folder" in
    mx-node-*[!A-Za-z0-9._+-]*) folder= ;;
    mx-node-*) ;;
    *) folder= ;;
esac
[ -n "$folder" ] || { refuse "le dossier du paquet n'est pas mx-node-<version>-<cible>"; exit 1; }
for file in LICENCES-TIERS.txt LICENSE LISEZMOI mx-node; do
    printf '%s/%s\n' "$folder" "$file"
done | sort >"$work/attendus"
sort "$work/noms" >"$work/tries"
comm -23 "$work/tries" "$work/attendus" >"$work/trop"
comm -13 "$work/tries" "$work/attendus" >"$work/manquants"
while IFS= read -r name; do
    refuse "fichier en trop : $name"
done <"$work/trop"
while IFS= read -r name; do
    refuse "fichier manquant : $name"
done <"$work/manquants"

while read -r mode owner size day hour name; do
    case "$name" in
        "$folder/mx-node"*) expected=-rwxr-xr-x ;;
        *) expected=-rw-r--r-- ;;
    esac
    [ "$mode" = "$expected" ] ||
        refuse "$name : $mode au lieu de $expected (ni lien, ni autre mode)"
    [ "$owner" = 0/0 ] || refuse "$name : propriétaire $owner au lieu de 0/0"
done <"$work/liste"
[ "$failed" -eq 0 ] || exit 1

tar -xzf "$package" -C "$work"
cmp -s "$root/LICENSE" "$work/$folder/LICENSE" ||
    refuse "$folder/LICENSE n'est pas la licence de ce dépôt"
for file in LICENCES-TIERS.txt LICENSE LISEZMOI mx-node; do
    if grep -aqE -- '-----BEGIN ([A-Z0-9]+ )*(PRIVATE KEY|CERTIFICATE)-----' "$work/$folder/$file"; then
        refuse "$folder/$file : certificat ou clé privée en PEM"
    fi
done
for path in /home/ /Users/ /root/ "${HOME:-}" "$root" "$@"; do
    # Un dossier vide ou réduit à `/` se trouverait dans tout programme.
    [ "${#path}" -gt 1 ] || continue
    if grep -aqF -- "$path" "$work/$folder/mx-node"; then
        refuse "mx-node : chemin de la machine de compilation : $path"
    fi
done
[ "$failed" -eq 0 ] || exit 1
echo "paquet accepté : $package"
