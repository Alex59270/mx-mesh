#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::{
    AuthorFingerprint, CompressedBatch, CompressedBatchProof, CompressedUnit, EntityName, OpId,
    ParentPrefix, PublicKey, Resolver, ShortNameId,
};
use mx_crypto::{open_compressed, open_compressed_batch, open_compressed_proof};

struct FromInput<'a>(&'a [u8]);

impl FromInput<'_> {
    fn words(&self) -> impl Iterator<Item = [u8; 32]> + '_ {
        self.0
            .chunks_exact(32)
            .take(6)
            .filter_map(|chunk| chunk.try_into().ok())
    }
}

impl Resolver for FromInput<'_> {
    fn author_candidates(&self, _: AuthorFingerprint) -> Vec<PublicKey> {
        self.words().map(PublicKey).collect()
    }

    fn name_candidates(&self, _: ShortNameId) -> Vec<EntityName> {
        self.0
            .split(|&byte| byte == b'\n')
            .take(6)
            .filter_map(|line| std::str::from_utf8(line).ok()?.parse().ok())
            .collect()
    }

    fn parent_candidates(&self, _: ParentPrefix) -> Vec<OpId> {
        self.words().map(OpId).collect()
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(unit) = CompressedUnit::decode(data) {
        let _ = open_compressed(&unit, &FromInput(data));
    }
    if let Ok(batch) = CompressedBatch::decode(data) {
        let _ = open_compressed_batch(&batch, &FromInput(data));
    }
    if let Ok(proof) = CompressedBatchProof::decode(data) {
        let _ = open_compressed_proof(&proof, &FromInput(data));
    }
});
