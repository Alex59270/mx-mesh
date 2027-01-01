use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

const ELF_MAGIC: [u8; 4] = *b"\x7fELF";
const ELFCLASS32: u8 = 1;
const ELFDATA2LSB: u8 = 1;
const PT_LOAD: u32 = 1;
const SHF_ALLOC: u32 = 0x2;
const SHT_SYMTAB: u32 = 2;
const STT_FUNC: u8 = 2;
const HOOK_RENODE: &str = "mx_renode_snapshot_insns";
/// Entre la boucle compacte (868 o) et la compression déroulée (26 632 o).
const SHA512_COMPACT_MAX: u64 = 4096;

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
    NoFunctionSymbol,
}

impl std::error::Error for ElfError {}

impl fmt::Display for ElfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => write!(f, "fichier ELF trop court"),
            Self::BadMagic => write!(f, "signature ELF absente"),
            Self::NotElf32LittleEndian => write!(f, "ELF32 petit-boutiste attendu"),
            Self::OutOfBounds => write!(f, "table d'en-têtes ELF hors limites"),
            Self::NoFunctionSymbol => write!(f, "aucune fonction dans la table des symboles"),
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

fn verifier_entete(bytes: &[u8]) -> Result<(), ElfError> {
    if bytes.len() < 52 {
        return Err(ElfError::TooShort);
    }
    if bytes[0..4] != ELF_MAGIC {
        return Err(ElfError::BadMagic);
    }
    if bytes[4] != ELFCLASS32 || bytes[5] != ELFDATA2LSB {
        return Err(ElfError::NotElf32LittleEndian);
    }
    Ok(())
}

fn entete_de_section(shoff: usize, shentsize: usize, idx: usize) -> Result<usize, ElfError> {
    idx.checked_mul(shentsize)
        .and_then(|decalage| shoff.checked_add(decalage))
        .ok_or(ElfError::OutOfBounds)
}

fn contenu(bytes: &[u8], entete: usize) -> Result<&[u8], ElfError> {
    let debut =
        usize::try_from(read_u32(bytes, entete + 16)?).map_err(|_| ElfError::OutOfBounds)?;
    let taille =
        usize::try_from(read_u32(bytes, entete + 20)?).map_err(|_| ElfError::OutOfBounds)?;
    bytes
        .get(debut..debut.saturating_add(taille))
        .ok_or(ElfError::OutOfBounds)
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
    verifier_entete(bytes)?;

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

/// Ce que l'ELF dit des deux réglages de taille du firmware.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reglages {
    /// `None` : le symbole de compression SHA-512 est absent de la table.
    pub sha512_compress_bytes: Option<u64>,
    /// Symboles de fonction qui partagent l'adresse d'un autre.
    pub fonctions_fusionnees: u64,
    /// Le symbole accroché par Renode partage son adresse : les comptes d'instructions seraient
    /// faux.
    pub hook_partage: bool,
}

/// Lit la table des symboles d'un ELF32, sans les symboles de taille nulle. Un ELF sans cette
/// table rend `None` et zéro fusion, que [`Reglages::verifier`] refuse toujours.
///
/// # Errors
///
/// Rend [`ElfError`] si le tampon n'est pas un ELF32 petit-boutiste valide.
pub fn parse_elf32_reglages(bytes: &[u8]) -> Result<Reglages, ElfError> {
    // Par adresse : noms distincts des fonctions.
    let mut fonctions: BTreeMap<u32, BTreeSet<&str>> = BTreeMap::new();
    let mut sha512_compress_bytes = None;
    pour_chaque_fonction(bytes, |nom, adresse, taille| {
        if nom.contains("sha2") && nom.contains("11compress512") {
            sha512_compress_bytes = Some(u64::from(taille));
        }
        fonctions.entry(adresse).or_default().insert(nom);
    })?;

    let mut fonctions_fusionnees = 0u64;
    let mut hook_partage = false;
    for noms in fonctions.values() {
        let partages = u64::try_from(noms.len().saturating_sub(1)).unwrap_or(u64::MAX);
        fonctions_fusionnees = fonctions_fusionnees.saturating_add(partages);
        hook_partage |= noms.len() > 1 && noms.contains(HOOK_RENODE);
    }
    Ok(Reglages {
        sha512_compress_bytes,
        fonctions_fusionnees,
        hook_partage,
    })
}

