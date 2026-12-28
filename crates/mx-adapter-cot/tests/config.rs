//! La configuration du client : tout ce qui est faux est refusé à la construction.

#[expect(dead_code, reason = "certificats partagés avec `tls`")]
#[path = "common/pki.rs"]
mod pki;

use std::time::Duration;

use mx_adapter_cot::{
    ClientIdentity, ConfigError, ConnectionId, CotAdapter, CotClientConfig, CotLimits, EntityArea,
};
use mx_core::UnixMillis;
use mx_store_mem::MemStore;
use pki::{pem, Authority, SERVER_NAME};

fn config(
    address: &str,
    name: &str,
    authorities: &[u8],
    identity: Option<ClientIdentity<'_>>,
) -> Result<CotClientConfig, ConfigError> {
    let connection = ConnectionId::new("tak").expect("connexion");
    CotClientConfig::new(address, name, authorities, identity, connection)
}

fn refusal(address: &str, name: &str, authorities: &[u8]) -> Option<ConfigError> {
    config(address, name, authorities, None).err()
}

fn identity_refusal(certificates: &[u8], key: &[u8]) -> Option<ConfigError> {
    let identity = ClientIdentity { certificates, key };
    let authorities = Authority::new().cert_pem();
    config("tak.test:8089", SERVER_NAME, &authorities, Some(identity)).err()
}

#[test]
fn a_complete_configuration_is_accepted() {
    let authority = Authority::new();
    let authorities = authority.cert_pem();
    for address in ["tak.test:8089", "127.0.0.1:1", "[::1]:65535"] {
        assert_eq!(
            refusal(address, SERVER_NAME, &authorities),
            None,
            "{address}"
        );
    }
    let client = authority.client();
    let (certificates, key) = (client.cert_pem(), client.key_pem());
    assert_eq!(identity_refusal(&certificates, &key), None);
}

#[test]
fn an_address_without_host_or_port_is_refused() {
    let authorities = Authority::new().cert_pem();
    for address in [
        "",
        "tak.test",
        ":8089",
        "tak.test:",
        "tak.test:0",
        "tak.test:65536",
    ] {
        assert_eq!(
            refusal(address, SERVER_NAME, &authorities),
            Some(ConfigError::Address),
            "{address:?}"
        );
    }
}

#[test]
fn an_invalid_server_name_is_refused() {
    let authorities = Authority::new().cert_pem();
    for name in ["", "tak test", "tak.test:8089"] {
        assert_eq!(
            refusal("tak.test:8089", name, &authorities),
            Some(ConfigError::ServerName),
            "{name:?}"
        );
    }
}

#[test]
fn an_empty_or_unreadable_list_of_authorities_is_refused() {
    let key_only = Authority::new().server().key_pem();
    for authorities in [&b""[..], b"pas du PEM", &key_only] {
        assert_eq!(
            refusal("tak.test:8089", SERVER_NAME, authorities),
            Some(ConfigError::NoAuthority)
        );
    }
    for authorities in [
        pem("CERTIFICATE", b"pas un certificat"),
        b"-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n".to_vec(),
        b"-----BEGIN CERTIFICATE-----\n".to_vec(),
    ] {
        assert_eq!(
            refusal("tak.test:8089", SERVER_NAME, &authorities),
            Some(ConfigError::Authority)
        );
    }
}

#[test]
fn a_client_certificate_that_cannot_be_read_is_refused() {
    let key = Authority::new().client().key_pem();
    for certificates in [
        &b""[..],
        b"-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n",
    ] {
        assert_eq!(
            identity_refusal(certificates, &key),
            Some(ConfigError::ClientCertificate)
        );
    }
}

#[test]
fn an_encrypted_key_is_refused_with_its_own_error() {
    let certificates = Authority::new().client().cert_pem();
    let pkcs8 = pem("ENCRYPTED PRIVATE KEY", b"secret");
    let legacy = b"-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\n\
                   DEK-Info: AES-256-CBC,00\n\nAAAA\n-----END RSA PRIVATE KEY-----\n";
    for key in [&pkcs8[..], legacy] {
        assert_eq!(
            identity_refusal(&certificates, key),
            Some(ConfigError::EncryptedKey)
        );
    }
}

#[test]
fn an_unreadable_or_foreign_key_is_refused() {
    let authority = Authority::new();
    let certificates = authority.client().cert_pem();
    let foreign = authority.client().key_pem();
    for key in [&b""[..], &pem("PRIVATE KEY", b"pas une clef"), &foreign] {
        assert_eq!(
            identity_refusal(&certificates, key),
            Some(ConfigError::ClientKey)
        );
    }
}

