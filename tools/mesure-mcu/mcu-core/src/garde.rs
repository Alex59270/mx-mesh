//! Scénario de garde active : le nœud écrit des `state`, deux gardiens les accusent, puis l'un
//! d'eux est révoqué. `run_class_0` tourne avec `k = 0` et n'exerce rien de tout cela.
use alloc::vec::Vec;
use core::hint::black_box;

use mx_core::{Hlc, Millis, NodeId, OpId, Operation, ParentPrefix, Priority, UnixMillis};
use mx_crypto::{seal_verified, sign_custody_ack, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, HostTime, Ingestion, LinkId,
    Output, ReleasedBytes,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer};
use mx_registry::{enrolment, revocation, Registry};

use crate::runner::{Phase, Probe, RunError};
use crate::store::BTreeStore;

const START_MS: u64 = 1_767_225_600_000;
/// Un accusé porte cinq préfixes : c'est le lot que le moteur d'un gardien émet.
const ACK_BATCH: usize = 5;

/// `live_*` et `peak` en octets de tas ; les autres coûts en instructions émulées, nuls sans
/// compteur.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CustodyReport {
    pub written: usize,
    pub secured: usize,
    pub unsecured: usize,
    pub live_after_writes: usize,
    pub live_after_revoke: usize,
    pub peak: usize,
    pub ack_worst: u64,
    pub ack_total: u64,
    pub revoke_guardian: u64,
    pub tick_after_revoke: u64,
}

type Node = Engine<BTreeStore, Ed25519Signer, AllowAll>;

/// Graine passée par `black_box` : sans cela LTO peut calculer la signature à la compilation.
fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed(black_box([seed; 32]))
}

fn handle(
    node: &mut Node,
    probe: &mut impl Probe,
    event: Event,
) -> Result<(Output, u64), RunError> {
    let start = probe.read_instructions().unwrap_or(0);
    let output = node.handle(event).map_err(|_| RunError::EngineHandle)?;
    let end = probe.read_instructions().unwrap_or(0);
    Ok((output, end.saturating_sub(start)))
}

/// Rend leur crédit aux liens, comme un transport qui sérialise aussitôt, jusqu'à ce que le
/// moteur n'ait plus rien à envoyer.
fn deliver(
    node: &mut Node,
    probe: &mut impl Probe,
    output: Output,
    now: HostTime,
) -> Result<(), RunError> {
    let mut actions = output.actions;
    while let Some(action) = actions.pop() {
        if let Action::Send { to, frame } = action {
            let ready = Event::LinkReady {
                link: to,
                bytes: ReleasedBytes(frame.bytes.len()),
                now,
            };
            actions.extend(handle(node, probe, ready)?.0.actions);
        }
    }
    Ok(())
}

fn signed_by_admin(
    (entity, payload): (mx_core::EntityName, Vec<u8>),
    hlc: Hlc,
    admin: &Ed25519Signer,
) -> Result<(Frame, mx_core::VerifiedOp), RunError> {
    let op = Operation::new(
        entity,
        Vec::new(),
        hlc,
        admin.public_key(),
        Priority::Flash,
        payload,
    )
    .map_err(|_| RunError::RegistrySetup)?;
    let (envelope, verified) = seal_verified(op, admin).map_err(|_| RunError::RegistrySetup)?;
    let frame = encode_envelope_frame(&envelope, 400).map_err(|_| RunError::RegistrySetup)?;
    Ok((frame, verified))
}

fn count(output: &Output, wanted: impl Fn(&Action) -> bool) -> usize {
    output
        .actions
        .iter()
        .filter(|action| wanted(action))
        .count()
}

