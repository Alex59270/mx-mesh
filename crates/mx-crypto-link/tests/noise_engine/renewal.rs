//! Deux moteurs autour d'un renouvellement de session de lien.

use super::*;

const DAY: u64 = 86_400_000;

fn renewed(event: &LinkEvent) -> bool {
    matches!(event, LinkEvent::Renewed { .. })
}

#[test]
fn a_renewal_gives_the_engine_no_link_down_and_loses_no_value_and_no_frame() -> AppResult<()> {
    for config in [EngineConfig::class_0(), EngineConfig::default()] {
        let mut net = Net::new(&config, None, true)?;
        net.run(35_000)?;
        let old = net.nodes[0].link.session();
        net.now = DAY - 3_000;
        net.run(1_000)?;
        let mut values: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
        for n in 0..50 {
            for (side, written) in values.iter_mut().enumerate() {
                let name = format!("s{side}n{n}");
                written.push(net.write(side, &name, Priority::Flash, 200)?);
            }
            net.run(STEP)?;
        }
        net.run(30_000)?;
        assert_ne!(net.nodes[0].link.session(), old);
        for side in 0..2 {
            assert_eq!(net.count(side, renewed), 1);
            assert_eq!(net.count(side, replaced), 0);
            assert_eq!(net.nodes[side].downs, 0);
            assert_eq!(net.nodes[side].link.stats().unauthenticated, 0);
            for value in &values[side] {
                assert!(net.nodes[1 - side].published.contains_key(value));
            }
        }
    }
    Ok(())
}

/// Le voisin s'éteint 10 s, 5 min avant l'échéance ; le survivant écrit pendant l'arrêt, puis le
/// voisin repart avec un lien neuf. Rend le temps, depuis la session neuve, au bout
/// duquel tout est arrivé.
fn restart_after_23_h_50(restores: bool) -> AppResult<u64> {
    let mut net = Net::new(&EngineConfig::class_0(), None, true)?;
    net.run(35_000)?;
    net.nodes[0].restores = restores;
    net.now = DAY - 500_000;
    // Les envois périodiques reprennent leur rythme après le saut.
    net.run(200_000)?;
    let mut values = Vec::new();
    for n in 0..10 {
        values.push(net.write(0, &format!("arret{n}"), Priority::Routine, 200)?);
    }
    for _ in 0..100 {
        net.turn(&mut |_, _| true)?;
    }
    // Le voisin repart de zéro : moteur et lien neufs.
    let air = Air::default();
    let link = link(1, &air, 2, INNER_BUDGET)?;
    net.nodes[1] = Node::new(1, link, air, &EngineConfig::class_0(), true)?;
    for _ in 0..1_000 {
        if net.count(0, renewed) > 0 {
            break;
        }
        net.turn(&mut |_, _| false)?;
    }
    assert_eq!(net.count(0, renewed), 1);
    assert_eq!(net.count(0, replaced), 0);
    let opened = net.now;
    for _ in 0..3_000 {
        if net.arrived(&values) == values.len() {
            return Ok(net.now - opened);
        }
        net.turn(&mut |_, _| false)?;
    }
    Err("valeurs perdues".into())
}

#[test]
fn a_neighbor_restarted_after_23_h_50_gets_at_once_what_was_written_while_it_was_off(
) -> AppResult<()> {
    let restored = restart_after_23_h_50(true)?;
    eprintln!("retour du lien : {restored} ms");
    assert!(restored <= 5_000, "{restored} ms");
    // Sans le retour du lien, rien n'est perdu mais il faut attendre l'échange périodique.
    let left_alone = restart_after_23_h_50(false)?;
    eprintln!("sans le retour du lien : {left_alone} ms");
    assert!(left_alone >= 30_000, "{left_alone} ms");
    Ok(())
}

/// La façade ne signale rien au moteur à un renouvellement et rend le crédit par
/// `poll_released` : les octets en vol doivent lui revenir quand même.
#[test]
fn announced_bytes_leave_no_link_blocked_by_a_renewal() -> AppResult<()> {
    let mut net = Net::new(&EngineConfig::class_0(), Some(SLOW), true)?;
    for node in &mut net.nodes {
        node.announces = true;
        node.restores = false;
    }
    net.run(35_000)?;
    net.now = DAY - 3_000;
    net.run(1_000)?;
    let mut values = Vec::new();
    for n in 0..30 {
        values.push(net.write(0, &format!("r{n}"), Priority::Routine, 400)?);
    }
    net.run(600_000)?;
    for n in 0..5 {
        values.push(net.write(0, &format!("apres{n}"), Priority::Flash, 400)?);
        net.run(2_000)?;
    }
    net.run(600_000)?;
    assert_eq!(net.count(0, renewed), 1);
    assert_eq!(net.count(0, replaced), 0);
    assert_eq!(net.arrived(&values), values.len());
    Ok(())
}
