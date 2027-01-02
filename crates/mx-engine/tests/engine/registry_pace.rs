//! Un renvoi répété du registre part au rythme qu'un nœud de classe 0 vérifie.

use core::num::NonZeroUsize;

use mx_core::{EntityName, Hlc, Millis, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_custody::StaticPolicy;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, Event, FrameBudget, HostTime, LinkId,
    Output, ReleasedBytes,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    host, read_sent_all, registry_enrolling, sealed, signer, Observer, ADMIN_SEED, REFERENCE_HLC,
    REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const LINK: LinkId = LinkId(1);
const SIDE: LinkId = LinkId(2);
const T0: u64 = REFERENCE_HLC >> 16;
const PERIOD: u64 = 10_000;

struct Node {
    engine: TestEngine,
    names: Vec<EntityName>,
}

/// Nœud qui signe avec la clé d'administration et a écrit `ops` enrôlements, lien `LINK` ouvert.
fn node(ops: u8, configure: impl FnOnce(&mut EngineConfig)) -> Node {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.reconcile = false;
    config.link_credit_frames = None;
    config.sync_period = Millis(PERIOD);
    config.sync_period_max = Millis(8 * PERIOD);
    configure(&mut config);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        StaticPolicy::unsecured(),
        AllowAll,
    );
    let mut names = Vec::new();
    for rank in 0..ops {
        let mut seed = [0x5a; 32];
        seed[0] = rank;
        let (entity, payload) =
            mx_registry::enrolment("t1", &signer(seed).public_key()).expect("enrôlement");
        names.push(entity.clone());
        write(&mut engine, entity, payload, T0);
    }
    engine
        .handle(Event::LinkUp {
            link: LINK,
            now: at(0),
        })
        .expect("LinkUp");
    Node { engine, names }
}

fn write(engine: &mut TestEngine, entity: EntityName, payload: Vec<u8>, unix: u64) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity,
                priority: Priority::Flash,
                payload,
            },
            now: host(UnixMillis(unix)),
        })
        .expect("écriture")
}

fn at(millis: u64) -> HostTime {
    host(UnixMillis(T0 + millis))
}

/// Une empreinte `05` qu'aucun registre de ces essais ne porte.
fn foreign() -> Frame {
    mx_engine::encode_registry_fingerprint_frame(
        &mx_registry::RegistryFingerprint::new([7; 32]),
        400,
    )
    .expect("tient")
}

impl Node {
    fn receive(&mut self, frame: Frame, now: HostTime) -> Output {
        self.engine
            .handle(Event::FrameReceived {
                from: LINK,
                peer: NodeId([0; 32]),
                frame,
                now,
            })
            .expect("réception")
    }

    fn hear(&mut self, millis: u64) -> usize {
        let output = self.receive(foreign(), at(millis));
        self.carried(&output)
    }

    fn tick(&mut self, millis: u64) -> usize {
        let output = self
            .engine
            .handle(Event::Tick { now: at(millis) })
            .expect("Tick");
        self.carried(&output)
    }

    /// Fait `event`, puis rend le crédit à `LINK` jusqu'à ce que plus rien n'en sorte.
    fn drain(&mut self, millis: u64, event: impl FnOnce(&mut Self) -> usize) {
        event(self);
        for _ in 0..40 {
            self.engine
                .handle(Event::LinkReady {
                    link: LINK,
                    bytes: ReleasedBytes(400),
                    now: at(millis),
                })
                .expect("LinkReady");
        }
    }

    /// Enrôlements que `output` porte vers `LINK`.
    fn carried(&self, output: &Output) -> usize {
        let observer = Observer {
            keys: vec![signer(ADMIN_SEED).public_key()],
            names: self.names.clone(),
            store: self.engine.store(),
        };
        output
            .actions
            .iter()
            .filter_map(|action| match action {
                Action::Send { to, frame } if *to == LINK && frame.bytes.first() != Some(&5) => {
                    Some(read_sent_all(frame, &observer).len())
                }
                _ => None,
            })
            .sum()
    }

