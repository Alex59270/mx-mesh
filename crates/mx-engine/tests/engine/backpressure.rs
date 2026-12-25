use core::num::NonZeroUsize;

use mx_core::{Millis, NodeId, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{
    decode_frame, encode_sync_frame, Action, Engine, EngineConfig, Event, FrameBody, FrameBudget,
    LinkId, Output, DEFAULT_LINK_CREDIT_FRAMES,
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
            bytes: budget,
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
                bytes: 4 * budget,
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
            bytes: 100_000,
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
            now: host(UnixMillis(NOW.0 + 20)),
        })
        .expect("réception");
    assert_eq!(
        sent_bytes(&recv),
        0,
        "crédit épuisé : la requête suivante reste en file"
    );

    // 10 secondes plus tard (> MIN_RESEND_DELAY = 2 s), aucun renvoi prématuré ne doit être armé.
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
                bytes: 400,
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
