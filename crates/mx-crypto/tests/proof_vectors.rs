//! Vecteurs de référence du lot avec preuve (forme 2) : chemins d'authentification de chaque
//! position de N = 1, 2, 3, 5, 8 et 10, et de quelques positions de N = 50, et octets d'une
//! enveloppe de forme 2. Valeurs calculées à part, par un script Python indépendant (`blake3`,
//! `cryptography`) qui reprend la RFC 9162 §2.1 et les contextes de domaine sans partager de code
//! avec `mx-crypto`.

use mx_core::{Attestation, Envelope, Hlc, Operation, Priority, Signature};
use mx_crypto::{open_batch, open_proof, seal_batch, seal_batch_proof, Ed25519Signer};
use mx_ports::Signer;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

/// `(N, signature de la racine)` : Ed25519 de la graine de référence sur
/// `"mx/v1/sig-batch-root" ‖ N ‖ racine`.
const ROOT_SIGNATURES: [(u32, &str); 7] = [
    (1, "276a8c979ad286f9404e7bb11fd6097387cb8883f4571cdcc890e98ebec54442633eadc17c0bf9c6adf159126a6ff93cf47ff4297ae896b984565db675a7b208"),
    (2, "f608d9b9024eed8560b18b2543497d1b1c55b1864e498391d3e891b387f7e872c6e611ac3776f7ac380c551eb2d0355265f49ae289e9d2c27a8a5fa070ea1301"),
    (3, "7fc302bcd846c679c496f3c47be11486633413a4930ec3b4f495ad746444c0da78bbba5672f2d3c90c2c27d60abac576869479425acd4bfac3237da7fc0a6709"),
    (5, "7b5c0d5a59eded73c666d7cc61a62f26cfcde289af362cfce32b39aefd466fa24bbbd440c81f4bbeebdb14961113bb032c916e2e8a087f5ecc3736b2988ea603"),
    (8, "0b69c18f65cba594de57add383c589172f1d25feb72c39ef13f89f1326d1308598877d73df6364876da16af223d864528515fdbce80202a4885fe3d53b53ea0c"),
    (10, "d0d2228006f3d86e9e90787894b12443486e8bc02dfb7a51fba9fe6c828ed9d416d104f1f997dced93d66eb9038e82f97765c1fff3f6a4e7584ad5aab71c1305"),
    (50, "39ad7826de50a907c93b241eb94c710e87266b54caeaf6902601e6c3ca413277706c022d7e835d733b4b0d68e3935f98eb5dfc45bf8866194fa7de2f9fae5002"),
];

