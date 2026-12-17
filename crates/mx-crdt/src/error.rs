use mx_core::{CodecError, DataClass};

/// Contenu d'une opération `state` qui n'est pas une mutation valide.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MutationError {
    #[error("contenu CBOR refusé : {0}")]
    Codec(#[from] CodecError),
    #[error("étiquette de mutation inconnue : {0}")]
    UnknownTag(u64),
    #[error("forme de mutation invalide")]
    Shape,
    #[error("mutation d'un autre type que celui du nom d'entité")]
    WrongType,
}

/// Échec d'une fusion.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StateError<E> {
    #[error("mutation refusée : {0}")]
    Mutation(#[from] MutationError),
    #[error("états de types différents")]
    KindMismatch,
    #[error(transparent)]
    Class(#[from] UnsupportedClass),
    #[error("relation causale illisible : {0}")]
    Causality(E),
}

/// Classe d'entité que la fusion ne traite pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("classe {0:?} sans fusion")]
pub struct UnsupportedClass(pub DataClass);
