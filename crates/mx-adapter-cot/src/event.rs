//! Lecture d'un événement complet, tel que la découpe l'a délimité.

use mx_core::UnixMillis;
use quick_xml::errors::{Error, IllFormedError};
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::attributes::AttrError;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::content::{MAX_LATITUDE_E7, MAX_LONGITUDE_E7};
use crate::{
    Altitude, ConnectionId, CotObservation, CotType, FieldError, Latitude, Longitude, Precision,
    Refusal, StreamError, Uid, MAX_EVENT_LEN,
};

/// Valeur CoT qui dit « inconnu » pour `hae`, `ce` et `le`.
const UNKNOWN: u64 = 9_999_999;

/// Attribut d'un événement CoT que l'adaptateur lit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Attribute {
    Version,
    Uid,
    CotType,
    Time,
    Stale,
    Lat,
    Lon,
    Hae,
    Ce,
    Le,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EventError {
    #[error("événement de plus de {MAX_EVENT_LEN} octets")]
    TooLarge,
    #[error("octets qui ne sont pas de l'UTF-8")]
    NotUtf8,
    #[error("XML mal formé")]
    Malformed,
    #[error("attribut en double")]
    DuplicateAttribute,
    #[error("élément point absent")]
    MissingPoint,
    #[error("plusieurs éléments point")]
    DuplicatePoint,
    #[error("attribut {0:?} absent")]
    Missing(Attribute),
    #[error("attribut {0:?} invalide")]
    Invalid(Attribute),
    #[error("attribut {0:?} hors bornes")]
    OutOfRange(Attribute),
    #[error(transparent)]
    Field(#[from] FieldError),
}

/// Lit un événement, de `<event` à sa dernière balise. quick-xml doit voir la racine finir sur
/// le dernier octet, sinon le flux est refusé : la découpe et lui ne s'accordent pas.
pub(crate) fn parse(event: &[u8], connection: &ConnectionId) -> Result<CotObservation, Refusal> {
    let mut found = Found::default();
    // Un octet par octet invalide, pour que les positions restent celles de la découpe.
    let mut text = String::with_capacity(event.len());
    for chunk in event.utf8_chunks() {
        text.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            found.fail(EventError::NotUtf8);
            text.extend(chunk.invalid().iter().map(|_| '_'));
        }
    }
    if !text.chars().all(is_xml_char) {
        found.fail(EventError::Malformed);
    }

    let mut reader = Reader::from_str(&text);
    reader.config_mut().check_comments = true;
    let mut depth = 0_usize;
    let mut root_end = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                found.element(depth, &start);
                depth = depth.saturating_add(1);
            }
            Ok(Event::Empty(start)) => {
                found.element(depth, &start);
                if depth == 0 {
                    root_end.get_or_insert(reader.buffer_position());
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    root_end.get_or_insert(reader.buffer_position());
                }
            }
            Ok(Event::Text(content)) => {
                if content.contains("]]>") {
                    found.fail(EventError::Malformed);
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if !is_known_reference(&reference) {
                    found.fail(EventError::Malformed);
                }
            }
            Ok(Event::Decl(_)) => found.fail(EventError::Malformed),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(
                Error::Syntax(_)
                | Error::IllFormed(
                    IllFormedError::MismatchedEndTag { .. } | IllFormedError::UnmatchedEndTag(_),
                ),
            ) => return Err(StreamError::Ambiguous.into()),
            Err(_) => found.fail(EventError::Malformed),
        }
    }
    if root_end != u64::try_from(text.len()).ok() {
        return Err(StreamError::Ambiguous.into());
    }
    Ok(found.observation(connection)?)
}

/// Ce qu'un parcours de l'événement a trouvé : la première faute, et les attributs lus.
#[derive(Default)]
struct Found {
    error: Option<EventError>,
    points: usize,
    values: Vec<(Attribute, String)>,
}

impl Found {
    fn fail(&mut self, error: EventError) {
        self.error.get_or_insert(error);
    }

