//! `licences` jugé sur son code de sortie et sur le fichier écrit, contre le vrai workspace et
//! contre des workspaces d'essai dont les crates « tiers » sont des dépendances par chemin.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const LINUX: &str = "x86_64-unknown-linux-gnu";

fn licences(target: &str, out: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["licences", "--target", target, "--out"])
        .arg(out)
        .args(extra)
        .output()
        .expect("lancement de xtask")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Un crate tiers d'essai, sous `ext/<nom>/`.
struct Ext<'a> {
    name: &'a str,
    /// Lignes ajoutées à `[package]`.
    license: &'a str,
    files: &'a [(&'a str, &'a str)],
    /// Sections ajoutées après `[package]`.
    rest: &'a str,
}

impl<'a> Ext<'a> {
    fn mit(name: &'a str) -> Self {
        Self {
            name,
            license: "license = \"MIT\"",
            files: &[("LICENSE", "texte de la licence\n")],
            rest: "",
        }
    }
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
    fs::write(path, content).expect("écriture");
}

fn package(name: &str, rest: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\n{rest}")
}

/// Écrit un workspace dont `mx-node` a les sections `node` et rend sa racine.
fn fixture(name: &str, node: &str, others: &[(&str, &str)], externals: &[Ext]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("licences")
        .join(name);
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage du workspace d'essai");
    }
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\"]\nexclude = [\"ext\"]\n",
    );
    write(&root.join("LICENSE"), "licence du dépôt\n");
    let members = [("mx-node", node)];
    for (member, rest) in members.iter().chain(others) {
        let dir = root.join("crates").join(member);
        write(&dir.join("Cargo.toml"), &package(member, rest));
        write(&dir.join("src/lib.rs"), "");
    }
    for ext in externals {
        let dir = root.join("ext").join(ext.name);
        let rest = format!("{}\n{}", ext.license, ext.rest);
        write(&dir.join("Cargo.toml"), &package(ext.name, &rest));
        write(&dir.join("src/lib.rs"), "");
        for (file, text) in ext.files {
            write(&dir.join(file), text);
        }
    }
    let locked = Command::new(env!("CARGO"))
        .args(["generate-lockfile", "--offline", "--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .output()
        .expect("lancement de cargo");
    assert!(locked.status.success(), "{}", stderr(&locked));
    root
}

fn dep(name: &str) -> String {
    format!("{name} = {{ path = \"../../ext/{name}\" }}\n")
}

fn run_on(root: &Path, out: &str) -> Output {
    let manifest = root.join("Cargo.toml");
    licences(
        LINUX,
        &root.join(out),
        &["--manifest-path", manifest.to_str().expect("chemin UTF-8")],
    )
}

fn written(root: &Path) -> String {
    let output = run_on(root, "tiers.txt");
    assert!(output.status.success(), "{}", stderr(&output));
    fs::read_to_string(root.join("tiers.txt")).expect("fichier écrit")
}

/// La commande échoue, n'écrit rien et nomme chacun des fragments.
fn assert_refused(root: &Path, expected: &[&str]) {
    let output = run_on(root, "tiers.txt");
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(!root.join("tiers.txt").exists());
    for fragment in expected {
        assert!(
            stderr.contains(fragment),
            "`{fragment}` absent de :\n{stderr}"
        );
    }
}

#[test]
fn only_what_is_linked_appears_with_its_texts() {
    let node = format!(
        "[features]\ndefault = []\n[dependencies]\n{}{}\
         [dev-dependencies]\n{}\
         [build-dependencies]\n{}\
         [target.'cfg(windows)'.dependencies]\n{}",
        dep("lie"),
        dep("partage"),
        dep("rcgen"),
        dep("constructeur"),
        dep("fenetres"),
    );
    // Un autre membre active l'option de `partage` : `mx-node` seul ne la lie pas.
    let other = "[dependencies]\n\
                 partage = { path = \"../../ext/partage\", features = [\"gros\"] }\n";
    let files = [
        ("LICENSE-MIT", "texte MIT de lie\n"),
        ("COPYING", "texte COPYING de lie\n"),
        ("NOTICE", "texte NOTICE de lie\n"),
        ("UNLICENSE", "texte UNLICENSE de lie\n"),
        ("README.md", "pas une licence\n"),
    ];
    let partage_rest = "[features]\ngros = [\"dep:option\"]\n\
                        [dependencies]\noption = { path = \"../option\", optional = true }\n";
    let root = fixture(
        "lie",
        &node,
        &[("autre", other)],
        &[
            Ext {
                files: &files,
                ..Ext::mit("lie")
            },
            Ext {
                rest: partage_rest,
                ..Ext::mit("partage")
            },
            Ext::mit("rcgen"),
            Ext::mit("constructeur"),
            Ext::mit("fenetres"),
            Ext::mit("option"),
        ],
    );
    let text = written(&root);
    for expected in [
        "lie 1.0.0",
        "partage 1.0.0",
        "texte MIT de lie",
        "texte COPYING de lie",
        "texte NOTICE de lie",
        "texte UNLICENSE de lie",
        "licence du dépôt",
        "COPYRIGHT-library.html",
        "<html",
    ] {
        assert!(text.contains(expected), "`{expected}` absent de :\n{text}");
    }
    for absent in [
        "rcgen",
        "constructeur",
        "fenetres",
        "option 1.0.0",
        "pas une",
    ] {
        assert!(!text.contains(&format!("\n{absent}")), "`{absent}` présent");
    }
    assert!(!text.contains(root.to_str().expect("chemin UTF-8")));
}

#[test]
fn package_without_license_file_fails_and_is_named() {
    let root = fixture(
        "sans-texte",
        &format!("[dependencies]\n{}", dep("muet")),
        &[],
        &[Ext {
            files: &[("README.md", "rien\n")],
            ..Ext::mit("muet")
        }],
    );
    assert_refused(&root, &["muet 1.0.0", "fichier de licence"]);
}

#[test]
fn package_without_license_field_fails_and_is_named() {
    let root = fixture(
        "sans-champ",
        &format!("[dependencies]\n{}", dep("anonyme")),
        &[],
        &[Ext {
            license: "",
            ..Ext::mit("anonyme")
        }],
    );
    assert_refused(&root, &["anonyme 1.0.0", "champ `license`"]);
}

/// Un workspace dont l'unique dépendance déclare `expression`.
fn declaring(case: &str, expression: &str) -> PathBuf {
    let license = format!("license = \"{expression}\"");
    fixture(
        case,
        &format!("[dependencies]\n{}", dep("tiers")),
        &[],
        &[Ext {
            license: &license,
            ..Ext::mit("tiers")
        }],
    )
}

fn assert_accepted(case: &str, expression: &str) {
    let text = written(&declaring(case, expression));
    assert!(text.contains(expression), "{text}");
}

fn assert_expression_refused(case: &str, expression: &str) {
    assert_refused(&declaring(case, expression), &["tiers 1.0.0", expression]);
}

#[test]
fn license_outside_the_list_fails_and_is_named() {
    assert_expression_refused("gpl", "GPL-3.0-only");
    assert_expression_refused("unlicense", "Unlicense");
}

#[test]
fn or_needs_one_admitted_branch() {
    assert_accepted("ou", "Unlicense OR MIT");
    assert_accepted("barre", "MIT/Apache-2.0");
    assert_expression_refused("ou-refuse", "Unlicense OR GPL-3.0-only");
}

#[test]
fn and_needs_every_branch() {
    assert_accepted("et", "Apache-2.0 AND ISC");
    assert_expression_refused("et-refuse", "MIT AND GPL-3.0-only");
    // `AND` lie plus fort que `OR`, sauf entre parenthèses.
    assert_accepted("priorite", "MIT OR Unlicense AND GPL-3.0-only");
    assert_expression_refused("parentheses", "(MIT OR Unlicense) AND GPL-3.0-only");
    assert_accepted("imbrique", "((MIT OR Apache-2.0) AND Unicode-3.0)");
}

#[test]
fn unknown_exception_fails_without_another_branch() {
    assert_expression_refused("with", "Apache-2.0 WITH LLVM-exception");
    assert_accepted("with-ou", "Apache-2.0 WITH LLVM-exception OR MIT");
}

// Cargo ne valide pas le champ : ces écritures arrivent jusqu'à la commande.
#[test]
fn unreadable_expression_fails() {
    for (index, expression) in [
        "",
        "MIT OR",
        "(MIT",
        "MIT)",
        "MIT Apache-2.0",
        "MIT WITH",
        "OR",
        "MIT or Apache-2.0",
    ]
    .iter()
    .enumerate()
    {
        let root = declaring(&format!("illisible-{index}"), expression);
        assert_refused(&root, &["tiers 1.0.0", "illisible"]);
    }
}

#[test]
fn every_refused_package_is_named_at_once() {
    let root = fixture(
        "deux-refus",
        &format!("[dependencies]\n{}{}", dep("premier"), dep("second")),
        &[],
        &[
            Ext {
                files: &[],
                ..Ext::mit("premier")
            },
            Ext {
                license: "",
                ..Ext::mit("second")
            },
        ],
    );
    assert_refused(&root, &["premier 1.0.0", "second 1.0.0"]);
}

#[test]
fn two_runs_write_the_same_file() {
    let root = fixture(
        "stable",
        &format!("[dependencies]\n{}{}", dep("zebre"), dep("abeille")),
        &[],
        &[Ext::mit("zebre"), Ext::mit("abeille")],
    );
    let first = written(&root);
    assert_eq!(first, written(&root));
    let at = |name: &str| first.find(name).expect("paquet présent");
    assert!(at("abeille 1.0.0") < at("zebre 1.0.0"));
}

/// Le vrai `mx-node` passe sur les deux cibles, et chaque licence de la liste y sert.
#[test]
fn current_mx_node_passes_on_both_linux_targets() {
    for target in [LINUX, "aarch64-unknown-linux-gnu"] {
        let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("licences-{target}.txt"));
        let output = licences(target, &out, &[]);
        assert!(output.status.success(), "{}", stderr(&output));
        let text = fs::read_to_string(&out).expect("fichier écrit");
        assert!(text.contains("\nserde_json "), "{target}");
        assert!(!text.contains("\nrcgen "), "{target}");
        assert!(text.contains("2012 The Go Authors"), "{target}");
        // Avis qui ne sont qu'en tête de sources de `ring`, liées au programme.
        for (path, notice) in [
            (
                "crypto/fipsmodule/ec/ecp_nistz384.inl",
                "2014, Intel Corporation",
            ),
            (
                "crypto/poly1305/poly1305.c",
                "Copyright (c) 2014, Google Inc.",
            ),
            (
                "crypto/fipsmodule/aes/aes_nohw.c",
                "Copyright (c) 2019, Google Inc.",
            ),
        ] {
            assert!(text.contains(path), "{path} absent sur {target}");
            assert!(text.contains(notice), "{notice} absent sur {target}");
        }
        let declared: String = text
            .lines()
            .filter_map(|line| line.strip_prefix("Licence déclarée : "))
            .collect::<Vec<_>>()
            .join("\n");
        for id in [
            "MIT",
            "Apache-2.0",
            "BSD-3-Clause",
            "ISC",
            "BlueOak-1.0.0",
            "Unicode-3.0",
        ] {
            assert!(declared.contains(id), "{id} sans emploi sur {target}");
        }
    }
}

