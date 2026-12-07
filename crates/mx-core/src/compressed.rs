use crate::{
    CodecError, DataClass, EntityName, Hlc, OpId, Operation, OperationError, Priority, PublicKey,
    Signature, Value, MAX_PARENTS,
};

const COMPRESSED_VERSION: u64 = 1;
const FORM_COMPRESSED_UNIT: u64 = 3;

/// Empreinte de 4 octets d'une clé d'auteur. Le calcul est celui de `mx-crypto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AuthorFingerprint(pub [u8; 4]);

/// Les 8 premiers octets de l'empreinte du nom complet d'une entité. Le calcul est celui de
/// `mx-crypto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShortNameId(pub [u8; 8]);

/// Nom d'entité d'une forme compressée : le nom complet, ou son identifiant court.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameRef {
    Full(EntityName),
    Short(ShortNameId),
}

/// Les 16 premiers octets de l'`OpId` d'un parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParentPrefix(pub [u8; 16]);

impl OpId {
    #[must_use]
    pub fn prefix(&self) -> ParentPrefix {
        let mut prefix = [0; 16];
        for (byte, id_byte) in prefix.iter_mut().zip(self.0) {
            *byte = id_byte;
        }
        ParentPrefix(prefix)
    }
}

/// Donne les candidats d'une référence de la forme compressée. Pur : aucune entrée-sortie,
/// et ce n'est pas un port.
///
/// Un candidat n'est jamais cru : l'ouverture le vérifie par la signature. Une liste vide dit
/// que la référence est inconnue.
pub trait Resolver {
    /// Clés enrôlées dont l'empreinte est `fingerprint`.
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey>;

    /// Noms complets connus de l'identifiant court `short`.
    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName>;

    /// `OpId` connus qui commencent par `prefix`.
    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId>;
}

/// Enveloppe unitaire sous sa forme compressée : le nom est complet ou un identifiant court,
/// chaque parent est un préfixe, l'auteur une empreinte. Rien n'y est vérifié ni résolu.
///
/// Forme sur le fil : `[1, 3, nom, [préfixes], hlc, empreinte, classe, priorité, contenu,
/// signature]`, où `nom` est un texte (nom complet) ou 8 octets (identifiant court).
/// Invariants du décodage : classe égale à celle du nom quand il est complet, au plus
/// [`MAX_PARENTS`] préfixes, aucun pour une `obs`, préfixes en ordre non décroissant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedUnit {
    name: NameRef,
    class: DataClass,
    parents: Vec<ParentPrefix>,
    hlc: Hlc,
    author: AuthorFingerprint,
    priority: Priority,
    payload: Vec<u8>,
    signature: Signature,
}

impl CompressedUnit {
    /// Compresse `op` : `name` est son nom complet ou l'identifiant court de ce nom, et
    /// `author` l'empreinte de la clé de son auteur, que `mx-crypto` calcule.
    #[must_use]
    pub fn new(
        op: &Operation,
        name: NameRef,
        author: AuthorFingerprint,
        signature: Signature,
    ) -> Self {
        Self {
            name,
            class: op.class(),
            parents: op.parents().iter().map(OpId::prefix).collect(),
            hlc: op.hlc(),
            author,
            priority: op.priority(),
            payload: op.payload().to_vec(),
            signature,
        }
    }

    pub fn name(&self) -> &NameRef {
        &self.name
    }

    pub fn class(&self) -> DataClass {
        self.class
    }

    pub fn parents(&self) -> &[ParentPrefix] {
        &self.parents
    }

    pub fn author(&self) -> AuthorFingerprint {
        self.author
    }

    pub fn signature(&self) -> &Signature {
        &self.signature
    }

    /// Forme canonique de l'opération, une fois le nom, l'auteur et les parents résolus.
    ///
    /// # Errors
    ///
    /// Celles de [`Operation::new`].
    pub fn rebuild(
        &self,
        name: EntityName,
        author: PublicKey,
        parents: Vec<OpId>,
    ) -> Result<Operation, OperationError> {
        Operation::new(
            name,
            parents,
            self.hlc,
            author,
            self.priority,
            self.payload.clone(),
        )
    }