/// `(N, position, frères)` : les hachages frères de 32 octets, mis bout à bout, de la feuille
/// vers la racine.
const PROOFS: [(u32, u32, &str); 37] = [
    (1, 0, ""),
    (2, 0, "ff3ee332303856ca3cd455e141fa37502bb55444c0700e1f3af7737adc6ab64b"),
    (2, 1, "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec137"),
    (3, 0, "ff3ee332303856ca3cd455e141fa37502bb55444c0700e1f3af7737adc6ab64b4828da28917838406267a7e9acbf8fdc0f29dccf3e9dbe3488baec744fec1729"),
    (3, 1, "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec1374828da28917838406267a7e9acbf8fdc0f29dccf3e9dbe3488baec744fec1729"),
    (3, 2, "6c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a79"),
    (5, 0, "ff3ee332303856ca3cd455e141fa37502bb55444c0700e1f3af7737adc6ab64b9b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c935b3ee45c78968e456b05d26fc27185d29b6fbde3080c7ca140305c9787f889f"),
    (5, 1, "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec1379b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c935b3ee45c78968e456b05d26fc27185d29b6fbde3080c7ca140305c9787f889f"),
    (5, 2, "ad4c2de6596b4ef9563adcb12097a9051e755ac3ef37a4edc6085c433907718e6c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a7935b3ee45c78968e456b05d26fc27185d29b6fbde3080c7ca140305c9787f889f"),
    (5, 3, "4828da28917838406267a7e9acbf8fdc0f29dccf3e9dbe3488baec744fec17296c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a7935b3ee45c78968e456b05d26fc27185d29b6fbde3080c7ca140305c9787f889f"),
    (5, 4, "58109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb"),
    (8, 0, "ff3ee332303856ca3cd455e141fa37502bb55444c0700e1f3af7737adc6ab64b9b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c9a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb353"),
    (8, 1, "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec1379b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c9a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb353"),
    (8, 2, "ad4c2de6596b4ef9563adcb12097a9051e755ac3ef37a4edc6085c433907718e6c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a79a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb353"),
    (8, 3, "4828da28917838406267a7e9acbf8fdc0f29dccf3e9dbe3488baec744fec17296c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a79a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb353"),
    (8, 4, "101b697840f9ca66b604b4a21ac83a1b01bbbce5765a19539f86f522047b12820c95ef81e2222c7d3f742355c82d9ccca91b77d1ad27a091b0758a5fd333e38e58109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb"),
    (8, 5, "35b3ee45c78968e456b05d26fc27185d29b6fbde3080c7ca140305c9787f889f0c95ef81e2222c7d3f742355c82d9ccca91b77d1ad27a091b0758a5fd333e38e58109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb"),
    (8, 6, "c358027e99f874dc739c403cc1c32afc9320355440a6327a1b1d0cb9d4f2e4ae8f69bfd7bb2147b5b54fe80c053f5aef5f53990810b9ab0bad494fbaf582f17458109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb"),
    (8, 7, "eda2faa3afa0de94d961eb48d51545f7240580160966e537777ba30a359dc0578f69bfd7bb2147b5b54fe80c053f5aef5f53990810b9ab0bad494fbaf582f17458109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb"),
    (10, 0, "ff3ee332303856ca3cd455e141fa37502bb55444c0700e1f3af7737adc6ab64b9b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c9a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb35346eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 1, "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec1379b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c9a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb35346eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 2, "ad4c2de6596b4ef9563adcb12097a9051e755ac3ef37a4edc6085c433907718e6c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a79a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb35346eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 3, "4828da28917838406267a7e9acbf8fdc0f29dccf3e9dbe3488baec744fec17296c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a79a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb35346eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 4, "101b697840f9ca66b604b4a21ac83a1b01bbbce5765a19539f86f522047b12820c95ef81e2222c7d3f742355c82d9ccca91b77d1ad27a091b0758a5fd333e38e58109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb46eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 5, "35b3ee45c78968e456b05d26fc27185d29b6fbde3080c7ca140305c9787f889f0c95ef81e2222c7d3f742355c82d9ccca91b77d1ad27a091b0758a5fd333e38e58109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb46eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 6, "c358027e99f874dc739c403cc1c32afc9320355440a6327a1b1d0cb9d4f2e4ae8f69bfd7bb2147b5b54fe80c053f5aef5f53990810b9ab0bad494fbaf582f17458109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb46eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 7, "eda2faa3afa0de94d961eb48d51545f7240580160966e537777ba30a359dc0578f69bfd7bb2147b5b54fe80c053f5aef5f53990810b9ab0bad494fbaf582f17458109d7de52cf2a1d61800296d89fdec7150bff38bd024d3dab28c650fae3bdb46eee186c54bba7d69c5e044f5ea6e2aecae99c82c16fbbf271e59a4b2b396ed"),
    (10, 8, "dd7413240fa09e86d846499ea3ec099cb9de01a534731c2a5d50e31289249a4386635bf4038c52f0517cf6f6c005fb4f16cd8cd9a8afcacdbf6b7a9c2b1d329d"),
    (10, 9, "d3c3f10a76cb7321d0563387d3ab9de7441c582f82bc1c6df4c1da4d6fb0d0d486635bf4038c52f0517cf6f6c005fb4f16cd8cd9a8afcacdbf6b7a9c2b1d329d"),
    (50, 0, "ff3ee332303856ca3cd455e141fa37502bb55444c0700e1f3af7737adc6ab64b9b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c9a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb3530782c30083cf0126043255040c300a6b3d4f48d125168196e93cdd67a6ccffa21cf358aa129cdcbfdc0b54e79fae94eea4b079bd810f30fb5392abe35c2c33574f8fad624d132728ecf2d5f1b455996e9da54e5ab9580b1815c9dc4d4506bed4"),
    (50, 1, "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec1379b355ef72014b82468e8a7dc48551c1220c46802c739d944fe6daeae9130f4c9a158d203398af9cc201a4700ca33036b12303f577888bdc754f6c3aaedcdb3530782c30083cf0126043255040c300a6b3d4f48d125168196e93cdd67a6ccffa21cf358aa129cdcbfdc0b54e79fae94eea4b079bd810f30fb5392abe35c2c33574f8fad624d132728ecf2d5f1b455996e9da54e5ab9580b1815c9dc4d4506bed4"),
    (50, 17, "c041d6f76137b3c1039ab5fb9ce6fbd2b904480c7bd5eae77d20a6497d55c3ba6b2817d0ad9dca99611f1392e9e3c1f3223305a0fce58d5c3f12d417c842d59eab4e2e7f34a7523db7b96e1f3096f42e2174a4f3c15ec700a91ca457553d4eb05362aee438fb71b1b86874fe0209eabd83d286b04ae4b6f8a80eca8b9a68ad810c64bec4f953843df960e96863be455b0dbc8952c25353c55a4179ed82778d544f8fad624d132728ecf2d5f1b455996e9da54e5ab9580b1815c9dc4d4506bed4"),
    (50, 31, "8b8583cbbb6cfb1d0fe3ae8126399c000fe636035a50fc32c4820770d1a6f21e2fdcfb433c56f248dc15e89caadac3cfece7b117e476b3cb35c862c8ca75bc981f34d0ad071351d38e767264781234a249ad479a7296be4efcd2dff3335fbc8226bb69d04213755dc2cc1741f107a6a94a81f9c2ac1d0182a5a57412b24eb8d10c64bec4f953843df960e96863be455b0dbc8952c25353c55a4179ed82778d544f8fad624d132728ecf2d5f1b455996e9da54e5ab9580b1815c9dc4d4506bed4"),
    (50, 32, "7019dfe9275f062cfa100c9783ba9614c8b6d95eabfb650496e84fb7cea9e0816337f7c4d67df8477364c397a2c867b4cd6626808b94a4c3ed7709115cb051b10317d1f2d09f5cace286ff8c79d14da1afe64541a0fc86054cd1047ed620d487a463989e7196acd301da49a89639264d60284bab2a810de2c1581ffb82ea6ef8abd63bf83f8bca695aae1e3fa526f0d22c053462350ed79e22cd8ff42f3772498d4f9467af8a5eaffb7aa3227e1ed03693f285bb9b4a9ebdeb753ecb2f97f727"),
    (50, 33, "46b560378007993874851110ba8af8dd094941e3958f7d00ef20934ce384fe826337f7c4d67df8477364c397a2c867b4cd6626808b94a4c3ed7709115cb051b10317d1f2d09f5cace286ff8c79d14da1afe64541a0fc86054cd1047ed620d487a463989e7196acd301da49a89639264d60284bab2a810de2c1581ffb82ea6ef8abd63bf83f8bca695aae1e3fa526f0d22c053462350ed79e22cd8ff42f3772498d4f9467af8a5eaffb7aa3227e1ed03693f285bb9b4a9ebdeb753ecb2f97f727"),
    (50, 48, "b08913cb5076aefcedd4006e9898758e4536c9746a9bd266676bd2ffea85edba4821fe007ab80940ffd736a385b712381c03cedf4e4287cbef15b07454771ad38d4f9467af8a5eaffb7aa3227e1ed03693f285bb9b4a9ebdeb753ecb2f97f727"),
    (50, 49, "a7d094e568bbb648fa57f7ba9baaea3cd8fc487e845d4cbdd60c05fad1f5467c4821fe007ab80940ffd736a385b712381c03cedf4e4287cbef15b07454771ad38d4f9467af8a5eaffb7aa3227e1ed03693f285bb9b4a9ebdeb753ecb2f97f727"),
];

const THREE_OP_PROOF_AT_1: &str = "8701028801762f74312f6334322f6f62732f747261636b2f30303031801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c000044000000010103825820cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec13758204828da28917838406267a7e9acbf8fdc0f29dccf3e9dbe3488baec744fec172958407fc302bcd846c679c496f3c47be11486633413a4930ec3b4f495ad746444c0da78bbba5672f2d3c90c2c27d60abac576869479425acd4bfac3237da7fc0a6709";

fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed([0x07; 32])
}

