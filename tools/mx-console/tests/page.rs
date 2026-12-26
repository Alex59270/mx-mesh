//! La page entière, servie par le serveur et affichée par un navigateur sans fenêtre.

mod commun;
mod navigateur;

use commun::{start, PETIT};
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

#[test]
fn shows_why_a_run_failed() {
    let url = format!("http://{}/?scenario=absent&graine=1", start());
    if let Some(dom) = dom(&url, &scratch()) {
        assert_eq!(text_of(&dom, "message"), "Échec : scénario inconnu");
    }
}
