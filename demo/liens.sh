#!/bin/sh
# Coupe, dégrade et rétablit les liens de la démonstration, sans arrêter ni prévenir les nœuds.
# Chaque geste passe par un conteneur bref, dans la pile réseau du nœud, avec le seul `NET_ADMIN`.
set -eu
cd "$(dirname "$0")"

PROJET=mx-demo
LIENS="ab bc cd de"
NOEUDS="a b c d e"
# Les conteneurs brefs, et eux seuls.
ETIQUETTE=mx.demo.coupure=$PROJET

usage() {
    echo "usage : sh demo/liens.sh couper LIEN | isoler NOEUD | partager NOEUDS |" \
        "degrader LIEN PERTE RETARD_MS | retablir [LIEN…] | etat | nettoyer | armer LIEN… |" \
        "octets LIEN…" >&2
    echo "LIEN : ab, bc, cd ou de ; NOEUD : a à e ; NOEUDS : un côté du partage, comme a,b" >&2
    exit 2
}

# Adresse du nœud $2 sur le lien $1, telle que `compose.yml` la fixe.
adresse() {
    case $1$2 in
    aba) echo 10.214.1.2 ;; abb) echo 10.214.1.3 ;;
    bcb) echo 10.214.2.2 ;; bcc) echo 10.214.2.3 ;;
    cdc) echo 10.214.3.2 ;; cdd) echo 10.214.3.3 ;;
    ded) echo 10.214.4.2 ;; dee) echo 10.214.4.3 ;;
    esac
}

est_lien() { case " $LIENS " in *" $1 "*) ;; *) return 1 ;; esac; }
est_noeud() { case " $NOEUDS " in *" $1 "*) ;; *) return 1 ;; esac; }
entier() { case $1 in '' | *[!0-9]*) return 1 ;; esac; }

# Exécuté dans le conteneur bref : ADRESSE voir | normal | netem…
# L'interface se trouve par l'adresse : les noms `ethN` changent d'un lancement à l'autre.
BOUT='
i=$(ip -o -4 addr show | awk -v a="$1/24" "\$4 == a { print \$2 }")
[ -n "$i" ] || { echo "aucune interface à l’adresse $1" >&2; exit 1; }
shift
case $1 in
voir) tc qdisc show dev "$i" root ;;
# Compteur placé avant netem : il voit aussi les octets que netem jette ensuite.
armer) tc qdisc add dev "$i" clsact; tc filter add dev "$i" egress matchall action gact pass ;;
# « passés émis » : les octets sortis de l’interface, puis ceux présentés à netem.
octets)
    p=$(awk -v i="$i:" "\$1 == i { print \$10; n = 1 } END { exit !n }" /proc/net/dev)
    e=$(tc -s filter show dev "$i" egress |
        awk "\$1 == \"Sent\" { print \$2; n = 1 } END { exit !n }")
    echo "$p $e" ;;
normal) case $(tc qdisc show dev "$i" root) in *netem*) tc qdisc del dev "$i" root ;; esac ;;
*) tc qdisc replace dev "$i" root "$@" ;;
esac
'

# bout LIEN NOEUD GESTE…
bout() {
    ip=$(adresse "$1" "$2")
    noeud=$2
    shift 2
    # Comparaison sans mx : ces services tiennent les places de `c` et `d` sur `lien-cd`.
    case ${MX_DEMO_CAS:-}$noeud in
    S1c) noeud=passerelle-a ;; S1d) noeud=passerelle-d ;;
    S2c) noeud=relais ;; S2d) noeud=taky-d ;;
    esac
    id=$(docker compose -p "$PROJET" -f compose.yml \
        ${MX_DEMO_CAS:+-f "compose-$MX_DEMO_CAS.yml"} ps -q "$noeud")
    [ -n "$id" ] || { echo "le nœud $noeud ne tourne pas" >&2; return 1; }
    code=0
    # L'erreur va dans une variable, sans fichier qu'une interruption laisserait ; la sortie passe.
    { erreur=$(docker run --rm --init --pull never --label mx.demo=1 --label "$ETIQUETTE" \
        --network "container:$id" --cap-drop ALL --cap-add NET_ADMIN \
        --security-opt no-new-privileges --read-only mx-demo-liens \
        sh -euc "$BOUT" bout "$ip" "$@" 2>&1 1>&3 3>&-) || code=$?; } 3>&1
    case $erreur in
    *'qdisc kind is unknown'*)
        echo "le noyau de cette machine n'a pas le module sch_netem (et n'a pas pu le charger) :" \
            "aucune coupure possible" >&2
        ;;
    ?*) echo "$erreur" >&2 ;;
    esac
    [ $code -eq 0 ] || return 1
}

