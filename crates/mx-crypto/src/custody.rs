use alloc::vec::Vec;

use mx_core::{AuthorFingerprint, CustodyAck, CustodyAckError, Hlc, ParentPrefix, PublicKey};
use mx_ports::Signer;

use crate::compressed::author_fingerprint;
use crate::unit::UsableKey;

pub(crate) const SIG_CUSTODY_CONTEXT: &[u8] = b"mx/v1/sig-custody";

/// Refus de vérification d'un accusé de garde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CustodyVerifyError {
    #[error("clé du gardien refusée : {0}")]
    Key(#[from] crate::unit::KeyError),
    #[error("empreinte {claimed:?} différente de celle du gardien {actual:?}")]
    GuardianMismatch {
        claimed: AuthorFingerprint,
        actual: AuthorFingerprint,
    },
    #[error("signature de l'accusé de garde invalide")]
    InvalidSignature,
}

/// Message signé par le gardien : `"mx/v1/sig-custody" ‖ empreinte (4 o) ‖ HLC (u64
/// gros-boutiste) ‖ préfixes (16 o chacun)`.
#[must_use]
pub fn custody_ack_message(
    guardian: AuthorFingerprint,
    hlc: Hlc,
    prefixes: &[ParentPrefix],
) -> Vec<u8> {
    let mut message = Vec::new();
    message.extend_from_slice(SIG_CUSTODY_CONTEXT);
    message.extend_from_slice(&guardian.0);
    message.extend_from_slice(&hlc.to_raw().to_be_bytes());
    for prefix in prefixes {
        message.extend_from_slice(&prefix.0);
    }
    message
}

/// Signe un accusé de garde avec la clé du signataire local.
///
/// # Errors
///
/// Celles de [`CustodyAck::new`] si aucun préfixe n'est fourni ou s'il y en a plus de
/// [`mx_core::MAX_CUSTODY_PREFIXES`].
pub fn sign_custody_ack(
    hlc: Hlc,
    mut prefixes: Vec<ParentPrefix>,
    signer: &impl Signer,
) -> Result<CustodyAck, CustodyAckError> {
    mx_core::sort::sort(&mut prefixes);
    prefixes.dedup();
    let guardian = author_fingerprint(&signer.public_key());
    let message = custody_ack_message(guardian, hlc, &prefixes);
    let signature = signer.sign(&message);
    CustodyAck::new(guardian, hlc, prefixes, signature)
}

/// Vérifie strictement la signature d'un accusé de garde sous la clé du gardien.
///
/// # Errors
///
/// [`CustodyVerifyError::Key`] si la clé est refusée ; [`CustodyVerifyError::InvalidSignature`]
/// si la signature ne porte pas sur le message d'accusé de garde.
pub fn verify_custody_ack(
    guardian: &PublicKey,
    ack: &CustodyAck,
) -> Result<(), CustodyVerifyError> {
    let usable = UsableKey::try_from(*guardian)?;
    let actual = author_fingerprint(guardian);
    if actual != ack.guardian() {
        return Err(CustodyVerifyError::GuardianMismatch {
            claimed: ack.guardian(),
            actual,
        });
    }
    let message = custody_ack_message(ack.guardian(), ack.hlc(), ack.prefixes());
    usable
        .verify_strict_bytes(&message, ack.signature())
        .map_err(|()| CustodyVerifyError::InvalidSignature)
}
