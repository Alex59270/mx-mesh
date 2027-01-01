#!/bin/sh
# Démonstration à cinq nœuds : sh demo/demo.sh, sans argument pour l'usage.
set -eu
APPELANT=$PWD
cd "$(dirname "$0")"

PROJET=mx-demo
SERVEURS="taky-a taky-d temoin-b temoin-c temoin-e"
SERVICES="a b c d e $SERVEURS"
# Secondes laissées à chaque serveur pour écouter après son démarrage.
ATTENTE=60

# MX_DEMO_CAS : S1 ou S2, les montages sans mx de la comparaison ; vide : la chaîne mx.
dc() {
    docker compose -p "$PROJET" -f compose.yml ${MX_DEMO_CAS:+-f "compose-$MX_DEMO_CAS.yml"} "$@"
}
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

usage() {
    echo "usage : sh demo/demo.sh lancer | verifier [secondes] | mesurer [passages] | arreter" >&2
    echo "        sh demo/demo.sh coupure lien|noeud|partage|pertes [secondes] [délai] | scenario" >&2
    echo "        sh demo/demo.sh mesurer-retour [passages] [cas] | comparaison [passages] [fichier]" >&2
    exit 2
}

lancer() {
    [ -z "$(restes)" ] || { echo "déjà lancée ou mal arrêtée : sh demo/demo.sh arreter" >&2; exit 1; }
    dc build cles certificats liens
    dc up -d
    # `up` rend la main avant que les serveurs écoutent.
    for s in $SERVEURS; do
        dans "$s" pret $ATTENTE || {
            echo "ÉCHEC : $s n'écoute pas (attente de $ATTENTE s au plus)" >&2
            exit 1
        }
    done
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

millisecondes() {
    echo $(($(date +%s%N) / 1000000))
}

# Compare les cinq nœuds, en même temps ; $1 et $2 : objets posés sur taky-a et taky-d.
# `a` ne reçoit pas de son serveur ce qu'il en tient : il n'est contrôlé que sur $2, `d` sur $1.
comparer() {
    r=0
    pids=
    dans taky-a controler a $2 &
    pids="$pids $!"
    dans temoin-b controler b $1 $2 &
    pids="$pids $!"
    dans temoin-c controler c $1 $2 &
    pids="$pids $!"
    dans taky-d controler d $1 &
    pids="$pids $!"
    dans temoin-e controler e $1 $2 &
    pids="$pids $!"
    for p in $pids; do wait "$p" || r=1; done
    return $r
}

# attendre_accord DELAI OBJETS_A OBJETS_D : sort en 2 sans accord dans le délai.
# Laisse dans `ecoule` les millisecondes attendues.
attendre_accord() {
    delai=$1
    debut=$(millisecondes)
    while :; do
        accord=
        lignes=$(comparer "$2" "$3") && accord=1
        ecoule=$(($(millisecondes) - debut))
        # Après la comparaison : un service tué pendant l'attente est nommé, code 1.
        en_marche
        if [ -n "$accord" ] && [ $ecoule -le $((delai * 1000)) ]; then
            echo "D'ACCORD : 5 nœuds sur 5 après $((ecoule / 1000)) s"
            return
        fi
        [ $ecoule -lt $((delai * 1000)) ] || break
        sleep 1
    done
    [ -z "$accord" ] || lignes="accord après $((ecoule / 1000)) s, au-delà du délai"
    echo "$lignes" >&2
    echo "ÉCHEC : pas d'accord en $delai s" >&2
    exit 2
}

verifier() {
    en_marche
    lat=$(latitude)
    pose_a=$(dans taky-a poser equipe-a "$lat" 2.00000) || { en_marche; exit 1; }
    pose_d=$(dans taky-d poser equipe-d "$lat" 3.00000) || { en_marche; exit 1; }
    echo "posés : $pose_a ; $pose_d"
    attendre_accord "${1:-120}" "$pose_a" "$pose_d"
}

# Choisit le geste d'un cas, les liens qu'il touche et les côtés qu'il sépare.
cas() {
    case $1 in
    lien) geste="couper cd" touches="cd" cotes="a,b,c d,e" ;;
    noeud) geste="isoler d" touches="cd de" cotes="a,b,c d e" ;;
    partage) geste="partager a,b" touches="bc" cotes="a,b c,d,e" ;;
    pertes) geste="degrader cd 30 200" touches="cd" cotes="a,b,c,d,e" ;;
    *) usage ;;
    esac
}

