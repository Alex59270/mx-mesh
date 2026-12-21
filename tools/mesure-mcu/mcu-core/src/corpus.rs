use core::fmt;

pub const CORPUS_MAGIC: [u8; 4] = *b"MXMC";
pub const CORPUS_VERSION: u8 = 1;

/// Métadonnées d'un corpus binaire pré-signé stocké en Flash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CorpusHeader {
    pub entities: u32,
    pub ops_per_entity: u32,
    pub seed: u64,
    pub base_hlc: u64,
    pub admin_key: [u8; 32],
    pub op_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorpusError {
    Truncated,
    BadMagic,
    UnsupportedVersion(u8),
    CountMismatch,
    TrailingBytes,
}

impl fmt::Display for CorpusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "corpus binaire tronqué"),
            Self::BadMagic => write!(f, "en-tête de corpus invalide"),
            Self::UnsupportedVersion(v) => write!(f, "version de corpus non supportée : {v}"),
            Self::CountMismatch => write!(f, "nombre d'opérations incohérent avec l'en-tête"),
            Self::TrailingBytes => write!(f, "octets superflus en fin de corpus"),
        }
    }
}

struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], CorpusError> {
        if self.rest.len() < len {
            return Err(CorpusError::Truncated);
        }
        let (head, tail) = self.rest.split_at(len);
        self.rest = tail;
        Ok(head)
    }

    fn read_u8(&mut self) -> Result<u8, CorpusError> {
        Ok(self.take(1)?[0])
    }

    fn read_u16(&mut self) -> Result<u16, CorpusError> {
        let bytes: [u8; 2] = self
            .take(2)?
            .try_into()
            .map_err(|_| CorpusError::Truncated)?;
        Ok(u16::from_le_bytes(bytes))
    }

    fn read_u32(&mut self) -> Result<u32, CorpusError> {
        let bytes: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| CorpusError::Truncated)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_u64(&mut self) -> Result<u64, CorpusError> {
        let bytes: [u8; 8] = self
            .take(8)?
            .try_into()
            .map_err(|_| CorpusError::Truncated)?;
        Ok(u64::from_le_bytes(bytes))
    }
}

/// Lecteur zéro-copie d'un corpus pré-signé embarqué en Flash.
#[derive(Debug, Clone, Copy)]
pub struct CorpusReader<'a> {
    header: CorpusHeader,
    enrolment: &'a [u8],
    revocation: &'a [u8],
    frames_blob: &'a [u8],
}

impl<'a> CorpusReader<'a> {
    /// Valide l'en-tête et la structure de toutes les trames sans allocation sur le tas.
    ///
    /// # Errors
    ///
    /// Rend [`CorpusError`] si le tampon est tronqué, mal formé ou contient des octets superflus.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, CorpusError> {
        let mut cursor = Cursor { rest: bytes };
        let magic = cursor.take(4)?;
        if magic != CORPUS_MAGIC {
            return Err(CorpusError::BadMagic);
        }
        let version = cursor.read_u8()?;
        if version != CORPUS_VERSION {
            return Err(CorpusError::UnsupportedVersion(version));
        }
        let _reserved = cursor.take(3)?;
        let entities = cursor.read_u32()?;
        let ops_per_entity = cursor.read_u32()?;
        let seed = cursor.read_u64()?;
        let base_hlc = cursor.read_u64()?;
        let admin_key: [u8; 32] = cursor
            .take(32)?
            .try_into()
            .map_err(|_| CorpusError::Truncated)?;

        let enrolment_len =
            usize::try_from(cursor.read_u32()?).map_err(|_| CorpusError::Truncated)?;
        let enrolment = cursor.take(enrolment_len)?;
        let revocation_len =
            usize::try_from(cursor.read_u32()?).map_err(|_| CorpusError::Truncated)?;
        let revocation = cursor.take(revocation_len)?;
        let op_count = cursor.read_u32()?;

        let expected = entities
            .checked_mul(ops_per_entity)
            .ok_or(CorpusError::CountMismatch)?;
        if op_count != expected {
            return Err(CorpusError::CountMismatch);
        }