    fn due(&self) -> Option<u64> {
        self.engine.next_deadline().map(|due| due.0 - T0)
    }

    /// Amorçage puis premier renvoi, à pleine vitesse, puis le deuxième renvoi à `2 * PERIOD` :
    /// ce qu'il laisse partir d'emblée.
    fn second_resend(&mut self) -> usize {
        let all = self.names.len();
        assert_eq!(self.hear(0), all, "amorçage à pleine vitesse");
        assert_eq!(self.hear(PERIOD), all, "premier renvoi à pleine vitesse");
        self.hear(2 * PERIOD)
    }

    /// Fait les `Tick` annoncés jusqu'à `all` opérations ; rend l'instant du dernier.
    fn finish(&mut self, mut sent: usize) -> u64 {
        let mut now = 2 * PERIOD;
        for _ in 0..1_000 {
            if sent == self.names.len() {
                return now;
            }
            let due = self.due().expect("l'envoi cadencé annonce sa suite");
            assert!(due > now, "un Tick sans fin : {due} <= {now}");
            now = due;
            sent += self.tick(now);
        }
        panic!("l'envoi ne finit pas : {sent}");
    }
}

#[test]
fn a_second_resend_leaves_three_at_once_then_fifteen_a_second() {
    let mut node = node(13, |_| {});

    assert_eq!(node.second_resend(), 3);
    assert_eq!(node.due(), Some(2 * PERIOD + 67));
    assert_eq!(node.tick(2 * PERIOD + 66), 0, "pas avant le jeton");
    let end = node.finish(3);

    assert_eq!(end, 2 * PERIOD + 667, "dix opérations à 15 par seconde");
    assert_eq!(node.due(), None, "plus rien à annoncer");
}

#[test]
fn a_host_that_ticks_late_gets_no_more_than_the_burst() {
    let mut node = node(13, |_| {});
    node.second_resend();

    assert_eq!(node.tick(2 * PERIOD + 5_000), 3);
}

#[test]
fn a_leaf_paces_its_second_resend_too() {
    let mut node = node(13, |config| config.leaf = true);

    assert_eq!(node.second_resend(), 3);
    node.finish(3);
}

#[test]
fn a_paced_resend_without_link_credit_queues_on_and_never_spins() {
    let mut node = node(13, |config| {
        config.link_credit_frames = NonZeroUsize::new(1);
    });
    node.drain(0, |node| node.hear(0));
    node.drain(PERIOD, |node| node.hear(PERIOD));
    // Plus aucun `LinkReady` : la première trame prend le seul crédit.
    node.hear(2 * PERIOD);

    let mut now = 2 * PERIOD;
    let mut ticks = 0;
    while let Some(due) = node.due().filter(|due| *due < 3 * PERIOD) {
        assert!(due > now, "un Tick sans fin : {due} <= {now}");
        now = due;
        node.tick(now);
        ticks += 1;
        assert!(ticks <= 20, "l'envoi ne finit pas");
    }

    assert_eq!(
        ticks, 10,
        "les dix opérations que la rafale n'a pas mises en file"
    );
    let mut received = 0;
    node.drain(now, |node| {
        let output = node
            .engine
            .handle(Event::LinkReady {
                link: LINK,
                bytes: ReleasedBytes(400),
                now: at(now),
            })
            .expect("LinkReady");
        received = node.carried(&output);
        received
    });
    assert!(received > 0);
}

#[test]
fn the_paced_deadline_follows_a_jump_of_the_wall_clock() {
    let mut node = node(13, |_| {});
    node.second_resend();
    let jump = 3_600_000;

    node.engine
        .handle(Event::Tick {
            now: HostTime::new(
                UnixMillis(T0 + 2 * PERIOD + jump),
                Millis(T0 + 2 * PERIOD + 1),
            ),
        })
        .expect("Tick");

    assert_eq!(node.due(), Some(2 * PERIOD + jump + 66));
}