    fn element(&mut self, depth: usize, start: &BytesStart<'_>) {
        let element = start.name().into_inner();
        if !is_name(element) || !attributes_are_separated(start.attributes_raw()) {
            self.fail(EventError::Malformed);
        }
        let point = depth == 1 && element == "point";
        if point {
            self.points = self.points.saturating_add(1);
        }
        for attribute in start.attributes() {
            let attribute = match attribute {
                Ok(attribute) => attribute,
                Err(AttrError::Duplicated(..)) => return self.fail(EventError::DuplicateAttribute),
                Err(_) => return self.fail(EventError::Malformed),
            };
            let name = attribute.key.into_inner();
            let value = match attribute.normalized_value(XmlVersion::Implicit1_0) {
                Ok(value)
                    if is_name(name)
                        && !attribute.value.contains('<')
                        && value.chars().all(is_xml_char) =>
                {
                    value
                }
                _ => return self.fail(EventError::Malformed),
            };
            let kept = match (depth, name) {
                (0, "version") => Attribute::Version,
                (0, "uid") => Attribute::Uid,
                (0, "type") => Attribute::CotType,
                (0, "time") => Attribute::Time,
                (0, "stale") => Attribute::Stale,
                (_, "lat") if point => Attribute::Lat,
                (_, "lon") if point => Attribute::Lon,
                (_, "hae") if point => Attribute::Hae,
                (_, "ce") if point => Attribute::Ce,
                (_, "le") if point => Attribute::Le,
                _ => continue,
            };
            self.values.push((kept, value.into_owned()));
        }
    }

    fn optional(&self, attribute: Attribute) -> Option<&str> {
        self.values
            .iter()
            .find(|(found, _)| *found == attribute)
            .map(|(_, value)| value.as_str())
    }

    fn required(&self, attribute: Attribute) -> Result<&str, EventError> {
        self.optional(attribute)
            .ok_or(EventError::Missing(attribute))
    }

    fn observation(&self, connection: &ConnectionId) -> Result<CotObservation, EventError> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if self.required(Attribute::Version)? != "2.0" {
            return Err(EventError::Invalid(Attribute::Version));
        }
        let uid = Uid::new(self.required(Attribute::Uid)?)?;
        let cot_type = CotType::new(self.required(Attribute::CotType)?)?;
        let time = self.instant(Attribute::Time)?;
        let stale = self.instant(Attribute::Stale)?;
        match self.points {
            0 => return Err(EventError::MissingPoint),
            1 => {}
            _ => return Err(EventError::DuplicatePoint),
        }
        Ok(CotObservation {
            uid,
            connection: connection.clone(),
            cot_type,
            time,
            stale,
            lat: Latitude::from_e7(
                self.position(Attribute::Lat, u64::from(MAX_LATITUDE_E7.unsigned_abs()))?,
            )?,
            lon: Longitude::from_e7(
                self.position(Attribute::Lon, u64::from(MAX_LONGITUDE_E7.unsigned_abs()))?,
            )?,
            hae: self.altitude()?,
            ce: self.precision(Attribute::Ce)?,
            le: self.precision(Attribute::Le)?,
        })
    }

    fn instant(&self, attribute: Attribute) -> Result<UnixMillis, EventError> {
        unix_millis(self.required(attribute)?)
            .ok_or(EventError::Invalid(attribute))
    }

    /// Degrés ×10⁷, de `-max` à `max` avant arrondi.
    fn position(&self, attribute: Attribute, max: u64) -> Result<i32, EventError> {
        let degrees =
            Decimal::scaled(self.required(attribute)?, 7).ok_or(EventError::Invalid(attribute))?;
        if degrees.exceeds(max) {
            return Err(EventError::OutOfRange(attribute));
        }
        degrees.signed().ok_or(EventError::OutOfRange(attribute))
    }

    /// Valeur en centimètres ; `None` si l'attribut manque ou vaut [`UNKNOWN`].
    fn centimetres(&self, attribute: Attribute) -> Result<Option<Decimal>, EventError> {
        let Some(metres) = self.optional(attribute) else {
            return Ok(None);
        };
        let invalid = EventError::Invalid(attribute);
        let whole = Decimal::scaled(metres, 0).ok_or(invalid.clone())?;
        if !whole.negative && whole.floor == UNKNOWN && !whole.rest {
            return Ok(None);
        }
        Decimal::scaled(metres, 2).ok_or(invalid).map(Some)
    }

    fn altitude(&self) -> Result<Option<Altitude>, EventError> {
        let Some(cm) = self.centimetres(Attribute::Hae)? else {
            return Ok(None);
        };
        let cm = cm.signed().ok_or(EventError::OutOfRange(Attribute::Hae))?;
        Ok(Some(Altitude::from_cm(cm)))
    }

    fn precision(&self, attribute: Attribute) -> Result<Option<Precision>, EventError> {
        let Some(cm) = self.centimetres(attribute)? else {
            return Ok(None);
        };
        // `-0.0` est nul, pas négatif.
        u32::try_from(cm.rounded())
            .ok()
            .filter(|_| !(cm.negative && cm.exceeds(0)))
            .map(|cm| Some(Precision::from_cm(cm)))
            .ok_or(EventError::OutOfRange(attribute))
    }
}

