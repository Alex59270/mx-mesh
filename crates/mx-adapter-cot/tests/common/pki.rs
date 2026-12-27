//! Autorités, certificats et clés créés à l'exécution : rien n'est enregistré dans le dépôt.

use std::sync::atomic::{AtomicUsize, Ordering};

use rcgen::{
    date_time_ymd, BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

/// Nom que portent les certificats serveur.
pub(crate) const SERVER_NAME: &str = "tak.test";

/// Un bloc PEM de libellé `label`.
pub(crate) fn pem(label: &str, der: &[u8]) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in der.chunks(3) {
        let mut group = [0_u8; 4];
        group[1..=chunk.len()].copy_from_slice(chunk);
        let bits = u32::from_be_bytes(group);
        for index in 0..4 {
            if index <= chunk.len() {
                let value = (bits >> (18 - 6 * index)) & 63;
                text.push(char::from(
                    ALPHABET[usize::try_from(value).expect("6 bits")],
                ));
            } else {
                text.push('=');
            }
        }
    }
    let mut block = format!("-----BEGIN {label}-----\n");
    for line in text.as_bytes().chunks(64) {
        block.push_str(std::str::from_utf8(line).expect("ASCII"));
        block.push('\n');
    }
    block.push_str(&format!("-----END {label}-----\n"));
    block.into_bytes()
}

/// Certificat d'une feuille et sa clé.
pub(crate) struct Leaf {
    pub(crate) der: CertificateDer<'static>,
    key: Vec<u8>,
}

impl Leaf {
    pub(crate) fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key.clone()))
    }

    pub(crate) fn cert_pem(&self) -> Vec<u8> {
        pem("CERTIFICATE", &self.der)
    }

    pub(crate) fn key_pem(&self) -> Vec<u8> {
        pem("PRIVATE KEY", &self.key)
    }
}

pub(crate) struct Authority {
    pub(crate) der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
}

impl Authority {
    pub(crate) fn new() -> Self {
        let key = KeyPair::generate().expect("clé");
        let mut params = CertificateParams::new(Vec::new()).expect("paramètres");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        // Deux autorités de même nom ne se distingueraient que par leur signature.
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("autorité {}", COUNT.fetch_add(1, Ordering::Relaxed));
        params.distinguished_name.push(DnType::CommonName, name);
        let der = params.self_signed(&key).expect("autorité").der().clone();
        Self {
            der,
            issuer: Issuer::new(params, key),
        }
    }

    pub(crate) fn cert_pem(&self) -> Vec<u8> {
        pem("CERTIFICATE", &self.der)
    }

    fn sign(&self, params: CertificateParams) -> Leaf {
        let key = KeyPair::generate().expect("clé");
        let certificate = params.signed_by(&key, &self.issuer).expect("certificat");
        Leaf {
            der: certificate.der().clone(),
            key: key.serialize_der(),
        }
    }

    /// Certificat serveur de [`SERVER_NAME`].
    pub(crate) fn server(&self) -> Leaf {
        self.sign(server_params(SERVER_NAME))
    }

    pub(crate) fn server_named(&self, name: &str) -> Leaf {
        self.sign(server_params(name))
    }

    pub(crate) fn expired_server(&self) -> Leaf {
        let mut params = server_params(SERVER_NAME);
        params.not_before = date_time_ymd(2000, 1, 1);
        params.not_after = date_time_ymd(2001, 1, 1);
        self.sign(params)
    }

    pub(crate) fn future_server(&self) -> Leaf {
        let mut params = server_params(SERVER_NAME);
        params.not_before = date_time_ymd(3000, 1, 1);
        params.not_after = date_time_ymd(3001, 1, 1);
        self.sign(params)
    }

    pub(crate) fn client(&self) -> Leaf {
        let mut params = CertificateParams::new(Vec::new()).expect("paramètres");
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        self.sign(params)
    }
}

fn server_params(name: &str) -> CertificateParams {
    let mut params = CertificateParams::new(vec![name.to_owned()]).expect("nom");
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params
}
