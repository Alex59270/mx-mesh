//! La logique de la page, sans affichage : `web/logique.js`, évaluée dans un navigateur.

mod navigateur;

use std::fs;

use navigateur::{dom, scratch, text_of};

/// Deux nœuds, un lien coupé de 2 000 à 6 000 ms.
const TRACE: &str = concat!(
    r#"{"type":"header","format_version":1,"mode":"détaillé","scenario":"x","seed":1,"duration_ms":10000,"nodes":["a","b"],"links":[{"name":"a-b","a":0,"b":1,"latency_ms":50,"forward_rate_bps":null,"backward_rate_bps":null}]}"#,
    "\n",
    r#"{"type":"journal","t_ms":0,"node":0,"held":0,"missing":0}"#,
    "\n",
    r#"{"type":"journal","t_ms":0,"node":1,"held":0,"missing":0}"#,
    "\n",
    r#"{"type":"sent","t_ms":0,"link":0,"dir":"forward","len":10}"#,
    "\n",
    r#"{"type":"sent","t_ms":999,"link":0,"dir":"forward","len":5}"#,
    "\n",
    r#"{"type":"sent","t_ms":1000,"link":0,"dir":"forward","len":7}"#,
    "\n",
    r#"{"type":"lost","t_ms":1000,"link":0,"dir":"backward","len":3}"#,
    "\n",
    r#"{"type":"dropped","t_ms":1500,"link":0,"dir":"backward","len":3}"#,
    "\n",
    r#"{"type":"lost_asleep","t_ms":1600,"link":0,"dir":"backward","len":3}"#,
    "\n",
    r#"{"type":"delivered","t_ms":1700,"link":0,"dir":"forward","len":99}"#,
    "\n",
    r#"{"type":"cut","t_ms":2000,"link":0}"#,
    "\n",
    r#"{"type":"journal","t_ms":3000,"node":1,"held":0,"missing":2}"#,
    "\n",
    r#"{"type":"journal","t_ms":3000,"node":0,"held":2,"missing":0}"#,
    "\n",
    r#"{"type":"restore","t_ms":6000,"link":0}"#,
    "\n",
    r#"{"type":"journal","t_ms":6100,"node":1,"held":2,"missing":0}"#,
    "\n",
    r#"{"type":"sent","t_ms":10000,"link":0,"dir":"backward","len":4}"#,
    "\n",
    r#"{"type":"result","reunion_ms":6000,"t_converge_ms":100,"identical_journals":true,"identical_states":true}"#,
    "\n",
);

/// JSON de l'expression `expression`, `trace` désignant le texte [`TRACE`].
fn eval(expression: &str) -> Option<String> {
    let dir = scratch();
    let page = dir.join("page.html");
    let logic = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/web/logique.js"))
        .expect("logique.js");
    let trace = serde_json::to_string(TRACE).expect("JSON");
    fs::write(
        &page,
        format!(
            "<meta charset=utf-8><pre id=r></pre><script>{logic}</script><script>\
             const trace = {trace}; let r;\
             try {{ r = JSON.stringify({expression}); }} catch (e) {{ r = 'ERREUR ' + e.message; }}\
             document.getElementById('r').textContent = r;</script>"
        ),
    )
    .expect("page");
    let url = format!("file:///{}", page.display().to_string().replace('\\', "/"));
    dom(&url, &dir).map(|dom| text_of(&dom, "r"))
}

fn check(expression: &str, expected: &str) {
    if let Some(found) = eval(expression) {
        assert_eq!(found, expected, "{expression}");
    }
}

#[test]
fn state_at_an_instant_takes_the_last_journal_line() {
    check(
        "[0, 2999, 3000, 6099, 6100, 10000].map(t => \
         MX.etatA(MX.lireTrace(trace), t).noeuds.map(n => [n.manquantes, n.detenues]))",
        "[[[0,0],[0,0]],[[0,0],[0,0]],[[0,2],[2,0]],[[0,2],[2,0]],[[0,2],[0,2]],[[0,2],[0,2]]]",
    );
}

#[test]
fn a_link_is_cut_from_the_cut_line_until_the_restore_line() {
    check(
        "[1999, 2000, 5999, 6000].map(t => MX.etatA(MX.lireTrace(trace), t).liens[0].coupe)",
        "[false,true,true,false]",
    );
}

#[test]
fn traffic_is_summed_per_interval_and_direction_with_lost_and_refused_apart() {
    check(
        "[0, 999, 1000, 10000].map(t => { const e = MX.etatA(MX.lireTrace(trace, 10), t); \
         return [e.debut, e.fin, ...e.liens[0].sens.map(s => [s.octets, s.perdues, s.refusees])]; })",
        "[[0,1000,[15,0,0],[0,0,0]],[0,1000,[15,0,0],[0,0,0]],\
         [1000,2000,[7,0,0],[0,2,1]],[9000,10000,[0,0,0],[4,0,0]]]",
    );
}

#[test]
fn the_interval_is_the_smallest_round_step_that_fits_the_count() {
    check(
        "[[10000, 10], [10001, 10], [3600000, 240], [7200000, 240], [1, 240]]\
         .map(([d, n]) => MX.pas(d, n))",
        "[1000,2000,15000,30000,100]",
    );
}

#[test]
fn a_step_curve_grouped_by_column_keeps_the_maximum_and_the_carried_value() {
    // Colonnes de 10 ms : le pic de 9 dans la première ne doit pas disparaître, la troisième ne
    // voit aucun point et garde la valeur en cours.
    check(
        "MX.regrouper({t: [0, 3, 4, 10, 35], v: [1, 9, 2, 5, 4]}, 0, 40, 4)",
        "[9,5,5,5]",
    );
    check("MX.regrouper({t: [20], v: [3]}, 0, 40, 4)", "[0,0,3,3]");
}

#[test]
fn simultaneous_cuts_share_one_band_that_names_them_all() {
    check(
        "MX.bandes([{nom: 'r1-b', coupures: [[10, 30]]}, {nom: 'r1-c', coupures: [[10, 30]]}, \
         {nom: 'r1-r2', coupures: [[20, 50], [60, 70]]}])",
        "[{\"debut\":10,\"fin\":20,\"noms\":[\"r1-b\",\"r1-c\"]},\
         {\"debut\":20,\"fin\":30,\"noms\":[\"r1-b\",\"r1-c\",\"r1-r2\"]},\
         {\"debut\":30,\"fin\":50,\"noms\":[\"r1-r2\"]},\
         {\"debut\":60,\"fin\":70,\"noms\":[\"r1-r2\"]}]",
    );
}

#[test]
fn a_truncated_or_foreign_trace_is_refused() {
    check(
        "MX.lireTrace(trace.slice(0, trace.indexOf('{\"type\":\"result\"')))",
        "ERREUR trace tronquée : pas de ligne « result »",
    );
    check(
        "MX.lireTrace(trace.replace('\"format_version\":1', '\"format_version\":2'))",
        "ERREUR format de trace 2 : seule la version 1 est lue",
    );
    check("MX.lireTrace('')", "ERREUR trace vide");
}

#[test]
fn the_map_keeps_every_node_apart_and_inside_the_frame() {
    check(
        "[2, 3, 5, 8].every(n => { \
           const liens = Array.from({length: n - 1}, (_, i) => ({a: i, b: i + 1})); \
           const p = MX.disposer(n, liens); \
           return p.length === n && p.every((a, i) => a.x >= 0 && a.x <= 1 && a.y >= 0 && a.y <= 1 \
             && p.every((b, j) => i === j || Math.hypot(a.x - b.x, a.y - b.y) > 0.1)); })",
        "true",
    );
}
