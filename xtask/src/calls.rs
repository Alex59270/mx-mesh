//! Appelants de `VerifiedOp::assume_verified` : permis dans `mx-crypto/src`, dans
//! `mx-store-redb/src` (relecture du journal) et dans le code de test (`tests/`, `benches/`,
//! éléments `#[cfg(test)]` et `#[test]`).
//!
//! Dans les crates du cœur, tout ce qui peut compiler, hors du code de test, un fichier que
//! ce contrôle ne lit pas (par exemple sous `tests/`) est de plus refusé : `#[path]`,
//! `include!`, une cible autre qu'un test ou un banc dont la source n'est pas lue
//! (`[lib] path`, `build`…), un `mod` qui se résout vers un fichier non lu.
//!
//! Les sources sont analysées par `syn` : commentaires et chaînes ne comptent pas, la
//! définition de la fonction non plus. Tout élément nommé `assume_verified` utilisé dans une
//! expression ou dans les jetons d'une macro compte, quel que soit son type.
//!
//! `include!` est refusé même pour un fichier généré dans `OUT_DIR` : le contrôle ne lit
//! pas ce fichier. Une macro locale nommée `include` donne un faux positif.

use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use syn::visit::{self, Visit};

const TARGET: &str = "assume_verified";
const INCLUDE: &str = "include";

/// Ce que le contrôle refuse dans une source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finding {
    /// Appel de `assume_verified`.
    Call,
    /// Attribut `#[path]` dans un crate du cœur.
    PathAttribute,
    /// Macro `include!`, appelée ou importée, dans un crate du cœur.
    IncludeMacro,
    /// Cible de production d'un crate du cœur dont la source n'est pas lue.
    UncheckedTarget,
    /// `mod` d'un crate du cœur, hors du code de test, qui compile un fichier non lu.
    UncheckedModule,
}

/// Rend ce qui est interdit dans un crate, avec sa place `chemin/relatif.rs:ligne` (sans
/// ligne pour une cible). `sources` : racines des cibles hors tests et bancs d'essai.
pub(crate) fn forbidden(
    krate: &str,
    root: &Path,
    sources: &[PathBuf],
    core: bool,
) -> Result<Vec<(Finding, String)>, String> {
    let mut files = Vec::new();
    for entry in entries(root)? {
        let name = entry.file_name().and_then(|name| name.to_str());
        // Tests et bancs d'essai.
        if !matches!(name, Some("tests" | "benches" | "target")) {
            rust_files(&entry, &mut files)?;
        }
    }
    files.sort();

    let mut found = Vec::new();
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
        // Une racine de cible cherche ses modules à côté d'elle, quel que soit son nom.
        let module_dir = if sources.contains(file) {
            file.parent().unwrap_or(root).to_path_buf()
        } else {
            module_dir(file)
        };
        let mut scan = Scan {
            module_dir,
            files: &files,
            in_test,
            found: Vec::new(),
            test_paths: &mut test_paths,
        };
        scan.visit_file(&syntax);
        found.extend(scan.found.into_iter().map(|finding| (file, finding)));
    }

    let unchecked = sources
        .iter()
        .filter(|source| core && !files.contains(source))
        .map(|source| (Finding::UncheckedTarget, relative(root, source)));

    // Les appelants légitimes le sont depuis leur `src/` seulement.
    let caller = matches!(krate, "mx-crypto" | "mx-store-redb").then(|| root.join("src"));
    Ok(found
        .into_iter()
        .filter(|(file, _)| !test_paths.iter().any(|test| file.starts_with(test)))
        .filter(|(file, (finding, _))| match finding {
            Finding::Call => !caller.as_ref().is_some_and(|src| file.starts_with(src)),
            Finding::PathAttribute
            | Finding::IncludeMacro
            | Finding::UncheckedTarget
            | Finding::UncheckedModule => core,
        })
        .map(|(file, (finding, line))| (finding, format!("{}:{line}", relative(root, file))))
        .chain(unchecked)
        .collect())
}

/// Chemin relatif au crate, séparé par des `/`.
pub(crate) fn relative(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.to_string_lossy().replace('\\', "/")
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let error = |error| format!("parcours de {} : {error}", dir.display());
    fs::read_dir(dir)
        .map_err(error)?
        .map(|entry| entry.map(|entry| entry.path()).map_err(error))
        .collect()
}

