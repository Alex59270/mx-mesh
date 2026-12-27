//! Ce qu'il faut pour joindre un serveur, vérifié à la construction.

use std::num::NonZeroU16;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};

use crate::ConnectionId;

/// Délai de silence par défaut.
const SILENCE: Duration = Duration::from_secs(5 * 60);

/// Certificat et clé du client, en PEM, pour le mTLS.
#[derive(Clone, Copy)]
pub struct ClientIdentity<'a> {
    /// La feuille d'abord, puis les intermédiaires.
    pub certificates: &'a [u8],
    /// Clé non chiffrée.
    pub key: &'a [u8],
}

impl core::fmt::Debug for ClientIdentity<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ClientIdentity").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    #[error("adresse sans hôte ou sans port de 1 à 65535")]
    Address,
    #[error("nom de serveur invalide")]
    ServerName,
    #[error("aucune autorité de certification")]
    NoAuthority,
    #[error("autorité de certification illisible")]
    Authority,
    #[error("certificat client absent ou illisible")]
    ClientCertificate,
    #[error("clé client chiffrée : à déchiffrer avant")]
    EncryptedKey,
    #[error("clé client absente, illisible ou d'un autre certificat")]
    ClientKey,
    #[error("délai de silence nul")]
    ZeroSilenceLimit,
    #[error("le fournisseur cryptographique n'offre ni TLS 1.2 ni TLS 1.3")]
    Versions,
}

/// Ce qu'il faut pour joindre un serveur CoT. Aucun champ ne permet de se passer de TLS ni de
/// vérifier le serveur.
pub struct CotClientConfig {
    pub(super) address: String,
    pub(super) server_name: ServerName<'static>,
    pub(super) tls: Arc<ClientConfig>,
    pub(super) connection: ConnectionId,
    pub(super) silence: Duration,
}

impl core::fmt::Debug for CotClientConfig {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CotClientConfig")
            .field("address", &self.address)
            .field("server_name", &self.server_name)
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

impl CotClientConfig {
    /// `address` est `hôte:port`, résolue à chaque essai. `server_name` est le nom que le
    /// certificat du serveur doit porter. Seules les autorités d'`authorities` (PEM) sont
    /// crues, jamais celles du système. `identity` sert au mTLS.
    ///
    /// `Ok` ne dit ni que l'adresse se résout, ni que le serveur répond ou acceptera
    /// `identity`, ni que les certificats sont encore valides.
    ///
    /// # Errors
    ///
    /// [`ConfigError`].
    pub fn new(
        address: &str,
        server_name: &str,
        authorities: &[u8],
        identity: Option<ClientIdentity<'_>>,
        connection: ConnectionId,
    ) -> Result<Self, ConfigError> {
        let has_host_and_port = address
            .rsplit_once(':')
            .is_some_and(|(host, port)| !host.is_empty() && port.parse::<NonZeroU16>().is_ok());
        if !has_host_and_port {
            return Err(ConfigError::Address);
        }
        let server_name =
            ServerName::try_from(server_name.to_owned()).map_err(|_| ConfigError::ServerName)?;
        let mut roots = RootCertStore::empty();
        for certificate in certificates(authorities).ok_or(ConfigError::Authority)? {
            roots.add(certificate).map_err(|_| ConfigError::Authority)?;
        }
        if roots.is_empty() {
            return Err(ConfigError::NoAuthority);
        }
        #[expect(
            deprecated,
            reason = "`ring` seul est admis ; rustls le déconseille faute d'échange post-quantique"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        // Ne peut échouer : `ring` offre des suites pour TLS 1.2 et 1.3.
        let builder = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| ConfigError::Versions)?
            .with_root_certificates(roots);
        let tls = match identity {
            None => builder.with_no_client_auth(),
            Some(identity) => {
                let chain = certificates(identity.certificates)
                    .filter(|chain| !chain.is_empty())
                    .ok_or(ConfigError::ClientCertificate)?;
                builder
                    .with_client_auth_cert(chain, private_key(identity.key)?)
                    .map_err(|_| ConfigError::ClientKey)?
            }
        };
        Ok(Self {
            address: address.to_owned(),
            server_name,
            tls: Arc::new(tls),
            connection,
            silence: SILENCE,
        })
    }

    /// Change le délai sans donnée déchiffrée au bout duquel le client se reconnecte, 5 minutes
    /// par défaut. Il ne se désactive pas.
    ///
    /// # Errors
    ///
    /// [`ConfigError::ZeroSilenceLimit`] si `limit` est nul.
    pub fn with_silence_limit(mut self, limit: Duration) -> Result<Self, ConfigError> {
        if limit.is_zero() {
            return Err(ConfigError::ZeroSilenceLimit);
        }
        self.silence = limit;
        Ok(self)
    }
}

/// Les certificats d'un texte PEM, `None` s'il est mal formé.
fn certificates(pem: &[u8]) -> Option<Vec<CertificateDer<'static>>> {
    CertificateDer::pem_slice_iter(pem)
        .collect::<Result<_, _>>()
        .ok()
}

fn private_key(pem: &[u8]) -> Result<PrivateKeyDer<'static>, ConfigError> {
    // PKCS#8 le dit dans son libellé, l'ancien format dans un en-tête.
    if pem.windows(9).any(|window| window == b"ENCRYPTED") {
        return Err(ConfigError::EncryptedKey);
    }
    PrivateKeyDer::from_pem_slice(pem).map_err(|_| ConfigError::ClientKey)
}