meme_cote() {
    for c in $cotes; do
        case ",$c," in
        *",$1,"*) case ",$c," in *",$2,"*) return 0 ;; *) return 1 ;; esac ;;
        esac
    done
    return 1
}

# Pendant la coupure : chaque nœud a les objets posés de son côté, et aucun de l'autre.
separes() {
    r=0
    for noeud in a b c d e; do
        if meme_cote $noeud a; then voulu_a=$pose_a; else voulu_a="!${pose_a%%=*}"; fi
        if meme_cote $noeud d; then voulu_d=$pose_d; else voulu_d="!${pose_d%%=*}"; fi
        case $noeud in a | d) service=taky-$noeud ;; *) service=temoin-$noeud ;; esac
        dans $service controler $noeud "$voulu_a" "$voulu_d" || r=1
    done
    return $r
}

# `wait` s'interrompt sur un signal, pas `sleep` en avant-plan.
pause() {
    # Sans le descripteur 9 : un `sleep` orphelin ne garde pas le verrou.
    sleep "$1" 9>&- &
    dormeur=$!
    wait $dormeur
    dormeur=
}

# Un seul déroulé à la fois : deux se déferaient les liens. Le noyau lâche le verrou avec le
# processus, même tué.
verrouiller() {
    [ -z "${verrouille:-}" ] || return 0
    for outil in flock setsid; do
        command -v $outil >/dev/null || {
            echo "$outil introuvable : installer util-linux" >&2
            exit 1
        }
    done
    verrouille=1
    verrou=${MX_DEMO_VERROU:-/tmp/mx-demo.lock}
    [ -e "$verrou" ] || : >"$verrou"
    exec 9<"$verrou"
    flock -n 9 || {
        echo "un autre scénario ou une autre mesure est déjà en cours : attendre sa fin" >&2
        exit 1
    }
}

# À la sortie, quelle qu'en soit la cause : liens rétablis, dossier de mesure effacé.
remettre() {
    code=$?
    # Ni un second signal ni un lecteur disparu (`| tee`, `| head`) ne doivent laisser un lien coupé.
    trap '' INT TERM HUP PIPE
    [ -z "${dormeur:-}" ] || kill "$dormeur" 2>/dev/null || :
    [ -z "${releveur:-}" ] || kill "$releveur" 2>/dev/null || :
    if [ -n "${tmp:-}" ]; then
        [ $code -eq 0 ] || cat "$tmp/sortie" >&2 2>/dev/null || :
        rm -rf "$tmp"
    fi
    if [ -n "${a_arreter:-}" ]; then
        [ $code -eq 0 ] || echo "ÉCHEC : passage abandonné (code $code), aucun tableau" >&2 || :
        echo "arrêt et effacement en cours : patienter" >&2 || :
        arret=$(setsid -w sh demo.sh arreter 2>&1) || {
            echo "$arret" >&2
            echo "ATTENTION : il reste peut-être des conteneurs : sh demo/demo.sh arreter" >&2
            exit 1
        }
        return
    fi
    [ -z "${a_retablir:-}" ] && return
    echo "remise en état des liens en cours, quelques secondes : patienter" >&2 || :
    # `trap ''` ne protège pas `docker`, qui reprend SIGINT : dans une autre session, les signaux
    # du terminal ne l'atteignent pas.
    # Leur sortie est recueillie : sur un tuyau fermé, `docker compose` mourrait en écrivant.
    r=0
    retabli=$(setsid -w sh liens.sh retablir 2>&1) || r=1
    nettoye=$(setsid -w sh liens.sh nettoyer 2>&1) || :
    [ -z "$retabli$nettoye" ] || echo "$retabli$nettoye" >&2 || :
    [ $r -eq 0 ] || {
        echo "ATTENTION : liens peut-être encore coupés. Si un nœud est arrêté, le redémarrer" \
            "d'abord (docker compose -p $PROJET -f demo/compose.yml start NOEUD), puis" \
            "sh demo/liens.sh retablir ; ou tout effacer : sh demo/demo.sh arreter" >&2 || :
        exit 1
    }
}

