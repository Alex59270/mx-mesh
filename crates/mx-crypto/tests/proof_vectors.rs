//! Vecteurs de référence du lot avec preuve (forme 2) : chemins d'authentification de chaque
//! position de N = 1, 2, 3, 5, 8 et 10, et de quelques positions de N = 50, et octets d'une
//! enveloppe de forme 2. Signatures et octets régénérés par le code ; chemins recoupés avec un script Python
//! indépendant (`hashlib`) qui reprend la RFC 9162 §2.1 et les contextes de domaine sans partager
//! de code avec `mx-crypto`.

use mx_core::{Attestation, Envelope, Hlc, Operation, Priority, Signature};
use mx_crypto::{open_batch, open_proof, seal_batch, seal_batch_proof, Ed25519Signer};
use mx_ports::Signer;

#[path = "common/hex.rs"]
mod hex;

use hex::hex;

/// `(N, signature de la racine)` : Ed25519 de la graine de référence sur
/// `"mx/v1/sig-batch-root" ‖ N ‖ racine`.
const ROOT_SIGNATURES: [(u32, &str); 7] = [
    (1, "deecbc90a4201863f4b00cafa03cc25b0bffa1e814b0c289751033463b322987c268dc3c9e4a15afd49ce775400d62640c8ea0c8640f75d2bd2eb09ce99d2c0b"),
    (2, "b83a1a06e0559a8deb34944e9772332a95475c174e0a94d025459ce1c3594609f0bbd7a09d700d8ba4c7be6ee78203a867ebc5b5f7c273c7444dec802ef32606"),
    (3, "3d08166eda72c0072529c830a0c566bc81842a8a64f9c6883571992d85cc1088b696771ac47a81840d0d0ca24a3973f27c37502aced5d1186cb0f528e9e5e408"),
    (5, "c7496b668e626f4b6740aa1306a86ef43f9d5944a3ca00afa22e2629bb1464f27610a5d0871470bc0cd758bcf58fe67304552019cf40797df9088d9ed1a3f40b"),
    (8, "e55ec3dd87a88fc4c159bee740a22582ece10e9d06a76f1cfa7fa43685753802af05ffbfff44ea4b357a2529c06db48c6a7a63d1c9881a0bf88ee5849244980e"),
    (10, "82e9670d7b68f953a664e8b24abfec966c98066d2893ea06e16f625c6024bb79d12292165fe4de78803355afeec141fe1c0345c93cd801aebcde66d17279fd0d"),
    (50, "10db942ffae0db0ef098af7cfda68b87bbe9b05c4be2545d87b399066bab095fd8a27eef3c98deed3a5c916a77c5395df57c9cacc3964b78f35607b184cf7e08"),
];

