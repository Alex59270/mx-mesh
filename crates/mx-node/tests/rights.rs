//! Création d'un essai, lecture et affichage du fichier des droits.

#[path = "common/chain.rs"]
mod chain;
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::path::Path;

use common::{empty_dir, entropy, hex, key, rights_text, seed, signed, signer, trial, write};
use common::{ADMIN, NODE_A, NODE_B};
use matrix::mx_core::{CodecError, EntityPrefix, Hlc, Operation, Priority};
use matrix::mx_crypto::{seal_batch, OpenError};
use matrix::mx_registry::{self, RegistryError};
use mx_node::{
    ChainLength, Config, CreateError, OperationFault, OperationRank, Right, Rights, RightsError,
};

fn prefix(text: &str) -> EntityPrefix {
    text.parse().expect("préfixe")
}

/// Fichier de droits écrit avec `text`, puis relu.
fn read(text: &str) -> Result<Rights, RightsError> {
    let path = empty_dir().join("rights.toml");
    write(&path, text);
    Rights::from_file(path)
}

fn enrolment_of(first: u8) -> String {
    let content = mx_registry::enrolment("t1", &key(first)).expect("enrôlement");
    signed(content, &signer(ADMIN))
}

/// Un fichier à deux opérations dont la seconde est `second`.
fn second(second: String) -> Result<Rights, RightsError> {
    read(&rights_text(&[key(ADMIN)], &[enrolment_of(NODE_A), second]))
}

fn fault_of(result: Result<Rights, RightsError>) -> OperationFault {
    match result {
        Err(RightsError::Operation { rank, fault, .. }) => {
            assert_eq!(rank, OperationRank(2));
            *fault
        }
        other => panic!("refus d'opération attendu : {other:?}"),
    }
}

#[test]
fn creation_enrols_both_nodes_and_lets_them_write_obs_and_state() {
    let dir = trial();
    let file = std::fs::read(dir.join("a/rights.toml")).expect("droits de a");
    assert_eq!(
        file,
        std::fs::read(dir.join("b/rights.toml")).expect("droits de b")
    );
    let rights = Rights::from_file(dir.join("a/rights.toml")).expect("droits");

    assert_eq!(rights.theatre(), "t1");
    assert_eq!(rights.anchor(), [key(ADMIN)]);
    let expected: Vec<Right> = [NODE_A, NODE_B]
        .into_iter()
        .flat_map(|node| {
            [
                Right::Enrolment {
                    key: key(node),
                    expires_at: None,
                },
                Right::Grant {
                    key: key(node),
                    prefix: prefix("c1/obs"),
                },
                Right::Grant {
                    key: key(node),
                    prefix: prefix("c1/state"),
                },
            ]
        })
        .collect();
    assert_eq!(rights.rights(), expected);
    assert_eq!(
        std::fs::read(dir.join("admin/anchor.key")).unwrap(),
        seed(ADMIN)
    );
    assert_eq!(
        std::fs::read(dir.join("a/identity.key")).unwrap(),
        seed(NODE_A)
    );
    assert_eq!(
        std::fs::read(dir.join("b/identity.key")).unwrap(),
        seed(NODE_B)
    );
}

fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .expect("dossier")
        .map(|entry| entry.expect("entrée").path())
        .flat_map(|path| {
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

#[test]
fn the_administration_key_is_in_no_file_of_a_node() {
    let dir = trial();
    let secret = seed(ADMIN);
    let written = hex(&secret);
    let files: Vec<_> = ["a", "b"]
        .into_iter()
        .flat_map(|node| files_under(&dir.join(node)))
        .collect();
    assert_eq!(files.len(), 8);
    for file in files {
        let bytes = std::fs::read(&file).expect("lecture");
        assert!(!bytes.windows(32).any(|w| w == secret), "{file:?}");
        let text = String::from_utf8_lossy(&bytes).to_lowercase();
        assert!(!text.contains(&written), "{file:?}");
    }
}

#[test]
fn a_directory_that_is_not_empty_is_refused_and_left_as_it_was() {
    let dir = empty_dir();
    write(&dir.join("present"), b"x");
    let refused = mx_node::create(&dir, "t1", "c1", entropy());
    assert!(matches!(refused, Err(CreateError::NotEmpty { .. })));
    assert_eq!(files_under(&dir).len(), 1);
}

#[test]
fn a_file_in_place_of_the_directory_is_refused() {
    let path = empty_dir().join("present");
    write(&path, b"x");
    let refused = mx_node::create(&path, "t1", "c1", entropy());
    assert!(
        matches!(refused, Err(CreateError::Write { .. })),
        "{refused:?}"
    );
    assert_eq!(std::fs::read(&path).expect("fichier"), b"x");
}

#[test]
fn a_rights_file_that_is_not_text_is_refused() {
    let path = empty_dir().join("rights.toml");
    write(&path, [0xff, 0xfe]);
    let refused = Rights::from_file(&path);
    assert!(
        matches!(refused, Err(RightsError::NotText { .. })),
        "{refused:?}"
    );
}

#[test]
fn an_empty_directory_is_accepted() {
    let dir = empty_dir();
    mx_node::create(&dir, "t1", "c1", entropy()).expect("création");
    assert_eq!(files_under(&dir).len(), 9);
}

#[test]
fn refused_names_create_nothing() {
    for (theatre, cell) in [("t1", "_mx"), ("theatre1", "c1"), ("t 1", "c1")] {
        let dir = empty_dir().join("essai");
        assert!(mx_node::create(&dir, theatre, cell, entropy()).is_err());
        assert!(!dir.exists(), "{theatre} {cell}");
    }
}

#[test]
fn a_failing_entropy_source_creates_nothing() {
    let dir = empty_dir().join("essai");
    let refused = mx_node::create(&dir, "t1", "c1", || {
        Err(std::io::ErrorKind::PermissionDenied.into())
    });
    assert!(matches!(refused, Err(CreateError::Entropy { .. })));
    assert!(!dir.exists());
}

#[cfg(unix)]
#[test]
fn keys_and_directories_are_for_their_owner_alone() {
    use std::os::unix::fs::PermissionsExt;
    // Le programme est lancé sous `umask 000` : les modes sont ceux qu'il demande lui-même.
    let dir = empty_dir().join("essai");
    let created = std::process::Command::new("sh")
        .args(["-c", "umask 000; exec \"$0\" create \"$1\" t1 c1"])
        .arg(env!("CARGO_BIN_EXE_mx-node"))
        .arg(&dir)
        .output()
        .expect("lancement");
    assert!(created.status.success(), "{created:?}");
    let mode = |path: &str| {
        std::fs::metadata(dir.join(path))
            .expect("métadonnées")
            .permissions()
            .mode()
            & 0o777
    };
    for secret in [
        "admin/anchor.key",
        "a/identity.key",
        "b/identity.key",
        "a/link.key",
        "b/link.key",
    ] {
        assert_eq!(mode(secret), 0o600, "{secret}");
    }
    for public in ["a/node.toml", "a/rights.toml"] {
        assert_eq!(mode(public) & 0o022, 0, "{public}");
    }
    for directory in ["", "admin", "a", "b"] {
        assert_eq!(mode(directory), 0o700, "{directory}");
    }
}

#[cfg(unix)]
#[test]
fn the_system_entropy_gives_different_seeds() {
    let first = mx_node::system_entropy().expect("aléa");
    assert_ne!(first, mx_node::system_entropy().expect("aléa"));
    assert_ne!(first, [0; 32]);
}

#[cfg(not(unix))]
#[test]
fn the_system_entropy_is_refused_outside_unix() {
    let refused = mx_node::system_entropy().expect_err("refus");
    assert_eq!(refused.kind(), std::io::ErrorKind::Unsupported);
}

#[test]
fn a_file_of_another_version_is_refused() {
    let text = rights_text(&[key(ADMIN)], &[enrolment_of(NODE_A)]);
    let refused = read(&text.replace("version = 1", "version = 2"));
    assert!(matches!(
        refused,
        Err(RightsError::Version { found: 2, .. })
    ));
}

#[test]
fn an_unknown_key_or_table_is_refused() {
    let text = rights_text(&[key(ADMIN)], &[enrolment_of(NODE_A)]);
    for extra in ["surplus = 1", "[surplus]"] {
        let refused = read(&format!("{text}{extra}\n")).expect_err("refus");
        assert!(matches!(refused, RightsError::Syntax { .. }), "{refused:?}");
        assert!(refused.to_string().contains("surplus"), "{refused}");
    }
}

#[test]
fn an_incomplete_file_is_refused() {
    let text = rights_text(&[key(ADMIN)], &[enrolment_of(NODE_A)]);
    let cut = &text[..text.len() / 2];
    assert!(matches!(read(cut), Err(RightsError::Syntax { .. })));
}

#[test]
fn a_refused_theatre_is_said() {
    let text = rights_text(&[key(ADMIN)], &[enrolment_of(NODE_A)]);
    let refused = read(&text.replace("\"t1\"", "\"theatre-trop-long\""));
    assert!(matches!(
        refused,
        Err(RightsError::Registry {
            cause: RegistryError::TheatreTooLong { .. },
            ..
        })
    ));
}

#[test]
fn an_anchor_that_is_not_a_usable_key_is_refused() {
    let good = hex(&key(ADMIN).0);
    let text = rights_text(&[key(ADMIN)], &[enrolment_of(NODE_A)]);
    for bad in [
        good.to_uppercase(),
        good[..62].to_owned(),
        good[..63].to_owned(),
        format!("{good}00"),
        format!("{}zz", &good[..62]),
        // Point d'ordre 1 : lisible, mais faible.
        format!("01{}", "00".repeat(31)),
    ] {
        let refused = read(&text.replace(&good, &bad));
        assert!(
            matches!(refused, Err(RightsError::Anchor { .. })),
            "{bad} : {refused:?}"
        );
    }
}

#[test]
fn an_anchor_empty_or_listed_twice_is_refused() {
    let empty = read(&rights_text(&[], &[enrolment_of(NODE_A)]));
    assert!(
        matches!(empty, Err(RightsError::Registry { .. })),
        "{empty:?}"
    );
    let twice = read(&rights_text(
        &[key(ADMIN), key(ADMIN)],
        &[enrolment_of(NODE_A)],
    ));
    assert!(matches!(twice, Err(RightsError::DuplicateAnchor { .. })));
}

#[test]
fn a_file_without_operation_is_refused() {
    let refused = read(&rights_text(&[key(ADMIN)], &[]));
    assert!(matches!(refused, Err(RightsError::NoOperation { .. })));
}

#[test]
fn an_operation_that_is_not_hexadecimal_is_refused() {
    for bad in ["abc", "AB", "zz"] {
        let fault = fault_of(second(bad.to_owned()));
        assert_eq!(fault, OperationFault::Hex, "{bad}");
    }
}

#[test]
fn an_operation_that_is_not_an_envelope_is_refused() {
    let fault = fault_of(second("00".to_owned()));
    assert!(matches!(fault, OperationFault::Envelope(_)), "{fault:?}");
}

#[test]
fn a_batch_or_a_compressed_envelope_is_refused() {
    let admin = signer(ADMIN);
    let (entity, payload) = mx_registry::enrolment("t1", &key(NODE_B)).expect("enrôlement");
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(1_000),
        key(ADMIN),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    let batch = seal_batch(&[op], &admin).expect("lot");
    let fault = fault_of(second(hex(&batch.encode())));
    assert!(
        matches!(fault, OperationFault::Signature(OpenError::UnsupportedForm)),
        "{fault:?}"
    );

    // `[1, 3]` : forme compressée, jugée avant le reste.
    let fault = fault_of(second("820103".to_owned()));
    assert_eq!(
        fault,
        OperationFault::Envelope(CodecError::UnsupportedForm(3))
    );
}

#[test]
fn a_false_signature_is_refused() {
    let mut operation = enrolment_of(NODE_B);
    let last = operation.pop().expect("chiffre");
    operation.push(if last == '0' { '1' } else { '0' });
    let fault = fault_of(second(operation));
    assert!(matches!(fault, OperationFault::Signature(_)), "{fault:?}");
}

#[test]
fn an_operation_that_does_not_come_from_the_anchor_is_refused() {
    let content = mx_registry::enrolment("t1", &key(NODE_B)).expect("enrôlement");
    let fault = fault_of(second(signed(content, &signer(NODE_A))));
    assert!(
        matches!(
            fault,
            OperationFault::Refused(RegistryError::AuthorOutsideAnchor(_))
        ),
        "{fault:?}"
    );
}

#[test]
fn the_size_limit_is_one_mebibyte() {
    let path = empty_dir().join("rights.toml");
    let mut text = rights_text(&[key(ADMIN)], &[enrolment_of(NODE_A)]);
    text.push('#');
    text.push_str(&"x".repeat((1 << 20) - text.len()));
    write(&path, &text);
    Rights::from_file(&path).expect("1 Mio accepté");
    text.push('x');
    write(&path, &text);
    let refused = Rights::from_file(&path);
    assert!(matches!(refused, Err(RightsError::File(_))), "{refused:?}");
}

#[test]
fn the_display_says_each_kind_of_right_in_clear() {
    let admin = signer(ADMIN);
    let node = key(NODE_A);
    let at = Hlc::from_raw(5_000 << 16);
    let operations = [
        mx_registry::enrolment("t1", &node).expect("enrôlement"),
        mx_registry::enrolment_with_expiry("t1", &node, at).expect("expirant"),
        mx_registry::acl_grant("t1", &node, &prefix("c1/obs")).expect("octroi"),
        mx_registry::acl_grant("t1", &node, &prefix("")).expect("octroi total"),
        mx_registry::acl_retraction("t1", &node, &prefix("c1"), at).expect("retrait"),
        mx_registry::revocation("t1", &node, at).expect("révocation"),
    ]
    .map(|content| signed(content, &admin));
    let rights = read(&rights_text(&[key(ADMIN)], &operations)).expect("droits");

    let node = hex(&node.0);
    let expected = format!(
        "théâtre : t1\nancre :\n  {}\nopérations :\n\
         \x20 1. enrôlement de {node}\n\
         \x20 2. enrôlement de {node}, expire à 5000 ms Unix\n\
         \x20 3. droit d'écrire pour {node} sous c1/obs\n\
         \x20 4. droit d'écrire pour {node} sur tout le théâtre\n\
         \x20 5. retrait du droit d'écrire de {node} sous c1, à partir de 5000 ms Unix\n\
         \x20 6. révocation de {node}, à partir de 5000 ms Unix\n",
        hex(&key(ADMIN).0)
    );
    assert_eq!(rights.to_string(), expected);
}

/// Le `node.toml` d'un nœud d'un essai à deux, au caractère près.
fn two_node_configuration(neighbor: u8, listen: u16, remote: u16) -> String {
    format!(
        r#"# Les chemins relatifs partent du dossier de ce fichier.
journal = "journal.redb"
rights = "rights.toml"

[matrix.node]
identity = "identity.key"

[matrix.transport]
frame_bytes = 1200

[cot]
cell = "c1"

# Même clé partagée et même `key_id` sur les deux nœuds. L'époque ne se copie ni ne se restaure.
[transport.encryption]
mode = "aead_psk"
key_file = "link.key"
key_id = 0
epoch_file = "link.epoch"

# Adresses d'exemple en boucle locale, à remplacer pour deux machines.
[link]
neighbor = "{}"
listen = "127.0.0.1:{listen}"
remote = "127.0.0.1:{remote}"

# Serveur TAK : remplir puis décommenter (voir le mode d'emploi de mx-node).
# [tak]
# connection = "tak-a"
# address = "tak.example:8089"
# server_name = "tak.example"
# authorities = "tak/ca.pem"
# certificate = "tak/client.pem"
# key = "tak/client.key"
# presentation = "mx-a"
# publish = true
"#,
        hex(&key(neighbor).0)
    )
}

#[test]
fn a_trial_of_two_keeps_the_same_configuration_files() {
    let dir = trial();
    for (node, neighbor, listen, remote) in [("a", NODE_B, 7400, 7401), ("b", NODE_A, 7401, 7400)] {
        let written = std::fs::read_to_string(dir.join(node).join("node.toml")).expect("fichier");
        assert_eq!(
            written,
            two_node_configuration(neighbor, listen, remote),
            "{node}"
        );
    }
}

#[test]
fn a_trial_takes_two_to_five_nodes_and_two_by_default() {
    assert_eq!(ChainLength::default(), chain::length(2));
    for refused in [0, 1, 6, usize::MAX] {
        let error = ChainLength::try_from(refused).expect_err("refus");
        assert_eq!(
            error.to_string(),
            format!("un essai compte de 2 à 5 nœuds, pas {refused}")
        );
    }
    for accepted in 2..=5 {
        let dir = chain::trial(accepted);
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .expect("essai")
            .map(|entry| {
                entry
                    .expect("entrée")
                    .file_name()
                    .into_string()
                    .expect("nom")
            })
            .collect();
        names.sort();
        let mut expected: Vec<_> = chain::NAMES[..accepted].to_vec();
        expected.push("admin");
        expected.sort_unstable();
        assert_eq!(names, expected);
    }
}

#[test]
fn a_trial_of_five_shares_one_rights_file_that_covers_every_key() {
    let dir = chain::trial(5);
    let file = std::fs::read(dir.join("a/rights.toml")).expect("droits");
    for node in chain::NAMES {
        let other = std::fs::read(dir.join(node).join("rights.toml")).expect("droits");
        assert_eq!(file, other, "{node}");
    }
    let rights = Rights::from_file(dir.join("a/rights.toml")).expect("droits");
    let expected: Vec<Right> = chain::NODES
        .into_iter()
        .flat_map(|node| {
            [
                Right::Enrolment {
                    key: key(node),
                    expires_at: None,
                },
                Right::Grant {
                    key: key(node),
                    prefix: prefix("c1/obs"),
                },
                Right::Grant {
                    key: key(node),
                    prefix: prefix("c1/state"),
                },
            ]
        })
        .collect();
    assert_eq!(rights.rights(), expected);
}

#[test]
fn a_trial_of_five_writes_the_administration_key_in_no_file_of_a_node() {
    let dir = chain::trial(5);
    let secret = seed(ADMIN);
    let written = hex(&secret);
    let files: Vec<_> = chain::NAMES
        .into_iter()
        .flat_map(|node| files_under(&dir.join(node)))
        .collect();
    assert_eq!(files.len(), 20);
    for file in files {
        let bytes = std::fs::read(&file).expect("lecture");
        assert!(!bytes.windows(32).any(|w| w == secret), "{file:?}");
        let text = String::from_utf8_lossy(&bytes).to_lowercase();
        assert!(!text.contains(&written), "{file:?}");
    }
}

/// Les liens écrits dans un `node.toml` : voisin, port d'écoute, port visé.
fn links(configuration: &Path) -> Vec<(String, u16, u16)> {
    let text = std::fs::read_to_string(configuration).expect("configuration");
    let value = |line: &str, name: &str| {
        let rest = line.strip_prefix(name)?.strip_prefix(" = \"")?;
        rest.strip_suffix('"').map(str::to_owned)
    };
    let port = |address: &str| {
        let port = address.strip_prefix("127.0.0.1:").expect("boucle locale");
        port.parse::<u16>().expect("port")
    };
    let all =
        |name: &str| -> Vec<String> { text.lines().filter_map(|line| value(line, name)).collect() };
    let (listens, remotes) = (all("listen"), all("remote"));
    all("neighbor")
        .into_iter()
        .zip(listens)
        .zip(remotes)
        .map(|((neighbor, listen), remote)| (neighbor, port(&listen), port(&remote)))
        .collect()
}

#[test]
fn a_trial_of_five_is_a_chain_with_one_port_for_each_end_of_a_link() {
    let dir = chain::trial(5);
    let public: Vec<String> = chain::NODES.iter().map(|&n| hex(&key(n).0)).collect();
    let mut listening = Vec::new();
    for (index, node) in chain::NAMES.into_iter().enumerate() {
        let file = dir.join(node).join("node.toml");
        Config::from_file(&file).expect("configuration acceptée");
        let written = links(&file);
        let neighbors: Vec<usize> = [index.checked_sub(1), Some(index + 1).filter(|&i| i < 5)]
            .into_iter()
            .flatten()
            .collect();
        let named: Vec<&String> = written.iter().map(|link| &link.0).collect();
        assert_eq!(
            named,
            neighbors.iter().map(|&i| &public[i]).collect::<Vec<_>>(),
            "{node}"
        );
        let text = std::fs::read_to_string(&file).expect("configuration");
        let header = if neighbors.len() == 1 {
            "[link]"
        } else {
            "[[link]]"
        };
        assert_eq!(
            text.lines().filter(|line| *line == header).count(),
            neighbors.len(),
            "{node}"
        );
        for (&other, &(_, listen, remote)) in neighbors.iter().zip(&written) {
            listening.push(listen);
            let back = links(&dir.join(chain::NAMES[other]).join("node.toml"));
            let back = back
                .iter()
                .find(|link| link.0 == public[index])
                .expect("retour");
            assert_eq!((back.1, back.2), (remote, listen), "{node}");
        }
    }
    listening.sort_unstable();
    listening.dedup();
    assert_eq!(listening.len(), 8);
}