/// Nombre décimal multiplié par une puissance de dix, sans flottant : la partie entière de sa
/// valeur absolue, saturée à `u64::MAX`, et ce qui reste après.
struct Decimal {
    negative: bool,
    floor: u64,
    /// La partie après la virgule n'est pas nulle.
    rest: bool,
    /// Elle vaut au moins la moitié.
    half: bool,
}

impl Decimal {
    /// `text` ×10^`shift`. `None` si `text` n'est pas `[+-]chiffres[.chiffres][e[+-]chiffres]`
    /// avec au moins un chiffre avant l'exposant.
    fn scaled(text: &str, shift: i64) -> Option<Self> {
        let (negative, text) = sign(text);
        let (mantissa, exponent) = match text.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => {
                let (down, digits) = sign(exponent);
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                // Au-delà du million, l'exposant ne change plus rien pour 16 Kio de chiffres.
                let size = digits.parse::<i64>().unwrap_or(i64::MAX).min(1_000_000);
                (mantissa, if down { size.saturating_neg() } else { size })
            }
            None => (text, 0),
        };
        let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = || integer.bytes().chain(fraction.bytes());
        if digits().next().is_none() || !digits().all(|b| b.is_ascii_digit()) {
            return None;
        }
        // Nombre de chiffres à gauche de la virgule une fois le décalage appliqué.
        let point = i64::try_from(integer.len())
            .ok()?
            .saturating_add(exponent)
            .saturating_add(shift);
        let mut floor = 0_u64;
        let (mut rest, mut half) = (false, false);
        let mut at = 0_i64;
        for digit in digits().map(|b| b.saturating_sub(b'0')) {
            if at < point {
                floor = floor.saturating_mul(10).saturating_add(u64::from(digit));
            } else {
                rest |= digit != 0;
                half |= at == point && digit >= 5;
            }
            at = at.saturating_add(1);
        }
        let zeros = u32::try_from(point.saturating_sub(at).clamp(0, 20)).ok()?;
        floor = floor.saturating_mul(10_u64.saturating_pow(zeros));
        Some(Self {
            negative,
            floor,
            rest,
            half,
        })
    }

    /// La valeur absolue dépasse `max`, avant arrondi.
    fn exceeds(&self, max: u64) -> bool {
        self.floor > max || (self.floor == max && self.rest)
    }

    /// Valeur absolue arrondie au plus proche, la moitié vers le haut.
    fn rounded(&self) -> u64 {
        self.floor.saturating_add(u64::from(self.half))
    }

    fn signed(&self) -> Option<i32> {
        let magnitude = i64::try_from(self.rounded()).ok()?;
        let value = if self.negative {
            magnitude.checked_neg()?
        } else {
            magnitude
        };
        i32::try_from(value).ok()
    }
}

/// Signe `+` ou `-` de tête, et le reste.
fn sign(text: &str) -> (bool, &str) {
    match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    }
}