        let frames_blob = cursor.rest;
        for _ in 0..op_count {
            let len = usize::from(cursor.read_u16()?);
            let _ = cursor.take(len)?;
        }
        if !cursor.rest.is_empty() {
            return Err(CorpusError::TrailingBytes);
        }

        Ok(Self {
            header: CorpusHeader {
                entities,
                ops_per_entity,
                seed,
                base_hlc,
                admin_key,
                op_count,
            },
            enrolment,
            revocation,
            frames_blob,
        })
    }

    #[must_use]
    pub const fn header(&self) -> CorpusHeader {
        self.header
    }

    #[must_use]
    pub const fn enrolment_frame(&self) -> &'a [u8] {
        self.enrolment
    }

    #[must_use]
    pub const fn revocation_frame(&self) -> &'a [u8] {
        self.revocation
    }

    #[must_use]
    pub const fn frames(&self) -> FrameIter<'a> {
        FrameIter {
            rest: self.frames_blob,
            remaining: self.header.op_count,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FrameIter<'a> {
    rest: &'a [u8],
    remaining: u32,
}

impl<'a> Iterator for FrameIter<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 || self.rest.len() < 2 {
            return None;
        }
        let len = usize::from(u16::from_le_bytes([self.rest[0], self.rest[1]]));
        let rest = &self.rest[2..];
        if rest.len() < len {
            self.remaining = 0;
            return None;
        }
        let (frame, tail) = rest.split_at(len);
        self.rest = tail;
        self.remaining -= 1;
        Some(frame)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let count = usize::try_from(self.remaining).unwrap_or(usize::MAX);
        (count, Some(count))
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::{CorpusError, CorpusReader, CORPUS_MAGIC, CORPUS_VERSION};

    fn build_raw(enrolment: &[u8], revocation: &[u8], frames: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&CORPUS_MAGIC);
        out.push(CORPUS_VERSION);
        out.extend_from_slice(&[0u8; 3]);
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(frames.len() as u32 / 2).to_le_bytes());
        out.extend_from_slice(&1u64.to_le_bytes());
        out.extend_from_slice(&0x019b_76da_a800_0000u64.to_le_bytes());
        out.extend_from_slice(&[0xABu8; 32]);
        out.extend_from_slice(&(enrolment.len() as u32).to_le_bytes());
        out.extend_from_slice(enrolment);
        out.extend_from_slice(&(revocation.len() as u32).to_le_bytes());
        out.extend_from_slice(revocation);
        out.extend_from_slice(&(frames.len() as u32).to_le_bytes());
        for frame in frames {
            out.extend_from_slice(&(frame.len() as u16).to_le_bytes());
            out.extend_from_slice(frame);
        }
        out
    }

    #[test]
    fn parses_valid_binary_corpus_zero_copy() {
        let blob = build_raw(b"enrol", b"revok", &[b"f1", b"frame2"]);
        let reader = CorpusReader::parse(&blob).expect("corpus valide");
        assert_eq!(reader.header().entities, 2);
        assert_eq!(reader.header().ops_per_entity, 1);
        assert_eq!(reader.header().seed, 1);
        assert_eq!(reader.header().admin_key, [0xABu8; 32]);
        assert_eq!(reader.enrolment_frame(), b"enrol");
        assert_eq!(reader.revocation_frame(), b"revok");
        let frames: Vec<&[u8]> = reader.frames().collect();
        assert_eq!(frames, alloc::vec![&b"f1"[..], &b"frame2"[..]]);
    }

    #[test]
    fn rejects_corrupted_or_truncated_corpus() {
        assert_eq!(
            CorpusReader::parse(b"MX").unwrap_err(),
            CorpusError::Truncated
        );
        let mut bad_magic = build_raw(b"e", b"r", &[b"a", b"b"]);
        bad_magic[0] = b'X';
        assert_eq!(
            CorpusReader::parse(&bad_magic).unwrap_err(),
            CorpusError::BadMagic
        );
        let mut trailing = build_raw(b"e", b"r", &[b"a", b"b"]);
        trailing.push(0xFF);
        assert_eq!(
            CorpusReader::parse(&trailing).unwrap_err(),
            CorpusError::TrailingBytes
        );
    }
}
