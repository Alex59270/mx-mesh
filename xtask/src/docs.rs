//! Contrôles mécaniques de dérive de la documentation.
//!
//! Règles vérifiées :
//! 1. terme interdit `blake3` (insensible à la casse) hors archives historiques
//!    (`docs/DECISIONS.md`, `docs/questions/`, `docs/brief/`) et hors lignes balisées
//!    par `<!-- historique -->` ou `<!-- historique: ... -->` ;
//! 2. existence dans `docs/DECISIONS.md` (décisions réservées comprises) de chaque
//!    référence `D-NNN` citée dans `docs/`, `GLOSSARY.md`, `UNDERSTANDING.md` et
//!    `crates/*/README.md` ;
//! 3. concordance entre `docs/ARCHITECTURE.md` §4.1 et les répertoires de `crates/` ;
//! 4. aucun en-tête `> Statut :` hors `docs/FORMAT.md` et `UNDERSTANDING.md` ;
//! 5. largeur des lignes de prose des fichiers de référence de `docs/*.md` (100 caractères
//!    au plus, hors tableaux, blocs de code, titres, commentaires HTML et liens/URLs) ;
//! 6. chaque fiche `.claude/agents/relecteur-*.md` demande `git -C <arbre relu> status
//!    --porcelain` (le contrôle porte sur l'arbre relu, pas sur le répertoire courant) ;
//! 7. dans `docs/DECISIONS.md`, un statut qui « complète », « amende » ou « remplace » une
//!    décision (adverbe en « -ment » admis, liste comprise) est nommé en retour par le statut
//!    de celle-ci après « complétée par », « amendée par », « remplacée par » ou « précisée
//!    par ». Ni « précise » ni le sens inverse ne sont contrôlés, et toute autre tournure
//!    (« complète aussi D-001 ») est ignorée sans message ;
//! 8. une plage « L-1 à L-N » de `CLAUDE.md`, `AGENTS.md` ou `README.md` s'arrête à la plus
//!    grande limite titrée « ## L-N » dans `docs/LIMITES.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::calls;

const MAX_PROSE_WIDTH: usize = 100;

pub(crate) fn check(root: &Path) -> Result<Vec<String>, String> {
    let mut violations = Vec::new();
    let doc_files = collect_doc_files(root)?;
    check_forbidden_terms(root, &doc_files, &mut violations)?;
    check_decision_refs(root, &doc_files, &mut violations)?;
    check_architecture_crates(root, &mut violations)?;
    check_statut_headers(root, &doc_files, &mut violations)?;
    check_prose_width(root, &doc_files, &mut violations)?;
    check_reviewer_status_tree(root, &mut violations)?;
    check_reciprocal_statuses(root, &mut violations)?;
    check_limit_ranges(root, &mut violations)?;
    Ok(violations)
}

const REVIEWED_TREE_STATUS: &str = "git -C <arbre relu> status --porcelain";

fn check_reviewer_status_tree(root: &Path, violations: &mut Vec<String>) -> Result<(), String> {
    let dir = root.join(".claude/agents");
    if !dir.is_dir() {
        return Ok(());
    }
    let error = |err| format!("parcours de {} : {err}", dir.display());
    let mut files = Vec::new();
    for entry in fs::read_dir(&dir).map_err(error)? {
        let path = entry.map_err(error)?.path();
        let is_reviewer = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("relecteur-") && name.ends_with(".md"));
        if is_reviewer {
            files.push(path);
        }
    }
    files.sort();
    for file in files {
        if !read_text(&file)?.contains(REVIEWED_TREE_STATUS) {
            violations.push(format!(
                "doc : la fiche relecteur {} doit demander `{REVIEWED_TREE_STATUS}`",
                calls::relative(root, &file)
            ));
        }
    }
    Ok(())
}

