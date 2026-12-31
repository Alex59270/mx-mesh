#!/usr/bin/env sh
# Étendue d'une pull request pour .github/workflows/ci.yml : lit sur l'entrée standard les
# chemins modifiés (un par ligne) et écrit `rust=<bool>`, `docs_only=<bool>` et `zenoh=<bool>`.
#   rust      : un fichier Rust, un manifeste, une configuration de build ou la page de
#               `tools/mx-console` est touché.
#   docs_only : tout est documentation (docs/, *.md, .claude/ hors scripts), sauf les documents
#               que des tests lisent (docs/FORMAT.md, .claude/settings.json).
#   zenoh     : `mx-transport-zenoh`, `mx-transport-udp`, `mx-ports`, `mx-core`, le `Cargo.toml`
#               racine, `Cargo.lock`, `clippy.toml` ou la CI est touché.
# Une entrée vide donne rust=true, docs_only=false et zenoh=true : dans le doute, tout tourne.
# Écrit aussi `taille=<bool>` : une crate liée dans le firmware de classe 0, ce qui le construit ou
# la façon de le mesurer est touché (vrai aussi pour une entrée vide).
# Écrit aussi `windows=<bool>` : la pull request doit passer sous Windows avant la fusion, car elle
# touche du stockage, des fichiers ou du réseau, ou ce qui les compile et les vérifie (vrai aussi
# pour une entrée vide).
# Écrit aussi `deps=<bool>` : un `Cargo.lock` ou `deny.toml` est touché, les alertes de sécurité
# des dépendances sont à contrôler (vrai aussi pour une entrée vide).
# Usage : git diff --no-renames --name-only <base>...HEAD | sh scripts/ci-scope.sh
set -eu

rust=false
docs_only=true
seen=false
zenoh=false
taille=false
windows=false
deps=false
while IFS= read -r path || [ -n "$path" ]; do
    path=${path%"$(printf '\r')"}
    [ -n "$path" ] || continue
    seen=true
    case "$path" in
        Cargo.lock | */Cargo.lock | deny.toml) deps=true ;;
    esac
    case "$path" in
        crates/mx-transport-zenoh/* | crates/mx-transport-udp/* | crates/mx-ports/* | \
            crates/mx-core/* | Cargo.toml | Cargo.lock | clippy.toml | \
            .github/workflows/ci.yml | scripts/ci.sh | scripts/ci-scope.sh | scripts/ci-zenoh.sh)
            zenoh=true
            ;;
    esac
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
    case "$path" in
        *.md | crates/mx-store-mem/* | crates/mx-transport-sim/*) ;;
        crates/mx-store-*/* | crates/mx-transport-*/* | crates/mx-adapter-*/* | \
            crates/mx-crypto-link/* | crates/matrix/* | crates/mx-node/* | crates/mx-sim/src/main.rs | \
            crates/mx-sim/tests/cli.rs | tools/mx-console/* | xtask/* | \
            Cargo.toml | Cargo.lock | rust-toolchain* | .cargo/* | .config/* | .gitattributes | \
            .github/workflows/ci.yml | scripts/*)
            windows=true
            ;;
    esac
    case "$path" in
        crates/mx-core/* | crates/mx-crdt/* | crates/mx-crypto/* | crates/mx-custody/* | \
            crates/mx-dag/* | crates/mx-engine/* | crates/mx-metrics/* | crates/mx-ports/* | \
            crates/mx-registry/* | crates/mx-sched/* | crates/mx-sync/*) taille=true ;;
        tools/mesure-mcu/* | Cargo.toml | Cargo.lock | rust-toolchain* | .cargo/* | \
            scripts/mesure-taille-classe0.sh | scripts/ci-scope.sh | .github/workflows/*)
            taille=true
            ;;
    esac
done

if [ "$seen" = false ]; then
    rust=true
    docs_only=false
    zenoh=true
    taille=true
    windows=true
    deps=true
fi
printf 'rust=%s\ndocs_only=%s\nzenoh=%s\ntaille=%s\nwindows=%s\ndeps=%s\n' \
    "$rust" "$docs_only" "$zenoh" "$taille" "$windows" "$deps"