#[test]
fn license_text_that_is_not_utf8_stops_the_command() {
    let root = fixture(
        "latin1",
        &format!("[dependencies]\n{}", dep("ancien")),
        &[],
        &[Ext::mit("ancien")],
    );
    fs::write(root.join("ext/ancien/LICENSE"), b"Copyright \xa9\n").expect("écriture");
    let output = run_on(&root, "tiers.txt");
    let stderr = stderr(&output);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("ancien"), "{stderr}");
    assert!(!root.join("tiers.txt").exists());
}

#[test]
fn notices_below_the_root_are_copied_once_with_their_paths() {
    let files = [
        ("LICENSE", "texte de la licence\n"),
        ("third_party/x/COPYRIGHT.md", "droits de x\n"),
        ("third_party/x/notice", "notice de x\n"),
        ("c/un.c", "/* Copyright A */\n\nint un;\n"),
        ("c/deux.c", "/* Copyright A */\n\nint deux;\n"),
        ("c/sans.c", "/* rien */\nint copyright_sans_avis;\n"),
        (
            "c/tard.h",
            "\n// titre\n\n/*\n * COPYRIGHT B\n */\n#include <x.h>\n",
        ),
        ("c/table.inl", "// copyright C\nint table;\n"),
        ("asm/a.S", "# Copyright D\n.text\n"),
        ("asm/b.asm", "; Copyright E\nsection .text\n"),
        (
            "asm/c.pl",
            "#! /usr/bin/env perl\n# Copyright F\nuse strict;\n",
        ),
        ("src/autre.rs", "//! Copyright G\n\npub fn f() {}\n"),
        ("doc/avis.txt", "Copyright hors source\n"),
        ("ACKNOWLEDGEMENTS.md", "remerciements avec avis\n"),
        ("asm/d.S", "# note\n@ Copyright H\n.arm\n"),
    ];
    let root = fixture(
        "sous-dossiers",
        &format!("[dependencies]\n{}", dep("profond")),
        &[],
        &[Ext {
            files: &files,
            ..Ext::mit("profond")
        }],
    );
    let text = written(&root);
    for expected in [
        "droits de x",
        "notice de x",
        "third_party/x/COPYRIGHT.md",
        "\n/* Copyright A */\n",
        "c/deux.c, c/un.c",
        "\n// titre\n\n/*\n * COPYRIGHT B\n */\n",
        "// copyright C",
        "# Copyright D",
        "; Copyright E",
        "# Copyright F",
        "//! Copyright G",
        "@ Copyright H",
        "remerciements avec avis",
    ] {
        assert!(text.contains(expected), "`{expected}` absent de :\n{text}");
    }
    assert_eq!(text.matches("Copyright A").count(), 1, "{text}");
    for absent in [
        "int un",
        "copyright_sans_avis",
        "c/sans.c",
        "#include",
        "int table",
        ".text",
        ".arm",
        "use strict",
        "pub fn",
        "hors source",
    ] {
        assert!(!text.contains(absent), "`{absent}` présent dans :\n{text}");
    }
    assert!(!text.contains(root.to_str().expect("chemin UTF-8")));
    assert_eq!(text, written(&root));
}

#[test]
fn license_identifiers_ignore_case() {
    assert_accepted("casse", "mit OR apache-2.0");
}
