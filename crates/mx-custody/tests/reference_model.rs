//! `StaticPolicy` comparée à un modèle de référence naïf sur des suites aléatoires
//! d'événements de garde.
use std::collections::{BTreeMap, BTreeSet};

use mx_core::{
    splitmix64, DataClass, EntityName, Hlc, Millis, NodeId, OpId, OpMeta, Priority, PublicKey,
};
use mx_custody::{GuardFactor, Guardian, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_ports::CustodyPolicy;
use proptest::prelude::*;

const ME: PublicKey = PublicKey([1; 32]);
const G1: PublicKey = PublicKey([2; 32]);
const G2: PublicKey = PublicKey([3; 32]);
const G3: PublicKey = PublicKey([4; 32]);
const G4: PublicKey = PublicKey([5; 32]);
const LEAF: PublicKey = PublicKey([6; 32]);
const OUTSIDER: PublicKey = PublicKey([7; 32]);

/// Signataires d'accusés et voisins tirés au sort, gardiens ou non.
const KEYS: [PublicKey; 7] = [ME, G1, G2, G3, G4, LEAF, OUTSIDER];
const DECLARED: [PublicKey; 4] = [G1, G2, G3, G4];
const AUTHORS: [PublicKey; 3] = [ME, G1, OUTSIDER];

const AFTER: u64 = 100;
const CAP: u64 = 700;
const SEED: u64 = 42;

/// Calendrier de réémission d'une opération : attente doublée et plafonnée, plus un aléa d'au
/// plus la moitié de l'attente.
#[derive(Debug, Clone)]
struct Schedule {
    first_stream: u64,
    stream: u64,
    delay: u64,
    due: u64,
}

impl Schedule {
    fn new(id: OpId) -> Self {
        let first_stream =
            id.0.iter()
                .fold(SEED ^ 0x9E37_79B9_7F4A_7C15, |state, &byte| {
                    splitmix64(state ^ u64::from(byte))
                });
        Self {
            first_stream,
            stream: first_stream,
            delay: AFTER,
            due: 0,
        }
    }

    fn draw(&mut self, now: u64) {
        self.stream = splitmix64(self.stream);
        let jitter = self.stream % (self.delay / 2 + 1);
        self.due = now + (self.delay + jitter).min(CAP);
    }

    fn rearm(&mut self, now: u64) {
        self.delay = AFTER;
        self.stream = self.first_stream;
        self.draw(now);
    }

    fn next(&mut self, now: u64) {
        self.delay = (self.delay * 2).min(CAP);
        self.draw(now);
    }
}

#[derive(Debug, Clone)]
struct ModelOp {
    author: PublicKey,
    acks: BTreeMap<PublicKey, u64>,
    secured: bool,
    schedule: Option<Schedule>,
}

#[derive(Debug)]
struct Model {
    k: usize,
    ops: BTreeMap<OpId, ModelOp>,
    revoked: BTreeMap<PublicKey, u64>,
    expired: BTreeSet<PublicKey>,
}

fn counts(horizon: u64, hlc: u64) -> bool {
    horizon != 0 && hlc <= horizon
}

impl Model {
    fn take_custody(&mut self, id: OpId, author: PublicKey, now: u64) -> bool {
        if self.k == 0 {
            return false;
        }
        self.ops.entry(id).or_insert_with(|| ModelOp {
            author,
            acks: BTreeMap::new(),
            secured: false,
            schedule: (author == ME).then(|| {
                let mut schedule = Schedule::new(id);
                schedule.draw(now);
                schedule
            }),
        });
        author == ME
    }

    fn ack(&mut self, id: OpId, by: PublicKey, hlc: u64) {
        let revoked = self.revoked.get(&by).is_some_and(|&h| !counts(h, hlc));
        let Some(op) = self.ops.get_mut(&id) else {
            return;
        };
        if !DECLARED.contains(&by) || revoked || op.author == by {
            return;
        }
        let kept = op.acks.entry(by).or_insert(hlc);
        *kept = (*kept).min(hlc);
        if op.acks.len() >= self.k {
            op.secured = true;
            op.schedule = None;
        }
    }

    fn revoke(&mut self, guardian: PublicKey, horizon: u64) -> Vec<OpId> {
        if !DECLARED.contains(&guardian) {
            return Vec::new();
        }
        let effective = *self
            .revoked
            .entry(guardian)
            .and_modify(|h| *h = (*h).min(horizon))
            .or_insert(horizon);
        let mut unsecured = Vec::new();
        for (&id, op) in &mut self.ops {
            op.acks
                .retain(|&key, &mut hlc| key != guardian || counts(effective, hlc));
            if op.secured && op.acks.len() < self.k {
                op.secured = false;
                op.schedule = (op.author == ME).then(|| Schedule::new(id));
                unsecured.push(id);
            }
        }
        unsecured
    }

    fn usable(&self, guardian: PublicKey) -> bool {
        DECLARED.contains(&guardian)
            && !self.revoked.contains_key(&guardian)
            && !self.expired.contains(&guardian)
    }

    fn link_up(&mut self, neighbor: PublicKey, now: u64) {
        if !self.usable(neighbor) {
            return;
        }
        for op in self.ops.values_mut() {
            if let Some(schedule) = &mut op.schedule {
                if !op.acks.contains_key(&neighbor) {
                    let previous = schedule.due;
                    schedule.rearm(now);
                    schedule.due = schedule.due.min(previous);
                }
            }
        }
    }

    fn due(&mut self, now: u64) -> Vec<OpId> {
        let mut due = Vec::new();
        let reachable: BTreeSet<OpId> = self.reachable_ops();
        for (&id, op) in &mut self.ops {
            if let Some(schedule) = &mut op.schedule {
                if reachable.contains(&id) && schedule.due <= now {
                    schedule.next(now);
                    due.push(id);
                }
            }
        }
        due
    }

    /// Opérations que les accusés comptés et les gardiens valides qui ne les ont pas accusées
    /// peuvent encore porter à `k` : les seules relancées.
    fn reachable_ops(&self) -> BTreeSet<OpId> {
        self.ops
            .iter()
            .filter(|(_, op)| {
                let pending = DECLARED
                    .into_iter()
                    .filter(|&g| !op.acks.contains_key(&g) && self.usable(g))
                    .count();
                op.acks.len() + pending >= self.k
            })
            .map(|(&id, _)| id)
            .collect()
    }

    fn next_deadline(&self) -> Option<Millis> {
        let reachable = self.reachable_ops();
        self.ops
            .iter()
            .filter(|(id, _)| reachable.contains(id))
            .filter_map(|(_, op)| op.schedule.as_ref().map(|s| Millis(s.due)))
            .min()
    }

    fn pending(&self, id: OpId) -> Vec<NodeId> {
        let Some(op) = self.ops.get(&id).filter(|op| !op.secured) else {
            return Vec::new();
        };
        DECLARED
            .into_iter()
            .filter(|&g| g != op.author && !op.acks.contains_key(&g) && self.usable(g))
            .map(|g| NodeId(g.0))
            .collect()
    }
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Take(u8, usize),
    Ack(u8, usize, u64),
    Revoke(usize, u64),
    Expire(usize, bool),
    Due,
    LinkUp(usize),
}

const OPS: u8 = 4;

/// Les accusés dominent, pour que des opérations soient sécurisées avant d'être révoquées.
fn step() -> impl Strategy<Value = (Step, u64)> {
    let step = prop_oneof![
        3 => (0..OPS, 0..AUTHORS.len()).prop_map(|(op, a)| Step::Take(op, a)),
        8 => (0..OPS, 0..KEYS.len(), 0..8u64).prop_map(|(op, g, hlc)| Step::Ack(op, g, hlc)),
        2 => (0..KEYS.len(), 0..8u64).prop_map(|(g, horizon)| Step::Revoke(g, horizon)),
        1 => (0..KEYS.len(), any::<bool>()).prop_map(|(g, on)| Step::Expire(g, on)),
        2 => Just(Step::Due),
        1 => (0..KEYS.len()).prop_map(Step::LinkUp),
    ];
    (step, 0..500u64)
}

fn meta(id: OpId, author: PublicKey) -> OpMeta {
    let entity: EntityName = "/t1/c42/state/track/a".parse().expect("nom");
    OpMeta {
        id,
        entity,
        class: DataClass::State,
        priority: Priority::Routine,
        hlc: Hlc::from_raw(100),
        author,
        encoded_len: 100,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn the_policy_behaves_like_the_reference_model(
        k in 1..=3u32,
        steps in prop::collection::vec(step(), 0..80),
    ) {
        let guardians = DECLARED
            .into_iter()
            .map(Guardian::new)
            .chain([Guardian::leaf(LEAF)]);
        let mut policy = StaticPolicy::with_retransmit(
            ME,
            guardians,
            GuardFactor::new(k),
            RetransmitConfig::new(Millis(AFTER), Millis(CAP), RetransmitSeed(SEED)),
        )
        .expect("politique valide");
        let mut model = Model {
            k: usize::try_from(k).expect("petit"),
            ops: BTreeMap::new(),
            revoked: BTreeMap::new(),
            expired: BTreeSet::new(),
        };
        let mut now = 0;
        for (step, elapsed) in steps {
            now += elapsed;
            match step {
                Step::Take(op, author) => {
                    let id = OpId([op; 32]);
                    let author = AUTHORS[author];
                    // Une opération garde son auteur d'une remise à l'autre.
                    let author = model.ops.get(&id).map_or(author, |known| known.author);
                    prop_assert_eq!(
                        policy.take_custody(&meta(id, author), &NodeId(author.0), Millis(now)),
                        model.take_custody(id, author, now)
                    );
                }
                Step::Ack(op, by, hlc) => {
                    let id = OpId([op; 32]);
                    policy.on_custody_ack(&id, &NodeId(KEYS[by].0), Hlc::from_raw(hlc));
                    model.ack(id, KEYS[by], hlc);
                }
                Step::Revoke(guardian, horizon) => {
                    let guardian = KEYS[guardian];
                    prop_assert_eq!(
                        policy.on_guardian_revoked(&NodeId(guardian.0), Hlc::from_raw(horizon)),
                        model.revoke(guardian, horizon)
                    );
                }
                Step::Expire(guardian, on) => {
                    let guardian = KEYS[guardian];
                    policy.set_guardian_expired(&NodeId(guardian.0), on);
                    if on {
                        model.expired.insert(guardian);
                    } else {
                        model.expired.remove(&guardian);
                    }
                }
                Step::Due => {
                    prop_assert_eq!(policy.due_for_retransmit(Millis(now)), model.due(now));
                }
                Step::LinkUp(neighbor) => {
                    let neighbor = KEYS[neighbor];
                    policy.on_link_up(&NodeId(neighbor.0), Millis(now));
                    model.link_up(neighbor, now);
                }
            }
            prop_assert_eq!(policy.next_retransmit_deadline(), model.next_deadline());
            let usable = DECLARED.into_iter().filter(|&g| model.usable(g)).count();
            prop_assert_eq!(policy.is_k_unreachable(), usable < model.k);
            for op in 0..OPS {
                let id = OpId([op; 32]);
                let secured = model.ops.get(&id).is_some_and(|op| op.secured);
                prop_assert_eq!(policy.is_secured(&id), secured);
                prop_assert_eq!(policy.pending_guardians(&id), model.pending(id));
                let scheduled = model.ops.get(&id).is_some_and(|op| op.schedule.is_some());
                prop_assert_eq!(
                    policy.is_retransmit_stopped(&id),
                    scheduled && !model.reachable_ops().contains(&id)
                );
            }
        }
    }
}
