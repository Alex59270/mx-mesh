#!/bin/sh
# Démonstration à cinq nœuds : sh demo/demo.sh lancer | verifier | mesurer | arreter
set -eu
cd "$(dirname "$0")"

PROJET=mx-demo
SERVICES="a b c d e taky-a taky-d temoin-b temoin-c temoin-e"

dc() { docker compose -p "$PROJET" -f compose.yml "$@"; }
dans() {
    service=$1
    shift
    dc exec -T "$service" python /demo/temoin.py "$@"
}
restes() {
    docker ps -aq --filter "label=com.docker.compose.project=$PROJET"
    docker volume ls -q --filter "label=com.docker.compose.project=$PROJET"
    docker network ls -q --filter "label=com.docker.compose.project=$PROJET"
}

lancer() {
    [ -z "$(restes)" ] || { echo "déjà lancée ou mal arrêtée : sh demo/demo.sh arreter" >&2; exit 1; }
    dc build cles certificats
    dc up -d
    echo "lancée ; vérifier : sh demo/demo.sh verifier"
}

en_marche() {
    actifs=" $(dc ps --status running --services | tr '\n' ' ') "
    arretes=
    for s in $SERVICES; do
        case $actifs in
        *" $s "*) ;;
        *) arretes="$arretes $s" ;;
        esac
    done
    [ -z "$arretes" ] || { echo "ÉCHEC : service arrêté :$arretes" >&2; exit 1; }
}

# Une latitude neuve à chaque appel : un ancien objet ne passe pas pour le nouveau.
latitude() {
    printf '48.%05d' $(($(date +%s) % 100000))
}

# Compare les cinq nœuds ; $1 et $2 : objets posés sur taky-a et taky-d.
comparer() {
    r=0
    dans taky-a controler a "$2" || r=1
    dans temoin-b controler b "$1" "$2" || r=1
    dans temoin-c controler c "$1" "$2" || r=1
    dans taky-d controler d "$1" || r=1
    dans temoin-e controler e "$1" "$2" || r=1
    return $r
}

verifier() {
    delai=${1:-120}
    en_marche
    lat=$(latitude)
    pose_a=$(dans taky-a poser equipe-a "$lat" 2.00000)
    pose_d=$(dans taky-d poser equipe-d "$lat" 3.00000)
    echo "posés : $pose_a ; $pose_d"
    debut=$(date +%s)
    while :; do
        if lignes=$(comparer "$pose_a" "$pose_d"); then
            echo "D'ACCORD : 5 nœuds sur 5 après $(($(date +%s) - debut)) s"
            return
        fi
        [ $(($(date +%s) - debut)) -lt "$delai" ] || break
        sleep 3
    done
    echo "$lignes" >&2
    echo "ÉCHEC : pas d'accord en $delai s" >&2
    exit 2
}

# un_passage ORIGINE DESTINATION : secondes entre la pose et l'arrivée.
un_passage() {
    # Attente au hasard avant chaque pose : sans elle, une pose suit l'arrivée précédente et
    # tombe toujours au même point du cycle des nœuds.
    sleep $(($(od -An -N2 -tu2 /dev/urandom) % 30))
    lat=$(latitude)
    dans "taky-$2" attendre "mesure-$1" "$lat" 180 >"$tmp/recu" &
    ecoute=$!
    i=0
    until grep -q prêt "$tmp/recu"; do
        i=$((i + 1))
        [ $i -lt 60 ] || { echo "l'écoute sur taky-$2 ne part pas" >&2; exit 1; }
        sleep 0.5
    done
    dans "taky-$1" poser "mesure-$1" "$lat" 2.50000 >/dev/null
    wait $ecoute
    tail -n 1 "$tmp/recu"
}

resume() {
    sort -n "$tmp/$1" | awk -v sens="$1" '{ v[NR] = $1 }
        END { m = NR % 2 ? v[(NR + 1) / 2] : (v[NR / 2] + v[NR / 2 + 1]) / 2
              printf "%s : %d passages, médiane %.1f s, de %.1f à %.1f s\n", sens, NR, m, v[1], v[NR] }'
}

mesurer() {
    n=${1:-10}
    en_marche
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    i=1
    while [ $i -le "$n" ]; do
        ad=$(un_passage a d)
        da=$(un_passage d a)
        echo "$ad" >>"$tmp/a-vers-d"
        echo "$da" >>"$tmp/d-vers-a"
        echo "passage $i : a vers d $ad s, d vers a $da s"
        i=$((i + 1))
    done
    echo "mesuré sur conteneurs, une seule machine"
    resume a-vers-d
    resume d-vers-a
}

arreter() {
    dc down --volumes --remove-orphans --timeout 10
    [ -z "$(restes)" ] || { echo "il reste des ressources du projet $PROJET" >&2; exit 1; }
    echo "conteneurs, réseaux et volumes effacés ; les images mx-demo-* restent"
}

case ${1:-} in
lancer | arreter) "$1" ;;
verifier | mesurer) "$@" ;;
*)
    echo "usage : sh demo/demo.sh lancer | verifier [secondes] | mesurer [passages] | arreter" >&2
    exit 2
    ;;
esac
