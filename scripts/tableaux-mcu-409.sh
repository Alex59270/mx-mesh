#!/usr/bin/env bash
# Tableaux de la grille #409 à partir des `resultats.txt` d'une séance.
# Usage : tableaux-mcu-409.sh [--resume] <dossier_séance>
# Sans option : tableaux Markdown et ajustement du coût par entité. `--resume` : une ligne par
# mesure au format de `xtask compare-sessions` (médiane des graines ; p99 = leur maximum).
# Colonnes « hors cache » : calculées, pas mesurées. Le parcours suit l'ordre des noms et le
# cache (8) garde les 8 dernières entités admises, soit les 8 derniers noms.
set -euo pipefail
mode=tableaux
if [ "${1:-}" = "--resume" ]; then
    mode=resume
    shift
fi
dir="${1:?usage : tableaux-mcu-409.sh [--resume] <dossier_séance>}"
mapfile -t files < <(find "$dir" -name resultats.txt | sort -V)
[ "${#files[@]}" -gt 0 ] || { echo "aucun resultats.txt sous $dir" >&2; exit 1; }

LC_ALL=C awk -v mode="$mode" '
function field(line, name,    i, n, parts) {
    n = split(line, parts, " ")
    for (i = 1; i <= n; i++)
        if (index(parts[i], name "=") == 1) return substr(parts[i], length(name) + 2)
    return ""
}
BEGIN { CONVFMT = OFMT = "%.10g" }
function sorted(list, v,    n, i, j, t) {
    n = split(list, v, " ")
    for (i = 2; i <= n; i++)
        for (j = i; j > 1 && v[j] + 0 < v[j - 1] + 0; j--) { t = v[j]; v[j] = v[j - 1]; v[j - 1] = t }
    return n
}
function med(list,    v, n) {
    n = sorted(list, v)
    if (n == 0) return "-"
    return (n % 2) ? v[(n + 1) / 2] : (v[n / 2] + v[n / 2 + 1]) / 2
}
function maxi(list,    v, n) { n = sorted(list, v); return n ? v[n] : "-" }
function mini(list,    v, n) { n = sorted(list, v); return n ? v[1] : "-" }
function span(list) {
    if (mini(list) == "-") return "-"
    if (mini(list) == maxi(list)) return mini(list)
    return med(list) " [" mini(list) " - " maxi(list) "]"
}
function add(name, value) { m[key, name] = m[key, name] " " value }
function hors(k, b, n,    hi, lo) {
    lo = (k - 1) * b
    hi = k * b
    if (hi > n - 8) hi = n - 8
    return hi > lo ? hi - lo : 0
}
# Droite `pire Tick = fixe + r x pente` de chaque cas, sur tous ses Tick.
function par_cas(    i, j, p, c, seen_c, n, sx, sy, sxx, sxy, a, b, e, maxrel) {
    print ""
    print "#### Modèle C : une droite par cas, `Tick` = fixe + r x coût par entité reconstruite"
    print ""
    print "| cas | M (opérations par entité) | J (journal) | fixe | coût par entité reconstruite | écart relatif maximum aux points | `Tick` |"
    print "|---|---|---|---|---|---|---|"
    for (i = 1; i <= nk; i++) {
        c = kcas[i]
        if (c in seen_c) continue
        seen_c[c] = 1
        split(c, d, "x")
        n = sx = sy = sxx = sxy = 0
        for (p = 1; p <= np; p++) {
            split(pk[p], kk, SUBSEP)
            if (kk[1] != c) continue
            n++; sx += pr[p]; sy += pt[p]; sxx += pr[p] * pr[p]; sxy += pr[p] * pt[p]
        }
        b = (n * sxy - sx * sy) / (n * sxx - sx * sx)
        a = (sy - b * sx) / n
        maxrel = 0
        for (p = 1; p <= np; p++) {
            split(pk[p], kk, SUBSEP)
            if (kk[1] != c) continue
            e = 100 * (pt[p] - a - b * pr[p]) / pt[p]
            if (e < 0) e = -e
            if (e > maxrel) maxrel = e
        }
        printf "| `%s` | %d | %d | %.0f | %.0f | %.1f %% | %d |\n", c, d[2], d[1] * d[2], a, b, maxrel, n
    }
}
# `Tick` entièrement en cache contre entièrement hors cache, à cas et nombre de reconstructions égaux.
function cache(    i, p, key_, nin, nout, somme_c, somme_h) {
    print ""
    print "#### `Tick` en cache contre hors cache, même cas, même budget (classement calculé)"
    print ""
    print "| cas | budget | en cache : moyenne (`Tick`) | hors cache : moyenne (`Tick`) | hors cache contre en cache |"
    print "|---|---|---|---|---|"
    for (i = 1; i <= nk; i++) {
        key_ = order[i]
        nin = nout = somme_c = somme_h = 0
        for (p = 1; p <= np; p++) {
            if (pk[p] != key_ || pr[p] != kb[i]) continue
            if (ph[p] == 0) { nin++; somme_c += pt[p] }
            else if (ph[p] == pr[p]) { nout++; somme_h += pt[p] }
        }
        if (nin && nout)
            printf "| `%s` | %d | %.0f (%d) | %.0f (%d) | %+.1f %% |\n", kcas[i], kb[i], somme_c / nin, nin, somme_h / nout, nout, 100 * (somme_h / nout - somme_c / nin) / (somme_c / nin)
    }
}
/^### / {
    cas = $2
    b = field($0, "budget") + 0
    split(cas, dims, "x")
    key = cas SUBSEP b
    if (!(key in seen)) { seen[key] = 1; order[++nk] = key; kcas[nk] = cas; kb[nk] = b }
    worst = -1
    somme = 0
    next
}
/^EVENT / {
    idx = field($0, "index") + 0
    ins = field($0, "insns") + 0
    r = field($0, "rebuilds") + 0
    # La somme des événements exclut l\047écriture des lignes EVENT, que compte le total du firmware.
    if (idx == 0) { add("trame_recon", r); somme = ins; next }
    somme += ins
    np++
    pk[np] = key; pidx[np] = idx; pt[np] = ins; pr[np] = r; pm[np] = dims[2] + 0
    pj[np] = dims[1] * dims[2]
    ph[np] = hors(idx, b, dims[1] + 0)
    if (ins > worst) { worst = ins; wr = r; wh = ph[np]; wi = idx }
    next
}
/^RESULT / {
    status = field($0, "status")
    if (status != "ok") {
        phase = field($0, "phase")
        fail[key] = fail[key] " " status (phase == "" ? "" : "(" phase ")")
        add("pile", field($0, "stack_used"))
        next
    }
    ok[key]++
    add("tick", field($0, "emu_revoke_tick_worst_insns"))
    add("evt", field($0, "emu_revoke_worst_insns"))
    add("trame", field($0, "emu_revoke_frame_insns"))
    add("total", somme ? somme : field($0, "emu_revoke_total_insns"))
    add("attente", field($0, "recalc_ticks"))
    add("recalc", field($0, "m_recalc"))
    add("pic", field($0, "m_pic"))
    add("pile", field($0, "stack_used"))
    add("recon", wr); add("hors", wh); add("rang", wi)
    next
}
# Moindres carrés de `fixe + r x (entité + M x opération)` sur les Tick des journaux d\047au moins
# 200 opérations : à 160 (8x20), le coût par opération est nettement plus bas (voir modèle par cas).
function feats(p, x) { x[1] = 1; x[2] = pr[p]; x[3] = pr[p] * pm[p] }
function predict(p,    x) { feats(p, x); return coef[1] * x[1] + coef[2] * x[2] + coef[3] * x[3] }
function fit(    n, p, i, j, q, f, a, x, t, e, rel, maxe, maxrel, sum2, key_, so, sp, s, best, bp) {
    for (p = 1; p <= np; p++) {
        if (pj[p] < 200) continue
        n++
        feats(p, x)
        for (i = 1; i <= 3; i++) {
            for (j = 1; j <= 3; j++) a[i, j] += x[i] * x[j]
            a[i, 4] += x[i] * pt[p]
        }
    }
    if (n < 20) return
    for (i = 1; i <= 3; i++) {
        q = i
        for (j = i + 1; j <= 3; j++) if (a[j, i] * a[j, i] > a[q, i] * a[q, i]) q = j
        for (j = 1; j <= 4; j++) { t = a[i, j]; a[i, j] = a[q, j]; a[q, j] = t }
        for (j = 1; j <= 3; j++) {
            if (j == i) continue
            f = a[j, i] / a[i, i]
            for (p = i; p <= 4; p++) a[j, p] -= f * a[i, p]
        }
    }
    for (i = 1; i <= 3; i++) coef[i] = a[i, 4] / a[i, i]
    for (p = 1; p <= np; p++) {
        if (pj[p] < 200) continue
        e = pt[p] - predict(p); rel = 100 * e / pt[p]
        if (e < 0) e = -e
        if (rel < 0) rel = -rel
        if (e > maxe) maxe = e
        if (rel > maxrel) maxrel = rel
        sum2 += rel * rel
    }
    print ""
    print "#### Modèle commun aux journaux de 224 à 240 opérations : fixe + r x (entité + M x opération)"
    print ""
    printf "Coefficients (insns, ajustés sur %d `Tick`) : fixe %.0f ; par entité reconstruite %.0f ;\npar entité et par opération d\047historique %.0f.\n", n, coef[1], coef[2], coef[3]
    printf "Écart aux points : maximum %.0f insns ; relatif maximum %.1f %%, quadratique moyen %.1f %%.\n", maxe, maxrel, sqrt(sum2 / n)
    print ""
    print "| cas | budget | pire `Tick` mesuré (moyenne des graines) | ajusté au même rang | écart |"
    print "|---|---|---|---|---|"
    for (i = 1; i <= nk; i++) {
        key_ = order[i]; if (!ok[key_]) continue
        split(kcas[i], d, "x")
        if (d[1] * d[2] < 200) continue
        so = sp = s = 0
        delete best; delete bp
        for (p = 1; p <= np; p++) {
            if (pk[p] != key_) continue
            if (p == 1 || pk[p - 1] != key_ || pidx[p] <= pidx[p - 1]) s++
            if (pt[p] > best[s]) { best[s] = pt[p]; bp[s] = p }
        }
        for (j = 1; j <= s; j++) { so += best[j]; sp += predict(bp[j]) }
        printf "| `%s` | %d | %.0f | %.0f | %+.1f %% |\n", kcas[i], kb[i], so / s, sp / s, 100 * (so - sp) / so
    }
}
END {
    if (mode == "resume") {
        split("tick:pire_tick evt:pire_evenement total:revocation_totale attente:N_attente recalc:M_recalc pic:M_pic pile:pile", names, " ")
        for (i = 1; i <= nk; i++) {
            key = order[i]; if (!ok[key]) continue
            for (j = 1; j <= 7; j++) {
                split(names[j], nm, ":")
                printf "%s b%d %s médiane %s p99 %s\n", kcas[i], kb[i], nm[2], med(m[key, nm[1]]), maxi(m[key, nm[1]])
            }
        }
        exit
    }
    print "#### Instructions émulées : médiane [min - max] des graines"
    print ""
    print "| cas | budget | pire `Tick` de recalcul | reconstructions dans ce `Tick` (mesuré) | dont hors cache (calculé) | `FrameReceived` de révocation | pire événement | révocation totale | `N_attente` (`Tick`) |"
    print "|---|---|---|---|---|---|---|---|---|"
    for (i = 1; i <= nk; i++) {
        key = order[i]
        if (!ok[key]) { printf "| `%s` | %d | échec :%s | - | - | - | - | - | - |\n", kcas[i], kb[i], fail[key]; continue }
        note = fail[key] == "" ? "" : " (" ok[key] " graines ; échec :" fail[key] ")"
        printf "| `%s` | %d | %s%s | %s | %s | %s | %s | %s | %s |\n", kcas[i], kb[i], span(m[key, "tick"]), note, span(m[key, "recon"]), span(m[key, "hors"]), span(m[key, "trame"]), span(m[key, "evt"]), span(m[key, "total"]), span(m[key, "attente"])
    }
    print ""
    print "#### Mémoire (o) : médiane [min - max] des graines"
    print ""
    print "| cas | budget | graines réussies | `M_recalc` | `M_pic` | pile utilisée |"
    print "|---|---|---|---|---|---|"
    for (i = 1; i <= nk; i++) {
        key = order[i]
        printf "| `%s` | %d | %d%s | %s | %s | %s |\n", kcas[i], kb[i], ok[key], fail[key] == "" ? "" : " (échec :" fail[key] ")", span(m[key, "recalc"]), span(m[key, "pic"]), span(m[key, "pile"])
    }
    if (np) {
        par_cas()
        cache()
        fit()
    }
}
' "${files[@]}"
