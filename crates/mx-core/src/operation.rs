use crate::{CodecError, DataClass, Hlc, OpId, Operation, Priority, PublicKey, Value};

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

    /// Décode une opération donnée sous sa forme canonique, et sous aucune autre.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`], et [`CodecError::Malformed`] si la valeur lue n'a pas la
    /// forme d'une opération.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let Value::Array(fields) = Value::decode(bytes)? else {
            return Err(CodecError::Malformed);
        };
        let Ok(
            [Value::Unsigned(version), Value::Text(id), Value::Array(parents), Value::Unsigned(hlc), Value::Bytes(author), Value::Unsigned(class), Value::Unsigned(priority), Value::Bytes(payload)],
        ) = <[Value; 8]>::try_from(fields)
        else {
            return Err(CodecError::Malformed);
        };
        let parents = parents
            .into_iter()
            .map(|parent| match parent {
                Value::Bytes(bytes) => hash(bytes).map(OpId),
                _ => Err(CodecError::Malformed),
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            version: u8::try_from(version).map_err(|_| CodecError::Malformed)?,
            id: id.parse().map_err(|_| CodecError::Malformed)?,
            parents,
            hlc: Hlc::from_raw(hlc),
            author: PublicKey(hash(author)?),
            class: u8::try_from(class)
                .ok()
                .and_then(|code| DataClass::try_from(code).ok())
                .ok_or(CodecError::Malformed)?,
            priority: u8::try_from(priority)
                .ok()
                .and_then(|code| Priority::try_from(code).ok())
                .ok_or(CodecError::Malformed)?,
            payload,
        })
    }
}

fn hash(bytes: Vec<u8>) -> Result<[u8; 32], CodecError> {
    bytes.try_into().map_err(|_| CodecError::Malformed)
}
