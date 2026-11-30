//! Le bloc de non-panique de `docs/agents/rust.md` §2 : chaque crate du cœur doit refuser les
//! neuf lints hors tests, par `#![cfg_attr(not(test), deny(...))]` dans son `src/lib.rs`.

use std::fs;

use syn::punctuated::Punctuated;
use syn::{AttrStyle, Meta, Path, Token};

use crate::metadata::Workspace;
use crate::rules::CORE;

const LINTS: [&str; 9] = [
    "clippy::unwrap_used",
    "clippy::expect_used",
    "clippy::panic",
    "clippy::todo",
    "clippy::unimplemented",
    "clippy::unreachable",
    "clippy::indexing_slicing",
    "clippy::arithmetic_side_effects",
    "clippy::as_conversions",
];

/// Un message par crate du cœur sans `src/lib.rs` et par lint manquant.
pub(crate) fn check(workspace: &Workspace) -> Result<Vec<String>, String> {
    let mut violations = Vec::new();
    for member in workspace
        .members
        .iter()
        .filter(|member| CORE.contains(&member.name.as_str()))
    {
        let krate = member.name.as_str();
        let lib = member.root.join("src").join("lib.rs");
        let Ok(source) = fs::read_to_string(&lib) else {
            violations.push(format!(
                "crate `{krate}` : bloc de non-panique (rust.md §2) : `src/lib.rs` introuvable"
            ));
            continue;
        };
        let denied = denied_outside_tests(&source)
            .map_err(|error| format!("{} illisible : {error}", lib.display()))?;
        for lint in LINTS
            .iter()
            .filter(|lint| !denied.contains(&(**lint).to_owned()))
        {
            violations.push(format!(
                "crate `{krate}` : bloc de non-panique (rust.md §2) : `{lint}` absent de \
                 `#![cfg_attr(not(test), deny(...))]` dans src/lib.rs"
            ));
        }
    }
    Ok(violations)
}

/// Lints des `#![cfg_attr(not(test), deny(...))]` de la racine du crate.
fn denied_outside_tests(source: &str) -> syn::Result<Vec<String>> {
    let file = syn::parse_file(source)?;
    let mut denied = Vec::new();
    for attr in &file.attrs {
        if !matches!(attr.style, AttrStyle::Inner(_)) || !attr.path().is_ident("cfg_attr") {
            continue;
        }
        let args = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
        let mut args = args.iter();
        let not_test = matches!(
            args.next(),
            Some(Meta::List(condition))
                if condition.path.is_ident("not") && condition.tokens.to_string() == "test"
        );
        if !not_test {
            continue;
        }
        for meta in args {
            if let Meta::List(list) = meta {
                if list.path.is_ident("deny") {
                    let paths =
                        list.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)?;
                    denied.extend(paths.iter().map(path_text));
                }
            }
        }
    }
    Ok(denied)
}

fn path_text(path: &Path) -> String {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}