#[test]
fn nothing_goes_to_a_link_closed_and_reopened_during_a_paced_resend() {
    let mut node = node(13, |_| {});
    node.second_resend();
    node.engine
        .handle(Event::LinkDown { link: LINK })
        .expect("LinkDown");
    assert_eq!(node.tick(2 * PERIOD + 100), 0);
    assert_eq!(node.due(), None);

    node.engine
        .handle(Event::LinkUp {
            link: LINK,
            now: at(2 * PERIOD + 200),
        })
        .expect("LinkUp");

    assert_eq!(node.tick(2 * PERIOD + 400), 0);
}

#[test]
fn the_wait_for_the_next_resend_counts_from_the_last_paced_operation() {
    let mut node = node(13, |_| {});
    let sent = node.second_resend();
    let end = node.finish(sent);

    assert_eq!(node.hear(end + PERIOD - 1), 0);
    assert_eq!(
        node.hear(end + PERIOD),
        3,
        "troisième renvoi, cadencé lui aussi"
    );
}

#[test]
fn equal_registries_end_the_resends_and_the_next_gap_starts_at_full_speed() {
    let mut node = node(13, |_| {});
    let sent = node.second_resend();
    let end = node.finish(sent);
    let own = node
        .engine
        .handle(Event::LinkUp {
            link: SIDE,
            now: at(end),
        })
        .expect("LinkUp")
        .actions
        .into_iter()
        .find_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .expect("empreinte propre");

    let equal = node.receive(own.clone(), at(end + PERIOD));
    assert_eq!(node.carried(&equal), 0);
    for step in 2..8 {
        assert_eq!(node.tick(end + step * PERIOD), 0);
        let equal = node.receive(own.clone(), at(end + step * PERIOD));
        assert_eq!(node.carried(&equal), 0);
    }

    assert_eq!(node.hear(end + 20 * PERIOD), 13);
}

#[test]
fn an_alert_repeat_leaves_while_the_registry_is_paced() {
    let mut node = node(200, |_| {});
    node.engine.set_link_flash_repeat(LINK, true);
    node.engine.set_link_flash_relay(LINK, true);
    node.engine
        .handle(Event::LinkUp {
            link: SIDE,
            now: at(0),
        })
        .expect("LinkUp");
    node.engine
        .handle(Event::FrameReceived {
            from: SIDE,
            peer: NodeId([1; 32]),
            frame: foreign(),
            now: at(0),
        })
        .expect("empreinte");
    for millis in [0, PERIOD] {
        node.hear(millis);
        for _ in 0..200 {
            node.tick(millis + 1);
        }
    }
    let start = 2 * PERIOD + 100;
    node.hear(start);
    let op = Operation::new(
        "/t1/c42/obs/alert/x".parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw((T0 + start) << 16),
        signer(REFERENCE_SEED).public_key(),
        Priority::Flash,
        vec![7; 40],
    )
    .expect("obs sans parent");
    let frame = encode_envelope_frame(&sealed(&op, REFERENCE_SEED), 400).expect("tient");
    let alerts_in = |output: &Output| {
        output
            .actions
            .iter()
            .filter(|action| {
                matches!(action, Action::Send { to, frame: sent } if *to == LINK
                    && sent.bytes.windows(40).any(|window| window == [7; 40]))
            })
            .count()
    };
    let output = node
        .engine
        .handle(Event::FrameReceived {
            from: SIDE,
            peer: NodeId([1; 32]),
            frame,
            now: at(start),
        })
        .expect("alerte");
    assert_eq!(alerts_in(&output), 1, "le premier envoi");

    let mut repeats = 0;
    let mut now = start;
    while now < start + 4_000 {
        now = node.due().expect("envoi en cours").max(now + 1);
        let output = node
            .engine
            .handle(Event::Tick { now: at(now) })
            .expect("Tick");
        if alerts_in(&output) > 0 {
            repeats += 1;
            assert!(
                node.due().is_some_and(|due| due < now + 100),
                "envoi cadencé en cours"
            );
        }
    }

    assert_eq!(
        repeats, 1,
        "le premier renvoi, 3 s après, pendant l'envoi cadencé"
    );
}
