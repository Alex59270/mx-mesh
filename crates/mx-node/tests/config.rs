//! Lecture de la configuration, depuis un fichier et depuis un texte : les refus.

mod common;
#[path = "common/wire.rs"]
mod wire;

use std::path::{Path, PathBuf};

use common::{key, rights_text, seed, signed, signer, trial, write, ADMIN, NODE_A, NODE_B};
use matrix::mx_core::{EntityPrefix, Hlc, NodeId};
use matrix::mx_registry;
use mx_node::{Config, ConfigError, FileError, LinkSettingError, OperationFault, RightsError};

/// Dossier du nœud `a` d'un essai neuf, et le texte de sa configuration.
fn node_a() -> (PathBuf, String) {
    let dir = trial().join("a");
    let text = std::fs::read_to_string(dir.join("node.toml")).expect("configuration");
    (dir, text)
}

/// Le refus de `text`, le même depuis la mémoire et depuis un fichier, au nom de ce fichier près.
fn refusal(dir: &Path, text: &str) -> ConfigError {
    let from_memory = Config::from_toml(text, dir).expect_err("refus");
    write(&dir.join("essayee.toml"), text);
    let mut from_file = Config::from_file(dir.join("essayee.toml")).expect_err("refus");
    if let ConfigError::Tak { config, .. } = &mut from_file {
        assert_eq!(config.take(), Some(dir.join("essayee.toml")));
    }
    assert_eq!(from_memory, from_file);
    from_memory
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from} absent");
    text.replace(from, to)
}

#[test]
fn a_created_configuration_is_accepted_from_a_file_and_from_memory() {
    let (dir, text) = node_a();
    for config in [
        Config::from_file(dir.join("node.toml")).expect("fichier"),
        Config::from_toml(&text, &dir).expect("texte"),
    ] {
        assert_eq!(config.journal(), dir.join("journal.redb"));
        assert_eq!(config.public_key(), key(NODE_A));
        assert_eq!(config.rights().theatre(), "t1");
        assert!(!config.has_tak());
    }
    // La création ne fabrique pas le journal.
    assert!(!dir.join("journal.redb").exists());
}

#[test]
fn an_unknown_key_or_table_is_named() {
    let (dir, text) = node_a();
    for (from, to) in [
        ("journal =", "surplus = 1\njournal ="),
        ("[cot]", "[surplus]\n\n[cot]"),
        ("[cot]", "[cot]\nsurplus = 1"),
    ] {
        let refused = refusal(&dir, &changed(&text, from, to));
        assert!(matches!(refused, ConfigError::Syntax(_)), "{refused:?}");
        assert!(refused.to_string().contains("surplus"), "{refused}");
    }
    let refused = refusal(&dir, &changed(&text, "frame_bytes", "surplus"));
    assert!(
        matches!(refused, ConfigError::MatrixSyntax(_)),
        "{refused:?}"
    );
    assert!(refused.to_string().contains("surplus"), "{refused}");
}

#[test]
fn the_line_of_a_syntax_fault_is_given() {
    let (dir, _) = node_a();
    let refused = refusal(&dir, "journal = \"j\"\n\nrights = 3\n");
    let ConfigError::Syntax(fault) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(fault.line(), 3);
}

#[test]
fn a_link_setting_is_read_and_never_ignored() {
    let (dir, text) = node_a();
    let listen = changed(&text, "127.0.0.1:7400", "0.0.0.0:7400");
    let config = Config::from_toml(&listen, &dir).expect("accepté");
    assert_eq!(config.neighbors()[0].0, key(NODE_B).0);
    for (from, to) in [
        ("[link]", "[link]\nsurplus = 1"),
        (
            "[transport.encryption]",
            "[transport]\nsurplus = 1\n\n[transport.encryption]",
        ),
        ("key_id = 0", "key_id = 0\nsurplus = 1"),
    ] {
        let refused = refusal(&dir, &changed(&text, from, to));
        assert!(refused.to_string().contains("surplus"), "{refused}");
    }
    let refused = refusal(&dir, &format!("{text}\n[matrix.link]\n"));
    assert!(refused.to_string().contains("link"), "{refused}");
}

#[test]
fn a_frame_budget_out_of_bounds_is_refused_by_matrix() {
    let (dir, text) = node_a();
    let refused = refusal(&dir, &changed(&text, "1200", "199"));
    assert!(
        matches!(
            &refused,
            ConfigError::Matrix(cause)
                if matches!(**cause, matrix::ConfigError::FrameBytesOutOfBounds(_))
        ),
        "{refused:?}"
    );
}

