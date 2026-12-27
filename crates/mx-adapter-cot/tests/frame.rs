//! Ce qu'un contenu d'observation CoT coûte sur le fil, mesuré avec le moteur : une opération
//! signée, un nom de 40 octets, deux nœuds qui s'échangent leurs trames.
//!
//! La trame d'une `obs` est `00 ‖` sa forme compressée : version, forme, nom (complet, 42 o, ou
//! identifiant court, 9 o), parents vides, HLC, empreinte d'auteur, classe, priorité, contenu et
//! signature de 64 o. Tableau des tailles :
//! `cargo test -p mx-adapter-cot --test frame -- --nocapture`.

use mx_adapter_cot::{
    Altitude, ConnectionId, CotObservation, CotType, EntityArea, Latitude, Longitude, Precision,
    Uid,
};
use mx_core::{
    EntityName, EntityPrefix, Hlc, Millis, NameRef, NodeId, Operation, Priority, UnixMillis,
};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{
    decode_frame, Action, Engine, EngineConfig, EngineError, Event, FrameBody, FrameBudget,
    FrameError, HostTime, LinkId, ReleasedBytes,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::Registry;
use mx_store_mem::MemStore;

const START: u64 = 1_767_225_600_000;
const LINK: LinkId = LinkId(0);
const WRITER: u8 = 1;
const PEER: u8 = 2;

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

/// Registre `t1` où la clé de l'écrivain est enrôlée et peut tout écrire.
fn registry() -> Registry {
    let admin = signer(0xad);
    let mut registry = Registry::new("t1", [admin.public_key()]).expect("registre");
    let writer = signer(WRITER).public_key();
    let everything: EntityPrefix = "".parse().expect("préfixe");
    for (entity, payload) in [
        mx_registry::enrolment("t1", &writer).expect("enrôlement"),
        mx_registry::acl_grant("t1", &writer, &everything).expect("octroi"),
    ] {
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(1_000),
            admin.public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération");
        let verified = open(seal(&op, &admin).expect("scellement")).expect("ouverture");
        registry.admit(&verified).expect("admission");
    }
    registry
}

/// Ce que l'écriture d'un contenu a donné sur le fil.
#[derive(Debug, PartialEq, Eq)]
struct Sent {
    /// Longueur de la première trame d'opération, et si elle porte le nom complet.
    frame: usize,
    full_name: bool,
    /// Le voisin, qui ne connaissait pas le nom, a publié ce contenu.
    received: bool,
    /// Il a fallu lui envoyer le nom à part, dans une trame d'indice de nom (`04`).
    name_hint: bool,
}

/// Écrit `payload` sous `entity`, sur des liens de `budget` octets par trame, et fait
/// s'échanger les deux nœuds.
fn send(entity: &EntityName, payload: &[u8], budget: usize) -> Result<Sent, EngineError> {
    let config = || {
        let mut config = EngineConfig::default();
        config.frame_budget = FrameBudget(budget);
        config
    };
    let mut nodes = [WRITER, PEER].map(|seed| {
        Engine::new(
            MemStore::new(),
            signer(seed),
            registry(),
            config(),
            StaticPolicy::unsecured(),
        )
    });
    let at = |ms: u64| HostTime::new(UnixMillis(START + ms), Millis(ms));
    let mut queue: Vec<(usize, Frame)> = Vec::new();
    let mut first = None;
    let mut received = false;
    let mut name_hint = false;
    let mut collect = |from: usize, actions: Vec<Action>, queue: &mut Vec<(usize, Frame)>| {
        for action in actions {
            match action {
                Action::Send { frame, .. } => {
                    match decode_frame(&frame) {
                        Ok(FrameBody::CompressedUnit(unit)) => {
                            let full_name = matches!(unit.name(), NameRef::Full(_));
                            first.get_or_insert((frame.bytes.len(), full_name));
                        }
                        Ok(FrameBody::NameHint(_)) => name_hint = true,
                        _ => {}
                    }
                    queue.push((from, frame));
                }
                Action::Publish(update) if from == 1 => received |= update.value == payload,
                _ => {}
            }
        }
    };
    for (index, node) in nodes.iter_mut().enumerate() {
        let event = Event::LinkUp {
            link: LINK,
            now: at(0),
        };
        collect(index, node.handle(event).expect("lien").actions, &mut queue);
    }
    for step in 1..40 {
        let now = at(step * 500);
        if step == 2 {
            let write = LocalWrite {
                entity: entity.clone(),
                priority: Priority::Routine,
                payload: payload.to_vec(),
            };
            let output = nodes[0].handle(Event::LocalWrite { write, now })?;
            collect(0, output.actions, &mut queue);
        }
        for (from, frame) in std::mem::take(&mut queue) {
            let bytes = ReleasedBytes(frame.bytes.len());
            let ready = Event::LinkReady {
                link: LINK,
                bytes,
                now,
            };
            let output = nodes[from].handle(ready).expect("lien libéré");
            collect(from, output.actions, &mut queue);
            let to = 1 - from;
            let arrival = Event::FrameReceived {
                from: LINK,
                peer: NodeId(signer([WRITER, PEER][from]).public_key().0),
                frame,
                now,
            };
            let output = nodes[to].handle(arrival).expect("trame reçue");
            collect(to, output.actions, &mut queue);
        }
        for (index, node) in nodes.iter_mut().enumerate() {
            let output = node.handle(Event::Tick { now }).expect("tic");
            collect(index, output.actions, &mut queue);
        }
    }
    let (frame, full_name) = first.expect("une écriture acceptée part sur le lien");
    Ok(Sent {
        frame,
        full_name,
        received,
        name_hint,
    })
}

fn entity(uid: &str) -> EntityName {
    let area = EntityArea::new("t1", "c42").expect("espace");
    let entity = area.entity(&Uid::new(uid).expect("UID")).expect("nom");
    assert_eq!(entity.as_str().len(), 40);
    entity
}

/// Contenu reçu après une première trame de `frame` octets : avec le nom complet, ou avec
/// l'identifiant court puis le nom à part.
fn received(frame: usize, full_name: bool) -> Sent {
    Sent {
        frame,
        full_name,
        received: true,
        name_hint: !full_name,
    }
}

#[test]
fn the_largest_content_in_a_200_byte_frame_is_102_bytes() {
    let entity = entity("u1");
    assert_eq!(send(&entity, &[7; 102], 200), Ok(received(200, false)));
    // La taille rendue est celle de la trame avec le nom complet.
    assert_eq!(
        send(&entity, &[7; 103], 200),
        Err(EngineError::Frame(FrameError::TooLarge {
            len: 234,
            budget: 200
        }))
    );
}

#[test]
fn a_200_byte_frame_carries_the_full_name_up_to_69_bytes_of_content() {
    let entity = entity("u1");
    assert_eq!(send(&entity, &[7; 69], 200), Ok(received(200, true)));
    assert_eq!(send(&entity, &[7; 70], 200), Ok(received(168, false)));
}

/// UID de 36 caractères, forme d'un UUID.
const UUID: &str = "550e8400-e29b-41d4-a716-446655440000";
/// `ANDROID-` et 16 caractères.
const ANDROID: &str = "ANDROID-589520ccfcd20f01";

/// Événement à Paris, à 35 m d'altitude, précis à 5 et 10 m.
fn event(uid: &str) -> CotObservation {
    CotObservation {
        uid: Uid::new(uid).expect("UID"),
        connection: ConnectionId::new("tak-1").expect("connexion"),
        cot_type: CotType::new("a-f-G-U-C").expect("type"),
        time: UnixMillis(START),
        stale: UnixMillis(START + 60_000),
        lat: Latitude::from_e7(488_566_000).expect("latitude"),
        lon: Longitude::from_e7(23_522_000).expect("longitude"),
        hae: Some(Altitude::from_cm(3_500).expect("altitude")),
        ce: Some(Precision::from_cm(500).expect("précision")),
        le: Some(Precision::from_cm(1_000).expect("précision")),
    }
}

fn without_precisions(observation: CotObservation) -> CotObservation {
    CotObservation {
        hae: None,
        ce: None,
        le: None,
        ..observation
    }
}

fn high(observation: CotObservation) -> CotObservation {
    CotObservation {
        hae: Some(Altitude::from_cm(120_000).expect("altitude")),
        ..observation
    }
}

fn worst_case() -> CotObservation {
    CotObservation {
        uid: Uid::new(&"u".repeat(64)).expect("UID"),
        connection: ConnectionId::new(&"c".repeat(32)).expect("connexion"),
        cot_type: CotType::new(&"t".repeat(32)).expect("type"),
        time: UnixMillis(START),
        stale: UnixMillis(START + 60_000),
        lat: Latitude::from_e7(-900_000_000).expect("latitude"),
        lon: Longitude::from_e7(-1_800_000_000).expect("longitude"),
        hae: Some(Altitude::from_cm(i32::MIN).expect("altitude")),
        ce: Some(Precision::from_cm(u32::MAX).expect("précision")),
        le: Some(Precision::from_cm(u32::MAX).expect("précision")),
    }
}

#[test]
fn common_events_fit_a_200_byte_frame_only_with_the_short_name_id() {
    // Contenu, trame avec le nom complet, trame émise à 200 o.
    let cases = [
        ("UUID", event(UUID), 93, 224, Some(191)),
        ("UUID, 1200 m", high(event(UUID)), 95, 226, Some(193)),
        (
            "UUID, sans précisions",
            without_precisions(event(UUID)),
            99,
            230,
            Some(197),
        ),
        ("ANDROID", event(ANDROID), 81, 212, Some(179)),
        ("ANDROID, 1200 m", high(event(ANDROID)), 83, 214, Some(181)),
        (
            "ANDROID, sans précisions",
            without_precisions(event(ANDROID)),
            87,
            218,
            Some(185),
        ),
        ("pire cas", worst_case(), 179, 310, None),
    ];
    println!("cas | contenu | trame, nom complet | trame émise à 200 o");
    for (label, observation, content, with_full_name, at_200) in cases {
        let entity = entity(observation.uid.as_str());
        let payload = observation.encode();
        assert_eq!(payload.len(), content, "{label}");
        // Ce budget est le plus petit où le nom complet part : un octet de moins, il ne part plus.
        assert_eq!(
            send(&entity, &payload, with_full_name),
            Ok(received(with_full_name, true)),
            "{label}"
        );
        let shorter = send(&entity, &payload, with_full_name - 1).expect("nom court");
        assert!(!shorter.full_name, "{label}");
        let emitted = send(&entity, &payload, 200);
        match at_200 {
            Some(frame) => assert_eq!(emitted, Ok(received(frame, false)), "{label}"),
            None => assert!(
                matches!(
                    emitted,
                    Err(EngineError::Frame(FrameError::TooLarge { .. }))
                ),
                "{label}"
            ),
        }
        println!("{label} | {content} | {with_full_name} | {at_200:?}");
    }
}
