//! QUIC : les certificats exigés, et ce que devient un datagramme perdu.

mod common;
#[path = "common/relay.rs"]
mod relay;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use common::certs::{file, Authority};
use common::*;
use mx_ports::Transport;
use mx_transport_zenoh::{
    Credential, LinkConfig, OpenError, Protocol, QuicCredentials, ZenohTransport,
};

/// Pendant 4 s, les deux bouts émettent : rien ne doit passer.
fn nothing_crosses(listener: &mut ZenohTransport, dialer: &mut ZenohTransport) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        send(dialer, b"refusee".to_vec());
        send(listener, b"refusee".to_vec());
        thread::sleep(Duration::from_millis(50));
        assert_eq!(listener.poll_recv(), None);
        assert_eq!(dialer.poll_recv(), None);
    }
}

/// Les réglages des deux bouts d'un lien qui ne doit pas s'ouvrir : le port n'est pas réservé.
fn quic_ends(listener: &QuicCredentials, dialer: &QuicCredentials) -> [LinkConfig; 2] {
    quic_ends_at(free_address_for(Protocol::Quic), listener, dialer)
}

fn quic_ends_at(
    address: SocketAddr,
    listener: &QuicCredentials,
    dialer: &QuicCredentials,
) -> [LinkConfig; 2] {
    let mut links = ends(Protocol::Quic, address, address);
    links[0].credentials = listener.clone();
    links[1].credentials = dialer.clone();
    links
}

/// Les deux bouts ouverts, celui qui écoute sur un port libre.
fn quic_pair(
    listener: &QuicCredentials,
    dialer: &QuicCredentials,
) -> (ZenohTransport, ZenohTransport) {
    let (_, listener, dialing) = listen(Protocol::Quic, |address| {
        let [listening, dialing] = quic_ends_at(address, listener, dialer);
        (listening, dialing)
    });
    (listener, open(dialing))
}

#[test]
fn a_certificate_of_another_authority_opens_no_session() {
    let (mut listener, mut dialer) = quic_pair(
        &Authority::new().issue("127.0.0.1", 4000),
        &Authority::new().trusted(),
    );
    nothing_crosses(&mut listener, &mut dialer);
}

#[test]
fn a_certificate_of_another_authority_opens_no_session_on_ipv6() {
    let (mut listener, dialing) = on_free_port_at(
        Ipv6Addr::LOCALHOST.into(),
        Protocol::Quic,
        |address| {
            quic_ends_at(
                address,
                &Authority::new().issue("::1", 4000),
                &Authority::new().trusted(),
            )
        },
        |_, [listening, dialing]| try_open(listening).map(|listener| (listener, dialing)),
    );
    let mut dialer = open(dialing);
    nothing_crosses(&mut listener, &mut dialer);
}

/// Le même bout qui joint passe dès que le voisin présente un bon certificat : seul le
/// certificat le retenait.
fn refused_then_accepted(bad_name: &str, bad_end: i32) {
    refused_then_accepted_at(Ipv4Addr::LOCALHOST.into(), bad_name, bad_end);
}

fn refused_then_accepted_at(ip: IpAddr, bad_name: &str, bad_end: i32) {
    let authority = Authority::new();
    let (address, mut listening, mut listener, dialing) = on_free_port_at(
        ip,
        Protocol::Quic,
        |address| {
            quic_ends_at(
                address,
                &authority.issue(bad_name, bad_end),
                &authority.trusted(),
            )
        },
        |address, [listening, dialing]| {
            try_open(listening.clone()).map(|listener| (address, listening, listener, dialing))
        },
    );
    let mut dialer = open(dialing);
    nothing_crosses(&mut listener, &mut dialer);
    drop(listener);
    listening.credentials = authority.issue(&address.ip().to_string(), 4000);
    // Exception à `on_free_port` : Zenoh lie lui-même le port, le test ne peut pas le tenir
    // jusqu'à la réouverture, et le bout qui joint, déjà réglé sur lui, interdit d'en changer.
    let mut listener = until("le port d'écoute rendu", || {
        ZenohTransport::open(listening.clone()).ok()
    });
    exchange(&mut dialer, &mut listener, b"aller");
}

#[test]
fn a_certificate_for_another_address_opens_no_session() {
    refused_then_accepted("127.0.0.2", 4000);
}

