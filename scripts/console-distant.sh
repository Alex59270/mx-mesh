# Partie de `console.sh` exécutée sur l'hôte : $1 branche, $2 secondes de silence tolérées.
# Entrée standard : un signe de vie par seconde. Sortie standard : l'adresse du serveur, rien
# d'autre.
set -eu

branch=$1
delay=$2
copy=$HOME/mx-console-copie
origin=https://github.com/Alex59270/mx-mesh.git

say() { echo "console : $*" >&2; }
refuse() {
    say "$*"
    exit 1
}

prepare() {
    command -v cargo >/dev/null 2>&1 || PATH=$HOME/.cargo/bin:$PATH
    command -v cargo >/dev/null 2>&1 || refuse "cargo introuvable sur l'hôte"
    foreign="$copy n'est pas la copie de la console : rien n'y est touché"
    [ ! -L "$copy" ] || refuse "$foreign"
    mkdir -p "$copy"
    cd "$copy"
    # Le verrou porte sur le dossier et dure autant que le serveur.
    exec 9<.
    flock -n 9 || refuse "une autre console utilise déjà la copie réservée"
    if [ -z "$(ls -A)" ]; then
        git clone --quiet -c mx.console=true "$origin" . >&2 || refuse "clonage impossible"
    fi
    [ -d .git ] && [ "$(git config --local --get mx.console)" = true ] &&
        [ "$(git config --local --get remote.origin.url)" = "$origin" ] || refuse "$foreign"

    changed=$(git status --porcelain --untracked-files=all)
    local_commits=$(git rev-list -n 1 HEAD --branches --not --remotes)
    [ -z "$changed$local_commits" ] ||
        refuse "copie réservée modifiée ($copy) : fichiers ou commits locaux, rien n'est écrasé"

    found=0
    git ls-remote --exit-code origin "refs/heads/$branch" >/dev/null || found=$?
    [ "$found" -ne 2 ] || refuse "branche inconnue sur le dépôt : $branch"
    [ "$found" -eq 0 ] || refuse "dépôt injoignable depuis l'hôte"
    # Sans le verrou : un ramasse-miettes détaché le garderait après la console.
    git fetch --quiet origin "+refs/heads/$branch:refs/remotes/origin/$branch" >&2 9<&-
    git checkout --quiet --detach "refs/remotes/origin/$branch" >&2

    say "compilation de $branch"
    export CARGO_TARGET_DIR="$copy/tools/mx-console/target"
    built=0
    nice cargo build --release --locked --manifest-path tools/mx-console/Cargo.toml \
        >&2 9<&- || built=$?
    [ "$built" -eq 0 ] || {
        say "la compilation a échoué"
        exit "$built"
    }
    exec "$CARGO_TARGET_DIR/release/mx-console" --port 0
}

# Chaque travail en arrière-plan a son groupe : `cargo`, `rustc` et le serveur meurent ensemble.
set -m
prepare </dev/null &
job=$!
stop() {
    kill -TERM -- "-$job" 2>/dev/null || return 0
    for _ in 1 2 3 4 5; do
        sleep 1
        kill -0 -- "-$job" 2>/dev/null || return 0
    done
    kill -KILL -- "-$job" 2>/dev/null || true
}
trap stop EXIT
trap 'exit 1' HUP INT TERM
# Une connexion perdue ne doit pas tuer ce script avant qu'il ait tout arrêté.
trap '' PIPE

seen=$SECONDS
while kill -0 "$job" 2>/dev/null; do
    if read -r -t 1 _; then
        seen=$SECONDS
    elif [ $? -le 128 ]; then
        exit 0 # entrée fermée : le script local s'arrête
    fi
    if [ $((SECONDS - seen)) -ge "$delay" ]; then
        stop
        say "plus de signe de vie depuis $delay s : arrêt" || true
        exit 1
    fi
done
wait "$job"
