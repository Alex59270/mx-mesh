#!/usr/bin/env sh
# Lance la console d'observation sur un hôte SSH et l'ouvre ici par un tunnel ; Ctrl-C arrête tout.
# Usage : sh scripts/console.sh [branche]   (branche du dépôt distant, `main` par défaut)
# Sortie : 130 après Ctrl-C ; 2 usage ; 255 hôte injoignable ou perdu ; autre : échec.
# Variables : MX_CONSOLE_HOST (`dell`), MX_CONSOLE_PORT (port local, 8448), MX_CONSOLE_DELAI
# (30 s sans signe de vie avant que l'hôte arrête tout), MX_CONSOLE_ATTENTE (30 s pour que la page
# réponde une fois le serveur lancé), MX_CONSOLE_SANS_PAGE (`1` : ne pas ouvrir le navigateur).
set -eu

fail() {
    echo "console : $2" >&2
    exit "$1"
}

host=${MX_CONSOLE_HOST:-dell}
branch=${1:-main}
port=${MX_CONSOLE_PORT:-8448}
delay=${MX_CONSOLE_DELAI:-30}
patience=${MX_CONSOLE_ATTENTE:-30}
no_page=${MX_CONSOLE_SANS_PAGE:-}
# Plages de caractères en ASCII strict.
LC_ALL=C
[ $# -le 1 ] || fail 2 "une seule branche attendue"
case "$branch" in
-* | *[!A-Za-z0-9._/-]*) fail 2 "nom de branche refusé : $branch" ;;
esac
case "$host" in
-* | *[!A-Za-z0-9._@-]*) fail 2 "MX_CONSOLE_HOST refusé : $host" ;;
esac
for pair in "MX_CONSOLE_PORT=$port" "MX_CONSOLE_DELAI=$delay" "MX_CONSOLE_ATTENTE=$patience"; do
    case "${pair#*=}" in
    *[!0-9]*) fail 2 "${pair%%=*} : nombre attendu" ;;
    esac
done
[ "$port" -ge 1 ] && [ "$port" -le 65535 ] || fail 2 "MX_CONSOLE_PORT : de 1 à 65535"
# Un signe de vie part chaque seconde : en dessous de 2 s, tout s'arrêterait aussitôt.
[ "$delay" -ge 2 ] || fail 2 "MX_CONSOLE_DELAI : 2 au moins"
case "$no_page" in
'' | 1) ;;
*) fail 2 "MX_CONSOLE_SANS_PAGE : 1 ou rien" ;;
esac

url=http://127.0.0.1:$port/
probe() { curl -s -o /dev/null --max-time 5 "$url"; }
command -v curl >/dev/null 2>&1 || fail 1 "curl introuvable"
code=0
probe || code=$?
# 7 : personne n'écoute.
[ "$code" -eq 7 ] || fail 1 "le port local $port est occupé (MX_CONSOLE_PORT en choisit un autre)"

work=$(mktemp -d)
session=""
tunnel=""
cleanup() {
    trap '' INT TERM HUP
    [ -z "$tunnel" ] || kill "$tunnel" 2>/dev/null || true
    # Sans ce fichier, les signes de vie cessent : l'hôte arrête tout, puis la session se ferme.
    rm -f "$work/alive"
    if [ -n "$session" ]; then
        i=0
        while kill -0 "$session" 2>/dev/null && [ "$i" -lt 15 ]; do
            sleep 1
            i=$((i + 1))
        done
        kill "$session" 2>/dev/null || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

lost() {
    code=0
    wait "$session" || code=$?
    session=""
    [ "$code" -ne 255 ] || fail 255 "hôte $host injoignable ou connexion perdue"
    [ "$code" -ne 0 ] || code=1
    fail "$code" "la session distante s'est arrêtée (code $code)"
}

set -- -T -o ConnectTimeout=10 -o ServerAliveInterval=10 -o ServerAliveCountMax=3
remote=$(sed "s/'/'\\\\''/g" "$(dirname "$0")/console-distant.sh")
: >"$work/alive"
# La redirection d'une commande en arrière-plan peut suivre la première lecture : créer avant.
: >"$work/address"
# `$$` reste le PID du script dans ce sous-shell : tué sans `cleanup`, les signes cessent aussi.
{
    while [ -e "$work/alive" ] && kill -0 $$; do
        echo || break
        sleep 1
    done
    if ! kill -0 $$; then
        [ ! -s "$work/tunnel" ] || kill "$(cat "$work/tunnel")"
        rm -rf "$work"
    fi
} 2>/dev/null |
    ssh "$@" -o ClearAllForwardings=yes "$host" \
        "bash -c '$remote' console-distant '$branch' $delay" >"$work/address" &
session=$!

# La compilation dure ce qu'elle dure : seule la fin de la session interrompt cette attente.
while :; do
    far=$(sed -n 's|^http://127\.0\.0\.1:\([0-9][0-9]*\)/$|\1|p' "$work/address")
    [ -z "$far" ] || break
    kill -0 "$session" 2>/dev/null || lost
    sleep 1
done

ssh "$@" -n -N -o ExitOnForwardFailure=yes -L "127.0.0.1:$port:127.0.0.1:$far" "$host" &
tunnel=$!
echo "$tunnel" >"$work/tunnel"
i=0
until probe; do
    kill -0 "$session" 2>/dev/null || lost
    kill -0 "$tunnel" 2>/dev/null || fail 1 "le tunnel n'a pas pu s'ouvrir"
    [ "$i" -lt "$patience" ] || fail 1 "le serveur ne répond pas par le tunnel"
    i=$((i + 1))
    sleep 1
done

echo "console : $url (Ctrl-C pour arrêter)"
if [ -z "$no_page" ]; then
    case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*) cmd //c start "" "$url" >/dev/null 2>&1 & ;;
    *) xdg-open "$url" >/dev/null 2>&1 & ;;
    esac
fi

while kill -0 "$session" 2>/dev/null && kill -0 "$tunnel" 2>/dev/null; do
    sleep 1
done
kill -0 "$session" 2>/dev/null || lost
fail 1 "le tunnel s'est fermé"
