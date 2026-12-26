//! La page entière, servie par le serveur et affichée par un navigateur sans fenêtre.

mod commun;
mod navigateur;

use commun::{start, PETIT};
use mx_console::Server;
use mx_sim::scenario::Scenario;
use navigateur::{dom, scratch, text_of};
use serde_json::Value;

fn trace() -> Vec<Value> {
    let mut out = Vec::new();
    Scenario::parse(PETIT)
        .expect("scénario")
        .run_traced(1, &mut out)
        .expect("exécution");
    String::from_utf8(out)
        .expect("UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON"))
        .collect()
}

#[test]
fn shows_the_values_of_the_trace_at_the_instant_given_in_the_address() {
    let trace = trace();
    // Un instant de la coupure où une trame part sur `a-relais`, de `a` vers `relais`.
    let at = trace
        .iter()
        .find(|line| {
            line["type"] == "sent"
                && line["link"] == 0
                && line["dir"] == "forward"
                && line["t_ms"].as_u64() > Some(10_000)
        })
        .and_then(|line| line["t_ms"].as_u64())
        .expect("trame pendant la coupure");
    let url = format!(
        "http://{}/?scenario=petit&graine=1&t={}",
        start(),
        at as f64 / 1000.0
    );
    let Some(dom) = dom(&url, &scratch()) else {
        return;
    };
    assert!(dom.contains("data-etat=\"pret\""), "{dom}");
    for node in 0..3 {
        let last = trace
            .iter()
            .rfind(|line| {
                line["type"] == "journal"
                    && line["node"] == node
                    && line["t_ms"].as_u64() <= Some(at)
            })
            .expect("ligne journal");
        assert_eq!(
            text_of(&dom, &format!("n{node}-manquantes")),
            last["missing"].to_string()
        );
        assert_eq!(
            text_of(&dom, &format!("n{node}-detenues")),
            last["held"].to_string()
        );
    }
    // 120 s en 240 intervalles au plus : des intervalles de 500 ms.
    let sent: u64 = trace
        .iter()
        .filter(|line| {
            line["type"] == "sent"
                && line["link"] == 0
                && line["dir"] == "forward"
                && line["t_ms"].as_u64().map(|t| t / 500) == Some(at / 500)
        })
        .filter_map(|line| line["len"].as_u64())
        .sum();
    assert_eq!(text_of(&dom, "l0-s0-octets"), sent.to_string());
    assert_eq!(text_of(&dom, "l0-s0-etat"), "actif");
    assert_eq!(text_of(&dom, "l1-s0-etat"), "coupé");
}

fn open(scenarios: Option<std::path::PathBuf>, query: &str) -> Option<String> {
    let dir = scenarios.unwrap_or_else(commun::scenarios);
    let server = Server::bind(0, &dir).expect("écoute");
    let address = server.local_addr().expect("adresse");
    std::thread::spawn(move || server.serve());
    dom(&format!("http://{address}/?graine=1&{query}"), &scratch())
}

/// Millisecondes d'un instant écrit `h:mm:ss,d`.
fn millis(instant: &str) -> u64 {
    let (clock, tenth) = instant.split_once(',').expect("dixièmes");
    let seconds = clock.split(':').fold(0, |sum, part| {
        sum * 60 + part.parse::<u64>().expect("nombre")
    });
    seconds * 1000 + tenth.parse::<u64>().expect("nombre") * 100
}

#[test]
fn the_period_until_agreement_ends_the_page_shortly_after_it() {
    let trace = trace();
    let result = trace.last().expect("résultat");
    let agreement = result["reunion_ms"].as_u64().expect("réunion")
        + result["t_converge_ms"].as_u64().expect("accord");
    // `t` au-delà de la période : ramené à sa fin.
    let Some(dom) = open(None, "scenario=petit&periode=accord&t=119") else {
        return;
    };
    let shown = text_of(&dom, "instant");
    let (at, end) = shown.split_once(" / ").expect("instant / fin");
    assert_eq!(at, end);
    let end = millis(end);
    assert!(
        agreement <= end && end <= agreement * 11 / 10 + 1000 && end < 120_000,
        "{agreement} {end}"
    );
    // Le dernier intervalle ne compte rien de postérieur à la fin de la période.
    let step = 500;
    assert!(end <= 240 * step, "intervalles de 500 ms ou moins : {end}");
    assert!(text_of(&dom, "note-trafic").contains("intervalle de 0.5 s"));
    let start = (end - 1) / step * step;
    let sent: u64 = trace
        .iter()
        .filter(|line| {
            line["type"] == "sent"
                && line["link"] == 0
                && line["dir"] == "forward"
                && line["t_ms"]
                    .as_u64()
                    .is_some_and(|t| start <= t && t <= end)
        })
        .filter_map(|line| line["len"].as_u64())
        .sum();
    assert_eq!(text_of(&dom, "l0-s0-octets"), sent.to_string());
}

#[test]
fn an_unknown_period_shows_the_whole_duration() {
    if let Some(dom) = open(None, "scenario=petit&periode=autre&t=119") {
        assert_eq!(text_of(&dom, "instant"), "0:01:59,0 / 0:02:00,0");
    }
}

#[test]
fn without_agreement_the_period_cannot_be_chosen_and_the_page_says_why() {
    let dir = commun::scenarios();
    let apart = PETIT
        .replace("kind = \"restore\"", "kind = \"cut\"")
        .replace(
            "at_ms = 60_000\nlink = \"relais-c\"",
            "at_ms = 60_000\nlink = \"a-relais\"",
        );
    std::fs::write(dir.join("petit.toml"), apart).expect("scénario");
    if let Some(dom) = open(Some(dir), "scenario=petit&periode=accord&t=119") {
        assert_eq!(text_of(&dom, "instant"), "0:01:59,0 / 0:02:00,0");
        assert!(
            dom.contains("<select id=\"periode\" disabled=\"\">"),
            "{dom}"
        );
        assert!(text_of(&dom, "periode-note").contains("pas d'accord"));
    }
}

/// Contenu du graphique d'identifiant `id`.
fn chart<'a>(dom: &'a str, id: &str) -> &'a str {
    let (_, after) = dom
        .split_once(&format!("id=\"{id}\""))
        .unwrap_or_else(|| panic!("pas de graphique {id} : {dom}"));
    after.split_once("</svg>").expect("fin du graphique").0
}

#[test]
fn a_traffic_chart_shows_the_cuts_of_its_own_link_only() {
    let url = format!("http://{}/?scenario=petit&graine=1", start());
    let Some(dom) = dom(&url, &scratch()) else {
        return;
    };
    for direction in 0..2 {
        // `a-relais` n'est jamais coupé, `relais-c` l'est de 5 à 60 s.
        let untouched = chart(&dom, &format!("trafic-l0-s{direction}"));
        assert!(!untouched.contains("class=\"bande\""), "{untouched}");
        assert!(!untouched.contains("coupé"), "{untouched}");
        let cut = chart(&dom, &format!("trafic-l1-s{direction}"));
        assert!(cut.contains("class=\"bande\""), "{cut}");
        assert!(cut.contains("coupé : relais-c"), "{cut}");
    }
    assert!(chart(&dom, "graphe-retard").contains("coupé : relais-c"));
}

#[test]
fn shows_why_a_run_failed() {
    let url = format!("http://{}/?scenario=absent&graine=1", start());
    if let Some(dom) = dom(&url, &scratch()) {
        assert_eq!(text_of(&dom, "message"), "Échec : scénario inconnu");
    }
}
