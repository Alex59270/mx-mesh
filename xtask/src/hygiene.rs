//! Contrôles d'hygiène du workspace (`docs/agents/rust.md`) :
//! 1. `[lints] workspace = true`, `#![forbid(unsafe_code)]` sur chaque membre et `#![no_std]`
//!    sur chaque crate du cœur ;
//! 2. sans-I/O, sans horloge, sans API système et sans `HashMap`/`HashSet` dans le cœur et
//!    sans horloge/OS dans `mx-sim` (hors tests) ;
//! 3. `OrderHandler` vide et sans implémentation dans tout le dépôt ;
//! 4. commentaires interdits (`rust.md` §1) dans les fichiers Rust des crates ;
//! 5. types d'erreur des bibliothèques sans `Box<dyn Error>` ni `String` (`rust.md` §3.3).

use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{AttrStyle, Attribute, Meta, ReturnType, Token, Visibility};

use crate::calls;
use crate::metadata::{Member, Workspace};
use crate::rules::CORE;

const CORE_FORBIDDEN_STD: [&str; 6] = ["fs", "net", "time", "thread", "process", "env"];
const SIM_FORBIDDEN_STD: [&str; 4] = ["time", "thread", "process", "net"];
const FORBIDDEN_HASH_COLLECTIONS: [&str; 2] = ["HashMap", "HashSet"];

/// Exécute les cinq contrôles d'hygiène sur le workspace.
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
    for member in &workspace.members {
        check_lints_and_unsafe(member, &mut violations)?;
        let needs_sans_io = CORE.contains(&member.name.as_str()) || member.name == "mx-sim";
        let needs_library_errors = !matches!(member.name.as_str(), "matrix" | "xtask");
        if needs_sans_io || needs_library_errors {
            let parsed_src = parse_src_files(member)?;
            if needs_sans_io {
                check_sans_io(member, &parsed_src, &mut violations);
            }
            if CORE.contains(&member.name.as_str()) {
                check_no_hash_collections(member, &parsed_src, &mut violations);
            }
            if needs_library_errors {
                check_library_errors(member, &parsed_src, &mut violations);
            }
        }
        if member.name != "xtask" {
            check_order_handler(member, &mut violations)?;
            check_comments(member, &mut violations)?;
        }
    }
    Ok(violations)
}

fn check_lints_and_unsafe(member: &Member, violations: &mut Vec<String>) -> Result<(), String> {
    let krate = member.name.as_str();
    let manifest_path = member.root.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("lecture de {} : {error}", manifest_path.display()))?;
    if !has_workspace_lints(&manifest) {
        violations.push(format!(
            "crate `{krate}` : hygiène : `[lints] workspace = true` absent de Cargo.toml"
        ));
    }

    for source_path in &member.crate_roots {
        let source = fs::read_to_string(source_path)
            .map_err(|error| format!("lecture de {} : {error}", source_path.display()))?;
        let syntax = syn::parse_file(&source)
            .map_err(|error| format!("analyse de {} : {error}", source_path.display()))?;
        if !has_forbid_unsafe(&syntax.attrs) {
            violations.push(format!(
                "crate `{krate}` : hygiène : `#![forbid(unsafe_code)]` absent de {}",
                calls::relative(&member.root, source_path)
            ));
        }
        if CORE.contains(&krate) && !has_no_std(&syntax.attrs) {
            violations.push(format!(
                "crate `{krate}` : hygiène : `#![no_std]` absent de {}",
                calls::relative(&member.root, source_path)
            ));
        }
    }
    Ok(())
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn has_workspace_lints(manifest: &str) -> bool {
    let mut section: Option<String> = None;
    for raw_line in manifest.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(header) = rest.strip_suffix(']') {
                section = Some(header.trim().to_owned());
                continue;
            }
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if section.as_deref() == Some("lints") && key == "workspace" && value == "true" {
            return true;
        }
        if section.is_none() {
            let compact_key: String = key.chars().filter(|ch| !ch.is_whitespace()).collect();
            if compact_key == "lints.workspace" && value == "true" {
                return true;
            }
            if key == "lints" {
                if let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
                    if let Some((inner_key, inner_value)) = inner.split_once('=') {
                        if inner_key.trim() == "workspace" && inner_value.trim() == "true" {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

fn has_forbid_unsafe(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !matches!(attr.style, AttrStyle::Inner(_)) || !attr.path().is_ident("forbid") {
            return false;
        }
        let Ok(args) = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else {
            return false;
        };
        args.iter()
            .any(|meta| matches!(meta, Meta::Path(path) if path.is_ident("unsafe_code")))
    })
}

fn has_no_std(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        matches!(attr.style, AttrStyle::Inner(_))
            && matches!(&attr.meta, Meta::Path(path) if path.is_ident("no_std"))
    })
}

/// Fichiers `.rs` sous `dir`, triés. Rend une liste vide si `dir` n'existe pas.
fn rust_files_under(dir: &Path) -> Result<Vec<PathBuf>, String> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    calls::rust_files(dir, &mut files)?;
    files.sort();
    Ok(files)
}