#[test]
fn a_missing_or_wrong_identity_is_refused_from_memory_as_from_a_file() {
    let (dir, text) = node_a();
    let without = changed(&text, "identity = \"identity.key\"", "");
    assert_eq!(refusal(&dir, &without), ConfigError::MissingIdentity);

    let elsewhere = changed(&text, "identity.key", "absente.key");
    let refused = refusal(&dir, &elsewhere);
    assert_eq!(
        refused.to_string(),
        format!(
            "lecture de {:?} impossible : fichier ou dossier introuvable ; vérifier le chemin \
             écrit dans la configuration et les droits du fichier",
            dir.join("absente.key")
        )
    );

    for length in [31, 33] {
        write(&dir.join("identity.key"), vec![7; length]);
        let refused = refusal(&dir, &text);
        assert!(
            matches!(refused, ConfigError::IdentityLength { .. }),
            "{length} : {refused:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_key_that_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, text) = node_a();
    let identity = dir.join("identity.key");
    for mode in [0o640, 0o604, 0o620, 0o601] {
        std::fs::set_permissions(&identity, std::fs::Permissions::from_mode(mode)).unwrap();
        let refused = refusal(&dir, &text);
        assert!(
            matches!(refused, ConfigError::File(FileError::SharedSecret { .. })),
            "{mode:o} : {refused:?}"
        );
    }
    std::fs::set_permissions(&identity, std::fs::Permissions::from_mode(0o400)).unwrap();
    Config::from_toml(&text, &dir).expect("lecture seule par le propriétaire");
}

#[test]
fn a_directory_in_place_of_a_file_is_refused() {
    let (dir, text) = node_a();
    let refused = refusal(&dir, &changed(&text, "identity.key", "."));
    assert!(
        matches!(refused, ConfigError::File(FileError::NotAFile { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_journal_that_cannot_be_a_file_is_refused() {
    let (dir, text) = node_a();
    for bad in ["", ".", "absent/journal.redb"] {
        let refused = refusal(
            &dir,
            &changed(&text, "\"journal.redb\"", &format!("\"{bad}\"")),
        );
        assert!(
            matches!(refused, ConfigError::Journal { .. }),
            "{bad:?} : {refused:?}"
        );
    }
}

#[test]
fn a_reserved_cell_is_refused() {
    let (dir, text) = node_a();
    let refused = refusal(&dir, &changed(&text, "cell = \"c1\"", "cell = \"_mx\""));
    assert!(matches!(refused, ConfigError::Area(_)), "{refused:?}");
}

/// Droits faits des opérations `contents`, signées par `author`.
fn rights_of(dir: &Path, contents: Vec<(matrix::mx_core::EntityName, Vec<u8>)>, author: u8) {
    let operations: Vec<_> = contents
        .into_iter()
        .map(|content| signed(content, &signer(author)))
        .collect();
    write(
        &dir.join("rights.toml"),
        rights_text(&[key(ADMIN)], &operations),
    );
}

fn enrolment() -> (matrix::mx_core::EntityName, Vec<u8>) {
    mx_registry::enrolment("t1", &key(NODE_A)).expect("enrôlement")
}

fn grant(prefix: &str) -> (matrix::mx_core::EntityName, Vec<u8>) {
    let prefix: EntityPrefix = prefix.parse().expect("préfixe");
    mx_registry::acl_grant("t1", &key(NODE_A), &prefix).expect("octroi")
}

#[test]
fn a_false_signature_or_a_foreign_author_is_refused_at_startup() {
    let (dir, text) = node_a();
    rights_of(&dir, vec![enrolment(), grant("c1/obs")], NODE_B);
    let refused = refusal(&dir, &text);
    assert!(
        matches!(
            &refused,
            ConfigError::Rights(RightsError::Operation { fault, .. })
                if matches!(**fault, OperationFault::Refused(_))
        ),
        "{refused:?}"
    );

    let mut forged = signed(grant("c1/obs"), &signer(ADMIN));
    let last = forged.pop().expect("chiffre");
    forged.push(if last == '0' { '1' } else { '0' });
    let good = signed(enrolment(), &signer(ADMIN));
    write(
        &dir.join("rights.toml"),
        rights_text(&[key(ADMIN)], &[good, forged]),
    );
    let refused = refusal(&dir, &text);
    assert!(
        matches!(
            &refused,
            ConfigError::Rights(RightsError::Operation { fault, .. })
                if matches!(**fault, OperationFault::Signature(_))
        ),
        "{refused:?}"
    );
}

#[test]
fn a_node_that_the_rights_do_not_enrol_is_refused() {
    let (dir, text) = node_a();
    let expired =
        mx_registry::enrolment_with_expiry("t1", &key(NODE_A), Hlc::from_raw(2_000 << 16))
            .expect("enrôlement");
    for contents in [vec![grant("c1/obs")], vec![expired, grant("c1/obs")]] {
        rights_of(&dir, contents, ADMIN);
        let refused = refusal(&dir, &text);
        assert_eq!(refused, ConfigError::NotEnrolled { key: key(NODE_A) });
        assert!(refused.to_string().contains(&common::hex(&key(NODE_A).0)));
    }
}

#[test]
fn a_node_that_cannot_write_its_cot_space_is_refused() {
    let (dir, text) = node_a();
    for contents in [
        vec![enrolment()],
        vec![enrolment(), grant("c1/state")],
        vec![enrolment(), grant("c2/obs")],
    ] {
        rights_of(&dir, contents, ADMIN);
        let refused = refusal(&dir, &text);
        let prefix: EntityPrefix = "c1/obs/cot".parse().expect("préfixe");
        assert_eq!(
            refused,
            ConfigError::NoWriteRight {
                key: key(NODE_A),
                prefix
            }
        );
        let shown = refused.to_string();
        assert!(shown.contains(&common::hex(&key(NODE_A).0)), "{shown}");
        assert!(shown.contains("c1/obs/cot"), "{shown}");
    }
}

/// Autorité et identité cliente en PEM, sous `dir/tak`.
fn certificates(dir: &Path) -> String {
    let tak = dir.join("tak");
    std::fs::create_dir_all(&tak).expect("dossier");
    let (certificate, key) = common::certificate();
    write(&tak.join("ca.pem"), &certificate);
    write(&tak.join("client.pem"), &certificate);
    let path = tak.join("client.key");
    write(&path, &key);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    key
}

const TAK: &str = r#"
[tak]
connection = "tak-a"
address = "127.0.0.1:8089"
server_name = "tak.test"
authorities = "tak/ca.pem"
certificate = "tak/client.pem"
key = "tak/client.key"
presentation = "mx-a"
publish = true
"#;

#[test]
fn a_full_tak_section_is_accepted_and_no_secret_is_shown() {
    let (dir, text) = node_a();
    let pem = certificates(&dir);
    let config = Config::from_toml(&format!("{text}{TAK}"), &dir).expect("configuration");
    assert!(config.has_tak());
    let shown = format!("{config:?}");
    let identity = format!("{:?}", seed(NODE_A));
    assert!(!shown.contains(identity.trim_matches(['[', ']'])));
    assert!(!shown.contains(&common::hex(&seed(NODE_A))));
    let secret_line = pem.lines().nth(1).expect("ligne");
    assert!(!shown.contains(secret_line));
}

#[test]
fn a_tak_section_without_client_certificate_or_publication_is_accepted() {
    let (dir, text) = node_a();
    certificates(&dir);
    let minimal = TAK
        .lines()
        .filter(|line| {
            !["certificate", "key", "presentation", "publish"]
                .iter()
                .any(|name| line.starts_with(name))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let config = Config::from_toml(&format!("{text}{minimal}\n"), &dir).expect("configuration");
    assert!(config.has_tak());
}

#[test]
fn each_wrong_tak_setting_is_refused() {
    use mx_adapter_cot::ConfigError as Cot;
    let (dir, text) = node_a();
    certificates(&dir);
    write(&dir.join("tak/vide.pem"), "");
    write(
        &dir.join("tak/chiffree.key"),
        common::pem("ENCRYPTED PRIVATE KEY", &[0]),
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Le certificat donné pour clé doit d'abord passer le contrôle d'accès.
        for file in ["tak/client.pem", "tak/chiffree.key"] {
            let mode = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(dir.join(file), mode).expect("mode");
        }
    }
    let text = format!("{text}{TAK}");
    let file = |name: &str| format!("{:?}", dir.join(name));
    let setting = |name: &str| format!("`tak.{name}`");
    for (from, to, expected, fix) in [
        (
            "127.0.0.1:8089",
            "127.0.0.1",
            Cot::Address,
            setting("address"),
        ),
        (
            "\"tak.test\"",
            "\"tak test\"",
            Cot::ServerName,
            setting("server_name"),
        ),
        (
            "tak/ca.pem",
            "tak/vide.pem",
            Cot::NoAuthority,
            file("tak/vide.pem"),
        ),
        (
            "tak/client.pem",
            "tak/vide.pem",
            Cot::ClientCertificate,
            file("tak/vide.pem"),
        ),
        (
            "tak/client.key",
            "tak/chiffree.key",
            Cot::EncryptedKey,
            file("tak/chiffree.key"),
        ),
        (
            "tak/client.key",
            "tak/client.pem",
            Cot::ClientKey,
            file("tak/client.pem"),
        ),
        (
            "\"mx-a\"",
            "\"  \"",
            Cot::PresentationName,
            setting("presentation"),
        ),
        (
            "presentation = \"mx-a\"",
            "",
            Cot::PublicationWithoutPresentation,
            setting("publish"),
        ),
    ] {
        let refused = refusal(&dir, &changed(&text, from, to));
        let said = refused.to_string();
        assert!(
            matches!(&refused, ConfigError::Tak { error, .. } if *error == expected),
            "{to} : {refused:?}"
        );
        assert_eq!(said, format!("section [tak] : {expected} ; corriger {fix}"));
    }
    for half in [
        "certificate = \"tak/client.pem\"",
        "key = \"tak/client.key\"",
    ] {
        let refused = refusal(&dir, &changed(&text, half, ""));
        assert_eq!(refused, ConfigError::HalfClientIdentity, "{half}");
    }
    let refused = refusal(&dir, &changed(&text, "\"tak-a\"", "\"\""));
    assert!(matches!(refused, ConfigError::Connection(_)), "{refused:?}");
    let refused = refusal(&dir, &changed(&text, "tak/ca.pem", "tak/absent.pem"));
    assert!(matches!(refused, ConfigError::File(_)), "{refused:?}");
}

#[cfg(unix)]
#[test]
fn a_tak_key_that_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, text) = node_a();
    certificates(&dir);
    std::fs::set_permissions(
        dir.join("tak/client.key"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let refused = refusal(&dir, &format!("{text}{TAK}"));
    assert!(
        matches!(refused, ConfigError::File(FileError::SharedSecret { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_secret_given_as_a_text_file_is_not_echoed() {
    let (dir, text) = node_a();
    let pem = certificates(&dir);
    let secret_line = pem.lines().nth(1).expect("ligne");
    for refused in [
        Config::from_file(dir.join("tak/client.key")).expect_err("refus"),
        refusal(&dir, &changed(&text, "rights.toml", "tak/client.key")),
    ] {
        for shown in [refused.to_string(), format!("{refused:?}")] {
            assert!(!shown.contains(secret_line), "{shown}");
        }
    }
}

#[test]
fn a_configuration_that_is_not_text_is_refused() {
    let (dir, _) = node_a();
    write(&dir.join("node.toml"), [0xff, 0xfe]);
    let refused = Config::from_file(dir.join("node.toml")).expect_err("refus");
    assert!(
        matches!(refused, ConfigError::NotText { .. }),
        "{refused:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_directory_name_that_is_not_utf8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let (dir, text) = node_a();
    let odd = dir.join(std::ffi::OsStr::from_bytes(b"\xff"));
    let refused = Config::from_toml(&text, odd).expect_err("refus");
    assert!(matches!(refused, ConfigError::Path { .. }), "{refused:?}");
}

#[test]
fn an_empty_directory_means_the_current_one() {
    let (dir, text) = node_a();
    let absolute = |name: &str| format!("{:?}", dir.join(name));
    let text = changed(&text, "\"identity.key\"", &absolute("identity.key"));
    let text = changed(&text, "\"rights.toml\"", &absolute("rights.toml"));
    let text = changed(&text, "\"link.key\"", &absolute("link.key"));
    let config = Config::from_toml(&text, "").expect("configuration");
    let current = std::env::current_dir().expect("dossier courant");
    assert_eq!(config.journal(), current.join("journal.redb"));
}

const PLANTED: &str = "SECRET-DEADBEEF";

/// Ni l'affichage ni `Debug` de `refused` ne recopient [`PLANTED`], et la clé fautive est nommée.
fn hides_the_value(refused: &dyn std::error::Error, key: &str) {
    for shown in [refused.to_string(), format!("{refused:?}")] {
        assert!(!shown.contains(PLANTED), "{shown}");
        assert!(!shown.contains("424242"), "{shown}");
    }
    assert!(refused.to_string().contains(key), "{refused}");
}

#[test]
fn a_fault_in_the_matrix_section_does_not_copy_its_line() {
    let (dir, text) = node_a();
    let added = format!("[matrix.node]\npsk = \"{PLANTED}\"");
    let refused = refusal(&dir, &changed(&text, "[matrix.node]", &added));
    hides_the_value(&refused, "psk");

    // Une valeur mal écrite, ou une clé donnée deux fois, dans ou hors de `[matrix]`.
    for added in [
        format!("[matrix.node]\npsk = {PLANTED}"),
        format!("[matrix.node]\nidentity = \"{PLANTED}\""),
        format!("[cot]\ncell = \"{PLANTED}"),
    ] {
        let table = added.lines().next().expect("table");
        let refused = refusal(&dir, &changed(&text, table, &added));
        assert!(matches!(refused, ConfigError::Syntax(_)), "{refused:?}");
        for shown in [refused.to_string(), format!("{refused:?}")] {
            assert!(!shown.contains(PLANTED), "{shown}");
        }
    }
}

/// Le refus de la configuration créée où `from` devient `to` ne montre pas la valeur écrite.
fn hidden_in_the_configuration(from: &str, to: &str, key: &str) {
    let (dir, text) = node_a();
    hides_the_value(&refusal(&dir, &changed(&text, from, to)), key);
}

#[test]
fn a_string_for_a_number_under_matrix_is_not_copied() {
    hidden_in_the_configuration("1200", &format!("\"{PLANTED}\""), "frame_bytes");
}

#[test]
fn a_number_out_of_its_domain_under_matrix_is_not_copied() {
    hidden_in_the_configuration("1200", "-424242", "frame_bytes");
}

#[test]
fn a_number_for_a_string_in_the_configuration_is_not_copied() {
    hidden_in_the_configuration("\"c1\"", "424242", "cell");
}

#[test]
fn a_string_for_publish_is_not_copied() {
    let added = format!("publish = \"{PLANTED}\"\n");
    let (dir, text) = node_a();
    let tak = changed(TAK, "publish = true\n", &added);
    hides_the_value(&refusal(&dir, &format!("{text}{tak}")), "publish");
}

#[test]
fn a_string_for_the_version_of_the_rights_is_not_copied() {
    let (dir, text) = node_a();
    write(
        &dir.join("rights.toml"),
        format!("version = \"{PLANTED}\"\n"),
    );
    hides_the_value(&refusal(&dir, &text), "version");
}

#[test]
fn a_node_given_the_identity_of_its_neighbor_is_refused() {
    let essai = trial();
    std::fs::copy(essai.join("b/identity.key"), essai.join("a/identity.key")).expect("copie");
    let refused = Config::from_file(essai.join("a/node.toml")).expect_err("refus");
    assert_eq!(refused, ConfigError::Link(LinkSettingError::SelfNeighbor));
}

#[cfg(unix)]
#[test]
fn a_configuration_or_rights_file_that_others_can_modify_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, _) = node_a();
    let file = dir.join("node.toml");
    for name in ["node.toml", "rights.toml"] {
        let path = dir.join(name);
        let chmod = |mode| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("mode");
        };
        // Le groupe seul, les autres seuls, les deux.
        for mode in [0o664, 0o646, 0o666] {
            chmod(mode);
            let refused = Config::from_file(&file).expect_err("refus").to_string();
            assert!(
                refused.contains("chmod go-w") && refused.contains(name),
                "{refused}"
            );
        }
        chmod(0o644);
        Config::from_file(&file).expect("lisible par d'autres");
    }
}

/// Lue d'un fichier, la configuration est nommée par ce fichier.
#[test]
fn a_tak_refusal_names_the_configuration_file() {
    let (dir, text) = node_a();
    certificates(&dir);
    let file = dir.join("node.toml");
    write(
        &file,
        format!("{text}{}", TAK.replace("127.0.0.1:8089", "127.0.0.1")),
    );
    let said = Config::from_file(&file).expect_err("refus").to_string();
    assert!(
        said.starts_with(&format!("section [tak] de {file:?} : ")),
        "{said}"
    );
}

/// Ce que dit la documentation de `assemble_over` : la section `[tak]` n'y sert à rien et n'est
/// pas une erreur.
#[test]
fn assembly_over_another_adapter_ignores_a_publishing_tak_section() {
    let (dir, text) = node_a();
    certificates(&dir);
    let config = Config::from_toml(&format!("{text}{TAK}"), &dir).expect("configuration");
    assert!(config.has_tak());
    let neighbors = config.neighbors();
    let wire = wire::Wire {
        me: NodeId(config.public_key().0),
        inbox: Default::default(),
        outbox: Default::default(),
    };
    let adapter = mx_node::text::TextAdapter::new();
    config
        .assemble_over(adapter, wire, mx_store_mem::MemStore::new(), neighbors)
        .expect("assemblage");
}
