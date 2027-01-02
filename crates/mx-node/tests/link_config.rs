//! Réglages de lien : ce qui est accepté, ce qui est refusé, et ce qu'un refus ne montre pas.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/noise.rs"]
mod mode_noise;

use std::path::{Path, PathBuf};

use common::{hex, key, seed, trial, write, NODE_A, NODE_B, PSK};
use matrix::mx_core::NodeId;
use mode_noise::{AEAD_LINES, NOISE_LINES};
use mx_crypto_link::LinkBudget;
use mx_node::{Config, ConfigError, FileError, LinkRank, LinkSettingError};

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
        assert_eq!(config.neighbors(), [NodeId(key(other).0)]);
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
        ("\"aead_psk\"", "\"NOISE\"", LinkSettingError::UnknownMode),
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
    for refused in [LinkSettingError::NoMode, LinkSettingError::UnknownMode] {
        let shown = refused.to_string();
        for mode in ["noise", "aead_psk", "external"] {
            assert!(shown.contains(mode), "{mode} : {shown}");
        }
    }
}

fn noise(text: &str) -> String {
    changed(text, AEAD_LINES, NOISE_LINES)
}

#[test]
fn noise_alone_is_accepted_and_every_other_setting_is_refused_by_name() {
    let (dir, text) = node_a();
    let config = Config::from_toml(&noise(&text), &dir).expect("accepté");
    assert_eq!(config.encryption(), "noise");
    for line in [
        "key_file = \"k\"",
        "key_id = 1",
        "epoch_file = \"e\"",
        "reason = \"VPN\"",
    ] {
        let text = changed(
            &noise(&text),
            NOISE_LINES,
            &format!("{NOISE_LINES}{line}\n"),
        );
        let name = line.split(' ').next().expect("nom");
        let refused = refused_setting(&dir, &text).to_string();
        assert!(
            refused.contains(name) && refused.contains("sans objet"),
            "{refused}"
        );
    }
}

/// Le budget du mode `noise` est celui du datagramme moins les 25 octets du lien.
#[test]
fn noise_takes_25_bytes_from_the_datagram() {
    let (dir, text) = node_a();
    let at = |bytes: usize| {
        changed(
            &noise(&text),
            "frame_bytes = 1200",
            &format!("frame_bytes = {bytes}"),
        )
    };
    Config::from_toml(&at(1_207), &dir).expect("accepté");
    let budget = LinkBudget(1_207);
    assert_eq!(
        refused_setting(&dir, &at(1_208)),
        LinkSettingError::FrameBytes { budget }
    );
}

