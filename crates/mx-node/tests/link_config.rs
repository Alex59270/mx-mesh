//! Réglages de lien : ce qui est accepté, ce qui est refusé, et ce qu'un refus ne montre pas.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::path::{Path, PathBuf};

use common::{hex, key, seed, trial, write, NODE_A, NODE_B, PSK};
use mx_crypto_link::LinkBudget;
use mx_node::{Config, ConfigError, FileError, LinkSettingError};

/// Dossier du nœud `a` d'un essai neuf, et le texte de sa configuration.
fn node_a() -> (PathBuf, String) {
    let dir = trial().join("a");
    let text = std::fs::read_to_string(dir.join("node.toml")).expect("configuration");
    (dir, text)
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from} absent");
    text.replace(from, to)
}

/// Le refus de `text` ; rien n'est créé dans `dir`.
fn refusal(dir: &Path, text: &str) -> ConfigError {
    let entries = || std::fs::read_dir(dir).expect("dossier").count();
    let before = entries();
    let refused = Config::from_toml(text, dir).expect_err("refus");
    assert_eq!(entries(), before);
    refused
}

fn refused_setting(dir: &Path, text: &str) -> LinkSettingError {
    match refusal(dir, text) {
        ConfigError::Link(refused) => refused,
        other => panic!("{other:?}"),
    }
}

const ENCRYPTION: &str = "[transport.encryption]\nmode = \"aead_psk\"\n\
                          key_file = \"link.key\"\nkey_id = 0\nepoch_file = \"link.epoch\"\n";

fn external(text: &str, reason: &str) -> String {
    changed(
        text,
        ENCRYPTION,
        &format!("[transport.encryption]\nmode = \"external\"\nreason = \"{reason}\"\n"),
    )
}

#[test]
fn a_created_configuration_chooses_the_shared_key_and_names_the_other_node() {
    for (name, own, other) in [("a", NODE_A, NODE_B), ("b", NODE_B, NODE_A)] {
        let dir = trial().join(name);
        let config = Config::from_file(dir.join("node.toml")).expect("configuration");
        assert_eq!(config.public_key(), key(own));
        assert_eq!(config.neighbor().0, key(other).0);
        assert_eq!(std::fs::read(dir.join("link.key")).expect("clé"), seed(PSK));
        assert!(!dir.join("link.epoch").exists());
    }
}

#[test]
fn the_choice_of_encryption_is_mandatory() {
    let (dir, text) = node_a();
    for (from, to, expected) in [
        (ENCRYPTION, "", LinkSettingError::NoMode),
        ("mode = \"aead_psk\"\n", "", LinkSettingError::NoMode),
        (
            "\"aead_psk\"",
            "\"noise\"",
            LinkSettingError::NoiseNotShipped,
        ),
        ("\"aead_psk\"", "\"aes\"", LinkSettingError::UnknownMode),
        (
            "\"aead_psk\"",
            "\"AEAD_PSK\"",
            LinkSettingError::UnknownMode,
        ),
    ] {
        let refused = refused_setting(&dir, &changed(&text, from, to));
        assert_eq!(refused, expected, "{to}");
    }
    let shown = LinkSettingError::NoMode.to_string();
    assert!(shown.contains("aead_psk") && shown.contains("external"));
}

#[test]
fn external_requires_a_reason() {
    let (dir, text) = node_a();
    let without = changed(&external(&text, "x"), "reason = \"x\"\n", "");
    assert_eq!(
        refused_setting(&dir, &without),
        LinkSettingError::Missing("transport.encryption.reason")
    );
    for blank in ["", "  ", "\\t"] {
        assert_eq!(
            refused_setting(&dir, &external(&text, blank)),
            LinkSettingError::BlankReason,
            "{blank:?}"
        );
    }
    Config::from_toml(&external(&text, "VPN"), &dir).expect("accepté");
}

