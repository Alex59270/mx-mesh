use mcu_core::{CORPUS_MAGIC, CORPUS_VERSION};
use mx_core::{EntityName, Hlc, OpId, Operation, Priority};
use mx_crdt::Mutation;
use mx_crypto::{seal_verified, Ed25519Signer};
use mx_engine::encode_envelope_frame;
use mx_ports::Signer;
use mx_transport_sim::{Random, SplitMix64};

const ADMIN_SEED: [u8; 32] = [0xa1; 32];
const BASE_HLC: u64 = 0x019b_76da_a800_0000;
const FRAME_BUDGET: usize = 400;

/// Génère un corpus binaire pré-signé (format `MXMC` v1) identique au scénario classe 0
/// (`crates/mx-sim/examples/mesures_classe0/scenario.rs`, ordre `RoundRobin`).
///
/// # Panics
///
/// Panique si `entities * ops_per_entity` déborde `u32`.
#[must_use]
pub fn generate_corpus(entities: usize, ops_per_entity: usize, seed: u64) -> Vec<u8> {
    let admin = Ed25519Signer::from_seed(ADMIN_SEED);
    let mut writer_seed = [0x07; 32];
    writer_seed[..8].copy_from_slice(&seed.to_be_bytes());
    let writer = Ed25519Signer::from_seed(writer_seed);

    let (enrol_entity, enrol_payload) =
        mx_registry::enrolment("t1", &writer.public_key()).expect("enrôlement");
    let enrol_op = Operation::new(
        enrol_entity,
        Vec::new(),
        Hlc::from_raw(1_000),
        admin.public_key(),
        Priority::Flash,
        enrol_payload,
    )
    .expect("enrôlement valide");
    let (enrol_env, _) = seal_verified(enrol_op, &admin).expect("scellement");
    let enrol_frame = encode_envelope_frame(&enrol_env, FRAME_BUDGET).expect("tient");

    let names: Vec<EntityName> = (0..entities)
        .map(|idx| {
            format!("/t1/c42/state/track/{idx:04x}")
                .parse()
                .expect("nom")
        })
        .collect();
    let mut last: Vec<Option<OpId>> = vec![None; entities];
    let mut rng = SplitMix64::new(seed ^ 0x5eed);
    let total = entities
        .checked_mul(ops_per_entity)
        .expect("taille du corpus");
    let mut frames = Vec::with_capacity(total);
    for index in 0..total {
        let entity = index % entities;
        let round = index / entities;
        let mut value = [0u8; 16];
        for chunk in value.chunks_mut(8) {
            chunk.copy_from_slice(&rng.next_u64().to_be_bytes());
        }
        let hlc = BASE_HLC + 100 + (round * entities + entity) as u64;
        let parents: Vec<OpId> = last[entity].into_iter().collect();
        let op = Operation::new(
            names[entity].clone(),
            parents,
            Hlc::from_raw(hlc),
            writer.public_key(),
            Priority::Routine,
            Mutation::Set(value.to_vec()).encode().expect("encodable"),
        )
        .expect("opération valide");
        let (env, verified) = seal_verified(op, &writer).expect("scellement");
        last[entity] = Some(verified.id());
        frames.push(
            encode_envelope_frame(&env, FRAME_BUDGET)
                .expect("tient")
                .bytes,
        );
    }

    let horizon = BASE_HLC + 100 + entities as u64 - 1;
    let (rev_entity, rev_payload) =
        mx_registry::revocation("t1", &writer.public_key(), Hlc::from_raw(horizon))
            .expect("révocation");
    let rev_op = Operation::new(
        rev_entity,
        Vec::new(),
        Hlc::from_raw(BASE_HLC + 100 + total as u64 + 2_000),
        admin.public_key(),
        Priority::Flash,
        rev_payload,
    )
    .expect("révocation valide");
    let (rev_env, _) = seal_verified(rev_op, &admin).expect("scellement");
    let rev_frame = encode_envelope_frame(&rev_env, FRAME_BUDGET).expect("tient");

    let entities_u32 = u32::try_from(entities).expect("entities <= u32::MAX");
    let ops_u32 = u32::try_from(ops_per_entity).expect("ops <= u32::MAX");
    let total_u32 = u32::try_from(total).expect("total <= u32::MAX");

    let mut out = Vec::with_capacity(128 + total * 210);
    out.extend_from_slice(&CORPUS_MAGIC);
    out.push(CORPUS_VERSION);
    out.extend_from_slice(&[0u8; 3]);
    out.extend_from_slice(&entities_u32.to_le_bytes());
    out.extend_from_slice(&ops_u32.to_le_bytes());
    out.extend_from_slice(&seed.to_le_bytes());
    out.extend_from_slice(&BASE_HLC.to_le_bytes());
    out.extend_from_slice(&admin.public_key().0);
    out.extend_from_slice(
        &u32::try_from(enrol_frame.bytes.len())
            .expect("enrol len")
            .to_le_bytes(),
    );
    out.extend_from_slice(&enrol_frame.bytes);
    out.extend_from_slice(
        &u32::try_from(rev_frame.bytes.len())
            .expect("rev len")
            .to_le_bytes(),
    );
    out.extend_from_slice(&rev_frame.bytes);
    out.extend_from_slice(&total_u32.to_le_bytes());
    for frame in &frames {
        out.extend_from_slice(&u16::try_from(frame.len()).expect("frame len").to_le_bytes());
        out.extend_from_slice(frame);
    }
    out
}

#[cfg(test)]
mod tests {
    use mcu_core::CorpusReader;

    use super::generate_corpus;

    #[test]
    fn generated_corpus_round_trips_through_no_std_reader() {
        let blob = generate_corpus(8, 20, 1);
        let reader = CorpusReader::parse(&blob).expect("corpus valide");
        assert_eq!(reader.header().entities, 8);
        assert_eq!(reader.header().ops_per_entity, 20);
        assert_eq!(reader.header().seed, 1);
        assert_eq!(reader.header().op_count, 160);
        assert_eq!(reader.frames().count(), 160);
    }
}
