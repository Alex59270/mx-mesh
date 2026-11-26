//! Valeurs génériques et leur forme canonique (D-021).

use std::convert::Infallible;

use minicbor::data::Int;
use minicbor::encode::{Encoder, Error};

/// Valeur CBOR générique des contenus définis par mx : ni flottant ni étiquette (D-021).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Entier positif ou nul.
    Unsigned(u64),
    /// Entier strictement négatif : `Negative(n)` vaut `-1 - n`.
    Negative(u64),
    /// Suite d'octets.
    Bytes(Vec<u8>),
    /// Texte UTF-8.
    Text(String),
    /// Booléen.
    Bool(bool),
    /// `null`.
    Null,
}

impl Value {
    /// Forme canonique de la valeur.
    pub fn encode(&self) -> Vec<u8> {
        let mut encoder = Encoder::new(Vec::new());
        // L'écriture dans un `Vec` ne peut pas échouer.
        let _ = self.write(&mut encoder);
        encoder.into_writer()
    }

    fn write(&self, e: &mut Encoder<Vec<u8>>) -> Result<(), Error<Infallible>> {
        match self {
            Self::Unsigned(n) => e.u64(*n)?,
            Self::Negative(n) => e.int(negative(*n))?,
            Self::Bytes(bytes) => e.bytes(bytes)?,
            Self::Text(text) => e.str(text)?,
            Self::Bool(b) => e.bool(*b)?,
            Self::Null => e.null()?,
        };
        Ok(())
    }
}

/// L'entier `-1 - n`.
fn negative(n: u64) -> Int {
    // De -2⁶⁴ à -1 : toujours dans le domaine de `Int`.
    Int::try_from(-1 - i128::from(n)).expect("entre -2⁶⁴ et -1")
}