/// Fichiers `.rs` du crate hors `target/` et sous-paquets.
fn all_crate_rust_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let error = |error| format!("parcours de {} : {error}", root.display());
    let mut files = Vec::new();
    for entry in fs::read_dir(root).map_err(error)? {
        let path = entry.map_err(error)?.path();
        if path.file_name().and_then(|name| name.to_str()) == Some("target") {
            continue;
        }
        calls::rust_files(&path, &mut files)?;
    }
    files.sort();
    Ok(files)
}

struct ParsedSrc {
    files: Vec<(PathBuf, syn::File)>,
    test_paths: Vec<PathBuf>,
}

/// Prépare les fichiers `src/**/*.rs` analysés avec `syn` et identifie les fichiers de test
/// externes (`#[cfg(test)] mod ...` ou `#![cfg(test)]`).
fn parse_src_files(member: &Member) -> Result<ParsedSrc, String> {
    let files = rust_files_under(&member.root.join("src"))?;
    let mut parsed = Vec::with_capacity(files.len());
    let mut test_paths = Vec::new();

    struct TestModCollector<'a> {
        module_dir: PathBuf,
        in_test: bool,
        test_paths: &'a mut Vec<PathBuf>,
    }

    impl TestModCollector<'_> {
        fn scoped(&mut self, attrs: &[Attribute], visit: impl FnOnce(&mut Self)) {
            let outer = self.in_test;
            self.in_test = outer || calls::is_test(attrs);
            visit(self);
            self.in_test = outer;
        }
    }

    impl<'ast> Visit<'ast> for TestModCollector<'_> {
        fn visit_item(&mut self, item: &'ast syn::Item) {
            self.scoped(calls::item_attributes(item), |collector| {
                visit::visit_item(collector, item);
            });
        }

        fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
            let name = item.ident.to_string();
            if item.content.is_none() && self.in_test {
                self.test_paths
                    .push(self.module_dir.join(format!("{name}.rs")));
                self.test_paths.push(self.module_dir.join(&name));
            }
            self.module_dir.push(&name);
            visit::visit_item_mod(self, item);
            self.module_dir.pop();
        }
    }

    for file in files {
        let source = fs::read_to_string(&file)
            .map_err(|error| format!("lecture de {} : {error}", file.display()))?;
        let syntax = syn::parse_file(&source)
            .map_err(|error| format!("analyse de {} : {error}", file.display()))?;
        let in_test = calls::is_test(&syntax.attrs);
        if in_test {
            test_paths.push(file.clone());
        }
        let module_dir = if member.sources.contains(&file) {
            file.parent().unwrap_or(&member.root).to_path_buf()
        } else {
            calls::module_dir(&file)
        };
        let mut collector = TestModCollector {
            module_dir,
            in_test,
            test_paths: &mut test_paths,
        };
        collector.visit_file(&syntax);
        parsed.push((file, syntax));
    }

    Ok(ParsedSrc {
        files: parsed,
        test_paths,
    })
}

fn check_sans_io(member: &Member, src: &ParsedSrc, violations: &mut Vec<String>) {
    let krate = member.name.as_str();
    let forbidden: &[&str] = if CORE.contains(&krate) {
        &CORE_FORBIDDEN_STD
    } else if krate == "mx-sim" {
        &SIM_FORBIDDEN_STD
    } else {
        return;
    };

    for (file, syntax) in &src.files {
        if src.test_paths.iter().any(|test| file.starts_with(test)) {
            continue;
        }
        let mut scan = StdApiScan {
            forbidden,
            in_test: calls::is_test(&syntax.attrs),
            found: Vec::new(),
        };
        scan.visit_file(syntax);
        for (module, line) in scan.found {
            violations.push(format!(
                "crate `{krate}` : sans-I/O : utilisation de `std::{module}` dans {}:{line}",
                calls::relative(&member.root, file)
            ));
        }
    }
}