#[test]
fn a_certificate_for_a_name_but_not_the_joined_address_opens_no_session() {
    refused_then_accepted("localhost", 4000);
}

#[test]
fn a_certificate_for_another_ipv6_address_opens_no_session() {
    refused_then_accepted_at(Ipv6Addr::LOCALHOST.into(), "::2", 4000);
}

#[test]
fn an_expired_certificate_opens_no_session() {
    refused_then_accepted("127.0.0.1", 2001);
}

/// `open` ne contrôle que les en-têtes PEM et le type des blocs ; Zenoh n'analyse le certificat de
/// l'autorité qu'à la connexion, et son refus reste muet.
#[test]
fn an_authority_block_that_holds_no_certificate_never_joins_and_says_nothing() {
    let authority = Authority::new();
    let listening = authority.issue("127.0.0.1", 4000);
    let mut wrong = QuicCredentials::default();
    wrong.authority = Some(file(
        "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n",
    ));
    let (mut listener, mut dialer) = quic_pair(&listening, &wrong);
    nothing_crosses(&mut listener, &mut dialer);
    assert_eq!(dialer.stats(), Default::default());
}

#[test]
fn a_key_that_does_not_match_the_certificate_does_not_open() {
    let authority = Authority::new();
    let mut credentials = authority.issue("127.0.0.1", 4000);
    credentials.private_key = authority.issue("127.0.0.1", 4000).private_key;
    let [listening, _] = quic_ends(&credentials, &authority.trusted());
    let refused = ZenohTransport::open(listening);
    assert!(matches!(refused, Err(OpenError::Session)), "{refused:?}");
}

#[test]
fn a_missing_or_unreadable_file_is_refused_at_open_and_named() {
    let authority = Authority::new();
    let complete = [authority.issue("127.0.0.1", 4000), authority.trusted()];
    for (end, element) in [
        (0, Credential::Certificate),
        (0, Credential::PrivateKey),
        (1, Credential::Authority),
    ] {
        let spoiled = |path| {
            let mut links = quic_ends(&complete[0], &complete[1]);
            let credentials = &mut links[end].credentials;
            match element {
                Credential::Certificate => credentials.certificate = path,
                Credential::PrivateKey => credentials.private_key = path,
                _ => credentials.authority = path,
            }
            let [listening, dialing] = links;
            ZenohTransport::open(if end == 0 { listening } else { dialing })
        };
        let refused = spoiled(None);
        assert!(
            matches!(refused, Err(OpenError::MissingCredential(got)) if got == element),
            "{element:?} : {refused:?}"
        );
        for path in [
            PathBuf::from("/nulle/part.pem"),
            file(""),
            file("pas un PEM, mais assez long pour la recherche du bloc"),
        ] {
            let refused = spoiled(Some(path));
            assert!(
                matches!(&refused, Err(OpenError::UnreadableCredential { element: got, .. }) if *got == element),
                "{element:?} : {refused:?}"
            );
        }
    }
}

#[test]
fn neither_debug_nor_the_error_shows_a_path() {
    let secret = file("secret");
    let mut link = ends(
        Protocol::Quic,
        free_address_for(Protocol::Quic),
        free_address_for(Protocol::Quic),
    );
    link[0].credentials.private_key = Some(secret.clone());
    let name = secret
        .file_name()
        .and_then(|name| name.to_str())
        .expect("nom");
    let shown = format!("{:?}", link[0]);
    assert!(!shown.contains(name), "{shown}");
    assert!(shown.contains("private_key: Some"), "{shown}");
    let error = ZenohTransport::open(link[0].clone()).expect_err("pas un PEM");
    let shown = format!("{error:?} {error}");
    assert!(
        !shown.contains(name) && !shown.contains("secret"),
        "{shown}"
    );
}

