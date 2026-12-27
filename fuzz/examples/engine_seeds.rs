//! Écrit les graines des cibles `engine_*` dans `fuzz/seeds/engine`, après avoir vérifié sur les
//! deux profils que le moteur admet leurs trames. Reproductible : clés et dates fixes.
//!
//! `cargo run --manifest-path fuzz/Cargo.toml --example engine_seeds`

use std::path::Path;

use mx_core::{EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey, VerifiedOp};
use mx_crdt::Mutation;
use mx_crypto::{
    compress, compress_batch, compress_proof, compress_short, name_short_id, seal, seal_batch,
    seal_batch_proof, seal_verified, sign_custody_ack, Ed25519Signer,
};
use mx_engine::{decode_frame, encode_frame_body, FrameBody, NameHint, ParentsRequest};
use mx_fuzz::{
    composite, run, Advance, Profile, Report, Script, ADMIN_SEED, PEER_SEEDS, START_UNIX,
};
use mx_ports::{Reconciler, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;
use mx_sync::RangeReconciler;

const STILL: Advance = Advance {
    unix: 0,
    monotonic: 0,
};
/// Assez de temps monotone pour rendre des vérifications au seau de classe 0.
const LATER: Advance = Advance {
    unix: 127,
    monotonic: 127,
};

const OBS: &str = "/t1/c1/obs/track/a";
const STATE: &str = "/t1/c1/state/track/a";

fn peer() -> Ed25519Signer {
    Ed25519Signer::from_seed(PEER_SEEDS[0])
}

fn op(entity: &str, offset: u64, parents: Vec<OpId>) -> Operation {
    let entity: EntityName = entity.parse().expect("nom");
    let payload = Mutation::Set(vec![7]).encode().expect("mutation");
    Operation::new(
        entity,
        parents,
        Hlc::from_raw((START_UNIX.0 + offset) << 16),
        peer().public_key(),
        Priority::Routine,
        payload,
    )
    .expect("opération")
}

fn bytes(body: FrameBody) -> Vec<u8> {
    encode_frame_body(&body, usize::MAX).expect("trame").bytes
}

fn unit(op: &Operation) -> FrameBody {
    FrameBody::Envelope(seal(op, &peer()).expect("signature"))
}

/// Ouvre le lien 0 vers le premier voisin et lève son amorçage.
fn opened() -> Script {
    // L'empreinte d'un registre vide diffère de celle du nœud : il envoie le sien.
    let fingerprint = Registry::new("t1", [admin()])
        .expect("registre")
        .fingerprint();
    let mut script = Script::default();
    script.link_up(0, STILL).frame(
        0,
        0,
        &bytes(FrameBody::RegistryFingerprint(fingerprint)),
        STILL,
    );
    script
}

fn admin() -> PublicKey {
    Ed25519Signer::from_seed(ADMIN_SEED).public_key()
}

/// Chaque trame du script, puis un tic.
fn delivering(frames: &[Vec<u8>]) -> Script {
    let mut script = opened();
    for frame in frames {
        script.frame(0, 0, frame, LATER);
    }
    script.tick(LATER).link_ready(0, 1_000, STILL);
    script
}

fn admitted(name: &str, script: Vec<u8>) -> [Report; 2] {
    [Profile::Default, Profile::Class0].map(|profile| {
        let report = run(profile, &script);
        assert!(
            report.refused.is_empty() && report.errors.is_empty(),
            "{name} {profile:?} : {report:?}"
        );
        report
    })
}

/// Vrai si une trame émise porte `name` en clair.
fn sends_name(report: &Report, name: &str) -> bool {
    report.last_sent.iter().any(|frame| {
        frame
            .bytes
            .windows(name.len())
            .any(|w| w == name.as_bytes())
    })
}

fn sync_messages_sent(report: &Report) -> usize {
    report
        .last_sent
        .iter()
        .filter(|frame| matches!(decode_frame(frame), Ok(FrameBody::Sync(_))))
        .count()
}

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("seeds/engine");
    std::fs::create_dir_all(&dir).expect("dossier des graines");
    let write = |name: &str, script: Vec<u8>| {
        std::fs::write(dir.join(name), script).expect("écriture d'une graine");
    };
    let keep = |name: &str, script: Script, inserted: usize| {
        let script = script.finish();
        let reports = admitted(name, script.clone());
        for report in &reports {
            assert_eq!(report.inserted.len(), inserted, "{name} : {report:?}");
        }
        write(name, script);
        reports
    };

    let obs = op(OBS, 1, Vec::new());
    let second = op(OBS, 2, Vec::new());
    let ops = [obs.clone(), second.clone()];
    let envelope = seal(&obs, &peer()).expect("signature");
    let batch = seal_batch(&ops, &peer()).expect("lot");
    let proof = seal_batch_proof(&ops, 0, &peer()).expect("preuve");
    let name = obs.id().clone();
    let hint = bytes(FrameBody::NameHint(
        NameHint::new(name_short_id(&name), name).expect("indice"),
    ));

    keep("unit", delivering(&[bytes(unit(&obs))]), 1);
    keep(
        "compressed_unit",
        delivering(&[bytes(FrameBody::CompressedUnit(
            compress(&envelope).expect("compression"),
        ))]),
        1,
    );
    let short = bytes(FrameBody::CompressedUnit(
        compress_short(&envelope).expect("compression"),
    ));
    // Sans l'indice de nom, la forme courte reste en attente.
    for report in admitted(
        "sans indice",
        delivering(std::slice::from_ref(&short)).finish(),
    ) {
        assert!(report.inserted.is_empty(), "sans indice : {report:?}");
    }
    keep("compressed_short", delivering(&[hint.clone(), short]), 1);
    keep("name_hint", delivering(&[hint]), 0);
    keep(
        "batch",
        delivering(&[bytes(FrameBody::Envelope(batch.clone()))]),
        2,
    );
    keep(
        "compressed_batch",
        delivering(&[bytes(FrameBody::CompressedBatch(
            compress_batch(&batch).expect("compression"),
        ))]),
        2,
    );
    keep(
        "proof",
        delivering(&[bytes(FrameBody::Envelope(proof.clone()))]),
        1,
    );
    keep(
        "compressed_proof",
        delivering(&[bytes(FrameBody::CompressedProof(
            compress_proof(&proof).expect("compression"),
        ))]),
        1,
    );
    keep(
        "composite",
        delivering(&[composite(&[unit(&obs), unit(&second)])
            .expect("composite")
            .bytes]),
        2,
    );

    // L'enfant arrive avant son parent : il attend, puis le parent le libère.
    let parent = op(STATE, 1, Vec::new());
    let parent_id = seal_verified(parent.clone(), &peer())
        .expect("signature")
        .1
        .id();
    let child = op(STATE, 2, vec![parent_id]);
    keep(
        "state_waiting",
        delivering(&[bytes(unit(&child)), bytes(unit(&parent))]),
        2,
    );
    let request = ParentsRequest::new(
        vec![ParentPrefix(
            parent_id.0[..16].try_into().expect("16 octets"),
        )],
        vec![name_short_id(parent.id())],
    )
    .expect("demande");
    // La demande fait renvoyer le parent sur le lien qui l'a apporté. Visible sur le seul profil
    // par défaut.
    let [unasked, _] = admitted("sans demande", delivering(&[bytes(unit(&parent))]).finish());
    let [asked, _] = keep(
        "parents_request",
        delivering(&[
            bytes(unit(&parent)),
            bytes(FrameBody::ParentsRequest(request)),
        ]),
        1,
    );
    assert!(!sends_name(&unasked, STATE), "{unasked:?}");
    assert!(sends_name(&asked, STATE), "{asked:?}");

    let mut journal = MemStore::new();
    let verified: VerifiedOp = seal_verified(parent, &peer()).expect("signature").1;
    journal.insert(verified).expect("journal");
    let sync = RangeReconciler::default()
        .initiate(&journal, &mx_core::NodeId([9; 32]), 200)
        .expect("ouverture");
    // Le moteur répond à l'ouverture par un message de plus. Visible sur le seul profil de
    // classe 0.
    let [_, silent] = admitted("sans ouverture", delivering(&[]).finish());
    let [_, answered] = keep("sync", delivering(&[bytes(FrameBody::Sync(sync))]), 0);
    assert_eq!(
        sync_messages_sent(&answered),
        sync_messages_sent(&silent) + 1,
        "{answered:?}"
    );

    // Écriture locale, puis les accusés de deux gardiens : elle devient sécurisée.
    let written = |script: &mut Script| {
        script.write(2, 2, 0, &[1, 2, 3], LATER);
    };
    let mut script = opened();
    written(&mut script);
    let id = run(Profile::Default, &script.finish()).inserted[0];
    let mut script = opened();
    script.link_up(1, STILL);
    written(&mut script);
    for (link, seed) in (0_u8..).zip(&PEER_SEEDS[..2]) {
        let ack = sign_custody_ack(
            Hlc::from_raw((START_UNIX.0 + 200) << 16),
            vec![ParentPrefix(id.0[..16].try_into().expect("16 octets"))],
            &Ed25519Signer::from_seed(*seed),
        )
        .expect("accusé");
        script.frame(link, link, &bytes(FrameBody::CustodyAck(ack)), LATER);
    }
    script.tick(LATER).link_down(1).link_down(0);
    let script = script.finish();
    for report in admitted("custody", script.clone()) {
        assert_eq!(report.secured, 1, "accusés : {report:?}");
    }
    write("custody", script);
}