/// `AAAA-MM-JJTHH:MM:SS[.f…](Z|±HH:MM)` en millisecondes Unix, tronquées. `None` si la forme
/// ou la date est fausse, si le décalage dépasse 14 h, ou si l'instant précède 1970.
#[must_use]
pub fn unix_millis(text: &str) -> Option<UnixMillis> {
    let [y0, y1, y2, y3, b'-', m0, m1, b'-', d0, d1, b'T', h0, h1, b':', n0, n1, b':', s0, s1, tail @ ..] =
        text.as_bytes()
    else {
        return None;
    };
    let year = number(&[*y0, *y1, *y2, *y3])?;
    let month = number(&[*m0, *m1])?;
    let day = number(&[*d0, *d1])?;
    let hour = number(&[*h0, *h1]).filter(|&hour| hour < 24)?;
    let minute = number(&[*n0, *n1]).filter(|&minute| minute < 60)?;
    let second = number(&[*s0, *s1]).filter(|&second| second < 60)?;

    let (millis, zone) = match tail {
        [b'.', fraction @ ..] => {
            let len = fraction.iter().take_while(|b| b.is_ascii_digit()).count();
            let (digits, zone) = fraction.split_at_checked(len)?;
            if digits.is_empty() {
                return None;
            }
            let mut padded = digits.iter().copied().chain(*b"00");
            let three = [padded.next()?, padded.next()?, padded.next()?];
            (number(&three)?, zone)
        }
        zone => (0, zone),
    };
    let offset_minutes = match zone {
        [b'Z'] => 0,
        [way @ (b'+' | b'-'), h0, h1, b':', m0, m1] => {
            let minutes = number(&[*m0, *m1]).filter(|&minutes| minutes < 60)?;
            let total = number(&[*h0, *h1])?
                .saturating_mul(60)
                .saturating_add(minutes);
            if total > 14 * 60 {
                return None;
            }
            if *way == b'-' {
                total.saturating_neg()
            } else {
                total
            }
        }
        _ => return None,
    };

    let seconds = days_since_1970(year, month, day)?
        .saturating_mul(24)
        .saturating_add(hour)
        .saturating_mul(60)
        .saturating_add(minute)
        .saturating_sub(offset_minutes)
        .saturating_mul(60)
        .saturating_add(second);
    u64::try_from(seconds.saturating_mul(1000).saturating_add(millis))
        .ok()
        .map(UnixMillis)
}

fn number(digits: &[u8]) -> Option<i64> {
    digits.iter().try_fold(0_i64, |n, &digit| {
        digit.is_ascii_digit().then(|| {
            n.saturating_mul(10)
                .saturating_add(i64::from(digit.saturating_sub(b'0')))
        })
    })
}

/// Jours depuis le 1er janvier 1970 dans le calendrier grégorien, `None` si la date n'existe
/// pas. Algorithme « days from civil » de H. Hinnant.
fn days_since_1970(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let length = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=length).contains(&day) {
        return None;
    }
    // Année commençant en mars : le jour bissextile tombe à la fin.
    let (year, march_month) = if month > 2 {
        (year, month.saturating_sub(3))
    } else {
        (year.saturating_sub(1), month.saturating_add(9))
    };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (march_month.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(day)
        .saturating_sub(1);
    let day_of_era = year_of_era
        .saturating_mul(365)
        .saturating_add(year_of_era / 4)
        .saturating_sub(year_of_era / 100)
        .saturating_add(day_of_year);
    Some(
        era.saturating_mul(146_097)
            .saturating_add(day_of_era)
            .saturating_sub(719_468),
    )
}

/// `AAAA-MM-JJTHH:MM:SS.fffZ`, que [`unix_millis`] relit. Un instant après 9999 est écrit comme
/// sa dernière milliseconde.
#[must_use]
pub fn date_time(UnixMillis(millis): UnixMillis) -> String {
    /// 9999-12-31T23:59:59.999Z.
    const LAST: u64 = 253_402_300_799_999;
    let millis = millis.min(LAST);
    let seconds = millis / 1000;
    let (year, month, day) = civil_from_days(seconds / 86_400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
        millis % 1000
    )
}

