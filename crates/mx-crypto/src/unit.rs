use ed25519_dalek::{Signature as DalekSignature, VerifyingKey};
use mx_core::{
    Attestation, Envelope, OpId, Operation, PublicKey, Signature, VerifiedOp, MAX_BATCH_OPS,
};
use mx_ports::Signer;

const OP_ID_CONTEXT: &str = "mx/v1/op-id";
const SIG_OP_CONTEXT: &[u8] = b"mx/v1/sig-op";

/// Identifiant d'une opération : BLAKE3 séparé par domaine de son encodage canonique.
#[must_use]
pub fn op_id(op: &Operation) -> OpId {
    OpId(blake3::derive_key(OP_ID_CONTEXT, &op.encode()))
}

fn signed_message(id: &OpId) -> Vec<u8> {
    [SIG_OP_CONTEXT, &id.0].concat()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SealError {
    #[error("l'auteur de l'opération n'est pas le signataire")]
    AuthorMismatch {
        author: PublicKey,
        signer: PublicKey,
    },
    #[error("lot de {0} opérations, hors de 1 à {MAX_BATCH_OPS}")]
    BatchSize(usize),
    #[error("deux opérations du lot ont le même OpId : {0:?}")]
    DuplicateOpId(OpId),
    #[error("position {position} hors d'un lot de {batch_size} opérations")]
    PositionOutOfBatch { position: u32, batch_size: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    #[error("l'enveloppe n'a pas la forme que cette ouverture traite")]
    UnsupportedForm,
    #[error("lot de {0} opérations, hors de 1 à {MAX_BATCH_OPS}")]
    BatchSize(usize),
    #[error("lot à plusieurs auteurs : {first:?} et {other:?}")]
    MixedAuthors { first: PublicKey, other: PublicKey },
    #[error("deux opérations du lot ont le même OpId : {0:?}")]
    DuplicateOpId(OpId),
    #[error("preuve incohérente : position {position}, lot de {batch_size}, {siblings} frères")]
    InvalidProof {
        position: u32,
        batch_size: u32,
        siblings: usize,
    },
    #[error("clé publique de l'auteur illisible : {0:?}")]
    InvalidPublicKey(PublicKey),
    #[error("clé publique d'ordre faible : {0:?}")]
    WeakPublicKey(PublicKey),
    #[error("signature invalide")]
    InvalidSignature,
}

/// Clé publique lisible et d'ordre non faible. Toute vérification de signature passe par
/// elle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsableKey(VerifyingKey);

/// Refus d'une clé publique par [`UsableKey::try_from`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("clé publique illisible : {0:?}")]
    Invalid(PublicKey),
    #[error("clé publique d'ordre faible : {0:?}")]
    Weak(PublicKey),
}

impl TryFrom<PublicKey> for UsableKey {
    type Error = KeyError;

    fn try_from(key: PublicKey) -> Result<Self, KeyError> {
        let parsed = VerifyingKey::from_bytes(&key.0).map_err(|_| KeyError::Invalid(key))?;
        if parsed.is_weak() {
            return Err(KeyError::Weak(key));
        }
        Ok(Self(parsed))
    }
}

impl From<KeyError> for OpenError {
    fn from(error: KeyError) -> Self {
        match error {
            KeyError::Invalid(key) => Self::InvalidPublicKey(key),
            KeyError::Weak(key) => Self::WeakPublicKey(key),
        }
    }
}

pub(crate) fn verify_strict(
    author: PublicKey,
    message: &[u8],
    signature: &Signature,
) -> Result<(), OpenError> {
    UsableKey::try_from(author)?
        .0
        .verify_strict(message, &DalekSignature::from_bytes(&signature.0))
        .map_err(|_| OpenError::InvalidSignature)
}

/// Scelle une opération en enveloppe de forme 0 : signature unitaire de l'`OpId`.
///
/// # Errors
///
/// [`SealError::AuthorMismatch`] si l'auteur de l'opération n'est pas la clé publique du
/// signataire.
pub fn seal(op: &Operation, signer: &impl Signer) -> Result<Envelope, SealError> {
    let signer_key = signer.public_key();
    if op.author() != signer_key {
        return Err(SealError::AuthorMismatch {
            author: op.author(),
            signer: signer_key,
        });
    }
    Ok(Envelope::Unit {
        op: op.clone(),
        signature: signer.sign(&signed_message(&op_id(op))),
    })
}

/// Ouvre une enveloppe de forme 0 : recalcule l'`OpId` et vérifie strictement la signature
/// sous la clé de l'auteur.
///
/// # Errors
///
/// [`OpenError::UnsupportedForm`] pour un lot ; [`OpenError::InvalidPublicKey`] ou
/// [`OpenError::WeakPublicKey`] si la clé de l'auteur est refusée ;
/// [`OpenError::InvalidSignature`] si la signature ne porte pas sur `"mx/v1/sig-op" ‖ OpId`.
#[must_use = "une enveloppe non ouverte n'est pas vérifiée"]
pub fn open(envelope: Envelope) -> Result<VerifiedOp, OpenError> {
    let Envelope::Unit { op, signature } = envelope else {
        return Err(OpenError::UnsupportedForm);
    };
    let id = op_id(&op);
    verify_strict(op.author(), &signed_message(&id), &signature)?;
    Ok(VerifiedOp::assume_verified(
        id,
        op,
        Attestation::Unit(signature),
    ))
}

/// Ouvre des enveloppes de forme 0 : un résultat par enveloppe, dans l'ordre d'entrée, chacun
/// celui de [`open`]. Chaque signature est vérifiée strictement, une à une : la vérification
/// groupée d'`ed25519-dalek` accepte des signatures que `verify_strict` refuse (point `R` à
/// composante de torsion).
#[must_use = "les enveloppes non ouvertes ne sont pas vérifiées"]
pub fn open_all(envelopes: Vec<Envelope>) -> Vec<Result<VerifiedOp, OpenError>> {
    envelopes.into_iter().map(open).collect()
}