struct StdApiScan<'a> {
    forbidden: &'a [&'a str],
    in_test: bool,
    found: Vec<(String, usize)>,
}

impl StdApiScan<'_> {
    fn report(&mut self, module: &str, span: Span) {
        if !self.in_test {
            self.found.push((module.to_owned(), span.start().line));
        }
    }

    fn scoped(&mut self, attrs: &[Attribute], visit: impl FnOnce(&mut Self)) {
        let outer = self.in_test;
        self.in_test = outer || calls::is_test(attrs);
        visit(self);
        self.in_test = outer;
    }

    fn check_use_tree(&mut self, tree: &syn::UseTree, prefix: &mut Vec<String>) {
        match tree {
            syn::UseTree::Path(path) => {
                let ident = path.ident.to_string();
                if prefix.len() == 1
                    && prefix[0] == "std"
                    && self.forbidden.contains(&ident.as_str())
                {
                    self.report(&ident, path.ident.span());
                    return;
                }
                if prefix.is_empty() && ident == "std" {
                    prefix.push(ident);
                    self.check_use_tree(&path.tree, prefix);
                    prefix.pop();
                }
            }
            syn::UseTree::Name(name) => {
                let ident = name.ident.to_string();
                if prefix.len() == 1
                    && prefix[0] == "std"
                    && self.forbidden.contains(&ident.as_str())
                {
                    self.report(&ident, name.ident.span());
                }
            }
            syn::UseTree::Rename(rename) => {
                let ident = rename.ident.to_string();
                if prefix.len() == 1
                    && prefix[0] == "std"
                    && self.forbidden.contains(&ident.as_str())
                {
                    self.report(&ident, rename.ident.span());
                }
            }
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    self.check_use_tree(item, prefix);
                }
            }
            syn::UseTree::Glob(glob) => {
                if prefix.len() == 1 && prefix[0] == "std" {
                    self.report("*", glob.star_token.span);
                }
            }
        }
    }

    fn scan_tokens(&mut self, tokens: TokenStream) {
        let list: Vec<TokenTree> = tokens.into_iter().collect();
        for (idx, token) in list.iter().enumerate() {
            if let TokenTree::Group(group) = token {
                self.scan_tokens(group.stream());
                continue;
            }
            let TokenTree::Ident(std_ident) = token else {
                continue;
            };
            if std_ident != "std" {
                continue;
            }
            // Ignore `<ident>::std::...` (ex. `crate::std::time`), garde `::std::...`.
            let qualified_by_ident = idx >= 3
                && matches!(&list[idx - 1], TokenTree::Punct(p) if p.as_char() == ':')
                && matches!(&list[idx - 2], TokenTree::Punct(p) if p.as_char() == ':')
                && matches!(&list[idx - 3], TokenTree::Ident(_));
            if qualified_by_ident {
                continue;
            }
            if let (Some(TokenTree::Punct(c1)), Some(TokenTree::Punct(c2)), Some(next)) =
                (list.get(idx + 1), list.get(idx + 2), list.get(idx + 3))
            {
                if c1.as_char() == ':' && c2.as_char() == ':' {
                    match next {
                        TokenTree::Ident(module) => {
                            let name = module.to_string();
                            if self.forbidden.contains(&name.as_str()) {
                                self.report(&name, module.span());
                            }
                        }
                        TokenTree::Punct(star) if star.as_char() == '*' => {
                            self.report("*", star.span());
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for StdApiScan<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.scoped(calls::item_attributes(item), |scan| {
            visit::visit_item(scan, item);
        });
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        self.scoped(calls::impl_item_attributes(item), |scan| {
            visit::visit_impl_item(scan, item);
        });
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        self.scoped(calls::trait_item_attributes(item), |scan| {
            visit::visit_trait_item(scan, item);
        });
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        self.scoped(&local.attrs, |scan| visit::visit_local(scan, local));
    }

    fn visit_stmt_macro(&mut self, statement: &'ast syn::StmtMacro) {
        self.scoped(&statement.attrs, |scan| {
            visit::visit_stmt_macro(scan, statement);
        });
    }

    fn visit_expr(&mut self, expression: &'ast syn::Expr) {
        self.scoped(calls::expr_attributes(expression), |scan| {
            visit::visit_expr(scan, expression);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.scoped(&arm.attrs, |scan| visit::visit_arm(scan, arm));
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.scoped(&field.attrs, |scan| visit::visit_field_value(scan, field));
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if !self.in_test {
            let mut prefix = Vec::new();
            self.check_use_tree(&item.tree, &mut prefix);
        }
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if !self.in_test {
            let mut segments = path.segments.iter();
            if let (Some(first), Some(second)) = (segments.next(), segments.next()) {
                if first.ident == "std" {
                    let name = second.ident.to_string();
                    if self.forbidden.contains(&name.as_str()) {
                        self.report(&name, second.ident.span());
                    }
                }
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if !self.in_test {
            self.visit_path(&invocation.path);
            self.scan_tokens(invocation.tokens.clone());
        }
    }
}

fn check_no_hash_collections(member: &Member, src: &ParsedSrc, violations: &mut Vec<String>) {
    let krate = member.name.as_str();
    for (file, syntax) in &src.files {
        if src.test_paths.iter().any(|test| file.starts_with(test)) {
            continue;
        }
        let mut scan = HashCollectionScan {
            in_test: calls::is_test(&syntax.attrs),
            found: Vec::new(),
        };
        scan.visit_file(syntax);
        for (collection, line) in scan.found {
            violations.push(format!(
                "crate `{krate}` : no_std : collection hachée `{collection}` interdite dans {}:{line}",
                calls::relative(&member.root, file)
            ));
        }
    }
}

struct HashCollectionScan {
    in_test: bool,
    found: Vec<(String, usize)>,
}

impl HashCollectionScan {
    fn report(&mut self, collection: &str, span: Span) {
        if !self.in_test {
            self.found.push((collection.to_owned(), span.start().line));
        }
    }

    fn scoped(&mut self, attrs: &[Attribute], visit: impl FnOnce(&mut Self)) {
        let outer = self.in_test;
        self.in_test = outer || calls::is_test(attrs);
        visit(self);
        self.in_test = outer;
    }

    fn check_use_tree(&mut self, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                let ident = path.ident.to_string();
                if FORBIDDEN_HASH_COLLECTIONS.contains(&ident.as_str()) {
                    self.report(&ident, path.ident.span());
                }
                self.check_use_tree(&path.tree);
            }
            syn::UseTree::Name(name) => {
                let ident = name.ident.to_string();
                if FORBIDDEN_HASH_COLLECTIONS.contains(&ident.as_str()) {
                    self.report(&ident, name.ident.span());
                }
            }
            syn::UseTree::Rename(rename) => {
                let ident = rename.ident.to_string();
                if FORBIDDEN_HASH_COLLECTIONS.contains(&ident.as_str()) {
                    self.report(&ident, rename.ident.span());
                }
            }
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    self.check_use_tree(item);
                }
            }
            syn::UseTree::Glob(_) => {}
        }
    }

    fn scan_tokens(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Group(group) => self.scan_tokens(group.stream()),
                TokenTree::Ident(ident) => {
                    let name = ident.to_string();
                    if FORBIDDEN_HASH_COLLECTIONS.contains(&name.as_str()) {
                        self.report(&name, ident.span());
                    }
                }
                _ => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for HashCollectionScan {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.scoped(calls::item_attributes(item), |scan| {
            visit::visit_item(scan, item);
        });
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        self.scoped(calls::impl_item_attributes(item), |scan| {
            visit::visit_impl_item(scan, item);
        });
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        self.scoped(calls::trait_item_attributes(item), |scan| {
            visit::visit_trait_item(scan, item);
        });
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        self.scoped(&local.attrs, |scan| visit::visit_local(scan, local));
    }

    fn visit_stmt_macro(&mut self, statement: &'ast syn::StmtMacro) {
        self.scoped(&statement.attrs, |scan| {
            visit::visit_stmt_macro(scan, statement);
        });
    }

    fn visit_expr(&mut self, expression: &'ast syn::Expr) {
        self.scoped(calls::expr_attributes(expression), |scan| {
            visit::visit_expr(scan, expression);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.scoped(&arm.attrs, |scan| visit::visit_arm(scan, arm));
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.scoped(&field.attrs, |scan| visit::visit_field_value(scan, field));
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if !self.in_test {
            self.check_use_tree(&item.tree);
        }
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if !self.in_test {
            for segment in &path.segments {
                let name = segment.ident.to_string();
                if FORBIDDEN_HASH_COLLECTIONS.contains(&name.as_str()) {
                    self.report(&name, segment.ident.span());
                }
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if !self.in_test {
            self.visit_path(&invocation.path);
            self.scan_tokens(invocation.tokens.clone());
        }
    }
}

fn check_order_handler(member: &Member, violations: &mut Vec<String>) -> Result<(), String> {
    struct OrderHandlerScan {
        non_empty_traits: Vec<usize>,
        impls: Vec<usize>,
    }

    impl<'ast> Visit<'ast> for OrderHandlerScan {
        fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
            if item.ident == "OrderHandler" && !item.items.is_empty() {
                self.non_empty_traits.push(item.ident.span().start().line);
            }
            visit::visit_item_trait(self, item);
        }

        fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
            if let Some((_, path, _)) = &item.trait_ {
                if let Some(last) = path.segments.last() {
                    if last.ident == "OrderHandler" {
                        self.impls.push(last.ident.span().start().line);
                    }
                }
            }
            visit::visit_item_impl(self, item);
        }
    }

    let krate = member.name.as_str();
    for file in all_crate_rust_files(&member.root)? {
        let source = fs::read_to_string(&file)
            .map_err(|error| format!("lecture de {} : {error}", file.display()))?;
        let syntax = syn::parse_file(&source)
            .map_err(|error| format!("analyse de {} : {error}", file.display()))?;
        let mut scan = OrderHandlerScan {
            non_empty_traits: Vec::new(),
            impls: Vec::new(),
        };
        scan.visit_file(&syntax);
        let rel = calls::relative(&member.root, &file);
        for line in scan.non_empty_traits {
            violations.push(format!(
                "crate `{krate}` : invariant `OrderHandler` : le trait `OrderHandler` doit \
                 rester vide dans {rel}:{line}"
            ));
        }
        for line in scan.impls {
            violations.push(format!(
                "crate `{krate}` : invariant `OrderHandler` : implémentation interdite de \
                 `OrderHandler` dans {rel}:{line}"
            ));
        }
    }
    Ok(())
}

fn check_comments(member: &Member, violations: &mut Vec<String>) -> Result<(), String> {
    let krate = member.name.as_str();
    for file in all_crate_rust_files(&member.root)? {
        let source = fs::read_to_string(&file)
            .map_err(|error| format!("lecture de {} : {error}", file.display()))?;
        let rel = calls::relative(&member.root, &file);
        for (line, body) in extract_comment_lines(&source) {
            if let Some(reference) = find_decision_ref(&body) {
                violations.push(format!(
                    "crate `{krate}` : commentaire interdit (rust.md §1) : référence \
                     `{reference}` dans {rel}:{line}"
                ));
            }
            if is_statut_comment(&body) {
                violations.push(format!(
                    "crate `{krate}` : commentaire interdit (rust.md §1) : mention `Statut :` \
                     dans {rel}:{line}"
                ));
            }
            if is_banner(&body) {
                violations.push(format!(
                    "crate `{krate}` : commentaire interdit (rust.md §1) : bandeau décoratif \
                     dans {rel}:{line}"
                ));
            }
        }
    }
    Ok(())
}

/// Extrait le contenu de chaque ligne de commentaire Rust (avec son numéro de ligne 1-indexé),
/// en ignorant les chaînes normales/brutes et les littéraux de caractères tout en préservant
/// les durées de vie (`'a`).
fn extract_comment_lines(source: &str) -> Vec<(usize, String)> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line = 1usize;
    let mut comments = Vec::new();

    while i < len {
        // Chaîne brute : `r"..."`, `r#"..."#`, `br"..."`, `br#"..."#`, `cr"..."`, `cr#"..."#`.
        if let Some((after_open, hashes)) = raw_string_start(bytes, i) {
            i = after_open;
            while i < len {
                if bytes[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if bytes[i] == b'"' && has_hashes(bytes, i + 1, hashes) {
                    i += 1 + hashes;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }

        // Chaîne normale (`"..."`, `b"..."`, `c"..."`).
        if bytes[i] == b'"' {
            i += 1;
            while i < len {
                match bytes[i] {
                    b'\\' => {
                        i += 1;
                        if i < len {
                            if bytes[i] == b'\n' {
                                line += 1;
                            }
                            i += 1;
                        }
                    }
                    b'"' => {
                        i += 1;
                        break;
                    }
                    b'\n' => {
                        line += 1;
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            continue;
        }

        // Littéral de caractère (`'x'`, `'\''`, `'\u{...}'`), sans confondre avec `'a`.
        if bytes[i] == b'\'' {
            if let Some(next_i) = char_literal_end(source, i) {
                i = next_i;
                continue;
            }
            i += 1;
            continue;
        }

        // Commentaire de ligne (`//`, `///`, `//!`).
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            let raw = source[start..i].trim_end_matches('\r');
            let body = strip_line_comment_prefix(raw);
            comments.push((line, body.to_owned()));
            continue;
        }

        // Commentaire de bloc imbriqué (`/* ... */`).
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            let start_line = line;
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            let block = &source[start..i];
            push_block_comment_lines(block, start_line, &mut comments);
            continue;
        }

        if bytes[i] == b'\n' {
            line += 1;
        }
        i += 1;
    }

    comments
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn raw_string_start(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 && is_ident_byte(bytes[i - 1]) {
        return None;
    }
    let r_pos = match bytes[i] {
        b'r' => i,
        b'b' | b'c' if bytes.get(i + 1) == Some(&b'r') => i + 1,
        _ => return None,
    };
    let mut pos = r_pos + 1;
    let mut hashes = 0usize;
    while bytes.get(pos) == Some(&b'#') {
        hashes += 1;
        pos += 1;
    }
    if bytes.get(pos) == Some(&b'"') {
        Some((pos + 1, hashes))
    } else {
        None
    }
}

fn has_hashes(bytes: &[u8], start: usize, hashes: usize) -> bool {
    bytes
        .get(start..start + hashes)
        .is_some_and(|slice| slice.iter().all(|&b| b == b'#'))
}

fn char_literal_end(source: &str, quote_pos: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let next = *bytes.get(quote_pos + 1)?;
    if next == b'\\' {
        let mut pos = quote_pos + 2;
        if pos < bytes.len() {
            pos += 1;
        }
        while pos < bytes.len() && bytes[pos] != b'\n' {
            if bytes[pos] == b'\'' {
                return Some(pos + 1);
            }
            pos += 1;
        }
        return None;
    }
    let rest = source.get(quote_pos + 1..)?;
    let ch = rest.chars().next()?;
    if ch == '\n' || ch == '\r' || ch == '\'' {
        return None;
    }
    let after_char = quote_pos + 1 + ch.len_utf8();
    (bytes.get(after_char) == Some(&b'\'')).then_some(after_char + 1)
}

fn strip_line_comment_prefix(raw: &str) -> &str {
    if let Some(rest) = raw.strip_prefix("//!") {
        rest
    } else if let Some(rest) = raw.strip_prefix("///") {
        if rest.starts_with('/') {
            &raw[2..]
        } else {
            rest
        }
    } else {
        raw.strip_prefix("//").unwrap_or(raw)
    }
}

fn push_block_comment_lines(block: &str, start_line: usize, out: &mut Vec<(usize, String)>) {
    let inner = block
        .strip_prefix("/*")
        .unwrap_or(block)
        .strip_suffix("*/")
        .unwrap_or(block);
    let inner = if let Some(rest) = inner.strip_prefix('!') {
        rest
    } else if let Some(rest) = inner.strip_prefix('*') {
        if rest.starts_with('*') {
            inner
        } else {
            rest
        }
    } else {
        inner
    };
    for (offset, raw_line) in inner.split('\n').enumerate() {
        let trimmed_cr = raw_line.trim_end_matches('\r');
        let body = if offset == 0 {
            trimmed_cr
        } else {
            let lead = trimmed_cr.trim_start();
            // Retire un unique `*` de marge de bloc sans masquer un bandeau `****`.
            if let Some(after_star) = lead.strip_prefix('*') {
                if after_star.is_empty() || after_star.starts_with(char::is_whitespace) {
                    after_star
                } else {
                    lead
                }
            } else {
                lead
            }
        };
        out.push((start_line + offset, body.to_owned()));
    }
}

fn find_decision_ref(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    for i in 0..=bytes.len() - 5 {
        if bytes[i] == b'D'
            && bytes[i + 1] == b'-'
            && bytes[i + 2].is_ascii_digit()
            && bytes[i + 3].is_ascii_digit()
            && bytes[i + 4].is_ascii_digit()
        {
            let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            let after_ok = i + 5 == bytes.len() || !is_ident_byte(bytes[i + 5]);
            if before_ok && after_ok {
                return Some(&text[i..i + 5]);
            }
        }
    }
    None
}

fn is_statut_comment(body: &str) -> bool {
    let trimmed = body
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '*' | '/' | '!' | '>'));
    trimmed
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("statut"))
        && trimmed[6..].trim_start().starts_with(':')
}

fn is_banner(body: &str) -> bool {
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed.starts_with('|') {
        return false;
    }
    let is_banner_char = |ch: char| matches!(ch, '-' | '=' | '*' | '_');
    let banner_count = trimmed.chars().filter(|&ch| is_banner_char(ch)).count();
    if banner_count >= 4
        && trimmed
            .chars()
            .all(|ch| is_banner_char(ch) || ch.is_whitespace())
    {
        return true;
    }
    trimmed.chars().take(4).count() == 4 && trimmed.chars().take(4).all(is_banner_char)
}

fn check_library_errors(member: &Member, src: &ParsedSrc, violations: &mut Vec<String>) {
    let krate = member.name.as_str();
    for (file, syntax) in &src.files {
        if src.test_paths.iter().any(|test| file.starts_with(test)) {
            continue;
        }
        let mut scan = LibraryErrorScan {
            krate,
            in_test: calls::is_test(&syntax.attrs),
            found: Vec::new(),
        };
        scan.visit_file(syntax);
        let rel = calls::relative(&member.root, file);
        for (message, line) in scan.found {
            violations.push(format!(
                "crate `{krate}` : erreurs de bibliothèque (rust.md §3.3) : {message} \
                 dans {rel}:{line}"
            ));
        }
    }
}

struct LibraryErrorScan<'a> {
    krate: &'a str,
    in_test: bool,
    found: Vec<(String, usize)>,
}

impl LibraryErrorScan<'_> {
    fn scoped(&mut self, attrs: &[Attribute], visit: impl FnOnce(&mut Self)) {
        let outer = self.in_test;
        self.in_test = outer || calls::is_test(attrs);
        visit(self);
        self.in_test = outer;
    }

    fn check_return_type(&mut self, output: &ReturnType, fn_name: &str) {
        if self.in_test {
            return;
        }
        if let ReturnType::Type(_, ty) = output {
            for line in find_dyn_error_lines(ty) {
                self.found.push((
                    format!(
                        "`Box<dyn Error>` / `dyn Error` interdit dans le retour de `{fn_name}`"
                    ),
                    line,
                ));
            }
        }
    }
}

impl<'ast> Visit<'ast> for LibraryErrorScan<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.scoped(calls::item_attributes(item), |scan| {
            visit::visit_item(scan, item);
        });
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        self.scoped(calls::impl_item_attributes(item), |scan| {
            visit::visit_impl_item(scan, item);
        });
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        self.scoped(calls::trait_item_attributes(item), |scan| {
            visit::visit_trait_item(scan, item);
        });
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        if !self.in_test && matches!(item.vis, Visibility::Public(_)) {
            let enum_name = item.ident.to_string();
            if enum_name.ends_with("Error") {
                for variant in &item.variants {
                    if calls::is_test(&variant.attrs) {
                        continue;
                    }
                    let variant_name = variant.ident.to_string();
                    let allow_string = matches!(
                        (self.krate, enum_name.as_str(), variant_name.as_str()),
                        ("mx-ports", "StoreError", "Backend")
                            | (
                                "mx-registry",
                                "RegistryError",
                                "ForeignTheatre" | "MismatchedTheatre"
                            )
                    );
                    for field in &variant.fields {
                        for line in find_dyn_error_lines(&field.ty) {
                            self.found.push((
                                format!("`dyn Error` interdit dans `{enum_name}::{variant_name}`"),
                                line,
                            ));
                        }
                        if !allow_string {
                            for line in find_string_lines(&field.ty) {
                                self.found.push((
                                    format!("`String` interdit dans `{enum_name}::{variant_name}`"),
                                    line,
                                ));
                            }
                        }
                    }
                }
            }
        }
        visit::visit_item_enum(self, item);
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if matches!(item.vis, Visibility::Public(_)) {
            self.check_return_type(&item.sig.output, &item.sig.ident.to_string());
        }
        visit::visit_item_fn(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if matches!(item.vis, Visibility::Public(_)) {
            self.check_return_type(&item.sig.output, &item.sig.ident.to_string());
        }
        visit::visit_impl_item_fn(self, item);
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if !self.in_test && matches!(item.vis, Visibility::Public(_)) {
            for trait_item in &item.items {
                if let syn::TraitItem::Fn(method) = trait_item {
                    if !calls::is_test(&method.attrs) {
                        self.check_return_type(&method.sig.output, &method.sig.ident.to_string());
                    }
                }
            }
        }
        visit::visit_item_trait(self, item);
    }
}

fn find_dyn_error_lines(ty: &syn::Type) -> Vec<usize> {
    struct DynErrorFinder {
        lines: Vec<usize>,
    }

    impl<'ast> Visit<'ast> for DynErrorFinder {
        fn visit_type_trait_object(&mut self, obj: &'ast syn::TypeTraitObject) {
            for bound in &obj.bounds {
                if let syn::TypeParamBound::Trait(trait_bound) = bound {
                    if let Some(last) = trait_bound.path.segments.last() {
                        if last.ident == "Error" {
                            self.lines.push(last.ident.span().start().line);
                        }
                    }
                }
            }
            visit::visit_type_trait_object(self, obj);
        }
    }

    let mut finder = DynErrorFinder { lines: Vec::new() };
    finder.visit_type(ty);
    finder.lines
}

fn find_string_lines(ty: &syn::Type) -> Vec<usize> {
    struct StringFinder {
        lines: Vec<usize>,
    }

    impl<'ast> Visit<'ast> for StringFinder {
        fn visit_type_path(&mut self, tp: &'ast syn::TypePath) {
            if tp.qself.is_none() {
                let segments: Vec<&syn::PathSegment> = tp.path.segments.iter().collect();
                let is_string = match segments.as_slice() {
                    [only] => only.ident == "String",
                    [.., prev, last] => prev.ident == "string" && last.ident == "String",
                    [] => false,
                };
                if is_string {
                    if let Some(last) = segments.last() {
                        self.lines.push(last.ident.span().start().line);
                    }
                }
            }
            visit::visit_type_path(self, tp);
        }
    }

    let mut finder = StringFinder { lines: Vec::new() };
    finder.visit_type(ty);
    finder.lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_workspace_lints_variants() {
        assert!(has_workspace_lints("[lints]\nworkspace = true\n"));
        assert!(has_workspace_lints(
            "[package]\nname = \"a\"\n\n[lints] # ok\nworkspace = true # oui\n"
        ));
        assert!(has_workspace_lints("lints.workspace = true\n[package]\n"));
        assert!(has_workspace_lints("lints = { workspace = true }\n"));
        assert!(!has_workspace_lints(
            "[package]\nversion.workspace = true\n# [lints]\n# workspace = true\n"
        ));
        assert!(!has_workspace_lints("[lints]\nworkspace = false\n"));
    }

    #[test]
    fn comment_lexer_skips_strings_raw_strings_and_lifetimes() {
        let code = r####"
fn f<'a>(s: &'a str) -> &'a str {
    let a = "D-039 // ---- Statut: ok";
    let b = r#"/* D-039 */ // ===="#;
    let c = '"'; // réel
    let d = '\''; /* bloc /* imbriqué */ fin */
    let r#type = "D-001";
    s
}
"####;
        let comments = extract_comment_lines(code);
        assert_eq!(comments.len(), 2, "{comments:?}");
        assert_eq!(comments[0].1.trim(), "réel");
        assert!(comments[1].1.contains("imbriqué"));
    }

    #[test]
    fn decision_ref_statut_and_banners() {
        assert_eq!(find_decision_ref("voir D-039 ici"), Some("D-039"));
        assert_eq!(find_decision_ref("ID-039"), None);
        assert_eq!(find_decision_ref("D-0390"), None);
        assert_eq!(find_decision_ref("D-039a"), None);

        assert!(is_statut_comment(" Statut : fait"));
        assert!(is_statut_comment("statut: en cours"));
        assert!(is_statut_comment(" > Statut : en cours"));
        assert!(is_statut_comment("> Statut: fait"));
        assert!(!is_statut_comment(" Le statut est bon"));

        assert!(is_banner(" ----"));
        assert!(is_banner(" ---- Section ----"));
        assert!(is_banner(" ========"));
        assert!(is_banner(" ****"));
        assert!(is_banner(" ____"));
        assert!(!is_banner(" |---|---|---|"));
        assert!(!is_banner(" ---"));
    }
}
