use core::num::NonZeroUsize;

use mx_core::{Millis, NodeId, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_parents_request_frame, encode_sync_frame, Action, Engine, EngineConfig,
    Event, FrameBody, FrameBudget, Ingestion, LinkId, Output, ParentsRequest, ReleasedBytes,
    DEFAULT_LINK_CREDIT_FRAMES,
};
use mx_ports::{AllowAll, LocalWrite, Reconciler, Signer};
use mx_store_mem::MemStore;
use mx_sync::RangeReconciler;

use crate::support::{
    host, name, open_link, open_link_at, read_sent_all, registry_enrolling, set, signer, Observer,
    REFERENCE_HLC,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const WRITER_SEED: [u8; 32] = [0x09; 32];
const PEER_SEED: [u8; 32] = [0x22; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const LINK: LinkId = LinkId(1);

fn make_engine(config: EngineConfig) -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(WRITER_SEED),
        registry_enrolling(&[
            signer(WRITER_SEED).public_key(),
            signer(PEER_SEED).public_key(),
        ]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn sent_bytes(output: &Output) -> usize {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.bytes.len()),
            _ => None,
        })
        .sum()
}

fn sent_frames(output: &Output) -> Vec<&mx_ports::Frame> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .collect()
}

#[test]
fn link_credit_caps_in_flight_bytes_lets_flash_jump_ahead_and_coalesces_obs() {
    assert_eq!(DEFAULT_LINK_CREDIT_FRAMES.get(), 4);
    assert_eq!(
        EngineConfig::default().link_credit_frames,
        Some(DEFAULT_LINK_CREDIT_FRAMES)
    );
    assert_eq!(
        EngineConfig::class_0().link_credit_frames,
        Some(DEFAULT_LINK_CREDIT_FRAMES)
    );

    let budget = 200;
    let mut engine = make_engine(EngineConfig::default());
    open_link(&mut engine, LINK);

    // Empile 8 opérations Routine distinctes (~144 o chacune => > 4 * 200 = 800 o).
    for i in 0..8_u8 {
        engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/obs/track/r{i:03}")),
                    priority: Priority::Routine,
                    payload: vec![i; 40],
                },
                now: host(NOW),
            })
            .expect("écriture Routine");
    }

    let first_tick = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 100)),
        })
        .expect("Tick");
    let emitted = sent_bytes(&first_tick);
    assert!(emitted > 0, "au moins une trame doit partir");
    assert!(
        emitted <= 4 * budget,
        "le crédit Some(4) borne les octets en vol à 4 * budget ({emitted} <= {})",
        4 * budget
    );
    let first_count = sent_frames(&first_tick).len();
    assert!(
        first_count < 8,
        "les trames excédentaires doivent rester dans LinkScheduler (émis {first_count})"
    );

    // Sans LinkReady, un autre Tick ne doit rien émettre de plus.
    let blocked = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 200)),
        })
        .expect("Tick bloqué");
    assert_eq!(sent_bytes(&blocked), 0);

    // Deux obs sur la même entité arrivent pendant la saturation : elles se coalescent.
    let coal_entity = "/t1/c42/obs/track/coal";
    for val in [0xA1_u8, 0xA2_u8] {
        engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(coal_entity),
                    priority: Priority::Routine,
                    payload: vec![val; 40],
                },
                now: host(UnixMillis(NOW.0 + 210)),
            })
            .expect("obs coalescée");
    }

    // Une alerte Flash arrive pendant que le crédit est épuisé : retenue jusqu'au prochain LinkReady.
    let flash_entity = "/t1/c42/obs/track/flsh";
    let flash_out = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(flash_entity),
                priority: Priority::Flash,
                payload: vec![0xFF; 40],
            },
            now: host(UnixMillis(NOW.0 + 220)),
        })
        .expect("écriture Flash");
    assert_eq!(
        sent_bytes(&flash_out),
        0,
        "crédit épuisé : même Flash attend le prochain LinkReady"
    );

    // Dès le premier LinkReady libérant un budget de trame, Flash passe en premier !
    let ready = engine
        .handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(budget),
            now: host(UnixMillis(NOW.0 + 300)),
        })
        .expect("LinkReady");
    let frames = sent_frames(&ready);
    assert!(
        !frames.is_empty(),
        "au moins une trame libérée par LinkReady"
    );
    {
        let observer = Observer {
            keys: vec![signer(WRITER_SEED).public_key()],
            names: vec![name(flash_entity), name(coal_entity)],
            store: engine.store(),
        };
        let ops = read_sent_all(frames[0], &observer);
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].op().priority(), Priority::Flash);
        assert_eq!(ops[0].op().payload(), &vec![0xFF; 40]);
    }

    // Vide tout le reste et vérifie que `coal_entity` n'a envoyé que la dernière valeur (0xA2).
    let mut coal_values = Vec::new();
    for step in 1..=20 {
        let out = engine
            .handle(Event::LinkReady {
                link: LINK,
                bytes: ReleasedBytes(4 * budget),
                now: host(UnixMillis(NOW.0 + 300 + step * 50)),
            })
            .expect("LinkReady vidange");
        let observer = Observer {
            keys: vec![signer(WRITER_SEED).public_key()],
            names: vec![name(flash_entity), name(coal_entity)],
            store: engine.store(),
        };
        for frame in sent_frames(&out) {
            for sent in read_sent_all(frame, &observer) {
                if sent.op().id().as_str() == coal_entity {
                    coal_values.push(sent.op().payload()[0]);
                }
            }
        }
    }
    assert_eq!(
        coal_values,
        vec![0xA2],
        "les deux obs Routine en attente doivent s'être coalescées"
    );
}

