//! Le bloc de non-panique de `docs/agents/rust.md` §2 : chaque crate du cœur doit refuser les
//! neuf lints hors tests, par `#![cfg_attr(not(test), deny(...))]` dans son `src/lib.rs`, et
//! aucun `allow` ni `warn` de ces lints ne doit l'annuler dans `src/`. `expect` avec une
//! raison est la forme d'exception admise : il n'est pas signalé.

use std::fs;
use std::path::{Path as FsPath, PathBuf};

use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{AttrStyle, Attribute, Meta, Path, Token};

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

/// Groupes globaux qui annuleraient en bloc les neuf lints ci-dessus.
const WEAKENING_GROUPS: [&str; 3] = ["warnings", "clippy::all", "clippy::restriction"];

/// Un message par crate du cœur absent (si `require_core`) ou sans `src/lib.rs`, par lint
/// manquant au bloc, et par `allow` ou `warn` d'un de ces lints.
pub(crate) fn check(workspace: &Workspace, require_core: bool) -> Result<Vec<String>, String> {
    let mut violations = Vec::new();
    if require_core {
        for name in CORE {
            if !workspace.members.iter().any(|member| member.name == name) {
                violations.push(format!(
                    "crate `{name}` : crate du cœur absent du workspace"
                ));
            }
        }
    }
    for member in workspace
        .members
        .iter()
        .filter(|member| CORE.contains(&member.name.as_str()))
    {
        let krate = member.name.as_str();
        let src = member.root.join("src");
        let lib = src.join("lib.rs");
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
            .filter(|lint| !denied.iter().any(|denied| denied == **lint))
        {
            violations.push(format!(
                "crate `{krate}` : bloc de non-panique (rust.md §2) : `{lint}` absent de \
                 `#![cfg_attr(not(test), deny(...))]` dans src/lib.rs"
            ));
        }
        for file in rust_files(&src)? {
            let text = fs::read_to_string(&file)
                .map_err(|error| format!("{} illisible : {error}", file.display()))?;
            let weakened = weakened_lints(&text)
                .map_err(|error| format!("{} illisible : {error}", file.display()))?;
            for (lint, line) in weakened {
                violations.push(format!(
                    "crate `{krate}` : bloc de non-panique (rust.md §2) : `allow` ou `warn` de \
                     `{lint}` dans {}:{line}",
                    file.strip_prefix(&member.root).unwrap_or(&file).display()
                ));
            }
        }
    }
    Ok(violations)
}

/// Tous les `.rs` sous `dir`.
fn rust_files(dir: &FsPath) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let entries =
            fs::read_dir(&dir).map_err(|error| format!("{} illisible : {error}", dir.display()))?;
        for entry in entries {
            let path = entry
                .map_err(|error| format!("{} illisible : {error}", dir.display()))?
                .path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Lints des `#![cfg_attr(not(test), deny(...))]` ou `forbid(...)` de la racine du crate.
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
                if list.path.is_ident("deny") || list.path.is_ident("forbid") {
                    let paths =
                        list.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)?;
                    denied.extend(paths.iter().map(path_text));
                }
            }
        }
    }
    Ok(denied)
}

/// Les `allow` et `warn` des neuf lints, avec leur ligne, où qu'ils soient dans le fichier.
fn weakened_lints(source: &str) -> syn::Result<Vec<(String, usize)>> {
    struct Finder {
        found: Vec<(String, usize)>,
        error: Option<syn::Error>,
    }
    impl<'ast> Visit<'ast> for Finder {
        fn visit_attribute(&mut self, attr: &'ast Attribute) {
            let line = attr.pound_token.spans[0].start().line;
            match weakened_by(attr) {
                Ok(lints) => self
                    .found
                    .extend(lints.into_iter().map(|lint| (lint, line))),
                Err(error) => self.error = self.error.take().or(Some(error)),
            }
        }
    }
    let file = syn::parse_file(source)?;
    let mut finder = Finder {
        found: Vec::new(),
        error: None,
    };
    finder.visit_file(&file);
    finder.error.map_or(Ok(finder.found), Err)
}

fn weakened_by(attr: &Attribute) -> syn::Result<Vec<String>> {
    weakened_by_meta(&attr.meta)
}

fn weakened_by_meta(meta: &Meta) -> syn::Result<Vec<String>> {
    let Meta::List(list) = meta else {
        return Ok(Vec::new());
    };
    if is_weakening(&list.path) {
        return lints_named(list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?);
    }
    if !list.path.is_ident("cfg_attr") {
        return Ok(Vec::new());
    }
    let args = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
    let mut found = Vec::new();
    for inner in args.iter().skip(1) {
        found.extend(weakened_by_meta(inner)?);
    }
    Ok(found)
}

fn is_weakening(path: &Path) -> bool {
    path.is_ident("allow") || path.is_ident("warn")
}

fn lints_named(metas: Punctuated<Meta, Token![,]>) -> syn::Result<Vec<String>> {
    Ok(metas
        .iter()
        .filter_map(|meta| match meta {
            Meta::Path(path) => Some(path_text(path)),
            _ => None,
        })
        .filter(|name| {
            let name = name.as_str();
            LINTS.contains(&name) || WEAKENING_GROUPS.contains(&name)
        })
        .collect())
}

fn path_text(path: &Path) -> String {
    path.segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
}