/// Le relais retient tout datagramme de plus de 500 o : la grande trame et ses réémissions. La
/// petite, émise après elle, passe le relais mais reste derrière elle chez le destinataire.
#[test]
fn a_lost_quic_datagram_is_sent_again_and_holds_the_next_frame() {
    let holding = Arc::new(AtomicBool::new(false));
    let lost = Arc::new(AtomicUsize::new(0));
    let passed = Arc::new(AtomicUsize::new(0));
    let (_, mut listener, dialing) = listen(Protocol::Quic, |address| {
        let (hold, count_lost, count_passed) =
            (Arc::clone(&holding), Arc::clone(&lost), Arc::clone(&passed));
        let front = relay::udp(address, move |way, datagram| {
            if way != relay::Way::Up || !hold.load(Ordering::SeqCst) {
                return true;
            }
            let large = datagram.len() > 500;
            let counter = if large { &count_lost } else { &count_passed };
            counter.fetch_add(1, Ordering::SeqCst);
            !large
        });
        let [listening, dialing] = ends(Protocol::Quic, address, front);
        (listening, dialing)
    });
    let mut dialer = open(dialing);
    exchange(&mut dialer, &mut listener, b"pret");
    thread::sleep(Duration::from_millis(300));
    while listener.poll_recv().is_some() {}

    let (large, small) = (vec![1; 900], vec![2; 100]);
    holding.store(true, Ordering::SeqCst);
    send(&mut dialer, large.clone());
    until("la grande trame perdue", || {
        (lost.load(Ordering::SeqCst) > 0).then_some(())
    });
    let before = passed.load(Ordering::SeqCst);
    send(&mut dialer, small.clone());
    thread::sleep(Duration::from_secs(1));
    assert!(
        passed.load(Ordering::SeqCst) > before,
        "la petite est partie"
    );
    assert_eq!(listener.poll_recv(), None, "elle attend la grande");
    holding.store(false, Ordering::SeqCst);

    let mut got = Vec::new();
    until("les deux trames", || {
        got.extend(std::iter::from_fn(|| listener.poll_recv()).map(|(_, f)| f.bytes));
        (got.len() >= 2).then_some(())
    });
    assert_eq!(got, [large, small]);
}

/// Zenoh annonce chaque abonnement une fois ; ici QUIC réémet. On perd tour à tour l'un des
/// premiers datagrammes chiffrés après la poignée de main, dans chaque sens : aucun sens ne reste
/// sourd.
#[test]
fn a_lost_datagram_leaves_no_direction_deaf_over_quic() {
    for way in [relay::Way::Up, relay::Way::Down] {
        for nth in 0..6 {
            let lost = Arc::new(AtomicBool::new(false));
            let (_, mut listener, dialing) = listen(Protocol::Quic, |address| {
                let flag = Arc::clone(&lost);
                let mut short = 0;
                let front = relay::udp(address, move |seen, datagram| {
                    // En-tête court : bit de poids fort nul.
                    if seen != way || datagram.first().is_none_or(|first| first & 0x80 != 0) {
                        return true;
                    }
                    short += 1;
                    if short == nth + 1 {
                        flag.store(true, Ordering::SeqCst);
                        return false;
                    }
                    true
                });
                let [listening, dialing] = ends(Protocol::Quic, address, front);
                (listening, dialing)
            });
            let mut dialer = open(dialing);
            exchange(&mut dialer, &mut listener, b"aller");
            exchange(&mut listener, &mut dialer, b"retour");
            assert!(lost.load(Ordering::SeqCst), "{way:?} {nth} : rien perdu");
        }
    }
}

/// QUIC exige des datagrammes de 1 200 o : un MTU déclaré plus petit ouvre le lien, qui ne joint
/// jamais un voisin derrière un chemin aussi étroit.
#[test]
fn quic_needs_datagrams_of_1200_bytes_whatever_the_declared_mtu() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let (_, mut listener, dialing) = listen(Protocol::Quic, |address| {
        let count = Arc::clone(&dropped);
        let front = relay::udp(address, move |_, datagram| {
            let fits = datagram.len() < 1_200;
            if !fits {
                count.fetch_add(1, Ordering::SeqCst);
            }
            fits
        });
        let [mut listening, mut dialing] = ends(Protocol::Quic, address, front);
        listening.mtu = Some(mx_transport_zenoh::Mtu(286));
        dialing.mtu = Some(mx_transport_zenoh::Mtu(286));
        (listening, dialing)
    });
    let mut dialer = open(dialing);
    nothing_crosses(&mut listener, &mut dialer);
    assert!(dropped.load(Ordering::SeqCst) > 0);
}