#[test]
fn link_credit_none_emits_all_frames_immediately_without_link_ready() {
    let mut config = EngineConfig::default();
    config.link_credit_frames = None;
    let mut engine = make_engine(config);
    open_link(&mut engine, LINK);

    for i in 0..8_u8 {
        engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/obs/track/u{i:03}")),
                    priority: Priority::Routine,
                    payload: vec![i; 40],
                },
                now: host(NOW),
            })
            .expect("écriture");
    }
    let out = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 100)),
        })
        .expect("Tick");
    assert_eq!(
        sent_frames(&out).len(),
        8,
        "sans crédit (None), toutes les trames partent d'un coup"
    );
}

#[test]
fn link_ready_caps_credit_at_maximum_and_link_down_up_resets_it() {
    let mut engine = make_engine(EngineConfig::default());
    let two = NonZeroUsize::new(2).expect("non nul");
    engine.set_link_credit_frames(LINK, Some(two));
    assert_eq!(engine.link_credit_frames(LINK), Some(two));
    assert_eq!(
        engine.link_credit_frames(LinkId(99)),
        Some(DEFAULT_LINK_CREDIT_FRAMES)
    );
    open_link(&mut engine, LINK);

    // LinkReady géant ne doit jamais dépasser le plafond 2 * 200 = 400 o.
    engine
        .handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(100_000),
            now: host(NOW),
        })
        .expect("LinkReady");

    for i in 0..5_u8 {
        engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/obs/track/c{i:03}")),
                    priority: Priority::Routine,
                    payload: vec![i; 40],
                },
                now: host(NOW),
            })
            .expect("écriture");
    }
    let out = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 100)),
        })
        .expect("Tick");
    assert!(
        sent_bytes(&out) <= 400,
        "plafonné à 2 * 200 = 400 o, obtenu {}",
        sent_bytes(&out)
    );
    assert!(sent_frames(&out).len() < 5);

    // LinkDown puis LinkUp réinitialise le crédit au plafond (400 o).
    engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    open_link(&mut engine, LINK);
    let flash = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/rst1"),
                priority: Priority::Flash,
                payload: vec![1; 40],
            },
            now: host(UnixMillis(NOW.0 + 200)),
        })
        .expect("Flash après LinkUp");
    assert_eq!(sent_frames(&flash).len(), 1);
}

