#!/usr/bin/env sh
# Étendue d'une pull request pour .github/workflows/ci.yml : lit sur l'entrée standard les
# chemins modifiés (un par ligne) et écrit `rust=<bool>` et `docs_only=<bool>`.
#   rust      : un fichier Rust, un manifeste, une configuration de build ou la page de
#               `tools/mx-console` est touché.
#   docs_only : tout est documentation (docs/, *.md, .claude/ hors scripts), sauf les documents
#               que des tests lisent (docs/FORMAT.md, .claude/settings.json).
# Une entrée vide donne rust=true et docs_only=false : dans le doute, tout tourne.
# Usage : git diff --name-only <base>...HEAD | sh scripts/ci-scope.sh
set -eu

rust=false
docs_only=true
seen=false
while IFS= read -r path || [ -n "$path" ]; do
    path=${path%"$(printf '\r')"}
    [ -n "$path" ] || continue
    seen=true
    case "$path" in
        *.rs | Cargo.toml | */Cargo.toml | Cargo.lock | */Cargo.lock | rust-toolchain* | \
            .cargo/* | clippy.toml | rustfmt.toml | .rustfmt.toml | deny.toml | tools/mx-console/web/*)
            rust=true
            docs_only=false
            ;;
        docs/FORMAT.md | .claude/settings.json | .claude/scripts/*)
            docs_only=false
            ;;
        docs/* | *.md | .claude/*) ;;
        *)
            docs_only=false
            ;;
    esac
done

if [ "$seen" = false ]; then
    rust=true
    docs_only=false
fi
printf 'rust=%s\ndocs_only=%s\n' "$rust" "$docs_only"
