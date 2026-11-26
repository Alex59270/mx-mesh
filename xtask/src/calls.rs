//! Appelants de `VerifiedOp::assume_verified` (D-025) : permis dans `mx-crypto/src` et dans
//! le code de test (`tests/`, `benches/`, éléments `#[cfg(test)]` et `#[test]`).
//!
//! Les sources sont analysées par `syn` : commentaires et chaînes ne comptent pas, la
//! définition de la fonction non plus. Tout élément nommé `assume_verified` utilisé dans une
//! expression ou dans les jetons d'une macro compte, quel que soit son type.

use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};

const TARGET: &str = "assume_verified";

/// Rend les appels interdits d'un crate, sous la forme `chemin/relatif.rs:ligne`.
pub fn forbidden_calls(krate: &str, root: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for entry in entries(root)? {
        let name = entry.file_name().and_then(|name| name.to_str());
        // Tests et bancs d'essai ; pour `mx-crypto`, `src/` est l'appelant légitime.
        let exempt = matches!(name, Some("tests" | "benches" | "target"))
            || (krate == "mx-crypto" && name == Some("src"));
        if !exempt {
            rust_files(&entry, &mut files)?;
        }
    }
    files.sort();

    let mut calls = Vec::new();
    // Modules `#[cfg(test)]` écrits dans leur propre fichier : fichiers et répertoires.
    let mut test_paths = Vec::new();
    for file in &files {
        let source = fs::read_to_string(file)
            .map_err(|error| format!("lecture de {} : {error}", file.display()))?;
        let syntax = syn::parse_file(&source)
            .map_err(|error| format!("analyse de {} : {error}", file.display()))?;
        let in_test = is_test(&syntax.attrs);
        if in_test {
            test_paths.push(file.clone());
        }
        let mut scan = Scan {
            module_dir: module_dir(file),
            in_test,
            lines: Vec::new(),
            test_paths: &mut test_paths,
        };
        scan.visit_file(&syntax);
        calls.extend(scan.lines.into_iter().map(|line| (file, line)));
    }

    Ok(calls
        .into_iter()
        .filter(|(file, _)| !test_paths.iter().any(|test| file.starts_with(test)))
        .map(|(file, line)| {
            let relative = file.strip_prefix(root).unwrap_or(file);
            let relative = relative.to_string_lossy().replace('\\', "/");
            format!("{relative}:{line}")
        })
        .collect())
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let error = |error| format!("parcours de {} : {error}", dir.display());
    fs::read_dir(dir)
        .map_err(error)?
        .map(|entry| entry.map(|entry| entry.path()).map_err(error))
        .collect()
}

/// Fichiers `.rs` sous `path`, sans entrer dans un autre paquet.
fn rust_files(path: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    if path.is_dir() {
        if !path.join("Cargo.toml").exists() {
            for entry in entries(path)? {
                rust_files(&entry, files)?;
            }
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        files.push(path.to_path_buf());
    }
    Ok(())
}

/// Répertoire où un fichier cherche les fichiers de ses sous-modules.
fn module_dir(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or(Path::new(""));
    match file.file_stem().and_then(|stem| stem.to_str()) {
        Some("lib" | "main" | "mod") | None => parent.to_path_buf(),
        Some(stem) => parent.join(stem),
    }
}

/// Vrai si ces attributs réservent l'élément aux tests.
fn is_test(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        if attribute.path().is_ident("test") {
            return true;
        }
        attribute.path().is_ident("cfg")
            && attribute
                .parse_args::<syn::Meta>()
                .is_ok_and(|predicate| requires_test(&predicate))
    })
}

/// Vrai si le prédicat `cfg` ne peut être satisfait que sous `cfg(test)`.
fn requires_test(predicate: &syn::Meta) -> bool {
    let syn::Meta::List(list) = predicate else {
        return predicate.path().is_ident("test");
    };
    let arguments = syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated;
    let Ok(arguments) = list.parse_args_with(arguments) else {
        return false;
    };
    if list.path.is_ident("all") {
        arguments.iter().any(requires_test)
    } else if list.path.is_ident("any") {
        !arguments.is_empty() && arguments.iter().all(requires_test)
    } else {
        false
    }
}

struct Scan<'a> {
    /// Répertoire des sous-modules à l'endroit visité.
    module_dir: PathBuf,
    in_test: bool,
    /// Lignes des appels hors code de test.
    lines: Vec<usize>,
    test_paths: &'a mut Vec<PathBuf>,
}

impl Scan<'_> {
    fn record(&mut self, ident: &proc_macro2::Ident) {
        if !self.in_test && ident == TARGET {
            self.lines.push(ident.span().start().line);
        }
    }

    /// Visite un élément en tenant compte de son éventuel `#[cfg(test)]`.
    fn scoped(&mut self, attributes: &[syn::Attribute], visit: impl FnOnce(&mut Self)) {
        let outer = self.in_test;
        self.in_test = outer || is_test(attributes);
        visit(self);
        self.in_test = outer;
    }

    /// Les jetons d'une macro ne sont pas analysés par `syn` : on les parcourt.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut defines = false;
        for token in tokens {
            match &token {
                TokenTree::Ident(ident) if !defines => self.record(ident),
                TokenTree::Group(group) => self.tokens(group.stream()),
                _ => {}
            }
            defines = matches!(&token, TokenTree::Ident(ident) if ident == "fn");
        }
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.scoped(&item.attrs, |scan| visit::visit_item_fn(scan, item));
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        self.scoped(&item.attrs, |scan| visit::visit_item_impl(scan, item));
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.scoped(&item.attrs, |scan| visit::visit_impl_item_fn(scan, item));
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        self.scoped(&item.attrs, |scan| visit::visit_item_trait(scan, item));
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        self.scoped(&item.attrs, |scan| visit::visit_trait_item_fn(scan, item));
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.scoped(&item.attrs, |scan| {
            let name = item.ident.to_string();
            if item.content.is_none() && scan.in_test {
                scan.test_paths
                    .push(scan.module_dir.join(format!("{name}.rs")));
                scan.test_paths.push(scan.module_dir.join(&name));
            }
            scan.module_dir.push(&name);
            visit::visit_item_mod(scan, item);
            scan.module_dir.pop();
        });
    }

    fn visit_expr_path(&mut self, expression: &'ast syn::ExprPath) {
        if let Some(segment) = expression.path.segments.last() {
            self.record(&segment.ident);
        }
        visit::visit_expr_path(self, expression);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.record(&call.method);
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        self.tokens(invocation.tokens.clone());
    }
}