/// `(N, position, frères)` : les hachages frères de 32 octets, mis bout à bout, de la feuille
/// vers la racine.
const PROOFS: [(u32, u32, &str); 37] = [
    (1, 0, ""),
    (2, 0, "62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d2"),
    (2, 1, "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c"),
    (3, 0, "62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d2fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d"),
    (3, 1, "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1cfbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d"),
    (3, 2, "128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda"),
    (5, 0, "62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d25c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153946a0fa9884be4f543cfef8fd1962f4d540380f059ea1763fdf9bc6c3d49829a"),
    (5, 1, "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c5c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153946a0fa9884be4f543cfef8fd1962f4d540380f059ea1763fdf9bc6c3d49829a"),
    (5, 2, "4d1504aeea609cb6f54691228f02c1c4ca7a0c00fcb7858579b7f0f6fd52ea07128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda946a0fa9884be4f543cfef8fd1962f4d540380f059ea1763fdf9bc6c3d49829a"),
    (5, 3, "fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda946a0fa9884be4f543cfef8fd1962f4d540380f059ea1763fdf9bc6c3d49829a"),
    (5, 4, "a1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507"),
    (8, 0, "62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d25c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4"),
    (8, 1, "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c5c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4"),
    (8, 2, "4d1504aeea609cb6f54691228f02c1c4ca7a0c00fcb7858579b7f0f6fd52ea07128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4"),
    (8, 3, "fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4"),
    (8, 4, "d545b65c3bcc8fbd9c9e716687018cc89c0138367eeb2f3005c0a2854395f695b77433784a779c75ea4b60d7324b6b73a3f7a9172611990576a499f0c0f8f201a1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507"),
    (8, 5, "946a0fa9884be4f543cfef8fd1962f4d540380f059ea1763fdf9bc6c3d49829ab77433784a779c75ea4b60d7324b6b73a3f7a9172611990576a499f0c0f8f201a1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507"),
    (8, 6, "bb63a6510d9dd6cb048c7306473026212ad0ee2b31140b12b09eb79ea03ca607872d01611dd5000d2aed864af6fd4ad2409de0be431dffb1de4e524dd94d186da1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507"),
    (8, 7, "8d5ea1da63f2501852ce69e7d99db424bb6ae9fbbf4eafe6d5178cf9f03cd663872d01611dd5000d2aed864af6fd4ad2409de0be431dffb1de4e524dd94d186da1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507"),
    (10, 0, "62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d25c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 1, "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c5c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 2, "4d1504aeea609cb6f54691228f02c1c4ca7a0c00fcb7858579b7f0f6fd52ea07128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 3, "fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc4bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 4, "d545b65c3bcc8fbd9c9e716687018cc89c0138367eeb2f3005c0a2854395f695b77433784a779c75ea4b60d7324b6b73a3f7a9172611990576a499f0c0f8f201a1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 5, "946a0fa9884be4f543cfef8fd1962f4d540380f059ea1763fdf9bc6c3d49829ab77433784a779c75ea4b60d7324b6b73a3f7a9172611990576a499f0c0f8f201a1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 6, "bb63a6510d9dd6cb048c7306473026212ad0ee2b31140b12b09eb79ea03ca607872d01611dd5000d2aed864af6fd4ad2409de0be431dffb1de4e524dd94d186da1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 7, "8d5ea1da63f2501852ce69e7d99db424bb6ae9fbbf4eafe6d5178cf9f03cd663872d01611dd5000d2aed864af6fd4ad2409de0be431dffb1de4e524dd94d186da1e303f3a62c5684fa2534ba79dba347d38ec97e8a41477046b6621c3adca507bd74edda6821319c0819093ca13975d7d68bf8e6a741e928d7c1c9ae8e3d44d2"),
    (10, 8, "0fe0867a854cd6dc5790082fd578a2e21f2fca7fab1e5dbe6780fbe7e970318af4e8a94c35ff28a61b17edb54c419bd9a91c12f63ea90d3e82ec08d4fa19a3ec"),
    (10, 9, "d869285011fd224ac1e11eedff0b816f7a37c0c609ce2a6bfa9175a0120226a8f4e8a94c35ff28a61b17edb54c419bd9a91c12f63ea90d3e82ec08d4fa19a3ec"),
    (50, 0, "62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d25c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc479be45b04c17b40b4d9b5a465f2c3e2429513658f2f1ec5a8a7c7eed6dd615d4801b7323a0e50f084846e609ad44a332d04b870c1854ba6e60809b8d86c422b927d3134b40ff75c89c6fea645339cd228054187dcfc1b7b72dd3c57c09706358"),
    (50, 1, "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c5c3f804b1d565d807821720a293ed1a020fce242056499c316f87ee84097f153444f01f02f8755b67d16b3071635f7d744618452751e9a03225d9a2e28a45bc479be45b04c17b40b4d9b5a465f2c3e2429513658f2f1ec5a8a7c7eed6dd615d4801b7323a0e50f084846e609ad44a332d04b870c1854ba6e60809b8d86c422b927d3134b40ff75c89c6fea645339cd228054187dcfc1b7b72dd3c57c09706358"),
    (50, 17, "cfc6639520854b634d860b6f7ec9e3536141e4a7310b578bb153dcbe7375ffc9b374c51b59c3353956e6da2a9d6c3102cdbc26c051009a4be211a51c18cb472866800921f15b6c825757ef56b14dec9b9402ebc25573fa29721b3ec0d9d8f4df023cf0ccbce20c581dfeb1e31462e4c8c3d22a9a0943f39ca36c307a31187d8d370b0497504d9e4630462f0a40093c755728702db08dddb812c3934f4cea4a4127d3134b40ff75c89c6fea645339cd228054187dcfc1b7b72dd3c57c09706358"),
    (50, 31, "52f915d89a8ebe89dc889a694e4b9994b56f27de8d1b00aba392490e145c8cd7a1e089469054d258054ee03b1bdbc957cba7cacf75001dfd1e2f40bef18990304ab02b7224c1d1f4d9d55215e30f06ca26767e7bd440b40e44fabaf771c3b1ab6e22c867c91dbe1934bea43ff6ea476a81057991ac18cb85b258fae31023fbdb370b0497504d9e4630462f0a40093c755728702db08dddb812c3934f4cea4a4127d3134b40ff75c89c6fea645339cd228054187dcfc1b7b72dd3c57c09706358"),
    (50, 32, "f162951926baf9233591bcaa4e203de44a88eb7ce218b80345b0e762774e36699630d340fe77bf9b7155adcf866f0819b6b6ddb12e5c03692465f7ceb21cbf57113fc19ac7a1acd959144c33b3b343f10966f0f983d316de88f433e0a38439248c8f4452bd8ab352c1eece22d689dc75b1663c830875df6f5feb49bf8182517f9021f79cf6f05196041274d3f3f81e67c03990c9ece430e1031a88074aa9e4971c2f4428e7f84f93f3adb81cd970b8feb9b49c408c00ec055533eee631655a86"),
    (50, 33, "8a7299f6cc0bcc00665734fb6af0e2f8c962bb21753f267ed2398da48cc3c9b79630d340fe77bf9b7155adcf866f0819b6b6ddb12e5c03692465f7ceb21cbf57113fc19ac7a1acd959144c33b3b343f10966f0f983d316de88f433e0a38439248c8f4452bd8ab352c1eece22d689dc75b1663c830875df6f5feb49bf8182517f9021f79cf6f05196041274d3f3f81e67c03990c9ece430e1031a88074aa9e4971c2f4428e7f84f93f3adb81cd970b8feb9b49c408c00ec055533eee631655a86"),
    (50, 48, "460b5166b1cdda57828d5798a81277f78f5ae344935a8a69516ecc5c64feadb502883216f01b408a55b064294d2c3f25806dbf130581db34e2f68cdc8ec4102d1c2f4428e7f84f93f3adb81cd970b8feb9b49c408c00ec055533eee631655a86"),
    (50, 49, "404c986f393a97d6bfbde8c4aabd83b2d58383b7f7f73a54803ca235f6a881d702883216f01b408a55b064294d2c3f25806dbf130581db34e2f68cdc8ec4102d1c2f4428e7f84f93f3adb81cd970b8feb9b49c408c00ec055533eee631655a86"),
];

const THREE_OP_PROOF_AT_1: &str = "8701028801762f74312f6334322f6f62732f747261636b2f30303031801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c000044000000010103825820a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c5820fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d58403d08166eda72c0072529c830a0c566bc81842a8a64f9c6883571992d85cc1088b696771ac47a81840d0d0ca24a3973f27c37502aced5d1186cb0f528e9e5e408";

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