    pub fn encode(&self) -> Vec<u8> {
        let prefixes = self
            .parents
            .iter()
            .map(|prefix| Value::Bytes(prefix.0.to_vec()))
            .collect();
        Value::Array(vec![
            Value::Unsigned(COMPRESSED_VERSION),
            Value::Unsigned(FORM_COMPRESSED_UNIT),
            match &self.name {
                NameRef::Full(name) => Value::Text(name.as_str().to_owned()),
                NameRef::Short(short) => Value::Bytes(short.0.to_vec()),
            },
            Value::Array(prefixes),
            Value::Unsigned(self.hlc.to_raw()),
            Value::Bytes(self.author.0.to_vec()),
            Value::Unsigned(self.class.code().into()),
            Value::Unsigned(self.priority.code().into()),
            Value::Bytes(self.payload.clone()),
            Value::Bytes(self.signature.0.to_vec()),
        ])
        .bytes()
    }

    /// Décode une forme compressée donnée sous sa forme canonique, et sous aucune autre. La
    /// version puis la forme sont jugées avant le reste.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`] ; [`CodecError::Malformed`] si la valeur lue n'a pas la
    /// forme attendue (dont un préfixe, une empreinte ou une signature de mauvaise longueur) ;
    /// [`CodecError::UnsupportedVersion`] ou [`CodecError::UnsupportedForm`] ;
    /// [`CodecError::Name`], [`CodecError::UnknownClassCode`] ou
    /// [`CodecError::UnknownPriorityCode`] pour un nom ou un code refusé ;
    /// [`CodecError::ClassMismatch`], [`CodecError::ObservationWithParents`],
    /// [`CodecError::TooManyParents`] ou [`CodecError::UnsortedParents`] si une règle de
    /// l'opération est rompue.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let Value::Array(fields) = Value::decode(bytes)? else {
            return Err(CodecError::Malformed);
        };
        match fields.first() {
            Some(&Value::Unsigned(COMPRESSED_VERSION)) => {}
            Some(&Value::Unsigned(version)) => return Err(CodecError::UnsupportedVersion(version)),
            _ => return Err(CodecError::Malformed),
        }
        match fields.get(1) {
            Some(&Value::Unsigned(FORM_COMPRESSED_UNIT)) => {}
            Some(&Value::Unsigned(form)) => return Err(CodecError::UnsupportedForm(form)),
            _ => return Err(CodecError::Malformed),
        }
        let Ok(
            [_, _, name, Value::Array(parents), Value::Unsigned(hlc), Value::Bytes(author), Value::Unsigned(class), Value::Unsigned(priority), Value::Bytes(payload), Value::Bytes(signature)],
        ) = <[Value; 10]>::try_from(fields)
        else {
            return Err(CodecError::Malformed);
        };
        let parents = parents
            .into_iter()
            .map(|parent| match parent {
                Value::Bytes(bytes) => bytes
                    .try_into()
                    .map(ParentPrefix)
                    .map_err(|_| CodecError::Malformed),
                _ => Err(CodecError::Malformed),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let name = match name {
            Value::Text(text) => NameRef::Full(text.parse()?),
            Value::Bytes(bytes) => NameRef::Short(ShortNameId(
                bytes.try_into().map_err(|_| CodecError::Malformed)?,
            )),
            _ => return Err(CodecError::Malformed),
        };
        let class = u8::try_from(class)
            .ok()
            .and_then(|code| DataClass::try_from(code).ok())
            .ok_or(CodecError::UnknownClassCode(class))?;
        let priority = u8::try_from(priority)
            .ok()
            .and_then(|code| Priority::try_from(code).ok())
            .ok_or(CodecError::UnknownPriorityCode(priority))?;
        let author = AuthorFingerprint(author.try_into().map_err(|_| CodecError::Malformed)?);
        let signature = Signature(signature.try_into().map_err(|_| CodecError::Malformed)?);
        if let NameRef::Full(name) = &name {
            if class != name.class() {
                return Err(CodecError::ClassMismatch {
                    field: class,
                    name: name.class(),
                });
            }
        }
        if class == DataClass::Obs && !parents.is_empty() {
            return Err(CodecError::ObservationWithParents);
        }
        if parents.len() > MAX_PARENTS {
            return Err(CodecError::TooManyParents(parents.len()));
        }
        if !parents.is_sorted() {
            return Err(CodecError::UnsortedParents);
        }
        Ok(Self {
            name,
            class,
            parents,
            hlc: Hlc::from_raw(hlc),
            author,
            priority,
            payload,
            signature,
        })
    }
}
