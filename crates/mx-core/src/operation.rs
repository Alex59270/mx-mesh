use crate::{CodecError, DataClass, Hlc, OpId, Operation, Priority, PublicKey, Value};

impl Operation {
    /// Forme canonique : tableau CBOR de 8 éléments, dans l'ordre des champs.
    ///
    /// # Errors
    ///
    /// [`CodecError::UnsupportedVersion`] si la version n'est pas 1 ;
    /// [`CodecError::ClassMismatch`] si `class` n'est pas celle du nom ;
    /// [`CodecError::UnsortedParents`] si les parents ne sont pas en octets strictement
    /// croissants ; [`CodecError::ObservationWithParents`] pour une `obs` à parents.
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        self.check()?;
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

    /// Décode une opération donnée sous sa forme canonique, et sous aucune autre. La version
    /// est jugée avant la forme des champs qui la suivent.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`] et de [`encode`](Operation::encode) ;
    /// [`CodecError::Malformed`] si la valeur lue n'a pas la forme d'une opération ;
    /// [`CodecError::Name`], [`CodecError::UnknownClassCode`] ou
    /// [`CodecError::UnknownPriorityCode`] pour un nom ou un code refusé.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let Value::Array(fields) = Value::decode(bytes)? else {
            return Err(CodecError::Malformed);
        };
        match fields.first() {
            Some(&Value::Unsigned(version)) => check_version(version)?,
            _ => return Err(CodecError::Malformed),
        }
        let Ok(
            [_, Value::Text(id), Value::Array(parents), Value::Unsigned(hlc), Value::Bytes(author), Value::Unsigned(class), Value::Unsigned(priority), Value::Bytes(payload)],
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
        let op = Self {
            version: VERSION,
            id: id.parse()?,
            parents,
            hlc: Hlc::from_raw(hlc),
            author: PublicKey(hash(author)?),
            class: u8::try_from(class)
                .ok()
                .and_then(|code| DataClass::try_from(code).ok())
                .ok_or(CodecError::UnknownClassCode(class))?,
            priority: u8::try_from(priority)
                .ok()
                .and_then(|code| Priority::try_from(code).ok())
                .ok_or(CodecError::UnknownPriorityCode(priority))?,
            payload,
        };
        op.check()?;
        Ok(op)
    }

    /// Les règles qui lient les champs entre eux, que les types ne portent pas.
    fn check(&self) -> Result<(), CodecError> {
        check_version(self.version.into())?;
        if self.class != self.id.class() {
            return Err(CodecError::ClassMismatch {
                field: self.class,
                name: self.id.class(),
            });
        }
        if !self.parents.iter().is_sorted_by(|a, b| a < b) {
            return Err(CodecError::UnsortedParents);
        }
        if self.class == DataClass::Obs && !self.parents.is_empty() {
            return Err(CodecError::ObservationWithParents);
        }
        Ok(())
    }
}

const VERSION: u8 = 1;

fn check_version(version: u64) -> Result<(), CodecError> {
    if version != u64::from(VERSION) {
        return Err(CodecError::UnsupportedVersion(version));
    }
    Ok(())
}

fn hash(bytes: Vec<u8>) -> Result<[u8; 32], CodecError> {
    bytes.try_into().map_err(|_| CodecError::Malformed)
}