/// Écrit `writes` opérations `state` de 16 o sur `entities` entités avec `k = 2`, une toutes les
/// 100 ms ; les deux gardiens accusent chaque lot de cinq, puis le premier est révoqué à
/// horizon 0. Un dernier lot incomplet n'est pas accusé.
///
/// # Errors
///
/// Rend [`RunError`] si le registre ou le moteur échoue, ou si une écriture n'est pas insérée.
pub fn run_custody(
    entities: usize,
    writes: usize,
    probe: &mut impl Probe,
) -> Result<CustodyReport, RunError> {
    probe.on_phase(Phase::Init);
    let admin = signer(0xa1);
    let guardians = [signer(0x21), signer(0x22)];
    let local = signer(0x09);
    let mut registry =
        Registry::new("t1", [admin.public_key()]).map_err(|_| RunError::RegistrySetup)?;
    let members = [
        local.public_key(),
        guardians[0].public_key(),
        guardians[1].public_key(),
    ];
    for (rank, member) in members.iter().enumerate() {
        let entry = enrolment("t1", member).map_err(|_| RunError::RegistrySetup)?;
        let hlc = Hlc::from_raw(1_000 + rank as u64);
        let (_, verified) = signed_by_admin(entry, hlc, &admin)?;
        registry
            .admit(&verified)
            .map_err(|_| RunError::RegistrySetup)?;
    }
    let policy = StaticPolicy::new(local.public_key(), [members[1], members[2]])
        .map_err(|_| RunError::RegistrySetup)?;
    let mut node = Engine::with_access(
        BTreeStore::new(),
        local,
        registry,
        EngineConfig::class_0(),
        policy,
        AllowAll,
    );
    let links = [LinkId(1), LinkId(2)];
    let at = |step: usize| {
        let now = START_MS + 100 * step as u64;
        HostTime::new(UnixMillis(now), Millis(now))
    };
    probe.on_phase(Phase::Admit);
    let mut report = CustodyReport::default();
    let mut waiting: Vec<OpId> = Vec::new();
    for link in links {
        let up = Event::LinkUp { link, now: at(0) };
        let (output, _) = handle(&mut node, probe, up)?;
        deliver(&mut node, probe, output, at(0))?;
    }
    for step in 0..writes {
        let name = alloc::format!("/t1/c42/state/track/{:04x}", step % entities.max(1));
        let mut value = [0x5a; 16];
        value[..8].copy_from_slice(&(step as u64).to_be_bytes());
        let write = LocalWrite {
            entity: name.parse().map_err(|_| RunError::EngineHandle)?,
            priority: Priority::Routine,
            payload: mx_crdt::Mutation::Set(value.to_vec())
                .encode()
                .map_err(|_| RunError::EngineHandle)?,
        };
        let event = Event::LocalWrite {
            write,
            now: at(step),
        };
        let (output, _) = handle(&mut node, probe, event)?;
        let Some(Ingestion::Inserted(id)) = output.ingestions.first() else {
            return Err(RunError::EngineHandle);
        };
        waiting.push(*id);
        deliver(&mut node, probe, output, at(step))?;
        report.written += 1;
        probe.on_admitted(report.written, writes);
        if waiting.len() == ACK_BATCH {
            for (guardian, link) in guardians.iter().zip(links) {
                let prefixes: Vec<ParentPrefix> = waiting.iter().map(OpId::prefix).collect();
                let hlc = Hlc::from_raw((START_MS + 100 * step as u64) << 16);
                let ack = sign_custody_ack(hlc, prefixes, guardian)
                    .map_err(|_| RunError::EngineHandle)?;
                let event = Event::FrameReceived {
                    from: link,
                    peer: NodeId(guardian.public_key().0),
                    frame: Frame {
                        bytes: mx_engine::encode_custody_ack_frame(&ack, 200)
                            .map_err(|_| RunError::EngineHandle)?
                            .bytes,
                    },
                    now: at(step),
                };
                let (output, spent) = handle(&mut node, probe, event)?;
                report.secured += count(&output, |action| matches!(action, Action::Secured(_)));
                report.ack_total += spent;
                report.ack_worst = report.ack_worst.max(spent);
                deliver(&mut node, probe, output, at(step))?;
            }
            waiting.clear();
            let (output, _) = handle(&mut node, probe, Event::Tick { now: at(step) })?;
            deliver(&mut node, probe, output, at(step))?;
        }
    }
    report.live_after_writes = probe.live_bytes();
    probe.on_phase(Phase::Revoke);
    let entry =
        revocation("t1", &members[1], Hlc::from_raw(0)).map_err(|_| RunError::RegistrySetup)?;
    let (frame, _) = signed_by_admin(entry, Hlc::from_raw(START_MS << 16), &admin)?;
    let event = Event::FrameReceived {
        from: links[1],
        peer: NodeId(members[2].0),
        frame,
        now: at(writes),
    };
    let (output, spent) = handle(&mut node, probe, event)?;
    report.unsecured = count(&output, |action| matches!(action, Action::Unsecured(_)));
    report.revoke_guardian = spent;
    drop(output);
    let tick = Event::Tick {
        now: at(writes + 1),
    };
    let (_, spent) = handle(&mut node, probe, tick)?;
    report.tick_after_revoke = spent;
    report.live_after_revoke = probe.live_bytes();
    report.peak = probe.peak_bytes();
    probe.on_phase(Phase::Done);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::run_custody;
    use crate::runner::Probe;

    struct Blind;

    impl Probe for Blind {
        fn live_bytes(&self) -> usize {
            0
        }
        fn peak_bytes(&self) -> usize {
            0
        }
        fn reset_peak(&mut self) {}
    }

    #[test]
    fn every_write_is_secured_then_unsecured_by_the_revocation() {
        for entities in [1, 12] {
            let report = run_custody(entities, 60, &mut Blind).expect("scénario de garde");
            assert_eq!(report.written, 60);
            assert_eq!(report.secured, 60);
            assert_eq!(report.unsecured, 60);
        }
    }
}