/// Fichiers `.rs` sous `path`, sans entrer dans un autre paquet.
pub(crate) fn rust_files(path: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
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
pub(crate) fn module_dir(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or(Path::new(""));
    match file.file_stem().and_then(|stem| stem.to_str()) {
        Some("lib" | "main" | "mod") | None => parent.to_path_buf(),
        Some(stem) => parent.join(stem),
    }
}

/// Vrai si ces attributs réservent l'élément aux tests.
pub(crate) fn is_test(attributes: &[syn::Attribute]) -> bool {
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

/// Vrai si cet attribut change le fichier d'un module hors du code de test : `path = …`,
/// seul ou sous un `cfg_attr`.
fn sets_path(attribute: &syn::Meta) -> bool {
    if attribute.path().is_ident("path") {
        return true;
    }
    let syn::Meta::List(list) = attribute else {
        return false;
    };
    let arguments = syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated;
    let Ok(arguments) = list.parse_args_with(arguments) else {
        return false;
    };
    let mut arguments = arguments.iter();
    list.path.is_ident("cfg_attr")
        && arguments
            .next()
            .is_some_and(|predicate| !requires_test(predicate))
        && arguments.any(sets_path)
}

/// Attributs d'un élément, quel que soit son genre.
pub(crate) fn item_attributes(item: &syn::Item) -> &[syn::Attribute] {
    use syn::Item;
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

pub(crate) fn impl_item_attributes(item: &syn::ImplItem) -> &[syn::Attribute] {
    use syn::ImplItem;
    match item {
        ImplItem::Const(item) => &item.attrs,
        ImplItem::Fn(item) => &item.attrs,
        ImplItem::Type(item) => &item.attrs,
        ImplItem::Macro(item) => &item.attrs,
        _ => &[],
    }
}

pub(crate) fn trait_item_attributes(item: &syn::TraitItem) -> &[syn::Attribute] {
    use syn::TraitItem;
    match item {
        TraitItem::Const(item) => &item.attrs,
        TraitItem::Fn(item) => &item.attrs,
        TraitItem::Type(item) => &item.attrs,
        TraitItem::Macro(item) => &item.attrs,
        _ => &[],
    }
}

/// Attributs d'une expression, quel que soit son genre.
pub(crate) fn expr_attributes(expression: &syn::Expr) -> &[syn::Attribute] {
    use syn::Expr;
    match expression {
        Expr::Array(e) => &e.attrs,
        Expr::Assign(e) => &e.attrs,
        Expr::Async(e) => &e.attrs,
        Expr::Await(e) => &e.attrs,
        Expr::Binary(e) => &e.attrs,
        Expr::Block(e) => &e.attrs,
        Expr::Break(e) => &e.attrs,
        Expr::Call(e) => &e.attrs,
        Expr::Cast(e) => &e.attrs,
        Expr::Closure(e) => &e.attrs,
        Expr::Const(e) => &e.attrs,
        Expr::Continue(e) => &e.attrs,
        Expr::Field(e) => &e.attrs,
        Expr::ForLoop(e) => &e.attrs,
        Expr::Group(e) => &e.attrs,
        Expr::If(e) => &e.attrs,
        Expr::Index(e) => &e.attrs,
        Expr::Infer(e) => &e.attrs,
        Expr::Let(e) => &e.attrs,
        Expr::Lit(e) => &e.attrs,
        Expr::Loop(e) => &e.attrs,
        Expr::Macro(e) => &e.attrs,
        Expr::Match(e) => &e.attrs,
        Expr::MethodCall(e) => &e.attrs,
        Expr::Paren(e) => &e.attrs,
        Expr::Path(e) => &e.attrs,
        Expr::Range(e) => &e.attrs,
        Expr::RawAddr(e) => &e.attrs,
        Expr::Reference(e) => &e.attrs,
        Expr::Repeat(e) => &e.attrs,
        Expr::Return(e) => &e.attrs,
        Expr::Struct(e) => &e.attrs,
        Expr::Try(e) => &e.attrs,
        Expr::TryBlock(e) => &e.attrs,
        Expr::Tuple(e) => &e.attrs,
        Expr::Unary(e) => &e.attrs,
        Expr::Unsafe(e) => &e.attrs,
        Expr::While(e) => &e.attrs,
        Expr::Yield(e) => &e.attrs,
        _ => &[],
    }
}

struct Scan<'a> {
    /// Répertoire des sous-modules à l'endroit visité.
    module_dir: PathBuf,
    /// Fichiers lus par ce contrôle.
    files: &'a [PathBuf],
    in_test: bool,
    /// Trouvailles hors code de test, avec leur ligne.
    found: Vec<(Finding, usize)>,
    test_paths: &'a mut Vec<PathBuf>,
}

impl Scan<'_> {
    fn record(&mut self, ident: &proc_macro2::Ident) {
        if ident == TARGET {
            self.report(Finding::Call, ident.span());
        }
    }

    fn report(&mut self, finding: Finding, span: proc_macro2::Span) {
        if !self.in_test {
            self.found.push((finding, span.start().line));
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
        let mut attribute = false;
        // Les deux jetons précédents, pour reconnaître `include!(…)`.
        let mut previous: [Option<TokenTree>; 2] = [None, None];
        for token in tokens {
            match &token {
                TokenTree::Ident(ident) if !defines => self.record(ident),
                TokenTree::Group(group) => {
                    if let [Some(TokenTree::Ident(name)), Some(TokenTree::Punct(bang))] = &previous
                    {
                        if name == INCLUDE && bang.as_char() == '!' {
                            self.report(Finding::IncludeMacro, name.span());
                        }
                    }
                    if attribute && group.delimiter() == Delimiter::Bracket {
                        self.attribute_tokens(group);
                    }
                    self.tokens(group.stream());
                }
                _ => {}
            }
            defines = matches!(&token, TokenTree::Ident(ident) if ident == "fn");
            // `#[…]` ou `#![…]`.
            attribute = match &token {
                TokenTree::Punct(punct) => {
                    punct.as_char() == '#' || (attribute && punct.as_char() == '!')
                }
                _ => false,
            };
            previous = [previous[1].take(), Some(token)];
        }
    }

    /// Attribut écrit dans une macro ; sa valeur peut être une métavariable.
    fn attribute_tokens(&mut self, group: &Group) {
        let named_path = matches!(
            group.stream().into_iter().next(),
            Some(TokenTree::Ident(ident)) if ident == "path"
        );
        if named_path || syn::parse2::<syn::Meta>(group.stream()).is_ok_and(|m| sets_path(&m)) {
            self.report(Finding::PathAttribute, group.span());
        }
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.scoped(item_attributes(item), |scan| visit::visit_item(scan, item));
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        self.scoped(impl_item_attributes(item), |scan| {
            visit::visit_impl_item(scan, item);
        });
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        self.scoped(trait_item_attributes(item), |scan| {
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
        self.scoped(expr_attributes(expression), |scan| {
            visit::visit_expr(scan, expression);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.scoped(&arm.attrs, |scan| visit::visit_arm(scan, arm));
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        self.scoped(&field.attrs, |scan| visit::visit_field_value(scan, field));
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        for attribute in &item.attrs {
            if sets_path(&attribute.meta) {
                self.report(Finding::PathAttribute, attribute.pound_token.span);
            }
        }
        let name = item.ident.to_string();
        if item.content.is_none() && self.in_test {
            self.test_paths
                .push(self.module_dir.join(format!("{name}.rs")));
            self.test_paths.push(self.module_dir.join(&name));
        }
        if item.content.is_none() && !self.in_test {
            let candidates = [
                self.module_dir.join(format!("{name}.rs")),
                self.module_dir.join(&name).join("mod.rs"),
            ];
            if candidates
                .iter()
                .any(|file| file.is_file() && !self.files.contains(file))
            {
                self.report(Finding::UncheckedModule, item.ident.span());
            }
        }
        self.module_dir.push(&name);
        visit::visit_item_mod(self, item);
        self.module_dir.pop();
    }

    /// `use std::include as autre;` rendrait l'appel méconnaissable : l'import compte.
    fn visit_use_name(&mut self, name: &'ast syn::UseName) {
        if name.ident == INCLUDE {
            self.report(Finding::IncludeMacro, name.ident.span());
        }
    }

    fn visit_use_rename(&mut self, rename: &'ast syn::UseRename) {
        if rename.ident == INCLUDE {
            self.report(Finding::IncludeMacro, rename.ident.span());
        }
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
        if let Some(segment) = invocation.path.segments.last() {
            if segment.ident == INCLUDE {
                self.report(Finding::IncludeMacro, segment.ident.span());
            }
        }
        self.tokens(invocation.tokens.clone());
    }
}