#[test]
fn await_reply_does_not_trigger_premature_resend_while_sync_request_is_queued() {
    let mut config = EngineConfig::default();
    config.link_credit_frames = NonZeroUsize::new(2);
    config.sync_period = Millis(60_000);
    config.frame_budget = FrameBudget(200);
    let mut engine = make_engine(config);
    let me = NodeId(signer(WRITER_SEED).public_key().0);
    let peer = NodeId(signer(PEER_SEED).public_key().0);
    let opened = open_link_at(&mut engine, LINK, peer, NOW);

    // Recharge le crédit consommé par l'ouverture et récupère la 1re requête Sync.
    let first_sync = opened
        .actions
        .iter()
        .find_map(|action| match action {
            Action::Send { frame, .. } => match decode_frame(frame) {
                Ok(FrameBody::Sync(message)) => Some(message),
                _ => None,
            },
            _ => None,
        })
        .expect("requête Sync initiale");

    // Épuise le crédit avec des écritures locales Flash.
    for i in 0..4_u8 {
        engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/state/track/s{i:03}")),
                    priority: Priority::Flash,
                    payload: set(&[i; 40]),
                },
                now: host(UnixMillis(NOW.0 + 10)),
            })
            .expect("écriture Flash");
    }

    // Réponse du pair : déclenche la requête suivante de la session, qui reste retenue dans
    // LinkScheduler faute de crédit (`sent = None`).
    let reply = RangeReconciler::default()
        .handle(&MemStore::new(), &me, &first_sync, 200)
        .expect("réponse")
        .reply
        .expect("une réponse");
    let recv = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer,
            frame: encode_sync_frame(&reply, 200).expect("tient"),
            // Aller-retour de 500 ms : le délai de renvoi est de 2 s.
            now: host(UnixMillis(NOW.0 + 500)),
        })
        .expect("réception");
    assert_eq!(
        sent_bytes(&recv),
        0,
        "crédit épuisé : la requête suivante reste en file"
    );

    // 10 secondes plus tard (plus que le délai de renvoi de 2 s), aucun renvoi prématuré ne doit être armé.
    assert_eq!(
        engine.next_deadline(),
        None,
        "await_reply ne doit pas armer d'échéance tant que la requête n'est pas sortie sur le fil"
    );
    let tick = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 10_020)),
        })
        .expect("Tick");
    assert_eq!(sent_bytes(&tick), 0);

    // Quand LinkReady libère le crédit, la requête part enfin et arme alors await_reply à t = +10_050.
    let mut emitted_sync = false;
    for step in 0..10 {
        let ready = engine
            .handle(Event::LinkReady {
                link: LINK,
                bytes: ReleasedBytes(400),
                now: host(UnixMillis(NOW.0 + 10_050 + step)),
            })
            .expect("LinkReady");
        if ready.actions.iter().any(|action| match action {
            Action::Send { frame, .. } => matches!(
                decode_frame(frame),
                Ok(FrameBody::Sync(_) | FrameBody::Composite(_))
            ),
            _ => false,
        }) {
            emitted_sync = true;
            break;
        }
    }
    assert!(emitted_sync, "la requête Sync doit finir par sortir");
    let deadline = engine
        .next_deadline()
        .expect("await_reply armé après émission effective");
    assert!(
        deadline.0 >= NOW.0 + 10_050 + 2_000,
        "l'échéance de renvoi doit partir de l'émission effective, obtenu {deadline:?}"
    );
}

#[test]
fn fingerprint_sends_debit_link_credit_so_in_flight_never_exceeds_cap() {
    let mut config = EngineConfig::default();
    config.link_credit_frames = NonZeroUsize::new(1);
    config.frame_budget = FrameBudget(200);
    config.reconcile = false;
    let mut engine = make_engine(config);

    // LinkUp émet une trame d'empreinte qui débite le crédit (200 - len < 200).
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let fp_frame = sent_frames(&up)
        .first()
        .copied()
        .expect("empreinte au LinkUp")
        .clone();
    let fp_len = fp_frame.bytes.len();
    assert!(fp_len > 0 && fp_len < 200);

    // Le pair renvoie la même empreinte -> sortie d'amorçage, mais le crédit restant (< 200)
    // empêche d'émettre une nouvelle trame avant que l'empreinte ait fini de sérialiser.
    engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(signer(PEER_SEED).public_key().0),
            frame: fp_frame,
            now: host(NOW),
        })
        .expect("empreinte du pair");

    let flash = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name("/t1/c42/obs/track/boot"),
                priority: Priority::Flash,
                payload: vec![1; 40],
            },
            now: host(NOW),
        })
        .expect("Flash");
    assert_eq!(
        sent_bytes(&flash),
        0,
        "avec crédit Some(1) débité par l'empreinte, les octets en vol ne dépassent jamais 1 * budget"
    );

    // Une fois LinkReady reçu pour l'empreinte, le crédit remonte à 200 et la Flash part.
    let ready = engine
        .handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(fp_len),
            now: host(UnixMillis(NOW.0 + 10)),
        })
        .expect("LinkReady");
    assert_eq!(sent_frames(&ready).len(), 1);
}