#[test]
fn no_error_and_no_debug_shows_a_key_or_a_certificate() {
    let authority = Authority::new();
    let client = authority.client();
    let (certificates, key) = (client.cert_pem(), client.key_pem());
    let identity = ClientIdentity {
        certificates: &certificates,
        key: &key,
    };
    let secret = b"-----BEGIN PRIVATE KEY-----\nSECRETSECRET\n";
    let error = identity_refusal(&certificates, secret).expect("refus");
    let debugged = format!(
        "{identity:?} {:?} {error:?} {error}",
        config(
            "tak.test:8089",
            SERVER_NAME,
            &authority.cert_pem(),
            Some(identity)
        )
        .expect("configuration")
    );
    assert!(debugged.contains("tak.test:8089"), "{debugged}");
    assert!(debugged.len() < 300, "{debugged}");
    // Ni le texte PEM ni ses octets écrits en liste.
    for leak in ["SECRET", "BEGIN", "[45, 45"] {
        assert!(!debugged.contains(leak), "{leak} : {debugged}");
    }
}

#[test]
fn the_crate_has_no_cargo_option_a_user_could_turn_on() {
    let manifest = include_str!("../Cargo.toml");
    for way in ["[features", "optional"] {
        assert!(!manifest.contains(way), "{way}");
    }
}

#[test]
fn a_zero_silence_limit_is_refused() {
    let authorities = Authority::new().cert_pem();
    let build = || config("tak.test:8089", SERVER_NAME, &authorities, None).expect("base");
    assert_eq!(
        build().with_silence_limit(Duration::ZERO).err(),
        Some(ConfigError::ZeroSilenceLimit)
    );
    assert!(build().with_silence_limit(Duration::from_nanos(1)).is_ok());
}

#[test]
fn a_presentation_name_of_1_to_64_bytes_is_accepted() {
    let authorities = Authority::new().cert_pem();
    for name in [
        "a".to_owned(),
        "a".repeat(64),
        "é".repeat(32),
        "mx <&\"'> 1".to_owned(),
    ] {
        let base = config("tak.test:8089", SERVER_NAME, &authorities, None).expect("base");
        assert!(base.with_presentation(&name).is_ok(), "{name:?}");
    }
}

#[test]
fn an_invalid_presentation_name_is_refused_with_its_own_error() {
    let authorities = Authority::new().cert_pem();
    for name in [
        "",
        &"a".repeat(65),
        &format!("{}a", "é".repeat(32)),
        " ",
        " \u{a0} ",
        "a\0",
        "a\tb",
        "a\nb",
        "a\u{1b}",
        "a\u{7f}",
        "a\u{85}",
        "a\u{fffe}",
        "a\u{ffff}",
    ] {
        let base = config("tak.test:8089", SERVER_NAME, &authorities, None).expect("base");
        assert_eq!(
            base.with_presentation(name).err(),
            Some(ConfigError::PresentationName),
            "{name:?}"
        );
    }
}

#[test]
fn a_publication_without_a_presentation_is_a_configuration_error() {
    let authorities = Authority::new().cert_pem();
    let build = || config("tak.test:8089", SERVER_NAME, &authorities, None).expect("base");
    let area = EntityArea::new("t1", "c42").expect("espace");
    let clock = || UnixMillis(0);
    let adapter =
        CotAdapter::new(area, clock, CotLimits::default(), &MemStore::new()).expect("adaptateur");
    assert_eq!(
        build().with_publication(adapter.output()).err(),
        Some(ConfigError::PublicationWithoutPresentation)
    );
    let presented = build().with_presentation("mx-1").expect("nom");
    assert!(presented.with_publication(adapter.output()).is_ok());
}

/// Une fonction publique de plus pourrait mener au TCP en clair : elle s'ajoute ici après
/// examen. Les implémentations de traits ne sont pas vues.
#[test]
fn only_the_expected_functions_of_the_client_are_public() {
    let sources = [
        include_str!("../src/client.rs"),
        include_str!("../src/client/config.rs"),
        include_str!("../src/client/link.rs"),
        include_str!("../src/client/presentation.rs"),
    ];
    let public: Vec<&str> = sources
        .iter()
        .flat_map(|source| source.lines())
        .filter_map(|line| {
            let mut rest = line.trim_start().strip_prefix("pub ")?;
            for modifier in ["const ", "async ", "unsafe "] {
                rest = rest.strip_prefix(modifier).unwrap_or(rest);
            }
            rest.strip_prefix("fn ")?.split(['(', '<']).next()
        })
        .collect();
    assert_eq!(
        public,
        [
            "start",
            "stop",
            "status",
            "new",
            "with_publication",
            "with_silence_limit",
            "with_presentation"
        ]
    );
}