#[test]
fn a_field_of_one_mode_given_to_the_other_is_refused() {
    let (dir, text) = node_a();
    let extra = changed(&text, "key_id = 0\n", "key_id = 0\nreason = \"VPN\"\n");
    assert_eq!(
        refused_setting(&dir, &extra),
        LinkSettingError::Foreign("transport.encryption.reason")
    );
    for line in ["key_file = \"k\"", "key_id = 1", "epoch_file = \"e\""] {
        let text = changed(
            &external(&text, "VPN"),
            "reason = \"VPN\"\n",
            &format!("reason = \"VPN\"\n{line}\n"),
        );
        let name = line.split(' ').next().expect("nom");
        let refused = refused_setting(&dir, &text).to_string();
        assert!(
            refused.contains(name) && refused.contains("sans objet"),
            "{refused}"
        );
    }
}

#[test]
fn each_field_of_the_shared_key_mode_is_required() {
    let (dir, text) = node_a();
    for (line, field) in [
        ("key_file = \"link.key\"\n", "transport.encryption.key_file"),
        ("key_id = 0\n", "transport.encryption.key_id"),
        (
            "epoch_file = \"link.epoch\"\n",
            "transport.encryption.epoch_file",
        ),
    ] {
        assert_eq!(
            refused_setting(&dir, &changed(&text, line, "")),
            LinkSettingError::Missing(field)
        );
    }
}

#[test]
fn a_key_number_above_15_is_refused() {
    let (dir, text) = node_a();
    let at = |id: &str| changed(&text, "key_id = 0", &format!("key_id = {id}"));
    for id in ["0", "2", "15"] {
        Config::from_toml(&at(id), &dir).expect("accepté");
    }
    assert_eq!(refused_setting(&dir, &at("16")), LinkSettingError::KeyId);
}

#[test]
fn the_link_has_exactly_one_neighbor_that_is_not_the_node() {
    let (dir, text) = node_a();
    let neighbor = format!("neighbor = \"{}\"\n", hex(&key(NODE_B).0));
    assert_eq!(
        refused_setting(&dir, &changed(&text, &neighbor, "")),
        LinkSettingError::Missing("link.neighbor")
    );
    let without_section = &text[..text.find("[link]").expect("section")];
    assert_eq!(
        refused_setting(&dir, without_section),
        LinkSettingError::Missing("link.neighbor")
    );
    for two in [
        changed(&text, "[link]", "[[link]]"),
        changed(&text, &neighbor, "neighbor = [\"a\", \"b\"]\n"),
    ] {
        let refused = refusal(&dir, &two);
        assert!(matches!(refused, ConfigError::Syntax(_)), "{refused:?}");
        assert!(refused.to_string().contains("link"), "{refused}");
    }
    let own = changed(&text, &hex(&key(NODE_B).0), &hex(&key(NODE_A).0));
    assert_eq!(refused_setting(&dir, &own), LinkSettingError::SelfNeighbor);
    for bad in ["00", &"A".repeat(64), &"0".repeat(63), &"0".repeat(66)] {
        let text = changed(&text, &hex(&key(NODE_B).0), bad);
        assert_eq!(refused_setting(&dir, &text), LinkSettingError::Neighbor);
    }
}

#[test]
fn addresses_are_two_of_one_family_with_a_reachable_remote() {
    let (dir, text) = node_a();
    let listen = "\"127.0.0.1:7400\"";
    let remote = "\"127.0.0.1:7401\"";
    for (from, to, expected) in [
        (
            listen,
            "\"127.0.0.1\"",
            LinkSettingError::Address("link.listen"),
        ),
        (
            remote,
            "\"hote:7401\"",
            LinkSettingError::Address("link.remote"),
        ),
        (remote, "\"[::1]:7401\"", LinkSettingError::Families),
    ] {
        let refused = refused_setting(&dir, &changed(&text, from, to));
        assert_eq!(refused, expected, "{to}");
    }
    let six = changed(&text, listen, "\"[::]:0\"");
    let six = changed(&six, remote, "\"[::1]:7401\"");
    Config::from_toml(&six, &dir).expect("IPv6");
    for (line, field) in [("listen = ", "link.listen"), ("remote = ", "link.remote")] {
        let without: String = text
            .lines()
            .filter(|read| !read.starts_with(line))
            .map(|read| format!("{read}\n"))
            .collect();
        assert_eq!(
            refused_setting(&dir, &without),
            LinkSettingError::Missing(field)
        );
    }
}