/// Zenoh ne sait pas vérifier un nom suivi d'une zone : le lien ne joindrait jamais.
#[test]
fn a_zoned_ipv6_address_is_refused_over_quic_and_the_error_says_why() {
    let address: SocketAddr = "[fe80::1%2]:9".parse().expect("adresse");
    let [_, dialing] = ends(Protocol::Quic, address, address);
    let refused = ZenohTransport::open(dialing);
    assert!(
        matches!(refused, Err(OpenError::ZonedAddress(got)) if got == address),
        "{refused:?}"
    );
    let shown = refused.expect_err("refus").to_string();
    assert!(shown.contains("zone"), "{shown}");
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_utf_8_is_refused() {
    use std::os::unix::ffi::OsStrExt;

    let authority = file("-----BEGIN CERTIFICATE-----");
    let name = std::ffi::OsStr::from_bytes(b"autorite-\xff.pem");
    let path = authority.with_file_name(name);
    std::fs::rename(&authority, &path).expect("renommage");
    let [_, mut dialing] = ends(
        Protocol::Quic,
        free_address_for(Protocol::Quic),
        free_address_for(Protocol::Quic),
    );
    dialing.credentials.authority = Some(path);
    let refused = ZenohTransport::open(dialing);
    assert!(
        matches!(
            &refused,
            Err(OpenError::UnreadableCredential { element: Credential::Authority, source })
                if source.kind() == std::io::ErrorKind::InvalidInput
        ),
        "{refused:?}"
    );
}

/// Copie de `path` dont le nom commence par `prefix`.
fn renamed(path: &Path, prefix: &str) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .expect("nom");
    let target = path.with_file_name(format!("{prefix}-{name}"));
    std::fs::copy(path, &target).expect("copie");
    target
}

/// Le chemin de `element` dans `credentials`.
fn path_of(credentials: &mut QuicCredentials, element: Credential) -> &mut Option<PathBuf> {
    match element {
        Credential::Certificate => &mut credentials.certificate,
        Credential::PrivateKey => &mut credentials.private_key,
        _ => &mut credentials.authority,
    }
}

/// Les trois fichiers, et le bout qui les lit : 0 écoute, 1 joint.
const FILES: [(usize, Credential); 3] = [
    (0, Credential::Certificate),
    (0, Credential::PrivateKey),
    (1, Credential::Authority),
];

/// Zenoh recopie le chemin dans une liste de réglages, qu'un de ces caractères découpe.
#[test]
fn a_path_that_zenoh_would_misread_is_refused_at_open_and_named() {
    let authority = Authority::new();
    let complete = [authority.issue("127.0.0.1", 4000), authority.trusted()];
    // Windows n'admet pas `?` dans un nom de fichier.
    let marks: &[&str] = if cfg!(windows) { &[";"] } else { &[";", "?"] };
    for (end, element) in FILES {
        for mark in marks {
            let mut links = quic_ends(&complete[0], &complete[1]);
            let path = path_of(&mut links[end].credentials, element);
            *path = path.as_deref().map(|path| renamed(path, mark));
            let refused = ZenohTransport::open(links[end].clone());
            assert!(
                matches!(&refused, Err(OpenError::UnreadableCredential { element: got, source })
                    if *got == element && source.kind() == std::io::ErrorKind::InvalidInput),
                "{element:?} {mark} : {refused:?}"
            );
        }
    }
}

#[test]
fn paths_with_spaces_accents_and_other_marks_carry_a_frame() {
    let authority = Authority::new();
    let (_, mut listener, dialing) = listen(Protocol::Quic, |address| {
        let [mut listening, mut dialing] = ends(Protocol::Quic, address, address);
        listening.credentials = authority.issue("127.0.0.1", 4000);
        dialing.credentials = authority.trusted();
        for (end, element) in FILES {
            let link = if end == 0 {
                &mut listening
            } else {
                &mut dialing
            };
            let path = path_of(&mut link.credentials, element);
            *path = path
                .as_deref()
                .map(|path| renamed(path, "clé de l'été #1=a"));
        }
        (listening, dialing)
    });
    let mut dialer = open(dialing);
    exchange(&mut dialer, &mut listener, b"aller");
}

