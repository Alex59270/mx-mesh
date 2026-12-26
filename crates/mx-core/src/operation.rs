use alloc::borrow::ToOwned;
use alloc::vec;
use alloc::vec::Vec;

use crate::{
    CodecError, DataClass, EntityName, Hlc, OpId, Operation, OperationError, Priority, PublicKey,
    Value, MAX_PARENTS,
};

impl Operation {
    /// Construit une opération. La version est 1 et la classe celle du nom. Les parents sont
    /// triés en octets croissants et dédoublonnés.
    ///
    /// Une opération cite au plus [`MAX_PARENTS`] parents distincts. Pour fusionner plus de
    /// têtes, l'écrivain enchaîne des opérations de fusion en cascade : chacune cite au plus
    /// [`MAX_PARENTS`] têtes et devient une tête à son tour, jusqu'à ce qu'il reste au plus
    /// [`MAX_PARENTS`] têtes, que l'opération suivante cite.
    ///
    /// # Errors
    ///
    /// [`OperationError::ObservationWithParents`] pour une `obs` qui cite un parent ;
    /// [`OperationError::TooManyParents`] au-delà de [`MAX_PARENTS`] parents distincts.
    pub fn new(
        id: EntityName,
        mut parents: Vec<OpId>,
        hlc: Hlc,
        author: PublicKey,
        priority: Priority,
        payload: Vec<u8>,
    ) -> Result<Self, OperationError> {
        crate::sort::sort(&mut parents);
        parents.dedup();
        if id.class() == DataClass::Obs && !parents.is_empty() {
            return Err(OperationError::ObservationWithParents);
        }
        if parents.len() > MAX_PARENTS {
            return Err(OperationError::TooManyParents(parents.len()));
        }
        Ok(Self {
            id,
            parents,
            hlc,
            author,
            priority,
            payload,
        })
    }

    pub fn id(&self) -> &EntityName {
        &self.id
    }

    /// Têtes de la même entité au moment de l'écriture, en octets strictement
    /// croissants ; vide pour une `obs`.
    pub fn parents(&self) -> &[OpId] {
        &self.parents
    }

    pub fn hlc(&self) -> Hlc {
        self.hlc
    }

    pub fn author(&self) -> PublicKey {
        self.author
    }

    /// Classe de donnée, lue dans le nom.
    pub fn class(&self) -> DataClass {
        self.id.class()
    }

    pub fn priority(&self) -> Priority {
        self.priority
    }

    /// Contenu propre à la classe. Opaque pour une `obs` écrite par l'hôte ; sous forme
    /// canonique pour les contenus définis par mx.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// Forme canonique : tableau CBOR de 8 éléments, dans l'ordre du fil.
    pub fn encode(&self) -> Vec<u8> {
        self.to_value().bytes()
    }

    pub(crate) fn to_value(&self) -> Value {
        let parents = self
            .parents
            .iter()
            .map(|parent| Value::Bytes(parent.0.to_vec()))
            .collect();
        Value::Array(vec![
            Value::Unsigned(OPERATION_VERSION.into()),
            Value::Text(self.id.as_str().to_owned()),
            Value::Array(parents),
            Value::Unsigned(self.hlc.to_raw()),
            Value::Bytes(self.author.0.to_vec()),
            Value::Unsigned(self.class().code().into()),
            Value::Unsigned(self.priority.code().into()),
            Value::Bytes(self.payload.clone()),
        ])
    }

    /// Décode une opération donnée sous sa forme canonique, et sous aucune autre. La version
    /// est jugée avant la forme des champs qui la suivent. Ne trie jamais les parents.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`], [`CodecError::TooDeep`] venant dès deux conteneurs
    /// dépassés, avant le contrôle de la version ;
    /// [`CodecError::Malformed`] si la valeur lue n'a pas la forme d'une opération ;
    /// [`CodecError::UnsupportedVersion`], [`CodecError::ClassMismatch`],
    /// [`CodecError::UnsortedParents`], [`CodecError::TooManyParents`] ou
    /// [`CodecError::ObservationWithParents`] si une règle de l'opération est rompue ;
    /// [`CodecError::Name`], [`CodecError::UnknownClassCode`] ou
    /// [`CodecError::UnknownPriorityCode`] pour un nom ou un code refusé.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_within(bytes, OPERATION_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CodecError> {
        Self::from_value(Value::decode_within(bytes, depth)?)
    }

    pub(crate) fn from_value(value: Value) -> Result<Self, CodecError> {
        let Value::Array(fields) = value else {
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
            .collect::<Result<Vec<_>, _>>()?;
        let id: EntityName = id.parse()?;
        let class = u8::try_from(class)
            .ok()
            .and_then(|code| DataClass::try_from(code).ok())
            .ok_or(CodecError::UnknownClassCode(class))?;
        let priority = u8::try_from(priority)
            .ok()
            .and_then(|code| Priority::try_from(code).ok())
            .ok_or(CodecError::UnknownPriorityCode(priority))?;
        let author = PublicKey(hash(author)?);
        if class != id.class() {
            return Err(CodecError::ClassMismatch {
                field: class,
                name: id.class(),
            });
        }
        if class == DataClass::Obs && !parents.is_empty() {
            return Err(CodecError::ObservationWithParents);
        }
        if parents.len() > MAX_PARENTS {
            return Err(CodecError::TooManyParents(parents.len()));
        }
        if !parents.is_sorted_by(|a, b| a < b) {
            return Err(CodecError::UnsortedParents);
        }
        Ok(Self {
            id,
            parents,
            hlc: Hlc::from_raw(hlc),
            author,
            priority,
            payload,
        })
    }
}

const OPERATION_VERSION: u8 = 1;

/// L'opération, puis le tableau de ses parents ; tous les autres champs sont des scalaires.
const OPERATION_DEPTH: usize = 2;

fn check_version(version: u64) -> Result<(), CodecError> {
    if version != u64::from(OPERATION_VERSION) {
        return Err(CodecError::UnsupportedVersion(version));
    }
    Ok(())
}

pub(crate) fn hash(bytes: Vec<u8>) -> Result<[u8; 32], CodecError> {
    bytes.try_into().map_err(|_| CodecError::Malformed)
}