#[test]
fn the_frame_size_cannot_exceed_the_link_budget() {
    let (dir, text) = node_a();
    let at = |text: &str, bytes: usize| changed(text, "1200", &bytes.to_string());
    for (text, budget) in [(text.clone(), 1_207), (external(&text, "VPN"), 1_232)] {
        Config::from_toml(&at(&text, budget), &dir).expect("au budget");
        assert_eq!(
            refused_setting(&dir, &at(&text, budget + 1)),
            LinkSettingError::FrameBytes {
                budget: LinkBudget(budget),
            }
        );
    }
}

#[test]
fn a_shared_key_that_is_absent_shared_or_of_the_wrong_length_is_refused() {
    let (dir, text) = node_a();
    let elsewhere = changed(&text, "\"link.key\"", "\"absente.key\"");
    assert!(matches!(
        refusal(&dir, &elsewhere),
        ConfigError::File(FileError::Read { .. })
    ));
    for length in [0, 31, 33] {
        write(&dir.join("link.key"), vec![7; length]);
        let refused = refusal(&dir, &text);
        assert!(
            matches!(refused, ConfigError::KeyLength { .. }),
            "{length} : {refused:?}"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        write(&dir.join("link.key"), [7; 32]);
        let mode = std::fs::Permissions::from_mode(0o640);
        std::fs::set_permissions(dir.join("link.key"), mode).expect("mode");
        assert!(matches!(
            refusal(&dir, &text),
            ConfigError::File(FileError::SharedSecret { .. })
        ));
    }
}

#[test]
fn an_epoch_file_that_cannot_be_a_file_is_refused() {
    let (dir, text) = node_a();
    for bad in ["", ".", "absent/link.epoch"] {
        let text = changed(&text, "\"link.epoch\"", &format!("\"{bad}\""));
        assert!(
            matches!(refusal(&dir, &text), ConfigError::EpochFile { .. }),
            "{bad:?}"
        );
    }
}

#[test]
fn a_refused_link_setting_never_copies_the_value() {
    const PLANTED: &str = "SECRET-DEADBEEF";
    let (dir, text) = node_a();
    let neighbor = format!("\"{}\"", hex(&key(NODE_B).0));
    let quoted = format!("\"{PLANTED}\"");
    let reason = external(&text, "x");
    for (text, from, to) in [
        (&text, "\"aead_psk\"", quoted.as_str()),
        (&text, "\"aead_psk\"", "424242"),
        (&text, "\"aead_psk\"", PLANTED),
        (&text, "key_id = 0", "key_id = 424242"),
        (&text, "key_id = 0", &format!("key_id = {quoted}")),
        (&text, "\"link.key\"", "424242"),
        (&text, "\"link.epoch\"", "424242"),
        (&reason, "\"x\"", "424242"),
        (&text, neighbor.as_str(), &quoted),
        (&text, neighbor.as_str(), "424242"),
        (&text, "\"127.0.0.1:7400\"", &quoted),
        (&text, "\"127.0.0.1:7401\"", "424242"),
    ] {
        let refused = refusal(&dir, &changed(text, from, to));
        for shown in [refused.to_string(), format!("{refused:?}")] {
            assert!(
                !shown.contains(PLANTED) && !shown.contains("424242"),
                "{to} : {shown}"
            );
        }
    }
}

#[test]
fn a_remote_where_nothing_can_be_sent_is_refused() {
    let (dir, text) = node_a();
    let at = |listen: &str, remote: &str| {
        let text = changed(&text, "\"127.0.0.1:7400\"", &format!("\"{listen}\""));
        changed(&text, "\"127.0.0.1:7401\"", &format!("\"{remote}\""))
    };
    for (listen, remote) in [
        ("127.0.0.1:7400", "127.0.0.1:7400"),
        ("127.0.0.1:7400", "127.0.0.1:0"),
        ("127.0.0.1:7400", "0.0.0.0:7401"),
        ("127.0.0.1:7400", "255.255.255.255:7401"),
        ("127.0.0.1:7400", "224.0.0.1:7401"),
        ("127.0.0.1:7400", "239.255.255.255:7401"),
        ("[::1]:7400", "[::1]:7400"),
        ("[::1]:7400", "[::]:7401"),
        ("[::1]:7400", "[ff02::1]:7401"),
        ("[::1]:7400", "[::ffff:239.1.2.3]:7401"),
    ] {
        assert_eq!(
            refused_setting(&dir, &at(listen, remote)),
            LinkSettingError::Remote,
            "{listen} {remote}"
        );
    }
    // La boucle locale reste permise : un essai sur une seule machine.
    for (listen, remote) in [
        ("127.0.0.1:7400", "127.0.0.1:7401"),
        ("127.0.0.1:7400", "127.0.0.2:7400"),
        ("[::1]:7400", "[::1]:7401"),
    ] {
        Config::from_toml(&at(listen, remote), &dir).expect(remote);
    }
    assert_eq!(
        LinkSettingError::Remote.to_string(),
        "`link.remote` : rien ne peut y être envoyé au voisin (égale à `link.listen`, adresse \
         nulle, de diffusion ou de groupe, ou port 0) : donner l'adresse et le port où le voisin \
         écoute"
    );
}

#[test]
fn a_neighbor_of_zeros_is_refused() {
    let (dir, text) = node_a();
    let text = changed(&text, &hex(&key(NODE_B).0), &"0".repeat(64));
    let refused = refused_setting(&dir, &text);
    assert_eq!(refused, LinkSettingError::ZeroNeighbor);
    assert_eq!(
        refused.to_string(),
        "`link.neighbor` est tout à zéro : y mettre la clé publique du voisin, que `mx-node \
         check` affiche sur sa machine"
    );
}

#[test]
fn a_shared_key_of_identical_bytes_is_refused() {
    let (dir, text) = node_a();
    let path = dir.join("link.key");
    for byte in [0, 7, 0xff] {
        write(&path, [byte; 32]);
        let refused = refusal(&dir, &text);
        assert_eq!(refused, ConfigError::WeakKey { path: path.clone() });
        assert_eq!(
            refused.to_string(),
            format!(
                "{path:?} : 32 octets identiques, ce n'est pas une clé tirée au hasard ; en faire \
                 une avec « head -c 32 /dev/urandom »"
            )
        );
    }
    // Le dernier octet seul suffit à la tenir pour tirée.
    let mut drawn = [7; 32];
    drawn[31] = 8;
    write(&path, drawn);
    Config::from_toml(&text, &dir).expect("accepté");
}

#[test]
fn a_shared_key_that_is_the_identity_of_the_node_is_refused() {
    let (dir, text) = node_a();
    // Le contenu est comparé : une copie comme le fichier lui-même.
    let path = dir.join("link.key");
    write(&path, seed(NODE_A));
    let renamed = changed(&text, "\"link.key\"", "\"identity.key\"");
    for (text, path) in [(&text, path), (&renamed, dir.join("identity.key"))] {
        let refused = refusal(&dir, text);
        assert_eq!(refused, ConfigError::KeyIsIdentity { path: path.clone() });
        assert_eq!(
            refused.to_string(),
            format!(
                "{path:?} a le même contenu que l'identité du nœud : en faire une neuve avec \
                 « head -c 32 /dev/urandom » et la copier sur tous les nœuds qui la partagent"
            )
        );
    }
}

/// Un tel nom est accepté par le système de fichiers pour un dossier seulement : chaque
/// démarrage échouerait ensuite.
#[test]
fn a_written_file_named_with_a_trailing_separator_is_refused() {
    let (dir, text) = node_a();
    let journal = changed(&text, "\"journal.redb\"", "\"journal.redb/\"");
    let path = dir.join("journal.redb/");
    assert_eq!(refusal(&dir, &journal), ConfigError::Journal { path });
    let epoch = changed(&text, "\"link.epoch\"", "\"link.epoch/\"");
    let path = dir.join("link.epoch/");
    assert_eq!(refusal(&dir, &epoch), ConfigError::EpochFile { path });
}