// `noise` tire son aléa de `/dev/urandom`.
#[cfg(unix)]
#[test]
fn noise_has_no_epoch_file_and_a_left_one_does_not_matter() {
    let socket = || std::net::UdpSocket::bind("127.0.0.1:0").expect("port");
    let dir = trial().join("a");
    let file = dir.join("node.toml");
    mode_noise::to_noise(&file);
    std::fs::remove_file(dir.join("link.key")).expect("clé partagée");
    let config = Config::from_file(&file).expect("accepté");
    assert_eq!(
        config.reset_epoch(),
        Err(mx_node::EpochFileError::NoEpochFile)
    );
    let link = config
        .open_link_on(socket(), &mut Vec::new())
        .expect("lien");
    drop(config.open_journal(&link).expect("journal"));
    for name in ["link.epoch", "link.epoch.lock", "link.epoch.new"] {
        assert!(!dir.join(name).exists(), "{name}");
    }
    write(&dir.join("link.epoch"), b"reste d'un essai");
    let config = Config::from_file(&file).expect("accepté");
    let mut warnings = Vec::new();
    drop(config.open_link_on(socket(), &mut warnings).expect("lien"));
    assert_eq!(warnings, b"");
    assert_eq!(
        std::fs::read(dir.join("link.epoch")).expect("époque"),
        b"reste d'un essai"
    );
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
fn a_link_table_has_one_neighbor_that_is_not_the_node() {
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
    let two = changed(&text, &neighbor, "neighbor = [\"a\", \"b\"]\n");
    let refused = refusal(&dir, &two);
    assert!(matches!(refused, ConfigError::Syntax(_)), "{refused:?}");
    assert!(refused.to_string().contains("link"), "{refused}");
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

/// La configuration `text`, ses liens remplacés par une liste : graine du voisin, `listen`,
/// `remote`.
fn listed(text: &str, links: &[(u8, &str, &str)]) -> String {
    let mut listed = text[..text.find("[link]").expect("section")].to_owned();
    for (neighbor, listen, remote) in links {
        listed.push_str(&format!(
            "[[link]]\nneighbor = \"{}\"\nlisten = \"{listen}\"\nremote = \"{remote}\"\n",
            hex(&key(*neighbor).0)
        ));
    }
    listed
}

const NODE_C: u8 = 0x20;
const NODE_D: u8 = 0x40;

#[test]
fn several_links_are_accepted_as_a_list() {
    accepted_list(&[
        (NODE_B, "127.0.0.1:7400", "127.0.0.1:7501"),
        (NODE_C, "127.0.0.1:7401", "127.0.0.1:7502"),
    ]);
}

/// La liste `links` est acceptée et rend ses voisins dans l'ordre écrit.
fn accepted_list(links: &[(u8, &str, &str)]) {
    let (dir, text) = node_a();
    let config = Config::from_toml(&listed(&text, links), &dir).expect("accepté");
    let expected: Vec<_> = links.iter().map(|it| NodeId(key(it.0).0)).collect();
    assert_eq!(config.neighbors(), expected);
}

#[test]
fn a_link_table_gives_its_one_neighbor() {
    let (dir, text) = node_a();
    let config = Config::from_toml(&text, &dir).expect("accepté");
    assert_eq!(config.neighbors(), [NodeId(key(NODE_B).0)]);
}

#[test]
fn a_list_of_one_link_is_accepted() {
    accepted_list(&[(NODE_B, "127.0.0.1:7400", "127.0.0.1:7501")]);
}

#[test]
fn port_0_may_be_listened_on_twice() {
    accepted_list(&[
        (NODE_C, "127.0.0.1:0", "127.0.0.1:7501"),
        (NODE_B, "127.0.0.1:0", "127.0.0.1:7502"),
    ]);
}

#[test]
fn one_port_on_two_given_addresses_is_accepted() {
    accepted_list(&[
        (NODE_C, "127.0.0.1:7400", "127.0.0.1:7501"),
        (NODE_B, "127.0.0.2:7400", "127.0.0.2:7501"),
    ]);
}

#[test]
fn links_of_two_families_are_accepted() {
    accepted_list(&[
        (NODE_C, "127.0.0.1:7400", "127.0.0.1:7501"),
        (NODE_B, "[::1]:7401", "[::1]:7501"),
    ]);
}

/// La liste `links` est refusée au lien `rank` pour `fault`, dit `message`.
fn refused_list(links: &[(u8, &str, &str)], rank: usize, fault: LinkSettingError, message: &str) {
    let (dir, text) = node_a();
    let refused = refusal(&dir, &listed(&text, links));
    assert_eq!(refused.to_string(), format!("lien {rank} : {message}"));
    let rank = LinkRank(rank);
    assert_eq!(refused, ConfigError::LinkAt { rank, fault });
}

const FIRST: (u8, &str, &str) = (NODE_B, "127.0.0.1:7400", "127.0.0.1:7501");
const SAME_PORT: &str = "`link.listen` : même port que celui du lien 1 ; un port d'écoute par \
                         voisin, une adresse nulle prenant toutes celles de la machine";
const SAME_REMOTE: &str = "`link.remote` : même adresse que celui du lien 1";

#[test]
fn a_neighbor_listed_twice_is_refused() {
    refused_list(
        &[FIRST, (NODE_B, "127.0.0.1:7401", "127.0.0.1:7502")],
        2,
        LinkSettingError::DuplicateNeighbor(LinkRank(1)),
        "`link.neighbor` : même voisin que le lien 1",
    );
}

#[test]
fn the_node_listed_as_its_own_neighbor_is_refused() {
    refused_list(
        &[FIRST, (NODE_A, "127.0.0.1:7401", "127.0.0.1:7502")],
        2,
        LinkSettingError::SelfNeighbor,
        "`link.neighbor` est la clé de ce nœud : donner celle du voisin",
    );
}

#[test]
fn a_remote_listed_twice_is_refused() {
    refused_list(
        &[FIRST, (NODE_C, "127.0.0.1:7401", "127.0.0.1:7501")],
        2,
        LinkSettingError::DuplicateRemote(LinkRank(1)),
        SAME_REMOTE,
    );
}

#[test]
fn a_remote_written_as_ipv6_is_the_ipv4_one() {
    refused_list(
        &[FIRST, (NODE_C, "[::]:7401", "[::ffff:127.0.0.1]:7501")],
        2,
        LinkSettingError::DuplicateRemote(LinkRank(1)),
        SAME_REMOTE,
    );
}

/// Le `remote` du deuxième lien vise l'écoute du premier.
#[test]
fn a_remote_that_an_earlier_link_listens_on_is_refused() {
    refused_list(
        &[FIRST, (NODE_C, "127.0.0.1:7401", "127.0.0.1:7400")],
        2,
        LinkSettingError::RemoteIsListen(LinkRank(1)),
        "`link.remote` : c'est l'adresse d'écoute du lien 1",
    );
}

#[test]
fn a_remote_that_a_later_link_listens_on_is_refused() {
    refused_list(
        &[
            (NODE_B, "127.0.0.1:7400", "127.0.0.1:7401"),
            (NODE_C, "127.0.0.1:7401", "127.0.0.1:7502"),
        ],
        1,
        LinkSettingError::RemoteIsListen(LinkRank(2)),
        "`link.remote` : c'est l'adresse d'écoute du lien 2",
    );
}

#[test]
fn a_listen_written_as_ipv6_is_the_ipv4_one_for_a_remote() {
    refused_list(
        &[
            (NODE_B, "127.0.0.1:7400", "127.0.0.1:7401"),
            (NODE_C, "[::ffff:127.0.0.1]:7401", "[::1]:7502"),
        ],
        1,
        LinkSettingError::RemoteIsListen(LinkRank(2)),
        "`link.remote` : c'est l'adresse d'écoute du lien 2",
    );
}

/// Le deuxième lien, qui écoute sur `listen` et vise `remote`, prend le port du premier.
fn refused_port(listen: &str, remote: &str) {
    refused_list(
        &[FIRST, (NODE_C, listen, remote)],
        2,
        LinkSettingError::DuplicateListen(LinkRank(1)),
        SAME_PORT,
    );
}

#[test]
fn a_listen_address_listed_twice_is_refused() {
    refused_port("127.0.0.1:7400", "127.0.0.1:7502");
}

#[test]
fn the_null_address_takes_the_port_of_a_given_one() {
    refused_port("0.0.0.0:7400", "127.0.0.1:7502");
}

#[test]
fn the_null_ipv6_address_takes_the_port_of_a_given_ipv4_one() {
    refused_port("[::]:7400", "[::1]:7502");
}

#[test]
fn a_listen_written_as_ipv6_is_the_ipv4_one() {
    refused_port("[::ffff:127.0.0.1]:7400", "[::1]:7502");
}

#[test]
fn a_given_address_takes_the_port_of_the_null_one() {
    refused_list(
        &[
            (NODE_B, "0.0.0.0:7400", "127.0.0.1:7501"),
            (NODE_C, "10.0.0.1:7400", "127.0.0.1:7502"),
        ],
        2,
        LinkSettingError::DuplicateListen(LinkRank(1)),
        SAME_PORT,
    );
}

#[test]
fn the_two_null_addresses_take_the_same_port() {
    refused_list(
        &[
            (NODE_B, "[::]:7400", "[::1]:7501"),
            (NODE_C, "0.0.0.0:7400", "127.0.0.1:7502"),
        ],
        2,
        LinkSettingError::DuplicateListen(LinkRank(1)),
        SAME_PORT,
    );
}

#[test]
fn the_third_link_is_compared_with_the_second() {
    refused_list(
        &[
            FIRST,
            (NODE_C, "127.0.0.1:7401", "127.0.0.1:7502"),
            (NODE_D, "127.0.0.1:7401", "127.0.0.1:7503"),
        ],
        3,
        LinkSettingError::DuplicateListen(LinkRank(2)),
        "`link.listen` : même port que celui du lien 2 ; un port d'écoute par voisin, une adresse \
         nulle prenant toutes celles de la machine",
    );
}

#[test]
fn a_fault_of_one_listed_link_names_its_rank() {
    refused_list(
        &[FIRST, (NODE_C, "127.0.0.1", "127.0.0.1:7502")],
        2,
        LinkSettingError::Address("link.listen"),
        "`link.listen` : une adresse `IP:port` est attendue",
    );
}

#[test]
fn an_empty_list_of_links_is_refused() {
    let (dir, text) = node_a();
    let without = &text[..text.find("[link]").expect("section")];
    let empty = format!("link = []\n{without}");
    let refused = refused_setting(&dir, &empty);
    assert_eq!(refused, LinkSettingError::NoLink);
    assert_eq!(
        refused.to_string(),
        "`[[link]]` : aucun lien, il en faut au moins un"
    );
}

#[test]
fn a_link_that_is_neither_a_table_nor_a_list_says_what_is_expected() {
    let (dir, text) = node_a();
    let without = &text[..text.find("[link]").expect("section")];
    let shown = refusal(&dir, &format!("link = 424242\n{without}")).to_string();
    let expected = "invalid type, expected une table [link] ou des tables [[link]]";
    assert!(shown.contains(expected), "{shown}");
    assert!(!shown.contains("424242"), "{shown}");
}

/// Trois liens ; `line` est ajoutée au lien `rank`, à la place de son `remote` si `replaces`.
/// Le refus de TOML doit dire la ligne, le rang et `fault`, sans la valeur.
fn refused_by_toml(rank: usize, line: &str, replaces: bool, fault: &str) {
    let (dir, text) = node_a();
    let list = listed(
        &text,
        &[
            FIRST,
            (NODE_C, "127.0.0.1:7401", "127.0.0.1:7502"),
            (NODE_D, "127.0.0.1:7402", "127.0.0.1:7503"),
        ],
    );
    let remote = format!("remote = \"127.0.0.1:{}\"\n", 7500 + rank);
    let with = if replaces {
        format!("{line}\n")
    } else {
        format!("{remote}{line}\n")
    };
    let faulty = changed(&list, &remote, &with);
    let at = faulty.find(line).expect("ligne");
    let number = 1 + faulty[..at].matches('\n').count();
    let shown = refusal(&dir, &faulty).to_string();
    let start = format!("configuration refusée, ligne {number} : lien {rank} : {fault}");
    assert!(shown.starts_with(&start), "{shown}");
    assert!(!shown.contains("424242"), "{shown}");
}

#[test]
fn an_unknown_key_in_the_first_link_names_it() {
    refused_by_toml(1, "surplus = 424242", false, "unknown field `surplus`");
}

#[test]
fn an_unknown_key_in_the_second_link_names_it() {
    refused_by_toml(2, "surplus = 424242", false, "unknown field `surplus`");
}

#[test]
fn an_unknown_key_in_the_last_link_names_it() {
    refused_by_toml(3, "surplus = 424242", false, "unknown field `surplus`");
}

#[test]
fn a_value_of_the_wrong_type_names_its_link_and_is_not_copied() {
    refused_by_toml(2, "remote = 424242", true, "invalid type");
}

#[test]
fn an_unknown_key_in_an_inline_list_names_its_link() {
    let (dir, text) = node_a();
    let without = &text[..text.find("[link]").expect("section")];
    let inline = format!("link = [{{}}, {{ surplus = 1 }}]\n{without}");
    let shown = refusal(&dir, &inline).to_string();
    assert!(
        shown.contains("lien 2 : unknown field `surplus`"),
        "{shown}"
    );
}

#[test]
fn an_unknown_key_in_a_single_table_has_no_rank() {
    let (dir, text) = node_a();
    let single = changed(&text, "[link]", "[link]\nsurplus = 1");
    let shown = refusal(&dir, &single).to_string();
    assert!(shown.contains("surplus"), "{shown}");
    assert!(!shown.contains("lien "), "{shown}");
}

/// Une faute hors de la liste, avant elle ou après elle, n'est attribuée à aucun lien.
fn refused_without_rank(text: &str, unknown: &str) {
    let (dir, _) = node_a();
    let shown = refusal(&dir, text).to_string();
    let fault = format!("unknown field `{unknown}`");
    assert!(shown.contains(&fault), "{shown}");
    assert!(!shown.contains("lien "), "{shown}");
}

/// La configuration de `a`, à deux liens écrits en liste.
fn two_listed() -> String {
    let (_, text) = node_a();
    listed(
        &text,
        &[FIRST, (NODE_C, "127.0.0.1:7401", "127.0.0.1:7502")],
    )
}

#[test]
fn an_unknown_key_written_before_the_list_has_no_rank() {
    refused_without_rank(&format!("surplus = 1\n{}", two_listed()), "surplus");
}

#[test]
fn an_unknown_key_of_a_table_written_after_the_list_has_no_rank() {
    refused_without_rank(&format!("{}[cot2]\nsurplus = 1\n", two_listed()), "cot2");
}

#[test]
fn an_unknown_key_of_a_known_table_after_the_list_has_no_rank() {
    let text = two_listed();
    let cell = "[cot]\ncell = \"c1\"\n";
    let moved = changed(&text, cell, "");
    refused_without_rank(&format!("{moved}{cell}surplus = 1\n"), "surplus");
}