proteger() {
    verrouiller
    trap remettre EXIT
    # Ignorer d'abord : un second signal ne doit pas couper court à la sortie.
    trap 'trap "" INT TERM HUP PIPE; exit 129' HUP
    trap 'trap "" INT TERM HUP PIPE; exit 130' INT
    trap 'trap "" INT TERM HUP PIPE; exit 143' TERM
    # Sans quoi un écrit sur un tuyau fermé tue le script sans passer par `remettre`.
    trap 'trap "" INT TERM HUP PIPE; exit 141' PIPE
}

# coupure CAS [SECONDES] [DELAI] : coupe, pose de chaque côté, prouve, rétablit, attend l'accord.
coupure() {
    cas "$1"
    en_marche
    proteger
    a_retablir=1
    sh liens.sh retablir
    sh liens.sh $geste
    echo "cas $1 : $geste, pendant ${2:-90} s"
    lat=$(latitude)
    pose_a=$(dans taky-a poser "$1-a-$(date +%s)" "$lat" 2.00000)
    pose_d=$(dans taky-d poser "$1-d-$(date +%s)" "$lat" 3.00000)
    pause "${2:-90}"
    en_marche
    if [ "$1" != pertes ]; then
        separes || {
            echo "ÉCHEC : pendant la coupure, les côtés ($cotes) ne sont pas ceux attendus" >&2
            exit 3
        }
        echo "coupure prouvée : chaque côté a ses objets, aucun de ceux de l'autre"
    fi
    sh liens.sh retablir $touches
    a_retablir=
    echo "liens rétablis"
    attendre_accord "${3:-120}" "$pose_a" "$pose_d"
}

scenario() {
    tous_a= tous_d=
    for nom in lien noeud partage pertes; do
        coupure $nom
        tous_a="$tous_a $pose_a" tous_d="$tous_d $pose_d"
    done
    echo "contrôle final : les objets des quatre cas"
    attendre_accord 30 "$tous_a" "$tous_d"
}

# mesurer_retour [PASSAGES] [CAS] : du lien rétabli à l'accord des cinq nœuds.
mesurer_retour() {
    passages=${1:-10}
    cas "${2:-lien}"
    # Le verrou d'abord : un refus ne laisse pas de dossier.
    proteger
    tmp=$(mktemp -d)
    i=1
    while [ $i -le "$passages" ]; do
        # Durée au hasard : sinon le retour tombe toujours au même point du cycle des nœuds.
        coupure "${2:-lien}" $((90 + $(od -An -N2 -tu2 /dev/urandom) % 30)) 180 >"$tmp/sortie"
        s=$(awk -v ms="$ecoule" 'BEGIN { printf "%.1f", ms / 1000 }')
        echo "$s" >>"$tmp/retour-${2:-lien}"
        echo "passage $i : $s s"
        i=$((i + 1))
    done
    echo "mesuré sur conteneurs, une seule machine"
    resume "retour-${2:-lien}"
}

# poser_un SITE UID LON : un objet à une latitude neuve ; écrit « uid=lat,lon,heure ».
poser_un() { dans "taky-$1" poser "$2" "$(latitude)" "$3"; }

# jusqu_a SECONDES : depuis la coupure (`t0`).
jusqu_a() {
    reste=$((t0 + $1 - $(date +%s)))
    [ $reste -le 0 ] || pause $reste
}

# compter INSTANT_APRES_RETOUR ATTENDU… : couples (site, objet) faux ; repère lu sur chaque site.
compter() {
    jusqu_a $((duree + $1))
    shift
    lu_a=$(dans taky-a manquants avant-a "$@")
    lu_d=$(dans taky-d manquants avant-d "$@")
    manquants=$((${lu_a% *} + ${lu_d% *}))
}

