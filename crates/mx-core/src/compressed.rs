use alloc::borrow::ToOwned;
use alloc::vec;
use alloc::vec::{IntoIter, Vec};
use core::convert::Infallible;

use crate::envelope::{
    decode_array_and_head, decode_proof_fields, signature_from, ENVELOPE_DEPTH, ENVELOPE_VERSION,
    FORM_COMPRESSED_BATCH, FORM_COMPRESSED_PROOF, FORM_COMPRESSED_UNIT,
};
use crate::{
    proof_path_len, CodecError, DataClass, EntityName, Hlc, OpId, Operation, OperationError,
    Priority, PublicKey, Signature, Value, MAX_BATCH_OPS, MAX_PARENTS,
};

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
    /// Les 16 premiers octets de l'identifiant.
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

/// Variante faillible de [`Resolver`] : permet de propager une erreur typée (par exemple de
/// stockage) pendant l'ouverture d'une forme compressée, sans état intérieur mutable.
///
/// Tout [`Resolver`] implémente automatiquement `TryResolver<Error = Infallible>`.
pub trait TryResolver {
    type Error;

    /// Clés enrôlées dont l'empreinte est `fingerprint`.
    ///
    /// # Errors
    ///
    /// Erreur du support sous-jacent.
    fn author_candidates(
        &self,
        fingerprint: AuthorFingerprint,
    ) -> Result<Vec<PublicKey>, Self::Error>;

    /// Noms complets connus de l'identifiant court `short`.
    ///
    /// # Errors
    ///
    /// Erreur du support sous-jacent.
    fn name_candidates(&self, short: ShortNameId) -> Result<Vec<EntityName>, Self::Error>;

    /// `OpId` connus qui commencent par `prefix`.
    ///
    /// # Errors
    ///
    /// Erreur du support sous-jacent.
    fn parent_candidates(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, Self::Error>;
}

impl<R: Resolver + ?Sized> TryResolver for R {
    type Error = Infallible;

    fn author_candidates(
        &self,
        fingerprint: AuthorFingerprint,
    ) -> Result<Vec<PublicKey>, Self::Error> {
        Ok(Resolver::author_candidates(self, fingerprint))
    }