/// Vrai si un symbole de fonction de taille non nulle a `fragment` dans son nom. Un ELF sans
/// table des symboles rend `false`.
///
/// # Errors
///
/// Rend [`ElfError`] si le tampon n'est pas un ELF32 petit-boutiste valide.
pub fn contient_un_symbole(bytes: &[u8], fragment: &str) -> Result<bool, ElfError> {
    let mut trouve = false;
    pour_chaque_fonction(bytes, |nom, _, _| trouve |= nom.contains(fragment))?;
    Ok(trouve)
}

/// Nom d'une fonction des tris de `core` présente dans la table des symboles, démanglé ou non.
/// `None` ne dit rien d'un tri que le compilateur a entièrement intégré à son appelant.
///
/// # Errors
///
/// Rend [`ElfError`] si le tampon n'est pas un ELF32 petit-boutiste valide, et
/// [`ElfError::NoFunctionSymbol`] sans table des symboles ou sans fonction dans cette table.
pub fn tri_de_core(bytes: &[u8]) -> Result<Option<&str>, ElfError> {
    const FORMES: [&str; 3] = ["4core5slice4sort", "core..slice..sort", "core::slice::sort"];
    let mut trouve = None;
    let mut vu = false;
    pour_chaque_fonction(bytes, |nom, _, _| {
        vu = true;
        if trouve.is_none() && FORMES.iter().any(|forme| nom.contains(forme)) {
            trouve = Some(nom);
        }
    })?;
    if !vu {
        return Err(ElfError::NoFunctionSymbol);
    }
    Ok(trouve)
}

/// Appelle `visite(nom, adresse, taille)` pour chaque fonction de taille non nulle.
fn pour_chaque_fonction<'a>(
    bytes: &'a [u8],
    mut visite: impl FnMut(&'a str, u32, u32),
) -> Result<(), ElfError> {
    verifier_entete(bytes)?;
    let shoff = usize::try_from(read_u32(bytes, 32)?).map_err(|_| ElfError::OutOfBounds)?;
    let shentsize = usize::from(read_u16(bytes, 46)?);
    let shnum = usize::from(read_u16(bytes, 48)?);
    for idx in 0..shnum {
        let base = entete_de_section(shoff, shentsize, idx)?;
        if read_u32(bytes, base + 4)? != SHT_SYMTAB {
            continue;
        }
        let lien =
            usize::try_from(read_u32(bytes, base + 24)?).map_err(|_| ElfError::OutOfBounds)?;
        let noms = contenu(bytes, entete_de_section(shoff, shentsize, lien)?)?;
        for symbole in contenu(bytes, base)?.as_chunks::<16>().0 {
            let taille = read_u32(symbole, 8)?;
            if symbole[12] & 0xf != STT_FUNC || read_u16(symbole, 14)? == 0 || taille == 0 {
                continue;
            }
            let debut =
                usize::try_from(read_u32(symbole, 0)?).map_err(|_| ElfError::OutOfBounds)?;
            visite(cstr_at(noms, debut), read_u32(symbole, 4)?, taille);
        }
    }
    Ok(())
}

