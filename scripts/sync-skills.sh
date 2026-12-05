#!/usr/bin/env sh
# Copie dans .claude/skills/ les skills du plugin mattpocock-skills que le plugin réserve au
# lancement manuel (`disable-model-invocation: true`), en retirant cette ligne, pour que tout
# agent du dépôt puisse les appeler. Les décisions restent à l'utilisateur (CLAUDE.md).
# À relancer après une mise à jour du plugin, puis relire le diff avant de commiter.
# Usage : sh scripts/sync-skills.sh [dossier skills du plugin]
set -eu
cd "$(dirname "$0")/.."

cache="${HOME}/.claude/plugins/cache/claude-plugins-official/mattpocock-skills"
src="${1:-}"
if [ -z "$src" ]; then
    [ -d "$cache" ] || { echo "plugin mattpocock-skills absent : $cache" >&2; exit 1; }
    version="$(ls "$cache" | sort -V | tail -n 1)"
    src="$cache/$version/skills"
fi
[ -d "$src" ] || { echo "dossier de skills introuvable : $src" >&2; exit 1; }

for skill in \
    engineering/to-spec \
    engineering/to-tickets \
    engineering/triage \
    engineering/retro \
    engineering/grill-with-docs \
    engineering/improve-codebase-architecture \
    productivity/handoff
do
    name="$(basename "$skill")"
    dest=".claude/skills/$name"
    rm -rf "$dest"
    mkdir -p "$dest"
    cp -R "$src/$skill/." "$dest/"
    sed '/^disable-model-invocation:[[:space:]]*true[[:space:]]*$/d' "$dest/SKILL.md" > "$dest/SKILL.md.tmp"
    mv "$dest/SKILL.md.tmp" "$dest/SKILL.md"
    printf 'copiée : %s\n' "$name"
done