# Octets passés et émis, du lien coupé puis de tous les liens entre nœuds (le même, sans mx).
compteurs() {
    lu=$(sh liens.sh octets cd)
    passes_cd=${lu% *} emis_cd=${lu#* }
    [ -n "${MX_DEMO_CAS:-}" ] || lu=$(sh liens.sh octets ab bc cd de)
    passes_tous=${lu% *} emis_tous=${lu#* }
}

# Une ligne « charge mémoire_disponible_Mio » toutes les 10 s.
relever() {
    while :; do
        echo "$(cut -d' ' -f1 /proc/loadavg) $(awk '/^MemAvailable/ { print int($2 / 1024) }' /proc/meminfo)"
        sleep 10
    done
}

# passage_compare CAS TOUR DUREE : une pile neuve, la coupure, une ligne dans $fichier.
passage_compare() {
    cas_mesure=$1
    duree=$3
    relever >"$tmp/releve" 9>&- &
    releveur=$!
    case $cas_mesure in
    M) export MX_DEMO_CAS= && SERVICES="a b c d e taky-a taky-d temoin-b temoin-c temoin-e" ;;
    S1) export MX_DEMO_CAS=S1 && SERVICES="taky-a taky-d passerelle-a passerelle-d" ;;
    S2) export MX_DEMO_CAS=S2 && SERVICES="taky-a taky-d relais" ;;
    esac
    a_arreter=1
    dc up -d $([ "$cas_mesure" = M ] || echo $SERVICES)
    for s in $SERVICES; do
        case $s in taky-* | temoin-*) dans "$s" pret $ATTENTE ;; esac
    done
    pause 10
    en_marche
    avant_a=$(poser_un a avant-a 2.00000)
    avant_d=$(poser_un d avant-d 3.00000)
    repere=$(poser_un a repere 4.00000)
    for site in a d; do
        vu=$(dans taky-$site guetter 180 "$avant_a" "$avant_d" "$repere")
        case $vu in
        '' | jamais) echo "ÉCHEC : $cas_mesure, pas d'accord avant la coupure" >&2 && exit 1 ;;
        esac
    done
    sh liens.sh armer $([ "$cas_mesure" = M ] && echo ab bc de) cd
    compteurs
    debut="$passes_cd $passes_tous $emis_cd $emis_tous"
    sh liens.sh couper cd
    t0=$(date +%s) coupe_a=$(date +%s.%N)
    echo "lien c–d coupé"
    jusqu_a 10
    a1=$(poser_un a a1 2.10000)
    d1=$(poser_un d d1 3.10000)
    jusqu_a 20
    poser_un a repere 4.10000 >/dev/null
    jusqu_a 30
    repere=$(poser_un d repere 4.20000)
    jusqu_a 40
    r_a=$(poser_un a r-a 2.20000)
    r_d=$(poser_un d r-d 3.20000)
    jusqu_a "$duree"
    en_marche
    # La preuve que la coupure a coupé : aucun site n'a l'objet posé sur l'autre.
    dans taky-a controler a "$a1" '!d1'
    dans taky-d controler d "$d1" '!a1'
    for site in a d; do
        dans taky-$site guetter 180 "$a1" "$d1" "$repere" >"$tmp/guet-$site" &
        eval "guet_$site=$!"
    done
    sh liens.sh retablir cd
    retour_lien=$(date +%s.%N)
    coupure_reelle=$(awk -v a="$coupe_a" -v b="$retour_lien" 'BEGIN { printf "%.1f", b - a }')
    t_retour=$(date +%s)
    duree=$((t_retour - t0))
    compter 55 "$a1" "$d1" "$repere" "$r_a" "$r_d"
    m55=$manquants
    jusqu_a $((duree + 60))
    r_a=$(poser_un a r-a 2.30000)
    r_d=$(poser_un d r-d 3.30000)
    wait "$guet_a"
    wait "$guet_d"
    retour=$(python3 -B bilan.py retour "$retour_lien" "$(cat "$tmp/guet-a")" "$(cat "$tmp/guet-d")")
    compter 180 "$a1" "$d1" "$repere" "$r_a" "$r_d"
    compteurs
    identique=non
    [ "${lu_a#* }" != "${lu_d#* }" ] || [ "${lu_a#* }" = absent ] || identique=oui
    # Avec mx, « partout » comprend les trois relais, que leurs témoins notent.
    if [ "$cas_mesure" = M ]; then
        for n in b c e; do dans temoin-$n controler $n "$repere" >&2 || identique=non; done
    fi
    en_marche
    kill $releveur
    releve=$(awk 'NR == 1 { c = $1; m = $2 } $1 > c { c = $1 } $2 < m { m = $2 }
        END { if (NR) print "charge_max=" c " memoire_min=" m }' "$tmp/releve")
    set -- "$1" "$2" "$3" $debut
    echo "commit=$commit cas=$cas_mesure tour=$2 coupure=$3 coupure_reelle=$coupure_reelle m55=$m55" \
        "m180=$manquants retour=$retour repere=$identique" \
        "octets=$((passes_cd - $4)) octets_liens=$((passes_tous - $5))" \
        "emis=$((emis_cd - $6)) emis_liens=$((emis_tous - $7)) $releve" | tee -a "$fichier"
    sh demo.sh arreter
    a_arreter=
}

