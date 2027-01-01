//! Lecture des demandes du mode texte, version 1.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufRead, Read};
use std::str::FromStr;

use matrix::mx_core::{DataClass, EntityName, NameError, Priority};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::error::Category;
use serde_json::Value;

use crate::hex;

/// Longueur maximale d'une ligne reçue, `\n` non compris.
pub const MAX_LINE_BYTES: usize = 16_384;

/// Longueur maximale d'un `id`, en caractères Unicode.
pub const MAX_ID_CHARS: usize = 64;

pub(super) const VERSION: u64 = 1;

/// Ce qu'un message répète au plus d'une valeur reçue, en caractères.
const SHOWN_CHARS: usize = 40;

/// Rang d'une ligne dans l'entrée, à partir de 1, lignes vides comprises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineNumber(pub u64);

/// `id` d'une demande, choisi par l'appelant : 1 à [`MAX_ID_CHARS`] caractères. Rien ne dit qu'il
/// est unique.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RequestId(String);

impl RequestId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for RequestId {
    type Err = Fault;

    fn from_str(text: &str) -> Result<Self, Fault> {
        let length = text.chars().take(MAX_ID_CHARS + 1).count();
        if (1..=MAX_ID_CHARS).contains(&length) {
            Ok(Self(text.to_owned()))
        } else {
            Err(Fault::Id)
        }
    }
}

/// Demande d'écriture comprise. Le moteur peut encore la refuser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRequest {
    pub id: RequestId,
    /// De classe `obs`, ou `state` à valeur simple.
    pub entity: EntityName,
    pub priority: Priority,
    /// Les octets à écrire, avant toute mise en forme pour le moteur.
    pub content: Vec<u8>,
}

/// Pourquoi une ligne n'est pas comprise ; son texte est le `message` de la ligne `error`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Fault {
    #[error("plus de {MAX_LINE_BYTES} octets")]
    TooLong,
    #[error("dernière ligne sans `\\n`")]
    Unterminated,
    #[error("octets hors UTF-8")]
    NotUtf8,
    #[error("marque d'ordre des octets (BOM) en tête de ligne")]
    ByteOrderMark,
    #[error("fin de ligne `\\r\\n` : `\\n` seul attendu")]
    CarriageReturn,
    #[error("JSON illisible, colonne {column}")]
    Json {
        /// À partir de 1, en octets.
        column: usize,
    },
    #[error("JSON trop imbriqué")]
    TooDeep,
    #[error("un objet JSON est attendu")]
    NotAnObject,
    #[error("champ « {0} » en double")]
    DuplicateKey(String),
    /// Le champ `v`, tel qu'il est écrit ; `None` s'il manque.
    #[error("version {}, attendue : {VERSION}", .0.as_deref().unwrap_or("absente"))]
    Version(Option<String>),
    #[error("champ inconnu « {0} »")]
    UnknownField(String),
    #[error("`op` : \"write\" attendu")]
    Operation,
    #[error("`id` : un texte de 1 à {MAX_ID_CHARS} caractères est attendu")]
    Id,
    #[error("`entity` : un texte est attendu")]
    Entity,
    #[error("`priority` : \"flash\", \"immediate\" ou \"routine\" attendu")]
    Priority,
    #[error("un texte est attendu dans `text` ou dans `hex`, jamais les deux")]
    Content,
    #[error("`hex` : chiffres `0-9a-f` en nombre pair attendus")]
    Hex,
}

/// Ce que la lecture refuse seule, sans le moteur.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReadRefusal {
    #[error("nom refusé : {0}")]
    Name(NameError),
    #[error("la classe `order` est refusée")]
    Class,
    #[error("écriture dans un ensemble ou un dictionnaire non prise en charge")]
    Unsupported,
}

/// Ligne qui ne donne aucune écriture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// À rendre en `error`.
    NotUnderstood {
        line: LineNumber,
        /// `None` s'il n'a pas pu être lu.
        id: Option<RequestId>,
        fault: Fault,
    },
    /// Comprise, mais le nœud n'en veut pas : à rendre en `refused`.
    Refused { id: RequestId, cause: ReadRefusal },
}

const PRIORITIES: [(&str, Priority); 3] = [
    ("flash", Priority::Flash),
    ("immediate", Priority::Immediate),
    ("routine", Priority::Routine),
];

