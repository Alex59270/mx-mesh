use std::fmt;

const ELF_MAGIC: [u8; 4] = *b"\x7fELF";
const ELFCLASS32: u8 = 1;
const ELFDATA2LSB: u8 = 1;
const PT_LOAD: u32 = 1;
const SHF_ALLOC: u32 = 0x2;

/// Tailles statiques extraites d'un binaire ELF32 ARM (Cortex-M).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElfSizes {
    pub flash_bytes: u64,
    pub text_bytes: u64,
    pub rodata_bytes: u64,
    pub data_bytes: u64,
    pub bss_bytes: u64,
    pub uninit_bytes: u64,
    pub ram_static_bytes: u64,
    pub stack_reserved_bytes: u64,
    pub ram_total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfError {
    TooShort,
    BadMagic,
    NotElf32LittleEndian,
    OutOfBounds,
}

impl fmt::Display for ElfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => write!(f, "fichier ELF trop court"),
            Self::BadMagic => write!(f, "signature ELF absente"),
            Self::NotElf32LittleEndian => write!(f, "ELF32 petit-boutiste attendu"),
            Self::OutOfBounds => write!(f, "table d'en-têtes ELF hors limites"),
        }
    }
}

fn read_u16(bytes: &[u8], off: usize) -> Result<u16, ElfError> {
    let slice = bytes.get(off..off + 2).ok_or(ElfError::OutOfBounds)?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], off: usize) -> Result<u32, ElfError> {
    let slice = bytes.get(off..off + 4).ok_or(ElfError::OutOfBounds)?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn cstr_at(table: &[u8], offset: usize) -> &str {
    let Some(tail) = table.get(offset..) else {
        return "";
    };
    let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    std::str::from_utf8(&tail[..end]).unwrap_or("")
}

/// Analyse les segments `PT_LOAD` et les sections `SHF_ALLOC` d'un binaire ELF32 Cortex-M
/// pour calculer l'occupation Flash, RAM statique (`.data`, `.bss`, `.uninit`) et la pile
/// réservée au sommet de la RAM (`[ram_origin, ram_origin + ram_len)`).
///
/// # Errors
///
/// Rend [`ElfError`] si le tampon n'est pas un ELF32 petit-boutiste valide.
pub fn parse_elf32_sizes(
    bytes: &[u8],
    ram_origin: u64,
    ram_len: u64,
) -> Result<ElfSizes, ElfError> {
    if bytes.len() < 52 {
        return Err(ElfError::TooShort);
    }
    if bytes[0..4] != ELF_MAGIC {
        return Err(ElfError::BadMagic);
    }
    if bytes[4] != ELFCLASS32 || bytes[5] != ELFDATA2LSB {
        return Err(ElfError::NotElf32LittleEndian);
    }

    let phoff = usize::try_from(read_u32(bytes, 28)?).map_err(|_| ElfError::OutOfBounds)?;
    let shoff = usize::try_from(read_u32(bytes, 32)?).map_err(|_| ElfError::OutOfBounds)?;
    let phentsize = usize::from(read_u16(bytes, 42)?);
    let phnum = usize::from(read_u16(bytes, 44)?);
    let shentsize = usize::from(read_u16(bytes, 46)?);
    let shnum = usize::from(read_u16(bytes, 48)?);
    let shstrndx = usize::from(read_u16(bytes, 50)?);

    let mut flash_bytes = 0u64;
    if phentsize >= 24 {
        for idx in 0..phnum {
            let base = phoff
                .checked_add(idx.checked_mul(phentsize).ok_or(ElfError::OutOfBounds)?)
                .ok_or(ElfError::OutOfBounds)?;
            let p_type = read_u32(bytes, base)?;
            if p_type == PT_LOAD {
                let p_filesz = u64::from(read_u32(bytes, base + 16)?);
                flash_bytes = flash_bytes.saturating_add(p_filesz);
            }
        }
    }

    let shstrtab: &[u8] = if shstrndx < shnum && shentsize >= 40 {
        let str_base = shoff
            .checked_add(
                shstrndx
                    .checked_mul(shentsize)
                    .ok_or(ElfError::OutOfBounds)?,
            )
            .ok_or(ElfError::OutOfBounds)?;
        let str_off =
            usize::try_from(read_u32(bytes, str_base + 16)?).map_err(|_| ElfError::OutOfBounds)?;
        let str_size =
            usize::try_from(read_u32(bytes, str_base + 20)?).map_err(|_| ElfError::OutOfBounds)?;
        bytes
            .get(str_off..str_off.saturating_add(str_size))
            .ok_or(ElfError::OutOfBounds)?
    } else {
        &[]
    };

    let ram_end = ram_origin.saturating_add(ram_len);
    let mut text_bytes = 0u64;
    let mut rodata_bytes = 0u64;
    let mut data_bytes = 0u64;
    let mut bss_bytes = 0u64;
    let mut uninit_bytes = 0u64;
    let mut ram_high_water = ram_origin;

    if shentsize >= 40 {
        for idx in 0..shnum {
            let base = shoff
                .checked_add(idx.checked_mul(shentsize).ok_or(ElfError::OutOfBounds)?)
                .ok_or(ElfError::OutOfBounds)?;
            let sh_name =
                usize::try_from(read_u32(bytes, base)?).map_err(|_| ElfError::OutOfBounds)?;
            let sh_flags = read_u32(bytes, base + 8)?;
            let sh_addr = u64::from(read_u32(bytes, base + 12)?);
            let sh_size = u64::from(read_u32(bytes, base + 20)?);
            if sh_flags & SHF_ALLOC == 0 || sh_size == 0 {
                continue;
            }
            let name = cstr_at(shstrtab, sh_name);
            match name {
                ".text" | ".vector_table" => text_bytes = text_bytes.saturating_add(sh_size),
                ".rodata" => rodata_bytes = rodata_bytes.saturating_add(sh_size),
                ".data" => data_bytes = data_bytes.saturating_add(sh_size),
                ".bss" => bss_bytes = bss_bytes.saturating_add(sh_size),
                ".uninit" => uninit_bytes = uninit_bytes.saturating_add(sh_size),
                _ => {}
            }
            if sh_addr >= ram_origin && sh_addr < ram_end {
                let sec_end = sh_addr.saturating_add(sh_size).min(ram_end);
                if sec_end > ram_high_water {
                    ram_high_water = sec_end;
                }
            }
        }
    }

    let ram_static_bytes = ram_high_water.saturating_sub(ram_origin);
    let stack_reserved_bytes = ram_len.saturating_sub(ram_static_bytes);

    Ok(ElfSizes {
        flash_bytes,
        text_bytes,
        rodata_bytes,
        data_bytes,
        bss_bytes,
        uninit_bytes,
        ram_static_bytes,
        stack_reserved_bytes,
        ram_total_bytes: ram_len,
    })
}

#[cfg(test)]
mod tests {
    use super::{parse_elf32_sizes, ElfError};

    fn make_synthetic_elf() -> Vec<u8> {
        let mut buf = vec![0u8; 512];
        buf[0..4].copy_from_slice(b"\x7fELF");
        buf[4] = 1; // ELFCLASS32
        buf[5] = 1; // ELFDATA2LSB
        buf[6] = 1; // EV_CURRENT
        buf[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
        let phoff: u32 = 64;
        buf[28..32].copy_from_slice(&phoff.to_le_bytes());
        buf[42..44].copy_from_slice(&32u16.to_le_bytes());
        buf[44..46].copy_from_slice(&1u16.to_le_bytes());
        let ph = phoff as usize;
        buf[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes());
        buf[ph + 16..ph + 20].copy_from_slice(&0x1400u32.to_le_bytes());
        buf[ph + 20..ph + 24].copy_from_slice(&0x1400u32.to_le_bytes());

        let strtab_off: u32 = 400;
        let names = b"\0.text\0.rodata\0.data\0.bss\0.uninit\0.shstrtab\0";
        buf[strtab_off as usize..strtab_off as usize + names.len()].copy_from_slice(names);

        let shoff: u32 = 128;
        buf[32..36].copy_from_slice(&shoff.to_le_bytes());
        buf[46..48].copy_from_slice(&40u16.to_le_bytes());
        buf[48..50].copy_from_slice(&7u16.to_le_bytes());
        buf[50..52].copy_from_slice(&6u16.to_le_bytes());

        let write_sh = |buf: &mut [u8],
                        idx: usize,
                        name: u32,
                        kind: u32,
                        flags: u32,
                        addr: u32,
                        off: u32,
                        size: u32| {
            let base = shoff as usize + idx * 40;
            buf[base..base + 4].copy_from_slice(&name.to_le_bytes());
            buf[base + 4..base + 8].copy_from_slice(&kind.to_le_bytes());
            buf[base + 8..base + 12].copy_from_slice(&flags.to_le_bytes());
            buf[base + 12..base + 16].copy_from_slice(&addr.to_le_bytes());
            buf[base + 16..base + 20].copy_from_slice(&off.to_le_bytes());
            buf[base + 20..base + 24].copy_from_slice(&size.to_le_bytes());
        };
        write_sh(&mut buf, 1, 1, 1, 0x6, 0x0000_0000, 0, 0x1000);
        write_sh(&mut buf, 2, 7, 1, 0x2, 0x0000_1000, 0, 0x300);
        write_sh(&mut buf, 3, 15, 1, 0x3, 0x2000_0000, 0, 0x100);
        write_sh(&mut buf, 4, 21, 8, 0x3, 0x2000_0100, 0, 0x400);
        write_sh(&mut buf, 5, 26, 8, 0x3, 0x2000_0500, 0, 0x30000);
        write_sh(&mut buf, 6, 34, 3, 0x0, 0, strtab_off, names.len() as u32);
        buf
    }

    #[test]
    fn extracts_flash_ram_and_reserved_stack_from_elf32() {
        let elf = make_synthetic_elf();
        let sizes = parse_elf32_sizes(&elf, 0x2000_0000, 0x40000).expect("elf valide");
        assert_eq!(sizes.flash_bytes, 0x1400);
        assert_eq!(sizes.text_bytes, 0x1000);
        assert_eq!(sizes.rodata_bytes, 0x300);
        assert_eq!(sizes.data_bytes, 0x100);
        assert_eq!(sizes.bss_bytes, 0x400);
        assert_eq!(sizes.uninit_bytes, 0x30000);
        assert_eq!(sizes.ram_static_bytes, 0x30500);
        assert_eq!(sizes.stack_reserved_bytes, 0x40000 - 0x30500);
    }

    #[test]
    fn rejects_invalid_elf() {
        assert_eq!(
            parse_elf32_sizes(b"nope", 0x2000_0000, 0x40000).unwrap_err(),
            ElfError::TooShort
        );
    }
}
