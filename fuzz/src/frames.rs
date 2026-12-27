//! Identités enrôlées, entités, et construction de trames valides à partir du script.

use std::sync::OnceLock;

use mx_core::{
    CustodyAck, EntityName, EntityPrefix, Envelope, Hlc, NodeId, OpId, Operation, ParentPrefix,
    Priority, PublicKey, VerifiedOp,
};
use mx_crdt::Mutation;
use mx_crypto::{
    compress, compress_batch, compress_proof, compress_short, name_short_id, seal_batch,
    seal_batch_proof, seal_verified, sign_custody_ack, Ed25519Signer,
};
use mx_engine::{encode_frame_body, FrameBody, NameHint, ParentsRequest};
use mx_ports::{Frame, Reconciler, Signer, Store};
use mx_registry::{Registry, RegistryFingerprint};
use mx_sched::TYPE_COMPOSITE;
use mx_store_mem::MemStore;
use mx_sync::RangeReconciler;

use crate::script::Reader;
use crate::{node_id, shifted, Known};

pub const NODE_SEED: [u8; 32] = [0x09; 32];
pub const ADMIN_SEED: [u8; 32] = [0xa1; 32];
pub const PEER_SEEDS: [[u8; 32]; 3] = [[0x11; 32], [0x12; 32], [0x13; 32]];
const STRANGER_SEED: [u8; 32] = [0x66; 32];

/// Entités écrites ou reçues. La dernière n'a aucun octroi d'accès.
const ENTITIES: [&str; 7] = [
    "/t1/c1/obs/track/a",
    "/t1/c1/obs/track/b",
    "/t1/c1/state/track/a",
    "/t1/c1/state/set-x/a",
    "/t1/c1/state/map-x/a",
    "/t1/c1/state/mapset-x/a",
    "/t1/c2/state/track/a",
];

/// Identifiants retenus, par entité et en tout.
const MAX_KNOWN: usize = 64;

pub(crate) fn node_signer() -> Ed25519Signer {
    Ed25519Signer::from_seed(NODE_SEED)
}

pub(crate) fn entity(byte: u8) -> EntityName {
    ENTITIES[usize::from(byte) % ENTITIES.len()]
        .parse()
        .expect("nom valide")
}

pub(crate) fn priority(byte: u8) -> Priority {
    match byte % 3 {
        0 => Priority::Routine,
        1 => Priority::Immediate,
        _ => Priority::Flash,
    }
}

/// Une mutation d'une des sortes de `mx-crdt`, sur la valeur lue dans le script.
pub(crate) fn payload(script: &mut Reader<'_>) -> Option<Vec<u8>> {
    let kind = script.u8()?;
    let len = usize::from(script.u8()?);
    let value = script.bytes(len).to_vec();
    let key = vec![kind >> 4];
    let mutation = match kind % 8 {
        0 => Mutation::Set(value),
        1 => Mutation::Add(value),
        2 => Mutation::Remove(value),
        3 => Mutation::Put { key, value },
        4 => Mutation::AddTo {
            key,
            element: value,
        },
        5 => Mutation::DropFrom {
            key,
            element: value,
        },
        6 => Mutation::RemoveKey { key },
        // Contenu pris tel quel : valide pour une `obs`, refusé pour la plupart des `state`.
        _ => return Some(value),
    };
    Some(mutation.encode().expect("mutation encodable"))
}

fn registry_op(entity: EntityName, payload: Vec<u8>, hlc: Hlc) -> VerifiedOp {
    let admin = Ed25519Signer::from_seed(ADMIN_SEED);
    let op = Operation::new(
        entity,
        Vec::new(),
        hlc,
        admin.public_key(),
        Priority::Flash,
        payload,
    )
    .expect("sans parent");
    seal_verified(op, &admin).expect("auteur du signataire").1
}

/// Enrôlement et droits d'écriture du nœud et de ses voisins, signés une fois par processus.
pub(crate) fn registry_ops() -> &'static [VerifiedOp] {
    static OPS: OnceLock<Vec<VerifiedOp>> = OnceLock::new();
    OPS.get_or_init(|| {
        let mut ops = Vec::new();
        let hlc = Hlc::from_raw(1_000);
        for seed in PEER_SEEDS.into_iter().chain([NODE_SEED]) {
            let key = Ed25519Signer::from_seed(seed).public_key();
            let (name, content) = mx_registry::enrolment("t1", &key).expect("enrôlement");
            ops.push(registry_op(name, content, hlc));
            for prefix in ["c1/obs", "c1/state"] {
                let prefix: EntityPrefix = prefix.parse().expect("préfixe");
                let (name, content) = mx_registry::acl_grant("t1", &key, &prefix).expect("octroi");
                ops.push(registry_op(name, content, hlc));
            }
        }
        ops
    })
}