#[test]
fn dropping_oversized_queued_sync_request_unblocks_reconciliation() {
    let mut config = EngineConfig::default();
    config.link_credit_frames = NonZeroUsize::new(1);
    config.sync_period = Millis(1_000);
    config.frame_budget = FrameBudget(400);
    let mut engine = make_engine(config);
    let peer = NodeId(signer(PEER_SEED).public_key().0);

    // Ouvre le lien (crédit 400 débité par l'empreinte -> < 400), puis reçoit l'empreinte du pair :
    // la requête Sync initiale est mise en file mais reste retenue par le crédit (`sent = None`).
    let up = engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");
    let fp = sent_frames(&up)[0].clone();
    let recv = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer,
            frame: fp.clone(),
            now: host(NOW),
        })
        .expect("réception empreinte");
    assert_eq!(sent_bytes(&recv), 0, "requête Sync retenue faute de crédit");

    // Baisse le budget sous la taille de la requête Sync en file, puis libère le crédit :
    // `drop_oversized` jette la requête et doit débloquer `SyncSchedule`.
    engine.set_link_frame_budget(LINK, FrameBudget(4));
    let _ = engine
        .handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(fp.bytes.len()),
            now: host(UnixMillis(NOW.0 + 10)),
        })
        .expect("LinkReady");

    // Remonte le budget et avance d'une période : une nouvelle session Sync doit s'ouvrir !
    engine.set_link_frame_budget(LINK, FrameBudget(400));
    let tick = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 1_500)),
        })
        .expect("Tick");
    let sent_sync = tick.actions.iter().any(|action| match action {
        Action::Send { frame, .. } => matches!(
            decode_frame(frame),
            Ok(FrameBody::Sync(_) | FrameBody::Composite(_))
        ),
        _ => false,
    });
    assert!(
        sent_sync,
        "la réconciliation ne doit pas rester figée après drop_oversized d'une requête Sync"
    );
}

#[test]
fn set_link_credit_frames_updates_live_credit_on_an_already_open_link() {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut engine = make_engine(config);
    open_link(&mut engine, LINK);
    engine
        .handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(200),
            now: host(NOW),
        })
        .expect("LinkReady empreinte");

    // Abaisse le crédit de Some(4) (800 o) à Some(1) (200 o) alors que le lien est déjà ouvert.
    engine.set_link_credit_frames(LINK, NonZeroUsize::new(1));
    for i in 0..3_u8 {
        engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/obs/track/live{i}")),
                    priority: Priority::Routine,
                    payload: vec![i; 40],
                },
                now: host(NOW),
            })
            .expect("écriture");
    }
    let out = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 100)),
        })
        .expect("Tick");
    assert!(
        sent_bytes(&out) <= 200,
        "crédit réduit en direct à 1 * 200 o, obtenu {}",
        sent_bytes(&out)
    );
    assert_eq!(sent_frames(&out).len(), 1);

    // Désactive le crédit en direct (None) : les 2 trames restantes partent immédiatement au Tick.
    engine.set_link_credit_frames(LINK, None);
    let rest = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 200)),
        })
        .expect("Tick sans crédit");
    assert_eq!(sent_frames(&rest).len(), 2);
}

/// Un nœud qui a trois opérations, à une trame de crédit, dont le voisin demande les trois.
fn engine_owing_answers() -> (TestEngine, Output) {
    let mut config = EngineConfig::default();
    config.link_credit_frames = NonZeroUsize::new(1);
    config.reconcile = false;
    let mut engine = make_engine(config);
    let mut held = Vec::new();
    for index in 0..3_u8 {
        let written = engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/state/track/a{index}")),
                    priority: Priority::Routine,
                    payload: set(&[index; 40]),
                },
                now: host(NOW),
            })
            .expect("écriture");
        held.extend(
            written
                .ingestions
                .iter()
                .filter_map(|ingestion| match ingestion {
                    Ingestion::Inserted(id) => Some(id.prefix()),
                    _ => None,
                }),
        );
    }
    held.sort();
    assert_eq!(held.len(), 3);
    open_link_at(&mut engine, LINK, NodeId([0; 32]), NOW);
    release(&mut engine, NOW);
    let request = ParentsRequest::new(held, Vec::new()).expect("demande");
    let first = engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(signer(PEER_SEED).public_key().0),
            frame: encode_parents_request_frame(&request, 200).expect("tient"),
            now: host(NOW),
        })
        .expect("demande");
    (engine, first)
}

fn release(engine: &mut TestEngine, now: UnixMillis) -> Output {
    engine
        .handle(Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(200),
            now: host(now),
        })
        .expect("LinkReady")
}