/// Lit les demandes d'une entrée, ligne par ligne, sans jamais garder plus d'une ligne de
/// [`MAX_LINE_BYTES`] octets en plus du tampon de `input`.
#[derive(Debug)]
pub struct LineReader<R> {
    input: R,
    /// La ligne en cours ; elle survit à une erreur de lecture.
    buffer: Vec<u8>,
    too_long: bool,
    /// Lignes terminées.
    read: u64,
}

impl<R: BufRead> LineReader<R> {
    pub fn new(input: R) -> Self {
        Self {
            input,
            buffer: Vec::new(),
            too_long: false,
            read: 0,
        }
    }

    /// La demande de la prochaine ligne non vide, ou son rejet ; `None` à la fin de l'entrée.
    ///
    /// # Errors
    ///
    /// Celles de `input`, sauf `Interrupted`, retentée. La ligne commencée est gardée : un appel
    /// suivant la reprend.
    pub fn read_request(&mut self) -> io::Result<Option<Result<WriteRequest, Rejection>>> {
        loop {
            // Un octet de plus que la borne : le `\n` d'une ligne pleine, ou la preuve qu'elle déborde.
            let room = MAX_LINE_BYTES + 1 - self.buffer.len();
            let added = (&mut self.input)
                .take(room as u64)
                .read_until(b'\n', &mut self.buffer)?;
            if self.buffer.last() == Some(&b'\n') {
                self.buffer.pop();
                if let Some(outcome) = self.finish_line() {
                    return Ok(Some(outcome));
                }
            // `added` : à la fin de l'entrée, aucune branche ne doit reboucler.
            } else if added != 0 && self.buffer.len() > MAX_LINE_BYTES {
                self.too_long = true;
                self.buffer.clear();
            } else if self.buffer.is_empty() && !self.too_long {
                return Ok(None);
            } else {
                return Ok(Some(Err(self.finish_unterminated())));
            }
        }
    }

    /// `None` pour une ligne vide.
    fn finish_line(&mut self) -> Option<Result<WriteRequest, Rejection>> {
        self.read = self.read.saturating_add(1);
        let line = LineNumber(self.read);
        let read = if std::mem::take(&mut self.too_long) {
            Err(Rejection::NotUnderstood {
                line,
                id: None,
                fault: Fault::TooLong,
            })
        } else if self.buffer.is_empty() {
            return None;
        } else {
            request(&self.buffer).map_err(|unread| unread.at(line))
        };
        self.buffer.clear();
        Some(read)
    }

    fn finish_unterminated(&mut self) -> Rejection {
        let line = LineNumber(self.read.saturating_add(1));
        self.read = line.0;
        let (id, fault) = if std::mem::take(&mut self.too_long) {
            (None, Fault::TooLong)
        } else {
            let id = Fields::parse(&self.buffer)
                .ok()
                .and_then(|fields| fields.id());
            (id, Fault::Unterminated)
        };
        self.buffer.clear();
        Rejection::NotUnderstood { line, id, fault }
    }
}

/// Rejet d'une ligne, avant qu'on lui donne son rang.
enum Unread {
    Fault(Option<RequestId>, Fault),
    Refused(RequestId, ReadRefusal),
}

impl Unread {
    fn at(self, line: LineNumber) -> Rejection {
        match self {
            Self::Fault(id, fault) => Rejection::NotUnderstood { line, id, fault },
            Self::Refused(id, cause) => Rejection::Refused { id, cause },
        }
    }
}

/// Champs d'un objet JSON, les clés en double retenues au lieu d'être écrasées en silence.
struct Fields {
    values: BTreeMap<String, Value>,
    duplicates: Vec<String>,
}

impl Fields {
    fn parse(line: &[u8]) -> Result<Self, Fault> {
        let text = std::str::from_utf8(line).map_err(|_| Fault::NotUtf8)?;
        if text.starts_with('\u{feff}') {
            return Err(Fault::ByteOrderMark);
        }
        serde_json::from_str(text).map_err(|error| match error.classify() {
            Category::Data => Fault::NotAnObject,
            // `serde_json` s'arrête au 128e niveau et ne le dit que par son texte.
            _ if error.to_string().starts_with("recursion limit exceeded") => Fault::TooDeep,
            _ => Fault::Json {
                column: error.column(),
            },
        })
    }

    fn id(&self) -> Option<RequestId> {
        if self.duplicates.iter().any(|name| name == "id") {
            return None;
        }
        self.values.get("id")?.as_str()?.parse().ok()
    }