/// Ce que le harnais sait du réseau : ses signataires et les opérations déjà construites.
pub(crate) struct World {
    pub(crate) node: Ed25519Signer,
    pub(crate) peers: [Ed25519Signer; 3],
    stranger: Ed25519Signer,
    ids: Known,
    by_entity: [Known; ENTITIES.len()],
    /// Journal d'un voisin, pour ouvrir une réconciliation.
    journal: MemStore,
}

impl World {
    pub(crate) fn new() -> Self {
        Self {
            node: node_signer(),
            peers: PEER_SEEDS.map(Ed25519Signer::from_seed),
            stranger: Ed25519Signer::from_seed(STRANGER_SEED),
            ids: Vec::new(),
            by_entity: Default::default(),
            journal: MemStore::new(),
        }
    }

    pub(crate) fn registry(&self) -> Registry {
        let admin = Ed25519Signer::from_seed(ADMIN_SEED).public_key();
        Registry::new("t1", [admin]).expect("registre")
    }

    /// Les trois voisins enrôlés, puis un inconnu.
    fn member(&self, byte: u8) -> &Ed25519Signer {
        self.peers
            .get(usize::from(byte % 4))
            .unwrap_or(&self.stranger)
    }

    fn member_key(&self, byte: u8) -> PublicKey {
        self.member(byte).public_key()
    }

    pub(crate) fn peer(&self, byte: u8) -> NodeId {
        node_id(self.member_key(byte))
    }

    pub(crate) fn remember_id(&mut self, id: OpId) {
        remember(&mut self.ids, id);
    }

    /// Un identifiant déjà vu parmi `known`, ou un identifiant qui ne désigne rien.
    fn pick(known: &[OpId], byte: u8) -> OpId {
        match known.get(usize::from(byte) % known.len().max(1)) {
            Some(&id) if byte < 224 => id,
            _ => OpId([byte; 32]),
        }
    }

    fn prefixes(&self, script: &mut Reader<'_>) -> Option<Vec<ParentPrefix>> {
        let count = 1 + script.u8()? % 4;
        let mut prefixes = Vec::new();
        for _ in 0..count {
            let id = Self::pick(&self.ids, script.u8()?);
            prefixes.push(ParentPrefix(id.0[..16].try_into().expect("16 octets")));
        }
        Some(prefixes)
    }

    /// Un élément de trame. `None` : script épuisé ; `Some(None)` : rien de constructible.
    pub(crate) fn item(&mut self, script: &mut Reader<'_>, unix: u64) -> Option<Option<FrameBody>> {
        Some(match script.u8()? % 7 {
            0 => self.operation(script, unix)?,
            1 => {
                let guardian = script.u8()?;
                let hlc = hlc_near(unix, script.u8()?, script.u8()?);
                let prefixes = self.prefixes(script)?;
                let ack: Option<CustodyAck> =
                    sign_custody_ack(hlc, prefixes, self.member(guardian)).ok();
                ack.map(FrameBody::CustodyAck)
            }
            2 => {
                let prefixes = self.prefixes(script)?;
                let names = vec![name_short_id(&entity(script.u8()?))];
                ParentsRequest::new(prefixes, names)
                    .ok()
                    .map(FrameBody::ParentsRequest)
            }
            3 => {
                let name = entity(script.u8()?);
                NameHint::new(name_short_id(&name), name)
                    .ok()
                    .map(FrameBody::NameHint)
            }
            4 => {
                let byte = script.u8()?;
                // 0 : l'empreinte du registre de départ, celle du nœud tant qu'il n'a rien reçu.
                let fingerprint = if byte == 0 {
                    let mut registry = self.registry();
                    for op in registry_ops() {
                        registry.admit(op).expect("opération de registre valide");
                    }
                    registry.fingerprint()
                } else {
                    RegistryFingerprint::new([byte; 32])
                };
                Some(FrameBody::RegistryFingerprint(fingerprint))
            }
            5 => {
                let peer = self.peer(script.u8()?);
                let budget = 1 + usize::from(script.u16()?);
                RangeReconciler::default()
                    .initiate(&self.journal, &peer, budget)
                    .ok()
                    .map(FrameBody::Sync)
            }
            _ => self.registry_change(script, unix)?,
        })
    }