#[test]
fn queued_answers_without_credit_ask_for_no_immediate_tick() {
    let (engine, first) = engine_owing_answers();
    assert_eq!(sent_frames(&first).len(), 1, "une trame de crédit");

    assert!(
        engine.next_deadline().is_none_or(|due| due > NOW),
        "{:?}",
        engine.next_deadline()
    );
}

#[test]
fn queued_answers_leave_at_the_link_ready_without_a_tick() {
    let (mut engine, _first) = engine_owing_answers();

    let second = release(&mut engine, NOW);
    let third = release(&mut engine, NOW);

    assert_eq!(sent_frames(&second).len(), 1);
    assert_eq!(sent_frames(&third).len(), 1);
}

#[test]
fn a_link_up_announces_no_past_deadline() {
    let mut engine = make_engine(EngineConfig::default());

    engine
        .handle(Event::LinkUp {
            link: LINK,
            now: host(NOW),
        })
        .expect("LinkUp");

    assert_eq!(
        engine.next_deadline(),
        Some(UnixMillis(
            NOW.0 + EngineConfig::default().parents_retry_delay.0
        ))
    );
}

/// Un nœud à une trame de crédit, épuisée, à qui son voisin demande les opérations qu'il a écrites
/// aux priorités de `priorities`, une demande par opération.
fn engine_asked_without_credit(priorities: &[Priority]) -> TestEngine {
    let mut engine = engine_just_asked_without_credit(priorities);
    for millis in 1..=4 {
        engine
            .handle(Event::Tick {
                now: host(UnixMillis(NOW.0 + millis)),
            })
            .expect("Tick");
    }
    engine
}

/// Comme [`engine_asked_without_credit`], sans aucun `Tick` après les demandes.
fn engine_just_asked_without_credit(priorities: &[Priority]) -> TestEngine {
    let mut config = EngineConfig::default();
    config.link_credit_frames = NonZeroUsize::new(1);
    config.reconcile = false;
    let mut engine = make_engine(config);
    let mut held = Vec::new();
    for (index, &priority) in priorities.iter().enumerate() {
        let written = engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/state/track/b{index}")),
                    priority,
                    payload: set(&[u8::try_from(index).expect("peu"); 40]),
                },
                now: host(NOW),
            })
            .expect("écriture");
        held.extend(written.ingestions.iter().filter_map(|i| match i {
            Ingestion::Inserted(id) => Some(id.prefix()),
            _ => None,
        }));
    }
    // L'ouverture dépense l'unique trame de crédit.
    open_link_at(&mut engine, LINK, NodeId([0; 32]), NOW);
    for prefix in held {
        let request = ParentsRequest::new(vec![prefix], Vec::new()).expect("demande");
        engine
            .handle(Event::FrameReceived {
                from: LINK,
                peer: NodeId(signer(PEER_SEED).public_key().0),
                frame: encode_parents_request_frame(&request, 200).expect("tient"),
                now: host(NOW),
            })
            .expect("demande");
    }
    engine
}

/// Ce que la file d'envoi contient déjà : sans crédit géré, un `Tick` la vide en entier et n'y
/// verse qu'une trame de réponses.
fn drained_at_once(engine: &mut TestEngine) -> usize {
    engine.set_link_credit_frames(LINK, None);
    let output = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 10)),
        })
        .expect("Tick");
    sent_frames(&output).len()
}

#[test]
fn routine_answers_are_not_poured_into_the_queue_of_a_link_without_credit() {
    let mut engine = engine_asked_without_credit(&[Priority::Routine; 3]);

    assert_eq!(drained_at_once(&mut engine), 1);
}

#[test]
fn flash_answers_enter_the_queue_of_a_link_without_credit_past_the_routine_ones() {
    let mut engine =
        engine_asked_without_credit(&[Priority::Routine, Priority::Flash, Priority::Flash]);

    // Les deux `Flash` sont en file ; la `Routine` demandée avant elles n'y est pas.
    assert_eq!(drained_at_once(&mut engine), 3);
}

#[test]
fn a_flash_answer_leaves_first_when_the_credit_returns() {
    let mut engine = engine_asked_without_credit(&[Priority::Routine, Priority::Flash]);

    let output = release(&mut engine, UnixMillis(NOW.0 + 10));

    let [frame] = sent_frames(&output).try_into().expect("une trame");
    let Ok(FrameBody::CompressedUnit(unit)) = decode_frame(frame) else {
        panic!("forme compressée attendue : {:?}", decode_frame(frame));
    };
    assert_eq!(unit.priority(), Priority::Flash);
}