    fn name_candidates(&self, short: ShortNameId) -> Result<Vec<EntityName>, Self::Error> {
        Ok(Resolver::name_candidates(self, short))
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, Self::Error> {
        Ok(Resolver::parent_candidates(self, prefix))
    }
}

/// Opération sous sa forme compressée, sans signature : le nom est complet ou un identifiant
/// court, chaque parent est un préfixe, l'auteur une empreinte. Rien n'y est vérifié ni résolu.
///
/// Sur le fil, sept champs : `nom, [préfixes], hlc, empreinte, classe, priorité, contenu`, où
/// `nom` est un texte (nom complet) ou 8 octets (identifiant court). Invariants du décodage :
/// classe égale à celle du nom quand il est complet, au plus [`MAX_PARENTS`] préfixes, aucun
/// pour une `obs`, préfixes strictement croissants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedOp {
    name: NameRef,
    class: DataClass,
    parents: Vec<ParentPrefix>,
    hlc: Hlc,
    author: AuthorFingerprint,
    priority: Priority,
    payload: Vec<u8>,
}

impl CompressedOp {
    /// Compresse `op` : `name` est son nom complet ou l'identifiant court de ce nom, et
    /// `author` l'empreinte de la clé de son auteur, que `mx-crypto` calcule.
    ///
    /// Ne vérifie pas l'accord entre `name` (lorsqu'il est [`NameRef::Full`]) et `op`, et
    /// recopie toujours `op.class()` ; un désaccord de classe est rejeté au décodage par
    /// [`CodecError::ClassMismatch`].
    #[must_use]
    pub fn new(op: &Operation, name: NameRef, author: AuthorFingerprint) -> Self {
        Self {
            name,
            class: op.class(),
            parents: op.parents().iter().map(OpId::prefix).collect(),
            hlc: op.hlc(),
            author,
            priority: op.priority(),
            payload: op.payload().to_vec(),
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

    pub fn priority(&self) -> Priority {
        self.priority
    }

    /// Forme canonique de l'opération, une fois le nom, l'auteur et les parents résolus.
    ///
    /// La classe de l'[`Operation`] construite provient de `name`, sans vérifier l'égalité
    /// avec [`self.class()`](Self::class).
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

    fn to_fields(&self) -> Vec<Value> {
        let prefixes = self
            .parents
            .iter()
            .map(|prefix| Value::Bytes(prefix.0.to_vec()))
            .collect();
        vec![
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
        ]
    }

    fn to_value(&self) -> Value {
        Value::Array(self.to_fields())
    }

    fn from_fields(fields: [Value; 7]) -> Result<Self, CodecError> {
        let [name, Value::Array(parents), Value::Unsigned(hlc), Value::Bytes(author), Value::Unsigned(class), Value::Unsigned(priority), Value::Bytes(payload)] =
            fields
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
        if !parents.is_sorted_by(|a, b| a < b) {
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
        })
    }

    fn from_value(value: Value) -> Result<Self, CodecError> {
        let Value::Array(fields) = value else {
            return Err(CodecError::Malformed);
        };
        Self::from_fields(fields.try_into().map_err(|_| CodecError::Malformed)?)
    }
}

/// Enveloppe unitaire sous sa forme compressée : une [`CompressedOp`] et sa signature.
///
/// Forme sur le fil : `[1, 3, nom, [préfixes], hlc, empreinte, classe, priorité, contenu,
/// signature]` (les champs de [`CompressedOp`], puis la signature).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedUnit {
    op: CompressedOp,
    signature: Signature,
}

impl CompressedUnit {
    /// Compresse `op` : `name` est son nom complet ou l'identifiant court de ce nom, et
    /// `author` l'empreinte de la clé de son auteur, que `mx-crypto` calcule.
    ///
    /// Ne vérifie pas l'accord entre `name` (lorsqu'il est [`NameRef::Full`]) et `op`, et
    /// recopie toujours `op.class()` ; un désaccord de classe est rejeté au décodage par
    /// [`CodecError::ClassMismatch`].
    #[must_use]
    pub fn new(
        op: &Operation,
        name: NameRef,
        author: AuthorFingerprint,
        signature: Signature,
    ) -> Self {
        Self {
            op: CompressedOp::new(op, name, author),
            signature,
        }
    }

    pub fn name(&self) -> &NameRef {
        self.op.name()
    }

    pub fn class(&self) -> DataClass {
        self.op.class()
    }

    pub fn parents(&self) -> &[ParentPrefix] {
        self.op.parents()
    }

    pub fn author(&self) -> AuthorFingerprint {
        self.op.author()
    }

    pub fn priority(&self) -> Priority {
        self.op.priority()
    }

    pub fn signature(&self) -> &Signature {
        &self.signature
    }

    /// Forme canonique de l'opération, une fois le nom, l'auteur et les parents résolus.
    ///
    /// La classe de l'[`Operation`] construite provient de `name`, sans vérifier l'égalité
    /// avec [`self.class()`](Self::class).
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
        self.op.rebuild(name, author, parents)
    }

    pub fn encode(&self) -> Vec<u8> {
        let head = [
            Value::Unsigned(ENVELOPE_VERSION),
            Value::Unsigned(FORM_COMPRESSED_UNIT),
        ];
        let tail = [Value::Bytes(self.signature.0.to_vec())];
        Value::Array([&head[..], &self.op.to_fields(), &tail[..]].concat()).bytes()
    }

    /// Décode une forme compressée donnée sous sa forme canonique, et sous aucune autre. La
    /// version puis la forme sont jugées avant le reste.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`], [`CodecError::TooDeep`] au-delà de quatre
    /// conteneurs emboîtés ; [`CodecError::Malformed`] si la valeur lue n'a pas la forme attendue
    /// (dont un préfixe, une empreinte ou une signature de mauvaise longueur) ;
    /// [`CodecError::UnsupportedVersion`] ou [`CodecError::UnsupportedForm`] ;
    /// [`CodecError::Name`], [`CodecError::UnknownClassCode`] ou
    /// [`CodecError::UnknownPriorityCode`] pour un nom ou un code refusé ;
    /// [`CodecError::ClassMismatch`], [`CodecError::ObservationWithParents`],
    /// [`CodecError::TooManyParents`] ou [`CodecError::UnsortedParents`] si une règle de
    /// l'opération est rompue.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_within(bytes, ENVELOPE_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CodecError> {
        let (form, fields) = decode_array_and_head(bytes, depth)?;
        if form != FORM_COMPRESSED_UNIT {
            return Err(CodecError::UnsupportedForm(form));
        }
        Self::decode_body(fields)
    }

    pub(crate) fn decode_body(mut fields: IntoIter<Value>) -> Result<Self, CodecError> {
        let (
            Some(name),
            Some(parents),
            Some(hlc),
            Some(author),
            Some(class),
            Some(priority),
            Some(payload),
            Some(Value::Bytes(signature)),
            None,
        ) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        )
        else {
            return Err(CodecError::Malformed);
        };
        let signature = signature_from(signature)?;
        Ok(Self {
            op: CompressedOp::from_fields([name, parents, hlc, author, class, priority, payload])?,
            signature,
        })
    }
}

