#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use mcu_gen::corpus::generate_corpus;
use mcu_gen::elf::{parse_elf32_reglages, parse_elf32_sizes, tri_de_core};
use mcu_gen::taille::{compte_rendu, taille_moteur};

const DEFAULT_RAM_ORIGIN: u64 = 0x2000_0000;
const DEFAULT_RAM_SIZE: u64 = 0x4_0000; // 256 Ko (nRF52840)

fn parse_u64_hex_or_dec(raw: &str) -> Option<u64> {
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        raw.parse().ok()
    }
}

fn run_gen_corpus(args: &[String]) -> Result<(), String> {
    let mut entities: Option<usize> = None;
    let mut ops: Option<usize> = None;
    let mut seed: u64 = 1;
    let mut out: Option<PathBuf> = None;
    let mut idx = 0;
    while idx < args.len() {
        let flag = args[idx].as_str();
        let val = args
            .get(idx + 1)
            .ok_or_else(|| format!("valeur manquante pour {flag}"))?;
        match flag {
            "--entities" => {
                entities = Some(
                    val.parse()
                        .map_err(|_| format!("entier invalide : {val}"))?,
                );
            }
            "--ops" => {
                ops = Some(
                    val.parse()
                        .map_err(|_| format!("entier invalide : {val}"))?,
                );
            }
            "--seed" => {
                seed = val
                    .parse()
                    .map_err(|_| format!("graine invalide : {val}"))?;
            }
            "--out" => {
                out = Some(PathBuf::from(val));
            }
            other => return Err(format!("option inconnue : {other}")),
        }
        idx += 2;
    }
    let entities = entities.ok_or("option --entities requise")?;
    let ops = ops.ok_or("option --ops requise")?;
    let out = out.ok_or("option --out requise")?;
    let blob = generate_corpus(entities, ops, seed);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("création répertoire : {e}"))?;
    }
    fs::write(&out, &blob).map_err(|e| format!("écriture {} : {e}", out.display()))?;
    println!(
        "corpus_gen entities={entities} ops={ops} seed={seed} bytes={} path={}",
        blob.len(),
        out.display()
    );
    Ok(())
}

fn run_elf_size(args: &[String]) -> Result<(), String> {
    let mut elf: Option<PathBuf> = None;
    let mut ram_origin = DEFAULT_RAM_ORIGIN;
    let mut ram_size = DEFAULT_RAM_SIZE;
    let mut idx = 0;
    while idx < args.len() {
        let flag = args[idx].as_str();
        let val = args
            .get(idx + 1)
            .ok_or_else(|| format!("valeur manquante pour {flag}"))?;
        match flag {
            "--elf" => elf = Some(PathBuf::from(val)),
            "--ram-origin" => {
                ram_origin = parse_u64_hex_or_dec(val)
                    .ok_or_else(|| format!("ram-origin invalide : {val}"))?;
            }
            "--ram-size" => {
                ram_size = parse_u64_hex_or_dec(val)
                    .ok_or_else(|| format!("ram-size invalide : {val}"))?;
            }
            other => return Err(format!("option inconnue : {other}")),
        }
        idx += 2;
    }
    let elf = elf.ok_or("option --elf requise")?;
    let bytes = fs::read(&elf).map_err(|e| format!("lecture {} : {e}", elf.display()))?;
    let sizes = parse_elf32_sizes(&bytes, ram_origin, ram_size)
        .map_err(|e| format!("analyse ELF {} : {e}", elf.display()))?;
    println!(
        "elf_size flash={} text={} rodata={} data={} bss={} uninit={} ram_static={} stack_reserved={} ram_total={}",
        sizes.flash_bytes,
        sizes.text_bytes,
        sizes.rodata_bytes,
        sizes.data_bytes,
        sizes.bss_bytes,
        sizes.uninit_bytes,
        sizes.ram_static_bytes,
        sizes.stack_reserved_bytes,
        sizes.ram_total_bytes,
    );
    Ok(())
}

