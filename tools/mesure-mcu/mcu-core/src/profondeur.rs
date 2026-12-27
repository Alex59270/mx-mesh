//! Trames les plus imbriquées remises au moteur en classe 0, une mesure de pile par trame.
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use core::hint::black_box;

use mx_core::{Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{seal_verified, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{encode_envelope_frame, Engine, EngineConfig, Event, HostTime, LinkId};
use mx_ports::{AllowAll, Frame, Signer};
use mx_registry::{enrolment, Registry};

use crate::runner::RunError;
use crate::store::BTreeStore;

const START_MS: u64 = 1_767_225_600_000;
const TAGS: [u8; 6] = [0x00, 0x01, 0x03, 0x04, 0x05, 0x06];
const COMPOSITE: u8 = 0x02;

type Node = Engine<BTreeStore, Ed25519Signer, AllowAll>;

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed(black_box([seed; 32]))
}

/// `depth` tableaux emboîtés, le dernier vide.
fn arrays(depth: usize) -> Vec<u8> {
    let mut bytes = vec![0x81; depth - 1];
    bytes.push(0x80);
    bytes
}

/// `depth` maps emboîtées par la valeur.
fn map_values(depth: usize) -> Vec<u8> {
    let mut bytes = [0xa1, 0x00].repeat(depth - 1);
    bytes.push(0xa0);
    bytes
}

/// `depth` maps emboîtées par la clé.
fn map_keys(depth: usize) -> Vec<u8> {
    let mut bytes = vec![0xa1; depth - 1];
    bytes.push(0xa0);
    bytes.extend(vec![0x00; depth - 1]);
    bytes
}

fn framed(tag: u8, body: &[u8]) -> Vec<u8> {
    [&[tag][..], body].concat()
}

/// Trame composite d'un seul élément.
fn composite(tag: u8, body: &[u8]) -> Vec<u8> {
    let len = u16::try_from(body.len()).unwrap_or(u16::MAX).to_be_bytes();
    [&[COMPOSITE, tag, len[0], len[1]][..], body].concat()
}

/// Entrée de parents d'une opération `state`, sept conteneurs emboîtés : la trame `06` valide
/// la plus profonde.
fn deepest_sync() -> Vec<u8> {
    let mut bytes = vec![
        0x06, 0x83, 0x00, 0x00, 0x81, 0x82, 0xf6, 0x82, 0x02, 0x81, 0x82,
    ];
    bytes.extend([0x58, 0x20]);
    bytes.extend([0x11; 32]);
    bytes.push(0x81);
    bytes.extend([0x58, 0x20]);
    bytes.extend([0x22; 32]);
    bytes
}

fn deliver(node: &mut Node, frame: &[u8], now: HostTime) -> bool {
    let event = Event::FrameReceived {
        from: LinkId(7),
        peer: NodeId([0; 32]),
        frame: Frame {
            bytes: frame.to_vec(),
        },
        now,
    };
    let mut handled = node.handle(event).is_ok();
    for step in 1..=4 {
        let at = now.unix.0 + step * 1_000;
        let now = HostTime::new(UnixMillis(at), Millis(at));
        handled &= node.handle(Event::Tick { now }).is_ok();
    }
    handled
}

fn signed(
    name: mx_core::EntityName,
    payload: Vec<u8>,
    hlc: u64,
    author: &Ed25519Signer,
) -> Result<Vec<u8>, RunError> {
    let op = Operation::new(
        name,
        Vec::new(),
        Hlc::from_raw((START_MS << 16) + hlc),
        author.public_key(),
        Priority::Flash,
        payload,
    )
    .map_err(|_| RunError::RegistrySetup)?;
    let (envelope, _) = seal_verified(op, author).map_err(|_| RunError::RegistrySetup)?;
    let frame = encode_envelope_frame(&envelope, 400).map_err(|_| RunError::RegistrySetup)?;
    Ok(frame.bytes)
}

/// Remet chaque trame à un même moteur de classe 0. `measure` entoure une remise : il reçoit le
/// nom du cas, sa profondeur et la trame remise.
///
/// # Errors
///
/// [`RunError::RegistrySetup`] si le registre ou une opération signée ne se construit pas. Une
/// trame refusée n'est pas une erreur.
pub fn run_depth(
    mut measure: impl FnMut(&str, usize, usize, &mut dyn FnMut() -> bool),
) -> Result<(), RunError> {
    let admin = signer(0xa1);
    let author = signer(0x21);
    let mut registry =
        Registry::new("t1", [admin.public_key()]).map_err(|_| RunError::RegistrySetup)?;
    let (name, payload) =
        enrolment("t1", &author.public_key()).map_err(|_| RunError::RegistrySetup)?;
    let op = Operation::new(
        name,
        Vec::new(),
        Hlc::from_raw(1_000),
        admin.public_key(),
        Priority::Flash,
        payload,
    )
    .map_err(|_| RunError::RegistrySetup)?;
    let (_, verified) = seal_verified(op, &admin).map_err(|_| RunError::RegistrySetup)?;
    registry
        .admit(&verified)
        .map_err(|_| RunError::RegistrySetup)?;
    let mut node = Engine::with_access(
        BTreeStore::new(),
        signer(0x09),
        registry,
        EngineConfig::class_0(),
        StaticPolicy::unsecured(),
        AllowAll,
    );
    let mut at = START_MS;
    let mut run = |case: &str, depth: usize, frame: Vec<u8>| {
        // Après les `Tick` de la remise précédente, et de quoi remplir le seau.
        at += 5_000;
        let now = HostTime::new(UnixMillis(at), Millis(at));
        measure(case, depth, frame.len(), &mut || {
            deliver(&mut node, &frame, now)
        });
    };

    run("vide", 0, Vec::new());
    for depth in [2, 4, 7, 32] {
        for tag in TAGS {
            for (shape, body) in [
                ("tableaux", arrays(depth)),
                ("valeurs", map_values(depth)),
                ("cles", map_keys(depth)),
            ] {
                run(&format!("{tag:02x}-{shape}"), depth, framed(tag, &body));
                run(
                    &format!("02-{tag:02x}-{shape}"),
                    depth,
                    composite(tag, &body),
                );
            }
        }
    }
    // Trame hostile de 32 o : le type, puis 31 têtes de tableau sans contenu.
    for tag in TAGS {
        run(
            &format!("{tag:02x}-hostile-32o"),
            31,
            framed(tag, &[0x81; 31]),
        );
    }
    run("06-parents-valide", 7, deepest_sync());
    let registry_name = enrolment("t1", &admin.public_key())
        .map_err(|_| RunError::RegistrySetup)?
        .0;
    let state_name: mx_core::EntityName = "/t1/c42/state/track/0001"
        .parse()
        .map_err(|_| RunError::RegistrySetup)?;
    let mut hlc = 1;
    for depth in [1, 32] {
        for (shape, body) in [("tableaux", arrays(depth)), ("cles", map_keys(depth))] {
            let frame = signed(state_name.clone(), body.clone(), hlc, &author)?;
            run(&format!("state-signe-{shape}"), depth, frame);
            let frame = signed(registry_name.clone(), body, hlc + 1, &admin)?;
            run(&format!("registre-signe-{shape}"), depth, frame);
            hlc += 2;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deepest_sync_frame_is_valid() {
        let frame = Frame {
            bytes: deepest_sync(),
        };
        assert!(mx_engine::decode_frame(&frame).is_ok());
    }
}
