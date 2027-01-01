#!/usr/bin/env sh
# Paquet à télécharger de `mx-node`, puis `SHA256SUMS` de tous les paquets du dossier de sortie.
# Le programme est pris tel quel (voir `compiler-paquet.sh`) ; le fichier des licences des tiers
# vient de `cargo run -p xtask -- licences`.
# Version : `Cargo.toml`. Commit : `MX_COMMIT`, sinon le `HEAD` de git. Dates : `SOURCE_DATE_EPOCH`,
# sinon celle de ce commit. Demande GNU tar.
# Usage : sh scripts/paquet.sh <programme> <cible> <licences> <dossier de sortie>
set -eu

usage() {
    echo "usage : sh scripts/paquet.sh <programme> <cible> <licences> <dossier de sortie>" >&2
    exit 2
}
[ $# -eq 4 ] || usage
program=$1
target=$2
licences=$3
out=$4
case "$target" in
    "" | *[!A-Za-z0-9_-]*) usage ;;
esac
root=$(cd "$(dirname "$0")/.." && pwd)
for input in "$program" "$licences" "$root/LICENSE"; do
    [ -f "$input" ] || { echo "paquet : $input n'est pas un fichier" >&2; exit 1; }
done

version=$(sed -n '/^\[workspace.package\]/,/^\[workspace.dependencies\]/s/^version *= *"\([0-9A-Za-z.+-]*\)".*/\1/p' "$root/Cargo.toml")
[ -n "$version" ] || { echo "paquet : version absente de Cargo.toml" >&2; exit 1; }
commit=${MX_COMMIT:-$(git -C "$root" rev-parse HEAD 2>/dev/null || true)}
page=https://github.com/Alex59270/mx-mesh/tree/$commit/crates/mx-node
case "$commit" in
    "" | *[!0-9a-f]*)
        commit=inconnu
        page=https://github.com/Alex59270/mx-mesh/tree/main/crates/mx-node
        ;;
esac
epoch=${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct 2>/dev/null || echo 0)}

name=mx-node-$version-$target
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
mkdir "$staging/$name"
cp "$root/LICENSE" "$staging/$name/LICENSE"
cp "$licences" "$staging/$name/LICENCES-TIERS.txt"
cp "$program" "$staging/$name/mx-node"
cat >"$staging/$name/LISEZMOI" <<EOF
mx-node $version ($target)
Commit : $commit

Ceci est une version d'essai. Ne pas compter sur elle pour l'urgence. Un journal écrit par une
version d'essai peut ne pas être relu par une version suivante.

Linux seulement : Ubuntu 22.04, Debian 12 ou plus récent. Pas essayé sur Raspberry Pi.

Mode d'emploi et limites, à lire avant de s'en servir :
$page

Licences : LICENSE (le programme), LICENCES-TIERS.txt (ce qu'il contient d'autrui).
EOF

# Ordre, propriétaire, modes et dates fixés : un même programme donne la même archive.
operation=-cf
for entry in LICENCES-TIERS.txt:0644 LICENSE:0644 LISEZMOI:0644 mx-node:0755; do
    tar "$operation" "$staging/archive.tar" -C "$staging" --format=ustar --owner=0 --group=0 \
        --numeric-owner --mtime="@$epoch" --mode="${entry#*:}" "$name/${entry%:*}"
    operation=-rf
done
mkdir -p "$out"
gzip -n -9 -c "$staging/archive.tar" >"$out/$name.tar.gz"
(cd "$out" && sha256sum mx-node-*.tar.gz >SHA256SUMS)
printf '%s\n' "$out/$name.tar.gz"