fn run_elf_reglages(args: &[String]) -> Result<(), String> {
    let mut elf: Option<PathBuf> = None;
    let mut sans = String::new();
    let mut idx = 0;
    while idx < args.len() {
        let flag = args[idx].as_str();
        let val = args
            .get(idx + 1)
            .ok_or_else(|| format!("valeur manquante pour {flag}"))?;
        match flag {
            "--elf" => elf = Some(PathBuf::from(val)),
            "--sans" => sans.clone_from(val),
            other => return Err(format!("option inconnue : {other}")),
        }
        idx += 2;
    }
    let (mut sha2_compact, mut icf) = (true, true);
    for reglage in sans.split(',').filter(|r| !r.is_empty()) {
        match reglage {
            "sha2" => sha2_compact = false,
            "icf" => icf = false,
            other => return Err(format!("réglage inconnu : {other}")),
        }
    }
    let elf = elf.ok_or("option --elf requise")?;
    let bytes = fs::read(&elf).map_err(|e| format!("lecture {} : {e}", elf.display()))?;
    let reglages =
        parse_elf32_reglages(&bytes).map_err(|e| format!("analyse ELF {} : {e}", elf.display()))?;
    reglages.verifier(sha2_compact, icf)?;
    println!(
        "elf_reglages sha2_compact={sha2_compact} icf={icf} sha512_compress_bytes={} fonctions_fusionnees={}",
        reglages.sha512_compress_bytes.unwrap_or_default(),
        reglages.fonctions_fusionnees,
    );
    Ok(())
}

fn run_taille_moteur(args: &[String]) -> Result<(), String> {
    let mut elf: Option<PathBuf> = None;
    let mut corpus: Option<PathBuf> = None;
    let mut plafond: Option<u64> = None;
    let mut idx = 0;
    while idx < args.len() {
        let flag = args[idx].as_str();
        let val = args
            .get(idx + 1)
            .ok_or_else(|| format!("valeur manquante pour {flag}"))?;
        match flag {
            "--elf" => elf = Some(PathBuf::from(val)),
            "--corpus" => corpus = Some(PathBuf::from(val)),
            "--plafond" => {
                plafond = Some(
                    val.parse()
                        .map_err(|_| format!("plafond invalide : {val}"))?,
                );
            }
            other => return Err(format!("option inconnue : {other}")),
        }
        idx += 2;
    }
    let lire = |chemin: Option<PathBuf>, option: &str| {
        let chemin = chemin.ok_or_else(|| format!("option {option} requise"))?;
        fs::read(&chemin).map_err(|e| format!("lecture {} : {e}", chemin.display()))
    };
    let plafond = plafond.ok_or("option --plafond requise")?;
    let moteur = taille_moteur(&lire(elf, "--elf")?, &lire(corpus, "--corpus")?)
        .map_err(|e| format!("mesure impossible : {e}"))?;
    print!("{}", compte_rendu(moteur, plafond));
    Ok(())
}

fn run_sans_tri_core(args: &[String]) -> Result<(), String> {
    let [option, chemin] = args else {
        return Err("usage : mcu-gen sans-tri-core --elf <PATH>".to_owned());
    };
    if option != "--elf" {
        return Err(format!("option inconnue : {option}"));
    }
    let bytes = fs::read(chemin).map_err(|e| format!("lecture {chemin} : {e}"))?;
    match tri_de_core(&bytes).map_err(|e| format!("analyse ELF {chemin} : {e}"))? {
        None => Ok(()),
        Some(nom) => Err(format!(
            "l'image embarque un tri de `core` : {nom} ; employer mx_core::sort ou \
             mx_core::ordered"
        )),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("gen-corpus") => run_gen_corpus(&args[1..]),
        Some("elf-size") => run_elf_size(&args[1..]),
        Some("elf-reglages") => run_elf_reglages(&args[1..]),
        Some("taille-moteur") => run_taille_moteur(&args[1..]),
        Some("sans-tri-core") => run_sans_tri_core(&args[1..]),
        _ => Err(
            "usage : mcu-gen gen-corpus --entities <E> --ops <O> [--seed <S>] --out <PATH>\n        \
             mcu-gen elf-size --elf <PATH> [--ram-origin <HEX>] [--ram-size <HEX>]\n        \
             mcu-gen elf-reglages --elf <PATH> [--sans sha2,icf]\n        \
             mcu-gen taille-moteur --elf <PATH> --corpus <PATH> --plafond <O>\n        \
             mcu-gen sans-tri-core --elf <PATH>"
                .to_owned(),
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("mcu-gen : {err}");
            ExitCode::FAILURE
        }
    }
}