/// U+2028 et U+2029 sont admis dans un nom de fichier, mais doivent être échappés dans le réglage
/// que lit Zenoh.
#[test]
fn a_path_with_a_line_or_paragraph_separator_carries_a_frame() {
    let authority = Authority::new();
    for separator in ["\u{2028}", "\u{2029}"] {
        let (_, mut listener, dialing) = listen(Protocol::Quic, |address| {
            let [mut listening, mut dialing] = ends(Protocol::Quic, address, address);
            listening.credentials = authority.issue("127.0.0.1", 4000);
            dialing.credentials = authority.trusted();
            for (end, element) in FILES {
                let link = if end == 0 {
                    &mut listening
                } else {
                    &mut dialing
                };
                let path = path_of(&mut link.credentials, element);
                *path = path.as_deref().map(|path| renamed(path, separator));
            }
            (listening, dialing)
        });
        let mut dialer = open(dialing);
        exchange(&mut dialer, &mut listener, b"aller");
    }
}

/// Zenoh recopie dans son journal la ligne d'en-tête qu'il ne comprend pas, clé comprise : `open`
/// refuse le fichier avant. Aucune assertion n'affiche la clé.
#[test]
fn a_key_whose_header_is_not_alone_on_its_line_is_refused_at_open() {
    let authority = Authority::new();
    let credentials = authority.issue("127.0.0.1", 4000);
    let path = credentials.private_key.as_deref().expect("clé");
    let pem = std::fs::read_to_string(path)
        .expect("lecture")
        .replace("\r\n", "\n");
    let body = pem.lines().nth(1).expect("corps");
    let one_line = pem.trim_end().replace('\n', " ");
    let (without_end, _) = one_line.split_once(" -----END").expect("fin");
    for (case, broken) in [
        one_line.clone(),
        without_end.to_owned(),
        pem.replacen('\n', "", 1),
        // Un bloc entier avant la ligne fautive ne la rachète pas.
        format!("{pem}{one_line}\n"),
    ]
    .iter()
    .enumerate()
    {
        let mut spoiled = credentials.clone();
        spoiled.private_key = Some(file(broken));
        let [listening, _] = quic_ends(&spoiled, &authority.trusted());
        let refused = ZenohTransport::open(listening);
        assert!(
            matches!(&refused, Err(OpenError::UnreadableCredential { element, .. })
                if *element == Credential::PrivateKey),
            "cas {case}"
        );
        let error = refused.expect_err("refus");
        let cause = std::error::Error::source(&error).expect("cause");
        assert!(
            !format!("{error:?} {error} {cause}").contains(body),
            "cas {case} : l'erreur montre la clé"
        );
    }
}

#[test]
fn a_file_without_a_block_of_the_expected_type_is_refused_at_open() {
    let authority = Authority::new();
    let complete = [authority.issue("127.0.0.1", 4000), authority.trusted()];
    let [certificate, key] = [&complete[0].certificate, &complete[0].private_key];
    for (end, element, other) in [
        (0, Credential::Certificate, key),
        (0, Credential::PrivateKey, certificate),
        (1, Credential::Authority, key),
    ] {
        let mut links = quic_ends(&complete[0], &complete[1]);
        path_of(&mut links[end].credentials, element).clone_from(other);
        let refused = ZenohTransport::open(links[end].clone());
        assert!(
            matches!(&refused, Err(OpenError::UnreadableCredential { element: got, .. })
                if *got == element),
            "{element:?}"
        );
    }
}

/// `rcgen` finit ses lignes par `\n` ou, sous Windows, par `\r\n` : le test impose `\r\n` partout.
#[test]
fn files_with_windows_line_endings_carry_a_frame() {
    let (_, mut listener, dialing) = listen(Protocol::Quic, |address| {
        let [mut listening, mut dialing] = ends(Protocol::Quic, address, address);
        for (end, element) in FILES {
            let link = if end == 0 {
                &mut listening
            } else {
                &mut dialing
            };
            let path = path_of(&mut link.credentials, element);
            let pem = std::fs::read_to_string(path.as_deref().expect("chemin"))
                .expect("lecture")
                .replace("\r\n", "\n");
            *path = Some(file(&pem.replace('\n', "\r\n")));
        }
        (listening, dialing)
    });
    let mut dialer = open(dialing);
    exchange(&mut dialer, &mut listener, b"aller");
}