/// Année, mois et jour, `days` jours après le 1er janvier 1970 : l'inverse de
/// [`days_since_1970`]. Algorithme « civil from days » de H. Hinnant.
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    // Jours depuis le 1er mars de l'an 0 : le jour bissextile tombe en fin d'année.
    let days = days.saturating_add(719_468);
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era = day_of_era
        .saturating_sub(day_of_era / 1460)
        .saturating_add(day_of_era / 36_524)
        .saturating_sub(day_of_era / 146_096)
        / 365;
    let day_of_year = day_of_era.saturating_sub(
        year_of_era
            .saturating_mul(365)
            .saturating_add(year_of_era / 4)
            .saturating_sub(year_of_era / 100),
    );
    let march_month = day_of_year.saturating_mul(5).saturating_add(2) / 153;
    let day = day_of_year
        .saturating_sub(march_month.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(1);
    let month = if march_month < 10 {
        march_month.saturating_add(3)
    } else {
        march_month.saturating_sub(9)
    };
    let year = year_of_era
        .saturating_add(era.saturating_mul(400))
        .saturating_add(u64::from(month <= 2));
    (year, month, day)
}

fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}

/// Nom d'élément ou d'attribut : les règles XML pour l'ASCII, tout caractère hors ASCII admis.
fn is_name(name: &str) -> bool {
    let start = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | ':') || !c.is_ascii();
    let mut chars = name.chars();
    chars.next().is_some_and(start)
        && chars.all(|c| start(c) || c.is_ascii_digit() || matches!(c, '-' | '.'))
}

/// Un blanc suit chaque valeur fermée : quick-xml accepte deux attributs collés, pas XML.
fn attributes_are_separated(raw: &str) -> bool {
    let mut quote = None;
    let mut closed = false;
    raw.chars().all(|c| {
        if closed && !c.is_ascii_whitespace() {
            return false;
        }
        closed = false;
        match quote {
            Some(open) if c == open => {
                quote = None;
                closed = true;
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            _ => {}
        }
        true
    })
}

fn is_known_reference(reference: &BytesRef<'_>) -> bool {
    match reference.resolve_char_ref() {
        Ok(Some(c)) => is_xml_char(c),
        Ok(None) => resolve_predefined_entity(reference).is_some(),
        Err(_) => false,
    }
}

/// L'événement CoT de `observation`, `None` si l'UID ou le type porte un caractère que XML
/// interdit. `start` reprend `time`, `how` vaut `h-g-i-g-o` et l'UID sert de `callsign` ; la
/// connexion n'est pas écrite. Une date après 9999 est écrite comme sa dernière milliseconde.
pub(crate) fn write(observation: &CotObservation) -> Option<String> {
    let uid = attribute(observation.uid.as_str())?;
    let cot_type = attribute(observation.cot_type.as_str())?;
    let time = date_time(observation.time);
    let stale = date_time(observation.stale);
    let lat = fixed(i64::from(observation.lat.e7()), 7);
    let lon = fixed(i64::from(observation.lon.e7()), 7);
    let hae = centimetres(observation.hae.map(|hae| i64::from(hae.cm())));
    let ce = centimetres(observation.ce.map(|ce| i64::from(ce.cm())));
    let le = centimetres(observation.le.map(|le| i64::from(le.cm())));
    Some(format!(
        "<event version=\"2.0\" uid=\"{uid}\" type=\"{cot_type}\" time=\"{time}\" \
         start=\"{time}\" stale=\"{stale}\" how=\"h-g-i-g-o\">\
         <point lat=\"{lat}\" lon=\"{lon}\" hae=\"{hae}\" ce=\"{ce}\" le=\"{le}\"/>\
         <detail><contact callsign=\"{uid}\"/></detail></event>"
    ))
}

/// `text` pour une valeur d'attribut entre guillemets. La tabulation et les fins de ligne
/// s'écrivent en référence : telles quelles, elles seraient relues comme des blancs.
fn attribute(text: &str) -> Option<String> {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\t' => escaped.push_str("&#9;"),
            '\n' => escaped.push_str("&#10;"),
            '\r' => escaped.push_str("&#13;"),
            c if is_xml_char(c) => escaped.push(c),
            _ => return None,
        }
    }
    Some(escaped)
}

/// `value` ×10^-`decimals` en décimal, sans flottant.
fn fixed(value: i64, decimals: u32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let scale = 10_u64.saturating_pow(decimals);
    let magnitude = value.unsigned_abs();
    let whole = magnitude.checked_div(scale).unwrap_or_default();
    let fraction = magnitude.checked_rem(scale).unwrap_or_default();
    let width = usize::try_from(decimals).unwrap_or_default();
    format!("{sign}{whole}.{fraction:0width$}")
}

