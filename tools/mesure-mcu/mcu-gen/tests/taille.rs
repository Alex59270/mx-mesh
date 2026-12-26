//! `mcu-gen taille-moteur` : la mesure informe, seule une mesure impossible échoue.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const SIGNATURE: &str = "_RNCINvMsf_13ed25519_dalek18ExpandedSecretKey8raw_sign";
const CORPUS: &[u8] = b"corpus-de-test";

/// ELF32 réduit : un segment chargé de `flash` octets, un symbole `symbole`, puis `contenu`.
fn elf(flash: u32, symbole: &str, contenu: &[u8]) -> Vec<u8> {
    let mut noms = vec![0u8];
    noms.extend_from_slice(symbole.as_bytes());
    noms.push(0);
    let mut table = vec![0u8; 16];
    for mot in [1u32, 0x101, 4] {
        table.extend_from_slice(&mot.to_le_bytes());
    }
    table.extend_from_slice(&[0x12, 0, 1, 0]);

    let mut buf = vec![0u8; 84];
    buf[0..6].copy_from_slice(b"\x7fELF\x01\x01");
    let table_off = buf.len();
    buf.extend_from_slice(&table);
    let noms_off = buf.len();
    buf.extend_from_slice(&noms);
    buf.extend_from_slice(contenu);
    let shoff = buf.len();
    let mot = |n: usize| u32::try_from(n).expect("court").to_le_bytes();
    for (genre, debut, taille, lien) in [
        (0u32, 0, 0, 0u32),
        (2, table_off, table.len(), 2),
        (3, noms_off, noms.len(), 0),
    ] {
        let mut entete = [0u8; 40];
        entete[4..8].copy_from_slice(&genre.to_le_bytes());
        entete[16..20].copy_from_slice(&mot(debut));
        entete[20..24].copy_from_slice(&mot(taille));
        entete[24..28].copy_from_slice(&lien.to_le_bytes());
        buf.extend_from_slice(&entete);
    }
    buf[28..32].copy_from_slice(&52u32.to_le_bytes());
    buf[32..36].copy_from_slice(&mot(shoff));
    buf[42..44].copy_from_slice(&32u16.to_le_bytes());
    buf[44..46].copy_from_slice(&1u16.to_le_bytes());
    buf[46..48].copy_from_slice(&40u16.to_le_bytes());
    buf[48..50].copy_from_slice(&3u16.to_le_bytes());
    buf[52..56].copy_from_slice(&1u32.to_le_bytes());
    buf[68..72].copy_from_slice(&flash.to_le_bytes());
    buf
}

fn mesurer(nom: &str, binaire: &[u8], corpus: &[u8], plafond: u64) -> Output {
    let dossier = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nom);
    fs::create_dir_all(&dossier).expect("dossier");
    let (chemin_elf, chemin_corpus) = (dossier.join("fw.elf"), dossier.join("corpus.bin"));
    fs::write(&chemin_elf, binaire).expect("elf");
    fs::write(&chemin_corpus, corpus).expect("corpus");
    Command::new(env!("CARGO_BIN_EXE_mcu-gen"))
        .args(["taille-moteur", "--plafond", &plafond.to_string()])
        .arg("--elf")
        .arg(chemin_elf)
        .arg("--corpus")
        .arg(chemin_corpus)
        .output()
        .expect("mcu-gen")
}

fn rapport(sortie: &Output) -> String {
    assert!(
        sortie.status.success(),
        "{}",
        String::from_utf8_lossy(&sortie.stderr)
    );
    String::from_utf8(sortie.stdout.clone()).expect("UTF-8")
}

#[test]
fn reports_the_engine_size_without_the_corpus() {
    let sortie = mesurer("sous", &elf(1_014, SIGNATURE, CORPUS), CORPUS, 1_200);
    assert_eq!(
        rapport(&sortie),
        "taille moteur classe 0 : 1000 o ; plafond 1200 o ; marge 200 o ; écart -200 o\n"
    );
}

#[test]
fn a_size_at_the_ceiling_is_not_a_warning() {
    let sortie = mesurer("egal", &elf(1_014, SIGNATURE, CORPUS), CORPUS, 1_000);
    assert!(!rapport(&sortie).contains("::warning::"));
}

#[test]
fn a_size_above_the_ceiling_warns_and_still_succeeds() {
    let sortie = mesurer("dessus", &elf(1_014, SIGNATURE, CORPUS), CORPUS, 999);
    assert_eq!(
        rapport(&sortie),
        "taille moteur classe 0 : 1000 o ; plafond 999 o ; marge -1 o ; écart +1 o\n\
         ::warning::taille du moteur en classe 0 au-dessus du plafond de 1 o\n"
    );
}

#[test]
fn an_impossible_measure_fails() {
    for (nom, binaire, corpus, attendu) in [
        ("illisible", b"nope".to_vec(), CORPUS, "trop court"),
        (
            "vide",
            elf(1_014, SIGNATURE, CORPUS),
            &b""[..],
            "corpus vide",
        ),
        (
            "sans-corpus",
            elf(1_014, SIGNATURE, b""),
            CORPUS,
            "corpus absent",
        ),
        (
            "sans-signature",
            elf(1_014, "main", CORPUS),
            CORPUS,
            "signature",
        ),
        ("flash", elf(13, SIGNATURE, CORPUS), CORPUS, "plus petite"),
    ] {
        let sortie = mesurer(nom, &binaire, corpus, 1_200);
        assert_eq!(sortie.status.code(), Some(1), "{nom}");
        assert!(sortie.stdout.is_empty(), "{nom}");
        let erreur = String::from_utf8_lossy(&sortie.stderr);
        assert!(erreur.contains(attendu), "{nom} : {erreur}");
    }
}
