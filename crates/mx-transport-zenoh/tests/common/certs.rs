//! Certificats créés par le test, écrits sous le dossier temporaire de Cargo.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use mx_transport_zenoh::QuicCredentials;
use rcgen::{
    date_time_ymd, BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair,
};

/// Autorité de test.
pub(crate) struct Authority(CertifiedIssuer<'static, KeyPair>);

/// Écrit `contents` dans un fichier propre à cet appel.
pub(crate) fn file(contents: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "mx-{}-{}.pem",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, contents).expect("fichier de test");
    path
}

impl Authority {
    pub(crate) fn new() -> Self {
        let mut params = CertificateParams::new(Vec::new()).expect("autorité");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().expect("clé");
        Self(CertifiedIssuer::self_signed(params, key).expect("autorité"))
    }

    /// Ce que reçoit le bout qui joint.
    pub(crate) fn trusted(&self) -> QuicCredentials {
        let mut credentials = QuicCredentials::default();
        credentials.authority = Some(file(&self.0.pem()));
        credentials
    }

    /// Ce que reçoit le bout qui écoute : certificat de `name`, valable jusqu'au 1er janvier de
    /// l'année `end`, et sa clé.
    pub(crate) fn issue(&self, name: &str, end: i32) -> QuicCredentials {
        let mut params = CertificateParams::new(vec![name.to_owned()]).expect("nom");
        params.not_before = date_time_ymd(2000, 1, 1);
        params.not_after = date_time_ymd(end, 1, 1);
        let key = KeyPair::generate().expect("clé");
        let certificate = params.signed_by(&key, &self.0).expect("certificat");
        let mut credentials = QuicCredentials::default();
        credentials.certificate = Some(file(&certificate.pem()));
        credentials.private_key = Some(file(&key.serialize_pem()));
        credentials
    }

    /// Les réglages des deux bouts d'un lien valide vers `address`.
    pub(crate) fn ends(&self, address: SocketAddr) -> (QuicCredentials, QuicCredentials) {
        (self.issue(&address.ip().to_string(), 4000), self.trusted())
    }
}
