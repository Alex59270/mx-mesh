//! Horloge logique hybride (D-008, D-022, D-042).

/// Horodatage logique hybride sur 64 bits : 48 bits de millisecondes Unix, puis 16 bits de
/// compteur (D-008).
///
/// L'ordre total des opérations départage les égalités d'HLC par `author`, puis par `OpId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Hlc(u64);

/// Largeur du compteur, sous les millisecondes.
const COUNTER_BITS: u32 = 16;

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
    pub fn local_write(self, now: UnixMillis) -> Result<Self, std::convert::Infallible> {
        // Les millisecondes sont au-dessus du compteur : ajouter 1 à la valeur brute
        // incrémente le compteur et, quand il est saturé, avance la milliseconde (D-042).
        Ok(Self((now.0 << COUNTER_BITS).max(self.0 + 1)))
    }
}