fn operation(index: u32) -> Operation {
    Operation::new(
        format!("/t1/c42/obs/track/{index:04x}")
            .parse()
            .expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(1_767_225_600_000 << 16),
        signer().public_key(),
        Priority::Routine,
        index.to_be_bytes().to_vec(),
    )
    .expect("obs sans parent")
}

fn operations(size: u32) -> Vec<Operation> {
    (0..size).map(operation).collect()
}

fn root_signature(size: u32) -> Signature {
    let (_, signature) = ROOT_SIGNATURES
        .iter()
        .find(|(n, _)| *n == size)
        .expect("N de référence");
    Signature(hex(signature).try_into().expect("64 octets"))
}

fn committed(size: u32, position: u32, siblings: &str) -> Envelope {
    Envelope::BatchProof {
        op: operation(position),
        position,
        batch_size: size,
        siblings: hex(siblings)
            .chunks(32)
            .map(|chunk| chunk.try_into().expect("32 octets"))
            .collect(),
        root_signature: root_signature(size),
    }
}

#[test]
fn sealing_each_reference_position_gives_the_committed_proof() {
    let signer = signer();
    for (size, position, siblings) in PROOFS {
        assert_eq!(
            seal_batch_proof(&operations(size), position, &signer),
            Ok(committed(size, position, siblings)),
            "N = {size}, position {position}"
        );
    }
}

