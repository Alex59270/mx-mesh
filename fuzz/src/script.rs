//! Format des scripts : un octet d'opération suivi de ses champs. [`Reader`] le lit, [`Script`]
//! l'écrit.

pub(crate) const RAW: u8 = 0;
pub(crate) const TICK: u8 = 1;
pub(crate) const LINK_UP: u8 = 2;
pub(crate) const LINK_DOWN: u8 = 3;
pub(crate) const LINK_READY: u8 = 4;
pub(crate) const WRITE: u8 = 5;
pub(crate) const BUILT: u8 = 6;

pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self(data)
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    /// Les `len` octets suivants, ou tout ce qui reste.
    pub(crate) fn bytes(&mut self, len: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(len.min(self.0.len()));
        self.0 = rest;
        taken
    }
}

/// Instant d'un événement : avance des deux horloges, en millisecondes, chacune entre -128 et 127.
#[derive(Debug, Clone, Copy)]
pub struct Advance {
    pub unix: i8,
    pub monotonic: i8,
}

/// Écrivain de scripts, pour les graines.
#[derive(Debug, Default)]
pub struct Script(Vec<u8>);

impl Script {
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.0
    }

    fn clock(&mut self, advance: Advance) {
        for delta in [advance.unix, advance.monotonic] {
            self.0.extend([delta.cast_unsigned(), 0]);
        }
    }

    pub fn link_up(&mut self, link: u8, advance: Advance) -> &mut Self {
        self.0.extend([LINK_UP, link]);
        self.clock(advance);
        self
    }

    pub fn link_down(&mut self, link: u8) -> &mut Self {
        self.0.extend([LINK_DOWN, link]);
        self
    }

    pub fn link_ready(&mut self, link: u8, bytes: u16, advance: Advance) -> &mut Self {
        self.0.extend([LINK_READY, link]);
        self.0.extend(bytes.to_be_bytes());
        self.clock(advance);
        self
    }

    pub fn tick(&mut self, advance: Advance) -> &mut Self {
        self.0.push(TICK);
        self.clock(advance);
        self
    }

    /// Écriture locale de l'entité de rang `entity`, mutation de sorte `mutation`.
    pub fn write(
        &mut self,
        entity: u8,
        priority: u8,
        mutation: u8,
        value: &[u8],
        advance: Advance,
    ) -> &mut Self {
        let len = u8::try_from(value.len()).expect("valeur courte");
        self.0.extend([WRITE, entity, priority, mutation, len]);
        self.0.extend_from_slice(value);
        self.clock(advance);
        self
    }

    /// Trame reçue telle quelle de `peer` sur `link`.
    pub fn frame(&mut self, link: u8, peer: u8, bytes: &[u8], advance: Advance) -> &mut Self {
        let len = u16::try_from(bytes.len()).expect("trame courte");
        self.0.extend([RAW, link, peer, 0]);
        self.clock(advance);
        self.0.extend(len.to_be_bytes());
        self.0.extend_from_slice(bytes);
        self
    }
}