/// Lot entier sous sa forme compressée : chaque entrée est une [`CompressedOp`] complète (pas
/// d'auteur mis en facteur) et la signature est celle de la racine du lot.
///
/// Forme sur le fil : `[1, 4, [entrées], signature de la racine]`. De 1 à [`MAX_BATCH_OPS`]
/// entrées ; leurs auteurs ne sont pas contrôlés ici.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedBatch {
    entries: Vec<CompressedOp>,
    root_signature: Signature,
}

impl CompressedBatch {
    /// Construit un lot compressé contenant de 1 à [`MAX_BATCH_OPS`] entrées.
    ///
    /// # Errors
    ///
    /// [`CodecError::BatchSize`] si `entries` est vide ou dépasse [`MAX_BATCH_OPS`].
    pub fn new(entries: Vec<CompressedOp>, root_signature: Signature) -> Result<Self, CodecError> {
        if !(1..=MAX_BATCH_OPS).contains(&entries.len()) {
            return Err(CodecError::BatchSize(entries.len()));
        }
        Ok(Self {
            entries,
            root_signature,
        })
    }

    pub fn entries(&self) -> &[CompressedOp] {
        &self.entries
    }

    pub fn root_signature(&self) -> &Signature {
        &self.root_signature
    }

    pub fn encode(&self) -> Vec<u8> {
        Value::Array(vec![
            Value::Unsigned(ENVELOPE_VERSION),
            Value::Unsigned(FORM_COMPRESSED_BATCH),
            Value::Array(self.entries.iter().map(CompressedOp::to_value).collect()),
            Value::Bytes(self.root_signature.0.to_vec()),
        ])
        .bytes()
    }

    /// Décode un lot compressé donné sous sa forme canonique, et sous aucune autre. La
    /// version puis la forme sont jugées avant le reste.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`], [`CodecError::TooDeep`] au-delà de quatre
    /// conteneurs emboîtés ; [`CodecError::Malformed`] (dont une empreinte, un préfixe, un
    /// identifiant court ou une signature de mauvaise longueur) ;
    /// [`CodecError::UnsupportedVersion`] ou [`CodecError::UnsupportedForm`] pour l'enveloppe ;
    /// [`CodecError::BatchSize`] si le lot est vide ou dépasse [`MAX_BATCH_OPS`] ; pour chaque
    /// entrée [`CompressedOp`], [`CodecError::Name`], [`CodecError::UnknownClassCode`],
    /// [`CodecError::UnknownPriorityCode`], [`CodecError::ClassMismatch`],
    /// [`CodecError::ObservationWithParents`], [`CodecError::TooManyParents`] ou
    /// [`CodecError::UnsortedParents`].
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_within(bytes, ENVELOPE_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CodecError> {
        let (form, fields) = decode_array_and_head(bytes, depth)?;
        if form != FORM_COMPRESSED_BATCH {
            return Err(CodecError::UnsupportedForm(form));
        }
        Self::decode_body(fields)
    }

    pub(crate) fn decode_body(mut fields: IntoIter<Value>) -> Result<Self, CodecError> {
        let (Some(Value::Array(entries)), Some(Value::Bytes(signature)), None) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Err(CodecError::Malformed);
        };
        if !(1..=MAX_BATCH_OPS).contains(&entries.len()) {
            return Err(CodecError::BatchSize(entries.len()));
        }
        Ok(Self {
            entries: entries
                .into_iter()
                .map(CompressedOp::from_value)
                .collect::<Result<_, _>>()?,
            root_signature: signature_from(signature)?,
        })
    }
}