fn collect_doc_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let docs_dir = root.join("docs");
    if docs_dir.is_dir() {
        collect_markdown_recursive(&docs_dir, &mut files)?;
    }
    for name in ["README.md", "GLOSSARY.md", "UNDERSTANDING.md"] {
        let path = root.join(name);
        if path.is_file() {
            files.push(path);
        }
    }
    let crates_dir = root.join("crates");
    if crates_dir.is_dir() {
        let error = |err| format!("parcours de {} : {err}", crates_dir.display());
        for entry in fs::read_dir(&crates_dir).map_err(error)? {
            let path = entry.map_err(error)?.path();
            if path.is_dir() {
                let readme = path.join("README.md");
                if readme.is_file() {
                    files.push(readme);
                }
            }
        }
    }
    files.sort();
    Ok(files)
}

fn collect_markdown_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let error = |err| format!("parcours de {} : {err}", dir.display());
    for entry in fs::read_dir(dir).map_err(error)? {
        let path = entry.map_err(error)?.path();
        if path.is_dir() {
            collect_markdown_recursive(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
    Ok(())
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|err| format!("lecture de {} : {err}", path.display()))
}

fn check_forbidden_terms(
    root: &Path,
    files: &[PathBuf],
    violations: &mut Vec<String>,
) -> Result<(), String> {
    for file in files {
        let rel = calls::relative(root, file);
        if is_historical_archive(&rel) {
            continue;
        }
        let content = read_text(file)?;
        for (idx, line) in content.lines().enumerate() {
            if contains_ascii_case_insensitive(line, "blake3") && !has_historical_marker(line) {
                violations.push(format!(
                    "doc : terme interdit `blake3` hors historique dans {rel}:{}",
                    idx + 1
                ));
            }
        }
    }
    Ok(())
}

fn is_historical_archive(rel: &str) -> bool {
    rel == "docs/DECISIONS.md"
        || rel.starts_with("docs/questions/")
        || rel.starts_with("docs/brief/")
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn has_historical_marker(line: &str) -> bool {
    let mut rest = line;
    while let Some(start) = rest.find("<!--") {
        let after_open = &rest[start + 4..];
        let Some(end) = after_open.find("-->") else {
            return false;
        };
        let body = after_open[..end].trim();
        if is_historical_body(body) {
            return true;
        }
        rest = &after_open[end + 3..];
    }
    false
}

fn is_historical_body(body: &str) -> bool {
    let bytes = body.as_bytes();
    let tag = b"historique";
    if bytes.len() < tag.len() || !bytes[..tag.len()].eq_ignore_ascii_case(tag) {
        return false;
    }
    let tail = body[tag.len()..].trim_start();
    tail.is_empty() || tail.starts_with(':')
}

fn check_decision_refs(
    root: &Path,
    files: &[PathBuf],
    violations: &mut Vec<String>,
) -> Result<(), String> {
    let decisions_path = root.join("docs/DECISIONS.md");
    let decisions_text = read_text(&decisions_path)?;
    let defined = parse_defined_decisions(&decisions_text);

    for file in files {
        let rel = calls::relative(root, file);
        if !is_decision_ref_scope(&rel) {
            continue;
        }
        let content = read_text(file)?;
        for (idx, line) in content.lines().enumerate() {
            for id in extract_decision_refs(line) {
                if !defined.contains(id) {
                    violations.push(format!(
                        "doc : décision inexistante `{id}` dans {rel}:{}",
                        idx + 1
                    ));
                }
            }
        }
    }
    Ok(())
}

fn is_decision_ref_scope(rel: &str) -> bool {
    rel.starts_with("docs/")
        || rel == "GLOSSARY.md"
        || rel == "UNDERSTANDING.md"
        || (rel.starts_with("crates/") && rel.ends_with("/README.md"))
}

fn parse_defined_decisions(content: &str) -> BTreeSet<String> {
    let mut defined = BTreeSet::new();
    for line in content.lines() {
        if let Some(after_heading) = line.strip_prefix("## ") {
            if let Some(id) = leading_decision_id(after_heading) {
                defined.insert(id.to_owned());
            }
        }
        for (id, end_pos) in decision_ref_spans(line) {
            let after = line[end_pos..].trim_start_matches([' ', '\t']);
            if let Some(tail) = after.strip_prefix("réservée") {
                if tail
                    .chars()
                    .next()
                    .is_none_or(|ch| !ch.is_alphanumeric() && ch != '_')
                {
                    defined.insert(id.to_owned());
                }
            }
        }
    }
    defined
}

const ACTIVE_LINKS: [&str; 3] = ["complète", "amende", "remplace"];
const PASSIVE_LINKS: [&str; 4] = ["complétée", "amendée", "remplacée", "précisée"];

fn check_reciprocal_statuses(root: &Path, violations: &mut Vec<String>) -> Result<(), String> {
    let content = read_text(&root.join("docs/DECISIONS.md"))?;
    let statuses = parse_statuses(&content);
    for (id, status) in &statuses {
        let words: Vec<&str> = status.split_whitespace().collect();
        for (idx, verb) in words.iter().enumerate() {
            if !ACTIVE_LINKS.contains(verb) {
                continue;
            }
            for target in decision_list(after_adverb(&words, idx + 1).iter()) {
                if !statuses
                    .get(target)
                    .is_some_and(|other| names_back(other, id))
                {
                    violations.push(format!(
                        "doc : statuts non réciproques dans docs/DECISIONS.md : {id} {verb} \
                         {target}, mais le statut de {target} ne nomme pas {id} après « complétée \
                         par », « amendée par », « remplacée par » ou « précisée par »"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn names_back(status: &str, id: &str) -> bool {
    let words: Vec<&str> = status.split_whitespace().collect();
    words.iter().enumerate().any(|(idx, word)| {
        if !PASSIVE_LINKS.contains(word) {
            return false;
        }
        match after_adverb(&words, idx + 1).split_first() {
            Some((&"par", list)) => decision_list(list.iter()).contains(&id),
            _ => false,
        }
    })
}

fn after_adverb<'a, 'b>(words: &'a [&'b str], start: usize) -> &'a [&'b str] {
    let rest = words.get(start..).unwrap_or_default();
    match rest.split_first() {
        Some((first, tail)) if first.ends_with("ment") => tail,
        _ => rest,
    }
}

/// La liste (« D-001, D-002 et D-003 ») s'arrête au premier mot qui la rompt : une
/// parenthèse ou un « à » entre deux décisions masque les suivantes.
fn decision_list<'a, 'b: 'a>(words: impl Iterator<Item = &'a &'b str>) -> Vec<&'b str> {
    let mut list = Vec::new();
    let mut expects_id = true;
    for word in words {
        let bare = word.trim_matches(|ch: char| !ch.is_alphanumeric());
        if let Some(id) = leading_decision_id(bare).filter(|_| expects_id) {
            list.push(id);
            expects_id = word.ends_with(',');
        } else if *word == "et" && !expects_id {
            expects_id = true;
        } else {
            break;
        }
    }
    list
}

fn parse_statuses(content: &str) -> BTreeMap<&str, String> {
    let mut statuses: BTreeMap<&str, String> = BTreeMap::new();
    let mut current = None;
    let mut in_status = false;
    for line in content.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            current = leading_decision_id(heading);
            in_status = false;
        } else if let Some(first) = line.strip_prefix("- **Statut** :") {
            in_status = current.is_some();
            if let Some(id) = current {
                statuses.insert(id, first.to_owned());
            }
        } else if in_status && line.starts_with(' ') {
            if let Some(status) = current.and_then(|id| statuses.get_mut(id)) {
                status.push('\n');
                status.push_str(line);
            }
        } else {
            in_status = false;
        }
    }
    statuses
}

fn check_limit_ranges(root: &Path, violations: &mut Vec<String>) -> Result<(), String> {
    for name in ["CLAUDE.md", "AGENTS.md", "README.md"] {
        let path = root.join(name);
        if !path.is_file() {
            continue;
        }
        let content = read_text(&path)?;
        for (line, end) in limit_range_ends(&content) {
            let limits = read_text(&root.join("docs/LIMITES.md"))?;
            let last = last_defined_limit(&limits);
            if end != last {
                violations.push(format!(
                    "doc : plage des limites périmée `L-1 à L-{end}` dans {name}:{line} (la plus \
                     grande limite de docs/LIMITES.md est L-{last})"
                ));
            }
        }
    }
    Ok(())
}

/// Chaque plage « L-1 à L-N », même coupée par un retour à la ligne : ligne de « L-1 » et N.
fn limit_range_ends(content: &str) -> Vec<(usize, u32)> {
    let words: Vec<(usize, &str)> = content
        .lines()
        .enumerate()
        .flat_map(|(idx, line)| {
            line.split_whitespace()
                .map(move |word| (idx + 1, word.trim_matches(|ch: char| !ch.is_alphanumeric())))
        })
        .collect();
    words
        .windows(3)
        .filter_map(|w| match w {
            [(line, "L-1"), (_, "à"), (_, end)] => {
                Some((*line, end.strip_prefix("L-")?.parse().ok()?))
            }
            _ => None,
        })
        .collect()
}

/// Une limite est définie par son titre « ## L-N » ; 0 s'il n'y en a aucun.
fn last_defined_limit(content: &str) -> u32 {
    content
        .lines()
        .filter_map(|line| line.strip_prefix("## L-")?.split_once(' ')?.0.parse().ok())
        .max()
        .unwrap_or(0)
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn leading_decision_id(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.len() < 5 || bytes[0] != b'D' || bytes[1] != b'-' {
        return None;
    }
    let mut end = 2;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end - 2 < 3 {
        return None;
    }
    if end < bytes.len() && is_ident_byte(bytes[end]) {
        return None;
    }
    Some(&text[..end])
}

fn decision_ref_spans(text: &str) -> Vec<(&str, usize)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i + 5 <= bytes.len() {
        if bytes[i] == b'D' && bytes[i + 1] == b'-' {
            let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            if before_ok {
                let mut end = i + 2;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                let digits = end - (i + 2);
                let after_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
                if digits >= 3 && after_ok {
                    found.push((&text[i..end], end));
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    found
}

fn extract_decision_refs(text: &str) -> Vec<&str> {
    decision_ref_spans(text)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

#[derive(Default)]
struct FenceState {
    active: Option<(u8, usize)>,
}

impl FenceState {
    /// Met à jour l'état de bloc de code clôturé et indique si `line` est dans un bloc
    /// (délimiteurs compris).
    fn step(&mut self, line: &str) -> bool {
        let trimmed = line.trim_start();
        let bytes = trimmed.as_bytes();
        let marker = match bytes.first() {
            Some(&b'`') => b'`',
            Some(&b'~') => b'~',
            _ => return self.active.is_some(),
        };
        let count = bytes.iter().take_while(|&&b| b == marker).count();
        if count < 3 {
            return self.active.is_some();
        }
        match self.active {
            None => {
                // CommonMark interdit un backtick dans la chaîne d'info d'une clôture backtick.
                if marker == b'`' && trimmed[count..].contains('`') {
                    return false;
                }
                self.active = Some((marker, count));
                true
            }
            Some((open_marker, open_count)) => {
                if marker == open_marker
                    && count >= open_count
                    && trimmed[count..].trim().is_empty()
                {
                    self.active = None;
                }
                true
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CrateState {
    Exists,
    Planned,
}

fn check_architecture_crates(root: &Path, violations: &mut Vec<String>) -> Result<(), String> {
    let arch_path = root.join("docs/ARCHITECTURE.md");
    let content = read_text(&arch_path)?;

    let Some(table_rows) = extract_section_4_1_table(&content) else {
        violations.push(
            "docs/ARCHITECTURE.md : section `### 4.1` ou tableau des crates absent".to_owned(),
        );
        return Ok(());
    };

    let (header_line, header_cells) = &table_rows[0];
    let crate_col = header_cells
        .iter()
        .position(|cell| cell.eq_ignore_ascii_case("crate"));
    let state_col = header_cells
        .iter()
        .position(|cell| cell.to_lowercase() == "état");
    let (Some(crate_col), Some(state_col)) = (crate_col, state_col) else {
        violations.push(format!(
            "docs/ARCHITECTURE.md:{header_line} : colonnes `Crate` et `État` attendues dans §4.1"
        ));
        return Ok(());
    };

    let mut declared: BTreeMap<String, (usize, Option<CrateState>)> = BTreeMap::new();
    for (line_no, cells) in table_rows.iter().skip(2) {
        let Some(raw_name) = cells.get(crate_col) else {
            continue;
        };
        let Some(raw_state) = cells.get(state_col) else {
            continue;
        };
        let name = raw_name.trim().trim_matches('`').trim();
        if name.is_empty() {
            continue;
        }
        let state = parse_crate_state(raw_state);
        if state.is_none() {
            violations.push(format!(
                "docs/ARCHITECTURE.md:{line_no} : état du crate `{name}` doit commencer par \
                 « existe » ou « prévu » (trouvé : « {raw_state} »)"
            ));
        }
        if declared
            .insert(name.to_owned(), (*line_no, state))
            .is_some()
        {
            violations.push(format!(
                "docs/ARCHITECTURE.md:{line_no} : crate `{name}` déclaré deux fois dans §4.1"
            ));
        }
    }

    let dirs = list_crate_dirs(&root.join("crates"))?;

    for (name, (line_no, state)) in &declared {
        let present = dirs.contains(name);
        match state {
            Some(CrateState::Exists) if !present => violations.push(format!(
                "docs/ARCHITECTURE.md:{line_no} : crate `{name}` marqué « existe » mais \
                 `crates/{name}` est absent"
            )),
            Some(CrateState::Planned) if present => violations.push(format!(
                "docs/ARCHITECTURE.md:{line_no} : crate `{name}` marqué « prévu » mais \
                 `crates/{name}` existe déjà"
            )),
            _ => {}
        }
    }

    for dir in &dirs {
        if !declared.contains_key(dir) {
            violations.push(format!(
                "crates/{dir} : répertoire absent du tableau `docs/ARCHITECTURE.md` §4.1"
            ));
        }
    }

    Ok(())
}

fn extract_section_4_1_table(content: &str) -> Option<Vec<(usize, Vec<String>)>> {
    let mut fence = FenceState::default();
    let mut in_section = false;
    let mut rows = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        if fence.step(line) {
            continue;
        }
        let trimmed = line.trim();
        if !in_section {
            if trimmed == "### 4.1" || trimmed.starts_with("### 4.1 ") {
                in_section = true;
            }
            continue;
        }
        if trimmed.starts_with('#') {
            break;
        }
        if trimmed.starts_with('|') {
            rows.push((idx + 1, split_table_row(trimmed)));
        } else if !rows.is_empty() {
            break;
        }
    }
    (rows.len() >= 2).then_some(rows)
}

fn split_table_row(line: &str) -> Vec<String> {
    let inner = line.strip_prefix('|').unwrap_or(line);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner
        .split('|')
        .map(|cell| cell.trim().to_owned())
        .collect()
}

fn parse_crate_state(raw: &str) -> Option<CrateState> {
    let lower = raw.trim().to_lowercase();
    if starts_with_word(&lower, "existe") {
        Some(CrateState::Exists)
    } else if starts_with_word(&lower, "prévu") {
        Some(CrateState::Planned)
    } else {
        None
    }
}

fn starts_with_word(text: &str, word: &str) -> bool {
    let Some(rest) = text.strip_prefix(word) else {
        return false;
    };
    rest.chars().next().is_none_or(|ch| !ch.is_alphanumeric())
}

fn list_crate_dirs(crates_dir: &Path) -> Result<BTreeSet<String>, String> {
    let mut dirs = BTreeSet::new();
    if !crates_dir.is_dir() {
        return Ok(dirs);
    }
    let error = |err| format!("parcours de {} : {err}", crates_dir.display());
    for entry in fs::read_dir(crates_dir).map_err(error)? {
        let entry = entry.map_err(error)?;
        if entry.path().is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                if !name.starts_with('.') {
                    dirs.insert(name.to_owned());
                }
            }
        }
    }
    Ok(dirs)
}

fn check_statut_headers(
    root: &Path,
    files: &[PathBuf],
    violations: &mut Vec<String>,
) -> Result<(), String> {
    for file in files {
        let rel = calls::relative(root, file);
        if rel == "docs/FORMAT.md" || rel == "UNDERSTANDING.md" {
            continue;
        }
        let content = read_text(file)?;
        let mut fence = FenceState::default();
        for (idx, line) in content.lines().enumerate() {
            if fence.step(line) {
                continue;
            }
            if is_statut_blockquote(line) {
                violations.push(format!(
                    "doc : en-tête `> Statut :` interdit hors `docs/FORMAT.md` et \
                     `UNDERSTANDING.md` dans {rel}:{}",
                    idx + 1
                ));
            }
        }
    }
    Ok(())
}

fn is_statut_blockquote(line: &str) -> bool {
    let Some(after_gt) = line.trim_start().strip_prefix('>') else {
        return false;
    };
    let rest = after_gt.trim_start().trim_start_matches(['*', '_']);
    let bytes = rest.as_bytes();
    let tag = b"statut";
    if bytes.len() < tag.len() || !bytes[..tag.len()].eq_ignore_ascii_case(tag) {
        return false;
    }
    rest[tag.len()..]
        .trim_start_matches(['*', '_'])
        .trim_start()
        .starts_with(':')
}

fn check_prose_width(
    root: &Path,
    files: &[PathBuf],
    violations: &mut Vec<String>,
) -> Result<(), String> {
    for file in files {
        let rel = calls::relative(root, file);
        if !is_top_level_doc(&rel) {
            continue;
        }
        let content = read_text(file)?;
        let mut fence = FenceState::default();
        for (idx, line) in content.lines().enumerate() {
            if fence.step(line) {
                continue;
            }
            let trimmed = line.trim_start();
            if trimmed.starts_with('#')
                || trimmed.starts_with('|')
                || trimmed.starts_with("<!--")
                || line.contains("http://")
                || line.contains("https://")
                || line.contains("](")
            {
                continue;
            }
            let measured = strip_historical_markers(line);
            let width = measured.trim_end().chars().count();
            if width > MAX_PROSE_WIDTH {
                violations.push(format!(
                    "doc : ligne de prose trop longue ({width} > {MAX_PROSE_WIDTH} car.) \
                     dans {rel}:{}",
                    idx + 1
                ));
            }
        }
    }
    Ok(())
}

fn is_top_level_doc(rel: &str) -> bool {
    rel.strip_prefix("docs/")
        .is_some_and(|rest| !rest.contains('/'))
}

fn strip_historical_markers(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("<!--") {
        let after_open = &rest[start + 4..];
        let Some(end) = after_open.find("-->") else {
            break;
        };
        let body = after_open[..end].trim();
        if is_historical_body(body) {
            out.push_str(&rest[..start]);
            rest = &after_open[end + 3..];
        } else {
            let chunk_end = start + 4 + end + 3;
            out.push_str(&rest[..chunk_end]);
            rest = &rest[chunk_end..];
        }
    }
    out.push_str(rest);
    out
}
