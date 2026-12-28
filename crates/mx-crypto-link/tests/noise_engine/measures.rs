//! Mesures du relais d'un remplacement, à temps simulé : un débit d'environ 10 kbit/s, deux
//! nœuds, aucune perte sur le fil.
//!
//! Un cas court de chacune reste dans la suite. Les séries se rejouent par
//! `cargo test -p mx-crypto-link --release --test noise_engine long_series -- --ignored --nocapture`.

use super::*;

/// Charge d'une trame `LoRa` : au-delà, le temps d'antenne calculé n'aurait pas de sens.
const LORA_INNER: usize = 255;

/// Durée d'émission `LoRa` calculée, en microsecondes : SF7, 125 kHz, CR 4/5, préambule de 8
/// symboles, en-tête explicite, CRC. La même que pour les mesures de la poignée de main.
fn airtime_us(len: usize) -> u64 {
    let blocks = (8 * len as u64 + 16).div_ceil(28);
    (20_250 + 5_000 * blocks) * 1_024 / 1_000
}

/// Ce qu'un ou les deux nœuds ont remis au fil.
#[derive(Debug, Default, Clone, Copy)]
struct Cost {
    /// Messages de poignée de main et trames vides.
    handshake: (u64, u64),
    /// Trames de données du moteur.
    engine: (u64, u64),
}

impl Cost {
    fn add(&mut self, len: usize, kind: u8) {
        let slot = if kind != 4 || len == 25 {
            &mut self.handshake
        } else {
            &mut self.engine
        };
        slot.0 += len as u64;
        slot.1 += airtime_us(len);
    }
}

fn cost(net: &Net) -> Cost {
    let mut cost = Cost::default();
    for node in &net.nodes {
        for &(len, kind) in &node.air.0.borrow().sent {
            cost.add(len, kind);
        }
    }
    cost
}

fn median_and_most(mut values: Vec<u64>) -> (u64, u64) {
    values.sort_unstable();
    (values[values.len() / 2], values[values.len() - 1])
}

/// Délai jusqu'à la dernière de 100 écritures de 900 o, en millisecondes. `replaced_after` : le
/// voisin repart avec un lien neuf ce temps-là après les écritures.
fn big_queue(seed: u64, replaced_after: Option<u64>) -> AppResult<u64> {
    let config = EngineConfig::class_0();
    let mut net = Net::seeded(&config, Some(SLOW), true, INNER_BUDGET, seed)?;
    net.run(35_000)?;
    let start = net.now;
    let mut values = Vec::new();
    for n in 0..100 {
        values.push(net.write(0, &format!("b{n}"), Priority::Routine, 900)?);
    }
    if let Some(after) = replaced_after {
        net.run(after)?;
        net.restart_link(1, 2 + 2 * seed)?;
    }
    while net.arrived(&values) < values.len() {
        assert!(
            net.now - start < 3_600_000,
            "graine {seed} : {}/{} après une heure",
            net.arrived(&values),
            values.len()
        );
        net.turn(&mut |_, _| false)?;
    }
    assert_eq!(
        net.count(0, replaced),
        usize::from(replaced_after.is_some()),
        "graine {seed}"
    );
    let published = &net.nodes[1].published;
    let last = values.iter().map(|value| published[value]).max();
    Ok(last.ok_or("rien")? - start)
}

/// L'instant du remplacement varie avec la graine, pendant que la file s'écoule.
fn restart_at(seed: u64) -> u64 {
    2_000 + seed * 6_100
}

#[test]
fn a_big_queue_still_arrives_whole_across_a_relayed_replacement() -> AppResult<()> {
    let without = big_queue(0, None)?;
    let with = big_queue(0, Some(restart_at(3)))?;
    eprintln!("file de 100 × 900 o : {without} ms sans remplacement, {with} ms avec");
    assert!(with > without, "le remplacement ne coûte rien ?");
    Ok(())
}

#[test]
#[ignore = "série longue : délai d'une grosse file, 12 graines"]
fn long_series_of_a_big_queue_across_a_relayed_replacement() -> AppResult<()> {
    const SEEDS: u64 = 12;
    let (mut without, mut with) = (Vec::new(), Vec::new());
    for seed in 0..SEEDS {
        without.push(big_queue(seed, None)?);
        with.push(big_queue(seed, Some(restart_at(seed)))?);
    }
    println!("sans : {without:?}\navec : {with:?}");
    println!(
        "{SEEDS} graines, médiane / maximum en ms : sans {:?}, avec {:?}",
        median_and_most(without),
        median_and_most(with)
    );
    Ok(())
}

/// Une demande de poignée de main du second nœud, tirée d'un autre lien que le sien.
fn a_request() -> AppResult<Vec<u8>> {
    let other = Air::default();
    link(1, &other, 9, INNER_BUDGET)?.poll(Millis(0))?;
    let request = other.0.borrow_mut().queued.pop_front().ok_or("rien")?;
    Ok(request)
}