/// Une valeur en mètres, ou [`UNKNOWN`] si elle est absente. La valeur égale à [`UNKNOWN`]
/// s'écrit un millimètre en dessous, qui s'arrondit à elle à la lecture : écrite telle quelle,
/// elle serait relue comme absente.
fn centimetres(value: Option<i64>) -> String {
    match value {
        None => format!("{UNKNOWN}.0"),
        Some(cm) if u64::try_from(cm) == Ok(UNKNOWN.saturating_mul(100)) => {
            format!("{}.999", UNKNOWN.saturating_sub(1))
        }
        Some(cm) => fixed(cm, 2),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_written_date_is_read_back_to_the_millisecond() {
        for (millis, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (999, "1970-01-01T00:00:00.999Z"),
            (86_399_999, "1970-01-01T23:59:59.999Z"),
            (86_400_000, "1970-01-02T00:00:00.000Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (951_868_800_000, "2000-03-01T00:00:00.000Z"),
            (1_700_000_000_123, "2023-11-14T22:13:20.123Z"),
            (1_709_164_800_000, "2024-02-29T00:00:00.000Z"),
            (1_735_689_599_999, "2024-12-31T23:59:59.999Z"),
            (1_735_689_600_000, "2025-01-01T00:00:00.000Z"),
            // 2100 n'est pas bissextile.
            (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
            (253_402_300_799_999, "9999-12-31T23:59:59.999Z"),
        ] {
            assert_eq!(date_time(UnixMillis(millis)), text);
            assert_eq!(unix_millis(text), Some(UnixMillis(millis)), "{text}");
        }
        for millis in [253_402_300_800_000, u64::MAX] {
            assert_eq!(date_time(UnixMillis(millis)), "9999-12-31T23:59:59.999Z");
        }
    }

    fn observation() -> CotObservation {
        CotObservation {
            uid: Uid::new("ANDROID-1").expect("UID"),
            connection: ConnectionId::new("tak").expect("connexion"),
            cot_type: CotType::new("a-f-G-U-C").expect("type"),
            time: UnixMillis(1_700_000_000_123),
            stale: UnixMillis(1_700_000_060_123),
            lat: Latitude::from_e7(488_566_000).expect("latitude"),
            lon: Longitude::from_e7(-5).expect("longitude"),
            hae: Some(Altitude::from_cm(-5)),
            ce: Some(Precision::from_cm(1_250)),
            le: None,
        }
    }

    /// L'événement écrit, relu comme le ferait un client : hors connexion, la même observation.
    fn read_back(event: &str) -> CotObservation {
        let connection = ConnectionId::new("tak").expect("connexion");
        match crate::CotStream::new(connection)
            .push(event.as_bytes())
            .as_slice()
        {
            [Ok(observation)] => observation.clone(),
            read => panic!("{read:?} : {event}"),
        }
    }

    #[test]
    fn an_event_carries_the_original_times_the_position_and_the_uid_as_name() {
        assert_eq!(
            write(&observation()).as_deref(),
            Some(
                "<event version=\"2.0\" uid=\"ANDROID-1\" type=\"a-f-G-U-C\" \
                 time=\"2023-11-14T22:13:20.123Z\" start=\"2023-11-14T22:13:20.123Z\" \
                 stale=\"2023-11-14T22:14:20.123Z\" how=\"h-g-i-g-o\">\
                 <point lat=\"48.8566000\" lon=\"-0.0000005\" hae=\"-0.05\" ce=\"12.50\" \
                 le=\"9999999.0\"/><detail><contact callsign=\"ANDROID-1\"/></detail></event>"
            )
        );
    }

    /// 999 999 900 cm s'écrirait comme « inconnu » : écrit autrement, il est relu exact.
    #[test]
    fn a_value_equal_to_the_unknown_marker_is_read_back_as_itself() {
        let mut observation = observation();
        observation.hae = Some(Altitude::from_cm(999_999_900));
        observation.ce = Some(Precision::from_cm(999_999_900));
        observation.le = Some(Precision::from_cm(999_999_900));
        let event = write(&observation).expect("événement");
        assert_eq!(read_back(&event), observation);
    }

    #[test]
    fn markup_and_blank_characters_of_the_uid_and_type_are_read_back() {
        let mut observation = observation();
        observation.uid = Uid::new("a<b>&\"'\tc\nd\re").expect("UID");
        observation.cot_type = CotType::new("a-<&\">\t").expect("type");
        let event = write(&observation).expect("événement");
        assert!(!event.contains(['\t', '\n', '\r']), "{event:?}");
        assert_eq!(read_back(&event), observation);
    }

    #[test]
    fn a_character_that_xml_forbids_gives_no_event() {
        for forbidden in ["\0", "\u{1}", "\u{1f}", "\u{fffe}", "\u{ffff}"] {
            let mut uid = observation();
            uid.uid = Uid::new(forbidden).expect("UID");
            assert_eq!(write(&uid), None, "{forbidden:?}");
            let mut cot_type = observation();
            cot_type.cot_type = CotType::new(forbidden).expect("type");
            assert_eq!(write(&cot_type), None, "{forbidden:?}");
        }
    }

    /// Les textes les plus longs, de caractères qui s'écrivent le plus long.
    #[test]
    fn the_longest_event_stays_far_under_the_limit_of_an_event() {
        let mut observation = observation();
        observation.uid = Uid::new(&"\"".repeat(64)).expect("UID");
        observation.cot_type = CotType::new(&"\"".repeat(32)).expect("type");
        let event = write(&observation).expect("événement");
        assert!(event.len() < MAX_EVENT_LEN / 8, "{}", event.len());
    }

    fn extreme<T>(low: T, high: T, any: impl Strategy<Value = T>) -> impl Strategy<Value = T>
    where
        T: Clone + core::fmt::Debug + 'static,
    {
        prop_oneof![Just(low), Just(high), any]
    }

    proptest! {
        #[test]
        fn any_writable_observation_is_read_back(
            uid in "[^\\x00-\\x08\\x0b\\x0c\\x0e-\\x1f\u{fffe}\u{ffff}]{1,16}",
            time in extreme(0, 253_402_300_799_999, 0..=253_402_300_799_999_u64),
            stale in extreme(0, 253_402_300_799_999, 0..=253_402_300_799_999_u64),
            lat in extreme(-MAX_LATITUDE_E7, MAX_LATITUDE_E7, -MAX_LATITUDE_E7..=MAX_LATITUDE_E7),
            lon in extreme(-MAX_LONGITUDE_E7, MAX_LONGITUDE_E7, -MAX_LONGITUDE_E7..=MAX_LONGITUDE_E7),
            hae in proptest::option::of(extreme(i32::MIN, i32::MAX, any::<i32>())),
            ce in proptest::option::of(extreme(0, u32::MAX, any::<u32>())),
            le in proptest::option::of(extreme(999_999_899, 999_999_901, any::<u32>())),
        ) {
            prop_assume!(uid.len() <= 64);
            let mut observation = observation();
            observation.uid = Uid::new(&uid).expect("UID");
            observation.time = UnixMillis(time);
            observation.stale = UnixMillis(stale);
            observation.lat = Latitude::from_e7(lat).expect("latitude");
            observation.lon = Longitude::from_e7(lon).expect("longitude");
            observation.hae = hae.map(Altitude::from_cm);
            observation.ce = ce.map(Precision::from_cm);
            observation.le = le.map(Precision::from_cm);
            prop_assert_eq!(read_back(&write(&observation).expect("événement")), observation);
        }
    }

    proptest::proptest! {
        #[test]
        fn any_date_up_to_9999_is_read_back(millis in 0..=253_402_300_799_999_u64) {
            proptest::prop_assert_eq!(unix_millis(&date_time(UnixMillis(millis))), Some(UnixMillis(millis)));
        }
    }

    /// La découpe ne donne jamais ces tranches : le garde se teste ici.
    #[test]
    fn a_slice_whose_root_does_not_end_on_the_last_byte_refuses_the_stream() {
        let connection = ConnectionId::new("tak").expect("connexion");
        for slice in [
            "<event/><a/>",
            "<event></event> ",
            "<event><a></a>",
            "<event",
        ] {
            assert_eq!(
                parse(slice.as_bytes(), &connection),
                Err(Refusal::Stream(StreamError::Ambiguous)),
                "{slice}"
            );
        }
    }
}
