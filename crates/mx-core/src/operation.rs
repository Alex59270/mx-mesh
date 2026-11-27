use crate::{CodecError, Operation, Value};

impl Operation {
    /// Forme canonique : tableau CBOR de 8 éléments, dans l'ordre des champs.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::encode`].
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        let parents = self
            .parents
            .iter()
            .map(|parent| Value::Bytes(parent.0.to_vec()))
            .collect();
        Value::Array(vec![
            Value::Unsigned(self.version.into()),
            Value::Text(self.id.as_str().to_owned()),
            Value::Array(parents),
            Value::Unsigned(self.hlc.to_raw()),
            Value::Bytes(self.author.0.to_vec()),
            Value::Unsigned(self.class.code().into()),
            Value::Unsigned(self.priority.code().into()),
            Value::Bytes(self.payload.clone()),
        ])
        .encode()
    }
}
