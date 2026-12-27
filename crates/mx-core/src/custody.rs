use alloc::vec::Vec;

use crate::{AuthorFingerprint, Hlc, ParentPrefix, Signature, Value};

/// Nombre maximal de préfixes d'`OpId` qu'un accusé de garde peut désigner.
pub const MAX_CUSTODY_PREFIXES: usize = 5;

/// Refus d'un accusé de garde mal formé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CustodyAckError {
    #[error("accusé de garde illisible ou non canonique")]
    Malformed,
    #[error("accusé de garde sans préfixe")]
    Empty,
    #[error("accusé de garde de {0} préfixes, au plus {MAX_CUSTODY_PREFIXES} permis")]
    TooMany(usize),
    #[error("préfixes non strictement croissants")]
    Unsorted,
}

/// L'accusé, puis le tableau de ses préfixes.
const CUSTODY_ACK_DEPTH: usize = 2;

/// Accusé de garde signé par un gardien : empreinte du gardien, son HLC, les préfixes des
/// opérations gardées et la signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustodyAck {
    guardian: AuthorFingerprint,
    hlc: Hlc,
    prefixes: Vec<ParentPrefix>,
    signature: Signature,
}

impl CustodyAck {
    /// Construit un accusé, en triant et dédoublonnant les préfixes.
    ///
    /// # Errors
    ///
    /// [`CustodyAckError::Empty`] sans préfixe ; [`CustodyAckError::TooMany`] au-delà de
    /// [`MAX_CUSTODY_PREFIXES`].
    pub fn new(
        guardian: AuthorFingerprint,
        hlc: Hlc,
        mut prefixes: Vec<ParentPrefix>,
        signature: Signature,
    ) -> Result<Self, CustodyAckError> {
        crate::sort::sort(&mut prefixes);
        prefixes.dedup();
        if prefixes.is_empty() {
            return Err(CustodyAckError::Empty);
        }
        if prefixes.len() > MAX_CUSTODY_PREFIXES {
            return Err(CustodyAckError::TooMany(prefixes.len()));
        }
        Ok(Self {
            guardian,
            hlc,
            prefixes,
            signature,
        })
    }

    #[must_use]
    pub fn guardian(&self) -> AuthorFingerprint {
        self.guardian
    }

    #[must_use]
    pub fn hlc(&self) -> Hlc {
        self.hlc
    }

    #[must_use]
    pub fn prefixes(&self) -> &[ParentPrefix] {
        &self.prefixes
    }

    #[must_use]
    pub fn signature(&self) -> &Signature {
        &self.signature
    }

    /// Encodage CBOR canonique de l'accusé.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let prefixes = self
            .prefixes
            .iter()
            .map(|prefix| Value::Bytes(prefix.0.to_vec()))
            .collect();
        Value::Array(alloc::vec![
            Value::Bytes(self.guardian.0.to_vec()),
            Value::Unsigned(self.hlc.to_raw()),
            Value::Array(prefixes),
            Value::Bytes(self.signature.0.to_vec()),
        ])
        .bytes()
    }

    /// Décode un accusé donné sous sa forme canonique, et sous aucune autre.
    ///
    /// # Errors
    ///
    /// [`CustodyAckError`] si les octets ne sont pas un accusé canonique valide.
    pub fn decode(bytes: &[u8]) -> Result<Self, CustodyAckError> {
        Self::decode_within(bytes, CUSTODY_ACK_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CustodyAckError> {
        let Ok(Value::Array(fields)) = Value::decode_within(bytes, depth) else {
            return Err(CustodyAckError::Malformed);
        };
        let [Value::Bytes(guardian), Value::Unsigned(hlc), Value::Array(prefixes), Value::Bytes(signature)] =
            fields.as_slice()
        else {
            return Err(CustodyAckError::Malformed);
        };
        let guardian = AuthorFingerprint(
            <[u8; 4]>::try_from(guardian.as_slice()).map_err(|_| CustodyAckError::Malformed)?,
        );
        let signature = Signature(
            <[u8; 64]>::try_from(signature.as_slice()).map_err(|_| CustodyAckError::Malformed)?,
        );
        let prefixes = prefixes
            .iter()
            .map(|prefix| match prefix {
                Value::Bytes(bytes) => <[u8; 16]>::try_from(bytes.as_slice())
                    .map(ParentPrefix)
                    .map_err(|_| CustodyAckError::Malformed),
                _ => Err(CustodyAckError::Malformed),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if prefixes.is_empty() {
            return Err(CustodyAckError::Empty);
        }
        if prefixes.len() > MAX_CUSTODY_PREFIXES {
            return Err(CustodyAckError::TooMany(prefixes.len()));
        }
        if !prefixes.is_sorted_by(|earlier, later| earlier < later) {
            return Err(CustodyAckError::Unsorted);
        }
        Ok(Self {
            guardian,
            hlc: Hlc::from_raw(*hlc),
            prefixes,
            signature,
        })
    }
}
