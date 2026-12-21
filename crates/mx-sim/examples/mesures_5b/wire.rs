//! Tailles filaires exactes en forme 3 des opérations de registre `_mx` (enrôlement sans et
//! avec `expires_at`, octroi et retrait ACL par préfixe), contre le plafond de 196 o (trame de
//! 200 o moins la réserve d'étiquette), et taille CBOR canonique d'une preuve d'équivoque hors
//! fil.

use mx_core::{
    Attestation, EntityName, EntityPrefix, Envelope, EquivocationProof, Hlc, OpId, Operation,
    Priority, PublicKey,
};
use mx_crypto::{compress, compress_short, op_id, seal, verify_equivocation, Ed25519Signer};
use mx_ports::Signer;

const LIMIT: usize = 196;
const HLC_2026: u64 = 0x019b_76da_a800_0000;
const EXPIRY_OFFSET: u64 = 86_400_000 << 16;
const THEATRES: [&str; 2] = ["t1", "t1234567"];
const PREFIXES: [&str; 4] = ["", "c42", "c42/state", "c42/state/track/7f3a"];
const NAME_FORMS: [(&str, bool); 2] = [("complet", false), ("ShortNameId", true)];

fn admin_signer() -> Ed25519Signer {
    Ed25519Signer::from_seed([0xa1; 32])
}

fn target_key() -> PublicKey {
    Ed25519Signer::from_seed([0x0b; 32]).public_key()
}

fn registry_op(entity: EntityName, payload: Vec<u8>, hlc: u64, author: PublicKey) -> Operation {
    Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(hlc),
        author,
        Priority::Flash,
        payload,
    )
    .expect("state sans parent")
}

fn form3_len(op: &Operation, signer: &Ed25519Signer, short: bool) -> usize {
    let envelope = seal(op, signer).expect("auteur du signataire");
    let unit = if short {
        compress_short(&envelope)
    } else {
        compress(&envelope)
    }
    .expect("opération compressible");
    unit.encode().len()
}

fn print_row(kind: &str, theatre: &str, name_form: &str, prefix: &str, len: usize) {
    let margin =
        isize::try_from(LIMIT).unwrap_or(isize::MAX) - isize::try_from(len).unwrap_or(isize::MAX);
    let verdict = if len <= LIMIT {
        "tient"
    } else {
        "ne tient pas"
    };
    println!(
        "{kind} theatre={theatre} nom={name_form} prefixe={prefix} forme3={len} marge={margin:+} verdict={verdict}"
    );
}

fn unit_attestation(op: &Operation, signer: &Ed25519Signer) -> Attestation {
    match seal(op, signer).expect("auteur du signataire") {
        Envelope::Unit { signature, .. } => Attestation::Unit(signature),
        other => panic!("forme unitaire attendue, obtenu {other:?}"),
    }
}

fn equivocation_size(parents: u8) -> usize {
    let signer = Ed25519Signer::from_seed([0x07; 32]);
    let name: EntityName = "/t1/c42/state/track/7f3a".parse().expect("nom conforme");
    let shared: Vec<OpId> = (0..parents).map(|_| OpId([0x33; 32])).collect();
    let op_a = Operation::new(
        name.clone(),
        shared.clone(),
        Hlc::from_raw(HLC_2026),
        signer.public_key(),
        Priority::Immediate,
        vec![0x22; 32],
    )
    .expect("state conforme");
    let op_b = Operation::new(
        name,
        shared,
        Hlc::from_raw(HLC_2026 + 1),
        signer.public_key(),
        Priority::Immediate,
        vec![0x22; 32],
    )
    .expect("state conforme");
    let att_a = unit_attestation(&op_a, &signer);
    let att_b = unit_attestation(&op_b, &signer);
    let proof = if op_id(&op_a) < op_id(&op_b) {
        EquivocationProof::new(op_a, att_a, op_b, att_b)
    } else {
        EquivocationProof::new(op_b, att_b, op_a, att_a)
    };
    verify_equivocation(&proof).expect("preuve d'équivoque valide");
    proof.encode().len()
}

pub(crate) fn run() {
    println!("## Tailles filaires en forme 3 des opérations _mx, plafond 196 o\n");
    let admin = admin_signer();
    let target = target_key();
    let expiry = Hlc::from_raw(HLC_2026 + EXPIRY_OFFSET);

    for theatre in THEATRES {
        for (name_form, short) in NAME_FORMS {
            let (entity, payload) = mx_registry::enrolment(theatre, &target).expect("enrôlement");
            let op = registry_op(entity, payload, HLC_2026 + 100, admin.public_key());
            let len = form3_len(&op, &admin, short);
            print_row("enrolement", theatre, name_form, "-", len);

            let (entity, payload) = mx_registry::enrolment_with_expiry(theatre, &target, expiry)
                .expect("enrôlement expirant");
            let op = registry_op(entity, payload, HLC_2026 + 100, admin.public_key());
            let len = form3_len(&op, &admin, short);
            print_row("enrolement_expires_at", theatre, name_form, "-", len);
        }
    }

    for theatre in THEATRES {
        for (name_form, short) in NAME_FORMS {
            for text in PREFIXES {
                let prefix: EntityPrefix = text.parse().expect("préfixe valide");
                let (entity, payload) =
                    mx_registry::acl_grant(theatre, &target, &prefix).expect("octroi ACL");
                let op = registry_op(entity, payload, HLC_2026 + 100, admin.public_key());
                let len = form3_len(&op, &admin, short);
                print_row(
                    "octroi_acl",
                    theatre,
                    name_form,
                    &format!("\"{text}\""),
                    len,
                );

                let (entity, payload) =
                    mx_registry::acl_retraction(theatre, &target, &prefix, Hlc::from_raw(HLC_2026))
                        .expect("retrait ACL");
                let op = registry_op(entity, payload, HLC_2026 + 100, admin.public_key());
                let len = form3_len(&op, &admin, short);
                print_row(
                    "retrait_acl",
                    theatre,
                    name_form,
                    &format!("\"{text}\""),
                    len,
                );
            }
        }
    }
    println!("\n## Preuve d'équivoque : taille CBOR canonique, hors fil 200 o\n");
    for parents in [0_u8, 1] {
        let len = equivocation_size(parents);
        println!("equivocation parents={parents} contenu=32 cbor={len} hors_fil=oui");
    }
}