    fn operation(&mut self, script: &mut Reader<'_>, unix: u64) -> Option<Option<FrameBody>> {
        let form = script.u8()? % 7;
        let author = script.u8()?;
        let at = usize::from(script.u8()?) % ENTITIES.len();
        let priority = priority(script.u8()?);
        let hlc = hlc_near(unix, script.u8()?, script.u8()?);
        let mut parents = Vec::new();
        for _ in 0..script.u8()? % 4 {
            parents.push(Self::pick(&self.by_entity[at], script.u8()?));
        }
        let payload = payload(script)?;
        let name: EntityName = ENTITIES[at].parse().expect("nom valide");
        if name.class() == mx_core::DataClass::Obs {
            parents.clear();
        }
        let key = self.member_key(author);
        let build = |hlc: Hlc| {
            Operation::new(
                name.clone(),
                parents.clone(),
                hlc,
                key,
                priority,
                payload.clone(),
            )
            .expect("parents triés et comptés")
        };
        let op = build(hlc);
        let second = build(Hlc::from_raw(hlc.to_raw().wrapping_add(1)));
        let signer = self.member(author);
        let (unit, verified) = seal_verified(op.clone(), signer).expect("auteur du signataire");
        let ops = [op, second];
        let body = match form {
            0 => Some(FrameBody::Envelope(unit)),
            1 => compress(&unit).ok().map(FrameBody::CompressedUnit),
            2 => compress_short(&unit).ok().map(FrameBody::CompressedUnit),
            3 => seal_batch(&ops, signer).ok().map(FrameBody::Envelope),
            4 => seal_batch(&ops, signer)
                .ok()
                .and_then(|batch| compress_batch(&batch).ok())
                .map(FrameBody::CompressedBatch),
            5 => seal_batch_proof(&ops, 0, signer)
                .ok()
                .map(FrameBody::Envelope),
            _ => seal_batch_proof(&ops, 1, signer)
                .ok()
                .and_then(|proof| compress_proof(&proof).ok())
                .map(FrameBody::CompressedProof),
        };
        let id = verified.id();
        self.journal.insert(verified).expect("journal en mémoire");
        remember(&mut self.ids, id);
        remember(&mut self.by_entity[at], id);
        Some(body)
    }

    /// Révocation d'un voisin ou retrait de son droit d'écriture, signés par l'administrateur.
    fn registry_change(&mut self, script: &mut Reader<'_>, unix: u64) -> Option<Option<FrameBody>> {
        let kind = script.u8()?;
        let target = self.member_key(script.u8()?);
        let horizon = hlc_near(unix, script.u8()?, script.u8()?);
        let built = if kind % 2 == 0 {
            mx_registry::revocation("t1", &target, horizon)
        } else {
            let prefix: EntityPrefix = if kind % 4 == 1 { "c1/obs" } else { "c1/state" }
                .parse()
                .expect("préfixe");
            mx_registry::acl_retraction("t1", &target, &prefix, horizon)
        };
        let Ok((name, content)) = built else {
            return Some(None);
        };
        let op = registry_op(name, content, hlc_near(unix, 0, 0));
        let envelope: Envelope = op.to_envelope();
        self.remember_id(op.id());
        Some(Some(FrameBody::Envelope(envelope)))
    }
}

fn remember(known: &mut Known, id: OpId) {
    if known.len() == MAX_KNOWN {
        known.remove(0);
    }
    known.push(id);
}

/// HLC proche de `unix` : même règle d'écart que les horloges des événements.
fn hlc_near(unix: u64, delta: u8, scale: u8) -> Hlc {
    let millis = shifted(unix, delta, scale);
    Hlc::from_raw(millis.saturating_mul(1 << 16))
}

/// La trame qui porte `items` : seul, ou en composite.
pub(crate) fn frame_of(mut items: Vec<FrameBody>) -> Option<Frame> {
    if items.len() > 1 {
        return composite(&items);
    }
    encode_frame_body(&items.pop()?, usize::MAX).ok()
}

/// La trame composite de `items`. Le moteur ne l'encode pas : c'est l'ordonnanceur qui compose.
#[must_use]
pub fn composite(items: &[FrameBody]) -> Option<Frame> {
    let mut bytes = vec![TYPE_COMPOSITE];
    for item in items {
        let frame = encode_frame_body(item, usize::MAX).ok()?;
        let (&tag, body) = frame.bytes.split_first()?;
        bytes.push(tag);
        bytes.extend(u16::try_from(body.len()).ok()?.to_be_bytes());
        bytes.extend_from_slice(body);
    }
    Some(Frame { bytes })
}