# comparaison [PASSAGES] [FICHIER] : les trois cas, même coupure par tour, ordre tiré au hasard.
comparaison() {
    passages=${1:-5}
    command -v python3 >/dev/null || { echo "python3 introuvable" >&2; exit 1; }
    proteger
    [ -z "$(restes)" ] || { echo "déjà lancée : sh demo/demo.sh arreter" >&2; exit 1; }
    fichier=${2:-$(mktemp "${TMPDIR:-/tmp}/mx-demo-comparaison.XXXXXX")}
    case $fichier in /*) ;; *) fichier=$APPELANT/$fichier ;; esac
    [ ! -s "$fichier" ] || { echo "$fichier n'est pas vide : en choisir un autre" >&2; exit 1; }
    : >"$fichier"
    echo "passages écrits dans $fichier"
    # Le commit sur chaque ligne ; un fichier suivi modifié se voit.
    commit=$(git rev-parse HEAD)
    [ -z "$(git status --porcelain --untracked-files=no)" ] || commit=$commit+modifié
    tmp=$(mktemp -d)
    dc --profile liens build
    MX_DEMO_CAS=S1 dc build passerelle-a
    tour=1
    while [ $tour -le "$passages" ]; do
        ordre=$(python3 -B bilan.py ordre)
        coupe=$((90 + $(od -An -N2 -tu2 /dev/urandom) % 30))
        for nom in $ordre; do
            echo "tour $tour, cas $nom, coupure $coupe s"
            passage_compare "$nom" $tour $coupe
        done
        tour=$((tour + 1))
    done
    python3 -B bilan.py "$passages" "$fichier"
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
    # `down` ne retire pas les conteneurs brefs, que `restes` compte pourtant.
    sh liens.sh nettoyer
    dc down --volumes --remove-orphans --timeout 10
    # Un conteneur bref peut finir de s'effacer, ou naître d'un scénario encore en marche.
    essais=0
    while [ -n "$(restes)" ]; do
        essais=$((essais + 1))
        [ $essais -le 10 ] || { echo "il reste des ressources du projet $PROJET" >&2; exit 1; }
        sleep 1
        sh liens.sh nettoyer
    done
    echo "conteneurs, réseaux et volumes effacés ; les images mx-demo-* restent"
}

case ${1:-} in
lancer | arreter | scenario) "$1" ;;
verifier | mesurer) "$@" ;;
coupure)
    [ $# -ge 2 ] || usage
    shift
    coupure "$@"
    ;;
comparaison)
    shift
    comparaison "$@"
    ;;
mesurer-retour)
    shift
    mesurer_retour "$@"
    ;;
*) usage ;;
esac
