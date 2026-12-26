#!/usr/bin/env sh
# Copie les résultats non versionnés d'un worktree (mesures, mutants, journaux) avant sa suppression,
# puis vérifie la copie. Ne supprime rien.
# Usage : sh scripts/archiver-worktree.sh <worktree> <dossier d'archive>
set -eu

[ $# -eq 2 ] || { echo "archiver-worktree : <worktree> <dossier d'archive> attendus" >&2; exit 2; }
tree="$1"
[ -e "$tree/.git" ] || { echo "archiver-worktree : $tree n'est pas un worktree" >&2; exit 2; }
top=$(cd "$tree" && pwd -P)
# Remonte depuis l'archive : `-ef` compare les dossiers eux-mêmes, donc ni la casse ni un lien ne
# trompent le contrôle. Rien n'est créé avant les refus.
parent="$2"
while [ ! -d "$parent" ]; do parent=$(dirname "$parent"); done
parent=$(cd "$parent" && pwd -P)
while :; do
    if [ "$parent" -ef "$top" ]; then
        echo "archiver-worktree : $2 est dans $tree et disparaîtrait avec lui" >&2
        exit 1
    fi
    [ "$parent" != "$(dirname "$parent")" ] || break
    parent=$(dirname "$parent")
done
dest="$2/$(basename "$top")"
[ ! -e "$dest" ] || { echo "archiver-worktree : $dest existe déjà" >&2; exit 1; }

dirty=$(git -C "$tree" status --porcelain)
if [ -n "$dirty" ]; then
    echo "archiver-worktree : modifications non enregistrées dans $tree, ne pas le supprimer :" >&2
    printf '%s\n' "$dirty" >&2
    exit 1
fi

mkdir -p "$dest"
count=0
for item in "$tree"/target/mesures "$tree"/target/mutants-full-* "$tree"/mutants.out \
    "$tree"/target/*.log "$tree"/target/*.txt "$tree"/target/*.md "$tree"/target/*.json \
    "$tree"/target/*.csv; do
    [ -e "$item" ] || continue
    cp -R "$item" "$dest/"
    diff -r "$item" "$dest/$(basename "$item")" >/dev/null || {
        echo "archiver-worktree : copie différente pour $item" >&2
        exit 1
    }
    count=$((count + 1))
done
echo "archiver-worktree : $count élément(s) copiés et vérifiés dans $dest"
