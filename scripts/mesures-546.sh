#!/usr/bin/env bash
# Journal de 10 000 et 100 000 opérations (#546), avec le binaire `mesure-alloc` donné : écriture
# (MX_ECRITURES passes, 5 par défaut), réouverture (MX_OUVERTURES, 30) et journal en mémoire.
# Ne rien lancer d'autre en parallèle. MX_DIR : dossier sur le support à mesurer (pas un `/tmp`
# en mémoire). Usage : mesures-546.sh <nom>=<binaire>… ; les binaires sont alternés à chaque passe.
set -euo pipefail
dir="${MX_DIR:?MX_DIR}/mesure-546-$$"
mkdir -p "$dir"
trap 'rm -rf "$dir"' EXIT
for n in 10000 100000; do
    for pass in $(seq "${MX_ECRITURES:-5}"); do
        for version in "$@"; do
            name="${version%%=*}" bin="${version#*=}"
            rm -f "$dir/$name-$n".redb*
            echo "$name passe=$pass $("$bin" journal ecrire "$n" "$dir/$name-$n.redb")"
            echo "$name passe=$pass $("$bin" journal memoire "$n")"
        done
    done
    for pass in $(seq "${MX_OUVERTURES:-30}"); do
        for version in "$@"; do
            name="${version%%=*}" bin="${version#*=}"
            echo "$name passe=$pass $("$bin" journal rouvrir "$n" "$dir/$name-$n.redb")"
        done
    done
done