/// Lot avec preuve sous sa forme compressée : une [`CompressedOp`], sa preuve d'inclusion et
/// la signature de la racine du lot.
///
/// Forme sur le fil : `[1, 5, entrée, position, N, [frères], signature de la racine]`. La
/// position est dans le lot et le nombre de frères est celui du chemin RFC 9162 de
/// (position, N) ; la racine n'est pas contrôlée ici.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedBatchProof {
    entry: CompressedOp,
    position: u32,
    batch_size: u32,
    siblings: Vec<[u8; 32]>,
    root_signature: Signature,
}

impl CompressedBatchProof {
    /// Construit un lot avec preuve compressé dont la forme est validée par [`proof_path_len`].
    ///
    /// # Errors
    ///
    /// [`CodecError::ProofShape`] si N est hors de 1 à [`MAX_BATCH_OPS`], si `position` n'est
    /// pas dans le lot ou si le nombre de frères n'est pas celui du chemin.
    pub fn new(
        entry: CompressedOp,
        position: u32,
        batch_size: u32,
        siblings: Vec<[u8; 32]>,
        root_signature: Signature,
    ) -> Result<Self, CodecError> {
        if proof_path_len(position, batch_size) != Some(siblings.len()) {
            return Err(CodecError::ProofShape {
                position: position.into(),
                batch_size: batch_size.into(),
                siblings: siblings.len(),
            });
        }
        Ok(Self {
            entry,
            position,
            batch_size,
            siblings,
            root_signature,
        })
    }

    pub fn entry(&self) -> &CompressedOp {
        &self.entry
    }

    pub fn position(&self) -> u32 {
        self.position
    }

    pub fn batch_size(&self) -> u32 {
        self.batch_size
    }

    pub fn siblings(&self) -> &[[u8; 32]] {
        &self.siblings
    }

    pub fn root_signature(&self) -> &Signature {
        &self.root_signature
    }

    pub fn encode(&self) -> Vec<u8> {
        Value::Array(vec![
            Value::Unsigned(ENVELOPE_VERSION),
            Value::Unsigned(FORM_COMPRESSED_PROOF),
            self.entry.to_value(),
            Value::Unsigned(self.position.into()),
            Value::Unsigned(self.batch_size.into()),
            Value::Array(
                self.siblings
                    .iter()
                    .map(|sibling| Value::Bytes(sibling.to_vec()))
                    .collect(),
            ),
            Value::Bytes(self.root_signature.0.to_vec()),
        ])
        .bytes()
    }

    /// Décode un lot avec preuve compressé donné sous sa forme canonique, et sous aucune
    /// autre. La version puis la forme sont jugées avant le reste.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`], [`CodecError::TooDeep`] au-delà de quatre
    /// conteneurs emboîtés ; [`CodecError::Malformed`] (dont une empreinte, un préfixe, un
    /// identifiant court, un frère ou une signature de mauvaise longueur) ;
    /// [`CodecError::UnsupportedVersion`] ou [`CodecError::UnsupportedForm`] pour l'enveloppe ;
    /// [`CodecError::ProofShape`] si la position, N ou le nombre de frères sont incohérents ; pour
    /// l'entrée [`CompressedOp`], [`CodecError::Name`], [`CodecError::UnknownClassCode`],
    /// [`CodecError::UnknownPriorityCode`], [`CodecError::ClassMismatch`],
    /// [`CodecError::ObservationWithParents`], [`CodecError::TooManyParents`] ou
    /// [`CodecError::UnsortedParents`].
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_within(bytes, ENVELOPE_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CodecError> {
        let (form, fields) = decode_array_and_head(bytes, depth)?;
        if form != FORM_COMPRESSED_PROOF {
            return Err(CodecError::UnsupportedForm(form));
        }
        Self::decode_body(fields)
    }

    pub(crate) fn decode_body(fields: IntoIter<Value>) -> Result<Self, CodecError> {
        let proof = decode_proof_fields(fields, CompressedOp::from_value)?;
        Ok(Self {
            entry: proof.entry,
            position: proof.position,
            batch_size: proof.batch_size,
            siblings: proof.siblings,
            root_signature: proof.root_signature,
        })
    }
}
