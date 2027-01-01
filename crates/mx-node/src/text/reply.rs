//! Lignes de sortie du mode texte, version 1.

use std::io;

use matrix::mx_core::{EntityName, Hlc, Priority, PublicKey};
use serde::Serialize;

use super::line::{Fault, LineNumber, ReadRefusal, Rejection, RequestId, VERSION};
use crate::hex;

/// Mot `reason` d'une ligne `error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorReason {
    Malformed,
    TooLong,
    Version,
}

/// Mot `reason` d'une ligne `refused`. La lecture ne rend que `Name`, `Class` et `Unsupported` ;
/// l'adaptateur rend `Name` et `Stopping` ; les autres viennent du moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Refusal {
    Name,
    Class,
    Access,
    TooLarge,
    Unsupported,
    Clock,
    Storage,
    /// Demande abandonnée parce que le nœud s'arrête : à refaire à la relance.
    Stopping,
    /// Une faute de mx, pas du programme.
    Internal,
}

/// Priorité et auteur d'une `obs`, tels que le journal les donne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Origin {
    pub priority: Priority,
    pub author: PublicKey,
}

/// Valeur publiée par le nœud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Data {
    pub entity: EntityName,
    /// Donne aussi `time_ms`.
    pub hlc: Hlc,
    /// `None` pour un `state`, ou si le journal ne les donne pas.
    pub origin: Option<Origin>,
    /// Redonnée par le premier pas après un lancement.
    pub replay: bool,
    pub content: Vec<u8>,
}

/// Ligne de sortie.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reply {
    Ready {
        node: PublicKey,
        theatre: String,
        cell: String,
    },
    /// Acceptée ici, ce qui ne dit pas qu'un voisin l'a reçue.
    Written {
        id: RequestId,
        durable: bool,
    },
    Data(Data),
    Retracted {
        entity: EntityName,
    },
    Blocked {
        entity: EntityName,
        author: PublicKey,
    },
    Lost {
        count: u64,
    },
    Refused {
        id: RequestId,
        reason: Refusal,
        /// Pour l'humain.
        message: String,
    },
    Error {
        line: LineNumber,
        id: Option<RequestId>,
        reason: ErrorReason,
        /// Pour l'humain.
        message: String,
    },
}

impl From<&Fault> for ErrorReason {
    fn from(fault: &Fault) -> Self {
        match fault {
            Fault::TooLong => Self::TooLong,
            Fault::Version(_) => Self::Version,
            _ => Self::Malformed,
        }
    }
}

impl From<Rejection> for Reply {
    fn from(rejection: Rejection) -> Self {
        match rejection {
            Rejection::NotUnderstood { line, id, fault } => Self::Error {
                line,
                id,
                reason: ErrorReason::from(&fault),
                message: fault.to_string(),
            },
            Rejection::Refused { id, cause } => Self::Refused {
                id,
                reason: match cause {
                    ReadRefusal::Name(_) => Refusal::Name,
                    ReadRefusal::Class => Refusal::Class,
                    ReadRefusal::Unsupported => Refusal::Unsupported,
                },
                message: cause.to_string(),
            },
        }
    }
}

impl Reply {
    /// La ligne JSON, `\n` final compris et aucun autre saut de ligne.
    ///
    /// # Errors
    ///
    /// Celle de `serde_json`, qu'aucune valeur de ce type ne provoque aujourd'hui.
    pub fn to_line(&self) -> io::Result<String> {
        let json = serde_json::to_string(&Wire {
            v: VERSION,
            body: Body::from(self),
        })?;
        // JSON laisse passer en clair trois caractères que `str.splitlines` de Python coupe. Ils
        // ne peuvent se trouver que dans une chaîne, où l'échappement dit la même valeur.
        let mut line = json
            .replace('\u{85}', "\\u0085")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029");
        line.push('\n');
        Ok(line)
    }
}

#[derive(Serialize)]
struct Wire<'a> {
    v: u64,
    #[serde(flatten)]
    body: Body<'a>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Body<'a> {
    Ready {
        node: String,
        theatre: &'a str,
        cell: &'a str,
    },
    Written {
        id: &'a str,
        durable: bool,
    },
    Data {
        entity: &'a str,
        /// En texte : un lecteur à flottants l'arrondirait.
        hlc: String,
        time_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        priority: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        author: Option<String>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        replay: bool,
        #[serde(flatten)]
        content: Content<'a>,
    },
    Retracted {
        entity: &'a str,
    },
    Blocked {
        entity: &'a str,
        author: String,
    },
    Lost {
        count: u64,
    },
    Refused {
        id: &'a str,
        reason: Refusal,
        message: &'a str,
    },
    Error {
        line: u64,
        id: Option<&'a str>,
        reason: ErrorReason,
        message: &'a str,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Content<'a> {
    Text(&'a str),
    Hex(String),
}

impl<'a> From<&'a Reply> for Body<'a> {
    fn from(reply: &'a Reply) -> Self {
        match reply {
            Reply::Ready {
                node,
                theatre,
                cell,
            } => Self::Ready {
                node: hex::encode(&node.0),
                theatre,
                cell,
            },
            Reply::Written { id, durable } => Self::Written {
                id: id.as_str(),
                durable: *durable,
            },
            Reply::Data(data) => Self::Data {
                entity: data.entity.as_str(),
                hlc: data.hlc.to_raw().to_string(),
                // Les 48 bits de poids fort d'un HLC sont des millisecondes Unix.
                time_ms: data.hlc.to_raw() >> 16,
                priority: data.origin.map(|origin| word(origin.priority)),
                author: data.origin.map(|origin| hex::encode(&origin.author.0)),
                replay: data.replay,
                content: match std::str::from_utf8(&data.content) {
                    Ok(text) => Content::Text(text),
                    Err(_) => Content::Hex(hex::encode(&data.content)),
                },
            },
            Reply::Retracted { entity } => Self::Retracted {
                entity: entity.as_str(),
            },
            Reply::Blocked { entity, author } => Self::Blocked {
                entity: entity.as_str(),
                author: hex::encode(&author.0),
            },
            Reply::Lost { count } => Self::Lost { count: *count },
            Reply::Refused {
                id,
                reason,
                message,
            } => Self::Refused {
                id: id.as_str(),
                reason: *reason,
                message,
            },
            Reply::Error {
                line,
                id,
                reason,
                message,
            } => Self::Error {
                line: line.0,
                id: id.as_ref().map(RequestId::as_str),
                reason: *reason,
                message,
            },
        }
    }
}

fn word(priority: Priority) -> &'static str {
    match priority {
        Priority::Flash => "flash",
        Priority::Immediate => "immediate",
        Priority::Routine => "routine",
    }
}