impl Reglages {
    /// Compare l'ELF aux réglages attendus : `sha2` compact et fusion des fonctions identiques.
    /// `Ok` ne prouve ni le niveau de fusion (`all` ou `safe`) ni le mode de SHA-256.
    ///
    /// # Errors
    ///
    /// Rend le premier écart : symbole de compression absent, `sha2` ou fusion différents de
    /// l'attendu, ou hook Renode fusionné.
    pub fn verifier(&self, sha2_compact: bool, icf: bool) -> Result<(), String> {
        let octets = self
            .sha512_compress_bytes
            .ok_or("symbole de compression SHA-512 introuvable")?;
        if (octets <= SHA512_COMPACT_MAX) != sha2_compact {
            return Err(format!(
                "sha2 compact attendu={sha2_compact}, compress512 pèse {octets} o"
            ));
        }
        if (self.fonctions_fusionnees > 0) != icf {
            return Err(format!(
                "fusion des fonctions attendue={icf}, fonctions fusionnées : {}",
                self.fonctions_fusionnees
            ));
        }
        if self.hook_partage {
            return Err(format!("{HOOK_RENODE} partage son adresse"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_elf32_reglages, parse_elf32_sizes, tri_de_core, ElfError, Reglages};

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

    /// ELF réduit à une table de symboles : `(nom, adresse, taille)`, tous de type fonction.
    fn elf_de_symboles(symboles: &[(&str, u32, u32)]) -> Vec<u8> {
        let mut noms = vec![0u8];
        let mut table = vec![0u8; 16];
        for (nom, adresse, taille) in symboles {
            let debut = u32::try_from(noms.len()).expect("court");
            noms.extend_from_slice(nom.as_bytes());
            noms.push(0);
            table.extend_from_slice(&debut.to_le_bytes());
            table.extend_from_slice(&adresse.to_le_bytes());
            table.extend_from_slice(&taille.to_le_bytes());
            table.extend_from_slice(&[0x12, 0, 1, 0]);
        }
        let mut buf = vec![0u8; 52];
        buf[0..6].copy_from_slice(b"\x7fELF\x01\x01");
        let table_off = u32::try_from(buf.len()).expect("court");
        buf.extend_from_slice(&table);
        let noms_off = u32::try_from(buf.len()).expect("court");
        buf.extend_from_slice(&noms);
        let shoff = u32::try_from(buf.len()).expect("court");
        let table_len = u32::try_from(table.len()).expect("court");
        let noms_len = u32::try_from(noms.len()).expect("court");
        buf[32..36].copy_from_slice(&shoff.to_le_bytes());
        buf[46..48].copy_from_slice(&40u16.to_le_bytes());
        buf[48..50].copy_from_slice(&3u16.to_le_bytes());
        for (kind, off, size, link) in [
            (0u32, 0u32, 0u32, 0u32),
            (2, table_off, table_len, 2),
            (3, noms_off, noms_len, 0),
        ] {
            let mut entete = [0u8; 40];
            entete[4..8].copy_from_slice(&kind.to_le_bytes());
            entete[16..20].copy_from_slice(&off.to_le_bytes());
            entete[20..24].copy_from_slice(&size.to_le_bytes());
            entete[24..28].copy_from_slice(&link.to_le_bytes());
            buf.extend_from_slice(&entete);
        }
        buf
    }

    const COMPRESS: &str = "_RNvNtCs4hz6qGOohOi_4sha26sha51211compress512";
    const HOOK: &str = "mx_renode_snapshot_insns";

    /// Noms tels que les écrivent les deux formes de l'éditeur de liens et un démangleur.
    #[test]
    fn finds_a_core_sort_under_each_spelling() {
        for nom in [
            "_RINvNtNtNtCs1_4core5slice4sort6stable14driftsort_mainhE",
            "_ZN4core5slice4sort6stable14driftsort_main17h0123456789abcdefE",
            "_ZN71_$LT$T$u20$as$u20$core..slice..sort..unstable..Freeze$GT$4sort17h01E",
            "core::slice::sort::unstable::ipnsort",
        ] {
            let elf = elf_de_symboles(&[("main", 0x101, 4), (nom, 0x201, 4)]);
            assert_eq!(tri_de_core(&elf).expect("elf valide"), Some(nom));
        }
    }

    #[test]
    fn accepts_the_compact_sort_and_other_core_code() {
        let elf = elf_de_symboles(&[
            ("_ZN7mx_core4sort7sort_by17h0123456789abcdefE", 0x101, 4),
            ("_RNvNtCs1_4core5slice6memchr6memchr", 0x201, 4),
        ]);
        assert_eq!(tri_de_core(&elf).expect("elf valide"), None);
    }

    /// Sans table, ou avec une table sans fonction, l'absence d'un tri ne prouve rien.
    #[test]
    fn refuses_an_image_without_function_symbols() {
        for elf in [make_synthetic_elf(), elf_de_symboles(&[])] {
            assert_eq!(tri_de_core(&elf), Err(ElfError::NoFunctionSymbol));
        }
    }

    #[test]
    fn reads_sha512_compress_size_and_folded_functions() {
        let elf = elf_de_symboles(&[
            (COMPRESS, 0x101, 868),
            ("a", 0x201, 4),
            ("b", 0x201, 4),
            ("c", 0x201, 4),
            (HOOK, 0x301, 4),
        ]);
        let reglages = parse_elf32_reglages(&elf).expect("elf valide");
        assert_eq!(reglages.sha512_compress_bytes, Some(868));
        assert_eq!(reglages.fonctions_fusionnees, 2);
        assert!(!reglages.hook_partage);
    }

    /// Les gestionnaires d'exception par défaut de `cortex-m-rt` sont des alias de taille nulle.
    #[test]
    fn ignores_zero_size_aliases() {
        let elf = elf_de_symboles(&[("DefaultHandler", 0x201, 0), ("SysTick", 0x201, 0)]);
        let reglages = parse_elf32_reglages(&elf).expect("elf valide");
        assert_eq!(reglages.fonctions_fusionnees, 0);
    }

    #[test]
    fn reports_a_hook_folded_with_another_function() {
        let elf = elf_de_symboles(&[(HOOK, 0x301, 4), ("a", 0x301, 4)]);
        let reglages = parse_elf32_reglages(&elf).expect("elf valide");
        assert!(reglages.hook_partage);
        assert_eq!(reglages.sha512_compress_bytes, None);
    }

    #[test]
    fn check_fails_when_either_setting_is_lost() {
        let bon = Reglages {
            sha512_compress_bytes: Some(868),
            fonctions_fusionnees: 177,
            hook_partage: false,
        };
        let sha_rapide = Reglages {
            sha512_compress_bytes: Some(26_632),
            ..bon
        };
        let sans_fusion = Reglages {
            fonctions_fusionnees: 0,
            ..bon
        };
        assert_eq!(bon.verifier(true, true), Ok(()));
        assert!(sha_rapide.verifier(true, true).is_err());
        assert!(sans_fusion.verifier(true, true).is_err());
        assert_eq!(sha_rapide.verifier(false, true), Ok(()));
        assert_eq!(sans_fusion.verifier(true, false), Ok(()));
        assert!(bon.verifier(false, true).is_err());
        assert!(bon.verifier(true, false).is_err());
    }

    #[test]
    fn compact_limit_is_inclusive() {
        let limite = Reglages {
            sha512_compress_bytes: Some(4096),
            fonctions_fusionnees: 1,
            hook_partage: false,
        };
        let au_dela = Reglages {
            sha512_compress_bytes: Some(4097),
            ..limite
        };
        assert_eq!(limite.verifier(true, true), Ok(()));
        assert!(au_dela.verifier(true, true).is_err());
    }

    #[test]
    fn check_fails_without_the_symbol_or_with_a_folded_hook() {
        let bon = Reglages {
            sha512_compress_bytes: Some(868),
            fonctions_fusionnees: 177,
            hook_partage: false,
        };
        let sans_symbole = Reglages {
            sha512_compress_bytes: None,
            ..bon
        };
        let hook = Reglages {
            hook_partage: true,
            ..bon
        };
        assert!(sans_symbole.verifier(true, true).is_err());
        assert!(hook.verifier(true, true).is_err());
    }
}