#[test]
fn flash_answers_waiting_without_credit_ask_for_no_immediate_tick() {
    let mut engine = engine_just_asked_without_credit(&[
        Priority::Routine,
        Priority::Flash,
        Priority::Flash,
        Priority::Flash,
    ]);

    assert!(
        engine.next_deadline().is_none_or(|due| due > NOW),
        "{:?}",
        engine.next_deadline()
    );
    let left: Vec<usize> = (1..=4)
        .map(|millis| flash_count(&release(&mut engine, UnixMillis(NOW.0 + millis))))
        .collect();
    // La deuxième trame est la part réservée aux `Routine` ; aucune alerte n'attend un `Tick`.
    assert_eq!(left, [1, 0, 1, 1]);
}

#[test]
fn flash_answers_left_behind_by_the_last_credit_ask_for_no_immediate_tick() {
    let mut config = EngineConfig::default();
    config.link_credit_frames = NonZeroUsize::new(1);
    config.reconcile = false;
    let mut engine = make_engine(config);
    let held = write_at(&mut engine, &[Priority::Flash; 3]);
    open_link_at(&mut engine, LINK, NodeId([0; 32]), NOW);
    release(&mut engine, NOW);

    let first = ask(&mut engine, held);

    assert_eq!(flash_count(&first), 1, "une trame de crédit");
    assert!(
        engine.next_deadline().is_none_or(|due| due > NOW),
        "{:?}",
        engine.next_deadline()
    );
    for millis in 1..=2 {
        let output = release(&mut engine, UnixMillis(NOW.0 + millis));
        assert_eq!(flash_count(&output), 1);
    }
}

#[test]
fn flash_answers_past_the_frame_share_of_a_link_with_credit_wait_for_the_next_tick() {
    let mut config = EngineConfig::default();
    config.link_credit_frames = None;
    config.reconcile = false;
    let mut engine = make_engine(config);
    let held = write_at(&mut engine, &[Priority::Flash; 2]);
    open_link_at(&mut engine, LINK, NodeId([0; 32]), NOW);

    let first = ask(&mut engine, held);

    assert_eq!(flash_count(&first), 1, "une trame de réponses par Tick");
    assert_eq!(engine.next_deadline(), Some(NOW));
    let second = engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
    assert_eq!(flash_count(&second), 1);
}

fn flash_count(output: &Output) -> usize {
    sent_frames(output)
        .into_iter()
        .filter(|frame| {
            matches!(
                decode_frame(frame),
                Ok(FrameBody::CompressedUnit(unit)) if unit.priority() == Priority::Flash
            )
        })
        .count()
}

/// Écrit une opération par priorité et rend les préfixes, triés.
fn write_at(engine: &mut TestEngine, priorities: &[Priority]) -> Vec<mx_core::ParentPrefix> {
    let mut held = Vec::new();
    for (index, &priority) in priorities.iter().enumerate() {
        let written = engine
            .handle(Event::LocalWrite {
                write: LocalWrite {
                    entity: name(&format!("/t1/c42/state/track/c{index}")),
                    priority,
                    payload: set(&[u8::try_from(index).expect("peu"); 40]),
                },
                now: host(NOW),
            })
            .expect("écriture");
        held.extend(written.ingestions.iter().filter_map(|i| match i {
            Ingestion::Inserted(id) => Some(id.prefix()),
            _ => None,
        }));
    }
    held.sort();
    held
}

fn ask(engine: &mut TestEngine, held: Vec<mx_core::ParentPrefix>) -> Output {
    let request = ParentsRequest::new(held, Vec::new()).expect("demande");
    engine
        .handle(Event::FrameReceived {
            from: LINK,
            peer: NodeId(signer(PEER_SEED).public_key().0),
            frame: encode_parents_request_frame(&request, 200).expect("tient"),
            now: host(NOW),
        })
        .expect("demande")
}

#[test]
fn an_answer_that_no_longer_fits_the_link_budget_does_not_hold_the_host_at_the_current_instant() {
    let (mut engine, _first) = engine_owing_answers();
    engine.set_link_credit_frames(LINK, None);
    engine.set_link_frame_budget(LINK, FrameBudget(20));

    for _ in 0..8 {
        engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
    }

    assert!(
        engine.next_deadline().is_none_or(|due| due > NOW),
        "{:?}",
        engine.next_deadline()
    );
}