# sur_le_lien LIEN GESTE… : les deux bouts, tous deux essayés même si le premier échoue.
sur_le_lien() {
    lien=$1
    shift
    # Pas `r` : sans variables locales, il écraserait celui de `retablir`.
    echec=0
    bout "$lien" "${lien%?}" "$@" || echec=1
    bout "$lien" "${lien#?}" "$@" || echec=1
    return $echec
}

# partager COTE : coupe chaque lien dont un seul bout est dans COTE (« a,b »).
partager() {
    cote=" $(echo "$1" | tr ',' ' ') "
    for n in $cote; do est_noeud "$n" || usage; done
    for l in $LIENS; do
        dedans=0
        case $cote in *" ${l%?} "*) dedans=$((dedans + 1)) ;; esac
        case $cote in *" ${l#?} "*) dedans=$((dedans + 1)) ;; esac
        [ $dedans -ne 1 ] || sur_le_lien "$l" netem loss 100%
    done
}

case ${1:-} in
couper)
    [ $# -eq 2 ] && est_lien "$2" || usage
    sur_le_lien "$2" netem loss 100%
    ;;
isoler)
    [ $# -eq 2 ] && est_noeud "$2" || usage
    partager "$2"
    ;;
partager)
    [ $# -eq 2 ] || usage
    partager "$2"
    ;;
degrader)
    [ $# -eq 4 ] && est_lien "$2" && entier "$3" && entier "$4" || usage
    sur_le_lien "$2" netem loss "$3%" delay "$4ms"
    ;;
retablir)
    shift
    [ $# -gt 0 ] || set -- $LIENS
    for l; do est_lien "$l" || usage; done
    r=0
    for l; do sur_le_lien "$l" normal || r=1; done
    exit $r
    ;;
nettoyer)
    # Un signal reçu pendant `docker run` peut laisser un conteneur créé, que `--rm` n'efface pas.
    restes=$(docker ps -aq --filter "label=$ETIQUETTE")
    [ -n "$restes" ] || exit 0
    erreur=$(docker rm -f $restes 2>&1 >/dev/null) || {
        # Un conteneur que `--rm` efface déjà n'est pas un échec.
        autres=$(printf '%s\n' "$erreur" | grep -v 'already in progress' || :)
        [ -z "$autres" ] || {
            echo "$autres" >&2
            exit 1
        }
    }
    ;;
armer)
    shift
    for l; do
        est_lien "$l" || usage
        sur_le_lien "$l" armer || exit 1
    done
    ;;
octets)
    # « passés émis », sommés aux deux bouts de chaque lien ; un bout illisible fait tout échouer.
    shift
    passes=0 emis=0
    for l; do
        est_lien "$l" || usage
        for n in "${l%?}" "${l#?}"; do
            vu=$(bout "$l" "$n" octets)
            entier "${vu% *}" && entier "${vu#* }" && [ "$vu" != "${vu% *}" ] ||
                { echo "compteur illisible sur le lien $l, côté $n" >&2; exit 1; }
            passes=$((passes + ${vu% *})) emis=$((emis + ${vu#* }))
        done
    done
    echo "$passes $emis"
    ;;
etat)
    for l in $LIENS; do
        for n in "${l%?}" "${l#?}"; do
            vu=$(bout "$l" "$n" voir)
            case $vu in
            *netem*) echo "lien $l, côté $n : netem${vu#*limit 1000}" ;;
            *) echo "lien $l, côté $n : normal" ;;
            esac
        done
    done
    ;;
*) usage ;;
esac
