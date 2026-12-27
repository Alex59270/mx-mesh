use mx_core::{CodecError, UnixMillis, Value};

use crate::Uid;

/// Longueur maximale d'un contenu, en octets : au-delà il est refusé. Le plus long que
/// [`CotObservation::encode`] produit en fait 179.
pub const MAX_CONTENT_LEN: usize = 196;

/// Version de l'encodage, premier élément du tableau.
const VERSION: u64 = 1;

/// Centimètres qui, sur le fil, disent qu'une altitude ou une précision est absente.
const ABSENT: u32 = 999_999;

const MAX_CONNECTION_LEN: usize = 32;
const MAX_TYPE_LEN: usize = 32;
const MAX_LATITUDE_E7: i32 = 900_000_000;
const MAX_LONGITUDE_E7: i32 = 1_800_000_000;

/// Champ du contenu d'une observation CoT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Field {
    Uid,
    Connection,
    CotType,
    Time,
    Stale,
    Latitude,
    Longitude,
    Altitude,
    /// `ce` : erreur circulaire.
    CircularError,
    /// `le` : erreur linéaire.
    LinearError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FieldError {
    #[error("{field:?} : {len} octets, hors de 1 à {max}")]
    TextLength {
        field: Field,
        len: usize,
        max: usize,
    },
    #[error("latitude {0} (×10⁷) hors de ±90°")]
    Latitude(i32),
    #[error("longitude {0} (×10⁷) hors de ±180°")]
    Longitude(i32),
    #[error("999999 cm veut dire « absent » et ne peut pas être une valeur")]
    ReservedCentimeters,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeError {
    #[error("contenu de {0} octets, au plus {MAX_CONTENT_LEN} permis")]
    TooLong(usize),
    #[error("CBOR refusé : {0}")]
    Cbor(#[from] CodecError),
    #[error("ce n'est pas un tableau qui commence par une version")]
    NotAnObservation,
    #[error("version {0} inconnue")]
    UnknownVersion(u64),
    #[error("{0} éléments au lieu de 11")]
    FieldCount(usize),
    /// Mauvais type CBOR, ou entier hors de ce que le champ peut stocker.
    #[error("{0:?} : type ou grandeur refusés")]
    FieldType(Field),
    #[error(transparent)]
    Field(#[from] FieldError),
}

/// Identifiant configuré de la connexion CoT : 1 à 32 octets UTF-8. Il n'authentifie rien.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionId(String);

impl ConnectionId {
    /// # Errors
    ///
    /// [`FieldError::TextLength`] si `id` est vide ou dépasse 32 octets.
    pub fn new(id: &str) -> Result<Self, FieldError> {
        text(Field::Connection, id, MAX_CONNECTION_LEN).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Type d'un événement CoT, par exemple `a-f-G-U-C` : 1 à 32 octets UTF-8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CotType(String);

impl CotType {
    /// # Errors
    ///
    /// [`FieldError::TextLength`] si `cot_type` est vide ou dépasse 32 octets.
    pub fn new(cot_type: &str) -> Result<Self, FieldError> {
        text(Field::CotType, cot_type, MAX_TYPE_LEN).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Latitude en degrés ×10⁷.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Latitude(i32);

impl Latitude {
    /// # Errors
    ///
    /// [`FieldError::Latitude`] hors de ±900 000 000.
    pub fn from_e7(e7: i32) -> Result<Self, FieldError> {
        if (-MAX_LATITUDE_E7..=MAX_LATITUDE_E7).contains(&e7) {
            Ok(Self(e7))
        } else {
            Err(FieldError::Latitude(e7))
        }
    }

    #[must_use]
    pub fn e7(self) -> i32 {
        self.0
    }
}

/// Longitude en degrés ×10⁷.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Longitude(i32);

impl Longitude {
    /// # Errors
    ///
    /// [`FieldError::Longitude`] hors de ±1 800 000 000.
    pub fn from_e7(e7: i32) -> Result<Self, FieldError> {
        if (-MAX_LONGITUDE_E7..=MAX_LONGITUDE_E7).contains(&e7) {
            Ok(Self(e7))
        } else {
            Err(FieldError::Longitude(e7))
        }
    }

    #[must_use]
    pub fn e7(self) -> i32 {
        self.0
    }
}

/// Altitude `hae` en centimètres au-dessus de l'ellipsoïde, négative en dessous.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Altitude(i32);

impl Altitude {
    /// # Errors
    ///
    /// [`FieldError::ReservedCentimeters`] pour 999999 : une altitude de 9999,99 m ne peut pas
    /// être portée.
    pub fn from_cm(cm: i32) -> Result<Self, FieldError> {
        if u32::try_from(cm) == Ok(ABSENT) {
            return Err(FieldError::ReservedCentimeters);
        }
        Ok(Self(cm))
    }

    #[must_use]
    pub fn cm(self) -> i32 {
        self.0
    }
}

/// Précision `ce` ou `le` en centimètres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Precision(u32);

impl Precision {
    /// # Errors
    ///
    /// [`FieldError::ReservedCentimeters`] pour 999999 : une précision de 9999,99 m ne peut pas
    /// être portée.
    pub fn from_cm(cm: u32) -> Result<Self, FieldError> {
        if cm == ABSENT {
            return Err(FieldError::ReservedCentimeters);
        }
        Ok(Self(cm))
    }

    #[must_use]
    pub fn cm(self) -> u32 {
        self.0
    }
}

/// Contenu d'une observation venue de CoT. L'encodage est décrit en tête du crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CotObservation {
    pub uid: Uid,
    pub connection: ConnectionId,
    pub cot_type: CotType,
    /// `time` de l'événement, en temps mural.
    pub time: UnixMillis,
    /// `stale` de l'événement, en temps mural.
    pub stale: UnixMillis,
    pub lat: Latitude,
    pub lon: Longitude,
    pub hae: Option<Altitude>,
    pub ce: Option<Precision>,
    pub le: Option<Precision>,
}

impl CotObservation {
    /// Contenu canonique de l'opération `obs`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let fields = vec![
            Value::Unsigned(VERSION),
            Value::Text(self.uid.as_str().to_owned()),
            Value::Text(self.connection.as_str().to_owned()),
            Value::Text(self.cot_type.as_str().to_owned()),
            Value::Unsigned(self.time.0),
            Value::Unsigned(self.stale.0),
            signed(self.lat.e7()),
            signed(self.lon.e7()),
            self.hae
                .map_or_else(absent, |altitude| signed(altitude.cm())),
            self.ce.map_or_else(absent, unsigned),
            self.le.map_or_else(absent, unsigned),
        ];
        // Profondeur 1, sous `MAX_DEPTH` : l'encodage ne peut pas échouer.
        Value::Array(fields).encode().unwrap_or_default()
    }

    /// Lit un contenu reçu. `Ok` dit seulement que les octets sont la forme canonique d'un
    /// contenu aux champs dans leurs bornes : ni que l'événement n'est pas expiré, ni que
    /// `stale` suit `time`, ni que l'UID est celui du nom de l'entité, ni qui l'a émis.
    ///
    /// # Errors
    ///
    /// Une variante de [`DecodeError`].
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        if bytes.len() > MAX_CONTENT_LEN {
            return Err(DecodeError::TooLong(bytes.len()));
        }
        let Value::Array(items) = Value::decode(bytes)? else {
            return Err(DecodeError::NotAnObservation);
        };
        // La version est jugée avant la forme : une autre version peut avoir d'autres champs.
        match items.first() {
            Some(&Value::Unsigned(VERSION)) => {}
            Some(&Value::Unsigned(version)) => return Err(DecodeError::UnknownVersion(version)),
            _ => return Err(DecodeError::NotAnObservation),
        }
        let [_, uid, connection, cot_type, time, stale, lat, lon, hae, ce, le] =
            <[Value; 11]>::try_from(items).map_err(|items| DecodeError::FieldCount(items.len()))?;
        Ok(Self {
            uid: Uid::new(read_text(&uid, Field::Uid)?)?,
            connection: ConnectionId::new(read_text(&connection, Field::Connection)?)?,
            cot_type: CotType::new(read_text(&cot_type, Field::CotType)?)?,
            time: read_instant(&time, Field::Time)?,
            stale: read_instant(&stale, Field::Stale)?,
            lat: Latitude::from_e7(read_signed(&lat, Field::Latitude)?)?,
            lon: Longitude::from_e7(read_signed(&lon, Field::Longitude)?)?,
            // Le seul refus de `from_cm` est la valeur qui dit « absent ».
            hae: Altitude::from_cm(read_signed(&hae, Field::Altitude)?).ok(),
            ce: read_precision(&ce, Field::CircularError)?,
            le: read_precision(&le, Field::LinearError)?,
        })
    }
}

fn signed(n: i32) -> Value {
    let magnitude = u64::from(n.unsigned_abs());
    if n < 0 {
        // `Negative(m)` vaut -1 - m.
        Value::Negative(magnitude.saturating_sub(1))
    } else {
        Value::Unsigned(magnitude)
    }
}

fn unsigned(precision: Precision) -> Value {
    Value::Unsigned(u64::from(precision.cm()))
}

fn absent() -> Value {
    Value::Unsigned(u64::from(ABSENT))
}

fn read_text(value: &Value, field: Field) -> Result<&str, DecodeError> {
    match value {
        Value::Text(text) => Ok(text),
        _ => Err(DecodeError::FieldType(field)),
    }
}

fn read_instant(value: &Value, field: Field) -> Result<UnixMillis, DecodeError> {
    match *value {
        Value::Unsigned(ms) => Ok(UnixMillis(ms)),
        _ => Err(DecodeError::FieldType(field)),
    }
}

fn read_signed(value: &Value, field: Field) -> Result<i32, DecodeError> {
    let n = match *value {
        Value::Unsigned(n) => i32::try_from(n).ok(),
        // `!m` vaut -1 - m.
        Value::Negative(m) => i32::try_from(m).ok().map(|m| !m),
        _ => None,
    };
    n.ok_or(DecodeError::FieldType(field))
}

fn read_precision(value: &Value, field: Field) -> Result<Option<Precision>, DecodeError> {
    let cm = match *value {
        Value::Unsigned(cm) => u32::try_from(cm).ok(),
        _ => None,
    };
    let cm = cm.ok_or(DecodeError::FieldType(field))?;
    // Le seul refus de `from_cm` est la valeur qui dit « absent ».
    Ok(Precision::from_cm(cm).ok())
}

/// Texte non vide d'au plus `max` octets.
pub(crate) fn text(field: Field, value: &str, max: usize) -> Result<String, FieldError> {
    let len = value.len();
    if len == 0 || len > max {
        return Err(FieldError::TextLength { field, len, max });
    }
    Ok(value.to_owned())
}