    fn check(&self) -> Result<(), Fault> {
        if let Some(name) = self.duplicates.first() {
            return Err(Fault::DuplicateKey(shown(name)));
        }
        let version = self.values.get("v");
        if version.and_then(Value::as_u64) != Some(VERSION) {
            return Err(Fault::Version(
                version.map(|value| shown(&value.to_string())),
            ));
        }
        let known = ["v", "op", "id", "entity", "priority", "text", "hex"];
        if let Some(name) = self
            .values
            .keys()
            .find(|name| !known.contains(&name.as_str()))
        {
            return Err(Fault::UnknownField(shown(name)));
        }
        if self.text("op") != Some("write") {
            return Err(Fault::Operation);
        }
        Ok(())
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.values.get(name).and_then(Value::as_str)
    }

    fn priority(&self) -> Result<Priority, Fault> {
        if !self.values.contains_key("priority") {
            return Ok(Priority::Routine);
        }
        let word = self.text("priority").ok_or(Fault::Priority)?;
        PRIORITIES
            .iter()
            .find(|(name, _)| *name == word)
            .map(|&(_, priority)| priority)
            .ok_or(Fault::Priority)
    }

    fn content(&self) -> Result<Vec<u8>, Fault> {
        match (self.values.get("text"), self.values.get("hex")) {
            (Some(Value::String(text)), None) => Ok(text.clone().into_bytes()),
            (None, Some(value)) => value.as_str().and_then(hex::decode).ok_or(Fault::Hex),
            _ => Err(Fault::Content),
        }
    }
}

fn shown(text: &str) -> String {
    match text.char_indices().nth(SHOWN_CHARS) {
        Some((end, _)) => format!("{}…", text.get(..end).unwrap_or_default()),
        None => text.to_owned(),
    }
}

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object;

        impl<'de> Visitor<'de> for Object {
            type Value = Fields;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("un objet")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Fields, A::Error> {
                let mut fields = Fields {
                    values: BTreeMap::new(),
                    duplicates: Vec::new(),
                };
                while let Some((name, value)) = map.next_entry::<String, Value>()? {
                    if fields.values.insert(name.clone(), value).is_some() {
                        fields.duplicates.push(name);
                    }
                }
                Ok(fields)
            }
        }

        deserializer.deserialize_map(Object)
    }
}

fn request(line: &[u8]) -> Result<WriteRequest, Unread> {
    // `\r` est un blanc pour JSON : il faut le chercher à part, après avoir tenté de lire `id`.
    let carriage_return = line.ends_with(b"\r");
    let fields = match Fields::parse(line) {
        Ok(fields) => fields,
        Err(_) if carriage_return => return Err(Unread::Fault(None, Fault::CarriageReturn)),
        Err(fault) => return Err(Unread::Fault(None, fault)),
    };
    let id = fields.id();
    let checked = if carriage_return {
        Err(Fault::CarriageReturn)
    } else {
        fields.check()
    };
    let parts = checked.and_then(|()| {
        Ok((
            id.clone().ok_or(Fault::Id)?,
            fields.text("entity").ok_or(Fault::Entity)?,
            fields.priority()?,
            fields.content()?,
        ))
    });
    let (id, entity, priority, content) = parts.map_err(|fault| Unread::Fault(id, fault))?;
    match writable(entity) {
        Ok(entity) => Ok(WriteRequest {
            id,
            entity,
            priority,
            content,
        }),
        Err(cause) => Err(Unread::Refused(id, cause)),
    }
}

/// Le nom, s'il désigne ce que la version 1 sait écrire.
fn writable(name: &str) -> Result<EntityName, ReadRefusal> {
    let entity: EntityName = name.parse().map_err(ReadRefusal::Name)?;
    match entity.class() {
        DataClass::Obs => Ok(entity),
        DataClass::Order => Err(ReadRefusal::Class),
        // Le moteur lit le type d'un `state` dans le préfixe du 4e segment.
        DataClass::State => {
            let kind = name.split('/').nth(4).unwrap_or_default();
            if ["set-", "map-", "mapset-"]
                .iter()
                .any(|prefix| kind.starts_with(prefix))
            {
                Err(ReadRefusal::Unsupported)
            } else {
                Ok(entity)
            }
        }
    }
}

#[cfg(test)]
mod tests;
