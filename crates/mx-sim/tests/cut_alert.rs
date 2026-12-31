//! Coupure muette, voisin qui écrit chaque seconde, relance sur réception : une alerte `Flash`
//! écrite juste avant le retour n'attend pas l'échange périodique.

use mx_core::{EntityName, Millis, Priority, UnixMillis};
use mx_engine::EngineConfig;
use mx_ports::{LocalWrite, Store};
use mx_sim::{Simulation, START};
use mx_transport_sim::{LinkParams, Permille};

fn name(text: &str) -> EntityName {
    text.parse().expect("nom")
}

fn at(ms: u64) -> UnixMillis {
    UnixMillis(START.0 + ms)
}

fn write(sim: &mut Simulation, node: usize, entity: &str, priority: Priority) {
    let write = LocalWrite {
        entity: name(entity),
        priority,
        payload: vec![7; 40],
    };
    sim.write(node, write).expect("écriture");
}

/// Coupure de `cut` ms commencée à `cut_start` ; A écrit une alerte 500 ms avant sa fin. Rend le
/// temps entre la fin de la coupure et l'arrivée de l'alerte chez B.
fn delay_after_the_return(cut_start: u64, cut: u64) -> u64 {
    let cut_end = cut_start + cut;
    let mut sim = Simulation::with_config(1, 2, EngineConfig::default()).expect("simulation");
    let params = LinkParams {
        latency: Millis(50),
        loss: Permille::try_from(0).expect("au plus 1000"),
    };
    let link = sim.connect(0, 1, params).expect("lien");
    sim.set_link_auto_restore(link, true).expect("lien");
    let alert = "/t1/c42/obs/alert/x";
    // Borne : 40 s après le retour, plus que la période de 30 s.
    for turn in 1..=(cut_end + 40_000) / 100 {
        let ms = turn * 100;
        sim.run_until(at(ms)).expect("avance");
        // Un hôte qui tourne toutes les 100 ms : la période n'attend pas un multiple exact.
        sim.tick_all().expect("tour");
        if ms == cut_start || ms == cut_end {
            sim.set_link_muted(link, ms == cut_start).expect("lien");
        }
        if ms % 1_000 == 0 {
            write(&mut sim, 1, "/t1/c42/obs/track/live", Priority::Routine);
        }
        if ms == cut_end - 500 {
            write(&mut sim, 0, alert, Priority::Flash);
        }
        let held = sim.engine(1).expect("nœud").store();
        if held.latest_obs(&name(alert)).expect("lu").is_some() {
            return ms - cut_end;
        }
    }
    panic!("l'alerte n'est pas arrivée en 40 s");
}

/// 60 phases : la coupure commence de 60 à 89,5 s après le départ, pas de 500 ms.
fn worst_over_sixty_phases(cut: u64) -> u64 {
    (0..60)
        .map(|phase| delay_after_the_return(60_000 + phase * 500, cut))
        .max()
        .expect("soixante phases")
}

#[test]
fn after_a_five_second_cut_an_alert_arrives_within_2_s_of_the_return() {
    let worst = worst_over_sixty_phases(5_000);
    println!("5 s : pire {worst} ms");
    assert!(worst < 2_000, "{worst} ms");
}

#[test]
fn after_a_twenty_second_cut_an_alert_arrives_within_2_s_of_the_return() {
    let worst = worst_over_sixty_phases(20_000);
    println!("20 s : pire {worst} ms");
    assert!(worst < 2_000, "{worst} ms");
}
