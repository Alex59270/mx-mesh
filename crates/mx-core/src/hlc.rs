//! Horloge logique hybride (D-008, D-022, D-042).

/// Horodatage logique hybride sur 64 bits : 48 bits de millisecondes Unix, puis 16 bits de
/// compteur (D-008).
///
/// L'ordre total des opérations départage les égalités d'HLC par `author`, puis par `OpId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Hlc(u64);

/// Plafond de dérive par défaut, en millisecondes (D-022).
pub const DEFAULT_MAX_DRIFT_MS: u64 = 5_000;

/// Largeur du compteur, sous les millisecondes.
const COUNTER_BITS: u32 = 16;

/// Plus grand temps physique représentable : 2⁴⁸ − 1 ms.
const MAX_MILLIS: u64 = u64::MAX >> COUNTER_BITS;

/// Temps physique : millisecondes Unix, passées en paramètre au calcul de l'HLC (D-022).
///
/// Le cœur ne lit jamais d'horloge (D-002). Distinct de [`Millis`](crate::Millis), temps
/// local monotone qui ne circule pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct UnixMillis(pub u64);

impl Hlc {
    /// Construit un HLC à partir de sa représentation brute sur le fil.
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Représentation brute sur le fil.
    pub const fn to_raw(self) -> u64 {
        self.0
    }

    /// HLC d'une écriture locale, `self` étant le dernier HLC du nœud.
    ///
    /// Le résultat est strictement supérieur à `self`, même si `now` stagne ou recule.
    ///
    /// # Errors
    ///
    /// [`HlcError::PhysicalTimeOutOfRange`] si `now` ne tient pas sur 48 bits ;
    /// [`HlcError::Exhausted`] si `self` est le plus grand HLC.
    pub fn local_write(self, now: UnixMillis) -> Result<Self, HlcError> {
        Self::successor(self, Self::at(now)?)
    }

    /// HLC du nœud après réception de `remote`, `self` étant son dernier HLC.
    ///
    /// Le résultat est strictement supérieur à `self` et à `remote`. La dérive porte sur les
    /// seules millisecondes de `remote` ; `max_drift_ms` vaut [`DEFAULT_MAX_DRIFT_MS`] sauf
    /// configuration contraire. En cas d'erreur, l'appelant garde `self`.
    ///
    /// # Errors
    ///
    /// [`HlcError::DriftExceeded`] si `remote` dépasse `now + max_drift_ms` ;
    /// [`HlcError::PhysicalTimeOutOfRange`] si `now` ne tient pas sur 48 bits ;
    /// [`HlcError::Exhausted`] s'il n'existe pas d'HLC supérieur.
    pub fn receive(
        self,
        remote: Self,
        now: UnixMillis,
        max_drift_ms: u64,
    ) -> Result<Self, HlcError> {
        let physical = Self::at(now)?;
        if remote.0 >> COUNTER_BITS > now.0.saturating_add(max_drift_ms) {
            return Err(HlcError::DriftExceeded {
                remote,
                now,
                max_drift_ms,
            });
        }
        Self::successor(self.max(remote), physical)
    }

    /// Premier HLC de la milliseconde `now`, compteur à 0.
    fn at(now: UnixMillis) -> Result<Self, HlcError> {
        if now.0 > MAX_MILLIS {
            return Err(HlcError::PhysicalTimeOutOfRange(now));
        }
        Ok(Self(now.0 << COUNTER_BITS))
    }

    /// Le plus petit HLC à la fois supérieur à `seen` et au moins égal à `physical`.
    fn successor(seen: Self, physical: Self) -> Result<Self, HlcError> {
        // Les millisecondes sont au-dessus du compteur : ajouter 1 à la valeur brute
        // incrémente le compteur et, quand il est saturé, avance la milliseconde (D-042).
        let next = seen.0.checked_add(1).ok_or(HlcError::Exhausted)?;
        Ok(Self(next).max(physical))
    }
}

/// Échec du calcul d'un HLC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HlcError {
    /// Le temps physique ne tient pas sur les 48 bits de l'HLC (D-042).
    #[error("temps physique hors des 48 bits : {} ms", .0.0)]
    PhysicalTimeOutOfRange(UnixMillis),
    /// L'HLC reçu dépasse le plafond de dérive (D-008, D-022).
    #[error("HLC reçu au-delà de {} ms + {max_drift_ms} ms de dérive", .now.0)]
    DriftExceeded {
        /// HLC refusé.
        remote: Hlc,
        /// Temps physique local à la réception.
        now: UnixMillis,
        /// Plafond appliqué.
        max_drift_ms: u64,
    },
    /// Aucun HLC n'est supérieur : les 64 bits sont épuisés.
    #[error("HLC épuisé : aucune valeur supérieure sur 64 bits")]
    Exhausted,
}