/// Débit d'environ 1 Mbit/s.
const FAST: usize = 12_500;

/// Sous 20 demandes par tour, chaque réponse étant remise au fil après les trames mx en attente.
#[test]
fn answers_to_repeated_requests_do_not_starve_the_engine_on_a_fast_link() -> AppResult<()> {
    let mut net = Net::new(&EngineConfig::class_0(), Some(FAST), true)?;
    net.run(35_000)?;
    let request = a_request()?;
    let start = net.now;
    let mut values = Vec::new();
    while net.now - start < 60_000 {
        {
            let mut wire = net.nodes[0].air.0.borrow_mut();
            for _ in 0..20 {
                wire.incoming.push_back((id(1), request.clone()));
            }
        }
        let elapsed = net.now - start;
        if elapsed % 2_000 == 0 {
            let name = format!("f{elapsed}");
            values.push((elapsed, net.write(0, &name, Priority::Flash, 200)?));
        }
        net.turn(&mut |_, _| false)?;
    }
    net.run(5_000)?;
    for (at, value) in &values {
        let published = net.nodes[1].published.get(value);
        let delay = published.map(|published| published - start - at);
        assert!(
            delay.is_some_and(|delay| delay <= 1_000),
            "écriture à {at} ms : {delay:?}"
        );
    }
    Ok(())
}

/// Délai jusqu'à la dernière de 10 écritures de 200 o, en millisecondes, et les demandes
/// auxquelles leur émetteur a répondu. `requests` : pendant 60 s, il reçoit à chaque tour une
/// demande de son voisin. Les écritures sont faites à la moitié de ce temps, demandes ou non.
fn writes_beside_requests(requests: bool) -> AppResult<(u64, u64)> {
    let mut net = Net::new(&EngineConfig::class_0(), Some(SLOW), true)?;
    net.run(35_000)?;
    let request = a_request()?;
    let before = net.nodes[0].link.stats().answered_requests;
    let start = net.now;
    let mut values = Vec::new();
    while values.is_empty() || net.arrived(&values) < values.len() || net.now - start < 60_000 {
        let elapsed = net.now - start;
        assert!(elapsed < 600_000, "{}", net.arrived(&values));
        if requests && elapsed < 60_000 {
            let mut wire = net.nodes[0].air.0.borrow_mut();
            wire.incoming.push_back((id(1), request.clone()));
        }
        if elapsed == 30_000 {
            for n in 0..10 {
                values.push(net.write(0, &format!("d{n}"), Priority::Flash, 200)?);
            }
        }
        net.turn(&mut |_, _| false)?;
    }
    assert_eq!((net.count(0, replaced), net.count(0, closed)), (0, 0));
    let published = &net.nodes[1].published;
    let last = values.iter().map(|value| published[value]).max();
    let answered = net.nodes[0].link.stats().answered_requests - before;
    Ok((last.ok_or("rien")? - start - 30_000, answered))
}

#[test]
fn answers_to_repeated_requests_delay_the_writes_and_are_counted() -> AppResult<()> {
    let (without, none) = writes_beside_requests(false)?;
    let (with, answered) = writes_beside_requests(true)?;
    eprintln!("10 × 200 o : {without} ms sans demande, {with} ms avec");
    assert_eq!((none, answered), (0, 600));
    assert!(with > 2 * without, "{without} {with}");
    Ok(())
}

/// Ce que deux moteurs au repos, qui tiennent 20 états, remettent au fil autour d'un
/// remplacement relayé, jusqu'à 20 s après lui : sans lui puis avec lui, sur la même durée.
fn one_replacement(seed: u64, inner: usize) -> AppResult<[Cost; 2]> {
    let run = |replace: bool, turns: u64| -> AppResult<(Cost, u64)> {
        let config = EngineConfig::class_0();
        let mut net = Net::seeded(&config, Some(SLOW), true, inner, seed)?;
        net.run(35_000)?;
        for n in 0..20 {
            net.write(0, &format!("e{n}"), Priority::Routine, 100)?;
        }
        net.run(120_000 + seed * 7_300)?;
        for node in &net.nodes {
            node.air.0.borrow_mut().sent.clear();
        }
        let mut end = turns;
        let mut turn = 0;
        while turn < end {
            assert!(turn < 2_000, "graine {seed} : pas de remplacement");
            // Avant 30 s de silence, la règle du doute ne demande rien.
            if replace && turn % 10 == 0 && net.count(0, replaced) == 0 {
                net.inject(0);
            }
            net.turn(&mut |_, _| false)?;
            turn += 1;
            if replace && end == u64::MAX && net.count(0, replaced) > 0 {
                end = turn + 200;
            }
        }
        Ok((cost(&net), turn))
    };
    let (with, turns) = run(true, u64::MAX)?;
    let (without, _) = run(false, turns)?;
    Ok([without, with])
}