#[test]
fn opening_a_whole_batch_computes_the_committed_proofs() {
    let signer = signer();
    for (size, position, siblings) in PROOFS {
        let opened =
            open_batch(seal_batch(&operations(size), &signer).expect("lot")).expect("ouverture");
        let at = usize::try_from(position).expect("petit");
        assert_eq!(
            opened[at].to_envelope(),
            committed(size, position, siblings),
            "N = {size}, position {position}"
        );
    }
}

#[test]
fn opening_each_committed_proof_gives_the_operation_with_that_proof() {
    for (size, position, siblings) in PROOFS {
        let verified =
            open_proof(committed(size, position, siblings)).expect("preuve de référence");
        assert_eq!(verified.op(), &operation(position));
        let Attestation::BatchProof {
            position: attested_position,
            batch_size,
            siblings: attested_siblings,
            root_signature: attested_signature,
        } = verified.attestation()
        else {
            panic!("BatchProof attendue");
        };
        assert_eq!((*attested_position, *batch_size), (position, size));
        assert_eq!(attested_siblings.concat(), hex(siblings));
        assert_eq!(*attested_signature, root_signature(size));
    }
}

#[test]
fn a_proof_for_the_middle_of_three_has_its_committed_bytes_and_opens() {
    let envelope = seal_batch_proof(&operations(3), 1, &signer()).expect("auteur");
    assert_eq!(envelope.encode(), hex(THREE_OP_PROOF_AT_1));
    let decoded = Envelope::decode(&hex(THREE_OP_PROOF_AT_1)).expect("octets canoniques");
    assert_eq!(decoded, envelope);
    let verified = open_proof(decoded).expect("ouverture");
    assert_eq!(verified.to_envelope(), envelope);
}