#[test]
fn a_relayed_replacement_at_rest_costs_a_bounded_number_of_bytes() -> AppResult<()> {
    let [quiet, replaced] = one_replacement(0, LORA_INNER)?;
    eprintln!("sans : {quiet:?}\navec : {replaced:?}");
    // Deux poignées de main croisées au plus.
    let handshake = replaced.handshake.0 - quiet.handshake.0;
    assert!((1..=900).contains(&handshake), "{handshake}");
    // Le rattrapage d'états déjà communs : une réconciliation au plus.
    assert!(
        replaced.engine.0 <= quiet.engine.0 + 600,
        "{quiet:?} {replaced:?}"
    );
    Ok(())
}

#[test]
#[ignore = "série longue : coût d'un remplacement relayé, 10 graines et deux charges"]
fn long_series_of_the_cost_of_a_relayed_replacement() -> AppResult<()> {
    for inner in [LORA_INNER, INNER_BUDGET] {
        let runs = (0..10)
            .map(|seed| one_replacement(seed, inner))
            .collect::<AppResult<Vec<_>>>()?;
        for (name, side) in [("sans", 0), ("avec", 1)] {
            let pick = |of: fn(&Cost) -> u64| {
                median_and_most(runs.iter().map(|run| of(&run[side])).collect())
            };
            println!(
                "lien {inner} o, {name} remplacement, médiane / maximum, deux nœuds : poignée de main {:?} o {:?} µs ; moteur {:?} o {:?} µs",
                pick(|c| c.handshake.0),
                pick(|c| c.handshake.1),
                pick(|c| c.engine.0),
                pick(|c| c.engine.1),
            );
        }
    }
    Ok(())
}

/// La première heure de deux moteurs qui reçoivent chacun, chaque seconde, une trame illisible
/// d'un tiers sans clé. `every` : une écriture du premier nœud à ce rythme, en secondes.
fn first_hour(seed: u64, third_party: bool, every: Option<u64>) -> AppResult<(Cost, usize)> {
    let config = EngineConfig::class_0();
    let mut net = Net::seeded(&config, Some(SLOW), true, LORA_INNER, seed)?;
    let mut written = 0;
    for turn in 0..36_000u64 {
        let second = turn % 10 == 0;
        if third_party && second {
            net.inject(0);
            net.inject(1);
        }
        if let Some(every) = every {
            if second && (turn / 10) % every == every - 1 {
                written += 1;
                net.write(0, &format!("h{written}"), Priority::Routine, 100)?;
            }
        }
        net.turn(&mut |_, _| false)?;
    }
    let replacements = net.count(0, replaced);
    Ok((cost(&net), replacements))
}

#[test]
fn the_first_hour_under_a_third_party_replaces_a_bounded_number_of_times() -> AppResult<()> {
    let (cost, replacements) = first_hour(0, true, None)?;
    eprintln!("première heure : {replacements} remplacements, {cost:?}");
    // L'écart entre deux doutes double depuis 30 s : sept demandes par nœud au plus dans l'heure.
    assert!((1..=14).contains(&replacements), "{replacements}");
    assert!(cost.handshake.0 <= 20_000, "{:?}", cost.handshake);
    assert!(cost.engine.0 <= 60_000, "{:?}", cost.engine);
    // Plus que les 1 506 o par nœud de la poignée de main seule, en silence, sur un lien rapide.
    // Deux moteurs ne se taisent pas : après chaque ouverture ils se synchronisent, la dernière
    // trame arrive chez l'un un tour après l'autre, et ils doutent ensuite à tour de rôle. Chaque
    // doute fait alors son propre remplacement, à une seule demande : 33 + 193 + 193 + 25 o.
    let (quiet, _) = first_hour(0, false, None)?;
    assert_eq!(quiet.handshake.0, 477);
    assert_eq!(replacements, 12);
    assert_eq!(cost.handshake.0, quiet.handshake.0 + 12 * 444);
    Ok(())
}

#[test]
#[ignore = "série longue : première heure sous un tiers sans clé, 10 graines"]
fn long_series_of_the_first_hour_of_two_engines_under_a_third_party() -> AppResult<()> {
    for (name, every) in [("silence", None), ("une écriture par 5 s", Some(5))] {
        for third_party in [false, true] {
            let all = (0..10)
                .map(|seed| first_hour(seed, third_party, every))
                .collect::<AppResult<Vec<_>>>()?;
            let pick =
                |of: fn(&(Cost, usize)) -> u64| median_and_most(all.iter().map(of).collect());
            println!(
                "{name}, tiers {third_party} : remplacements {:?} ; deux nœuds : poignée de main {:?} o {:?} µs ; moteur {:?} o {:?} µs",
                pick(|r| r.1 as u64),
                pick(|r| r.0.handshake.0),
                pick(|r| r.0.handshake.1),
                pick(|r| r.0.engine.0),
                pick(|r| r.0.engine.1),
            );
        }
    }
    Ok(())
}
