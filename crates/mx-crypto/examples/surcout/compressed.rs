use mx_core::{Operation, VerifiedOp};
use mx_crypto::{
    compress, compress_batch, compress_batch_short, compress_proof, compress_proof_short,
    compress_short, open_compressed, open_compressed_batch, open_compressed_proof, seal,
    seal_batch, seal_batch_proof,
};

use crate::reference::{self, Kind, NameLen, Steady, BATCH_SIZES, CONTENT_LENS};
use crate::table::{middle, Share};

type Failure = String;

const VERDICT_OBS_LEN: usize = 64;
const VERDICT_STATE2_LEN: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Canonical,
    Full,
    Short,
    BatchFull,
    BatchShort,
    ChainShort,
    ProofFull,
    ProofShort,
}

impl Form {
    const fn label(self) -> &'static str {
        match self {
            Self::Canonical => "canon",
            Self::Full => "unit-nom",
            Self::Short => "unit-id",
            Self::BatchFull => "lot-nom",
            Self::BatchShort => "lot-id",
            Self::ChainShort => "chaine-id",
            Self::ProofFull => "preuve-nom",
            Self::ProofShort => "preuve-id",
        }
    }
}

#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) kind: Kind,
    pub(crate) content_len: usize,
    pub(crate) name: NameLen,
    pub(crate) form: Form,
    pub(crate) n: usize,
    pub(crate) envelope_len: usize,
    pub(crate) overhead: Share,
    pub(crate) overhead_max: Option<usize>,
    pub(crate) frames: Option<usize>,
}

impl Row {
    fn fits(&self) -> bool {
        reference::tient(self.envelope_len)
    }

    fn is(&self, kind: Kind, content_len: usize, form: Form, name: NameLen) -> bool {
        self.kind == kind
            && self.content_len == content_len
            && self.form == form
            && self.name == name
            && self.n == 1
    }
}

fn same(expected: &Operation, opened: &VerifiedOp) -> Result<(), Failure> {
    if opened.op() == expected {
        Ok(())
    } else {
        Err("l'opération ouverte diffère de l'opération compressée".to_owned())
    }
}

fn unit_row(kind: Kind, content_len: usize, name: NameLen, form: Form, envelope_len: usize) -> Row {
    Row {
        kind,
        content_len,
        name,
        form,
        n: 1,
        envelope_len,
        overhead: Share::new(envelope_len.saturating_sub(content_len), 1),
        overhead_max: None,
        frames: None,
    }
}

fn unit_rows(kind: Kind, content_len: usize) -> Result<Vec<Row>, Failure> {
    let signer = reference::signer();
    let mut rows = Vec::new();
    for name in [NameLen::Reference, NameLen::Max] {
        let op = reference::unit_named(kind, name, content_len);
        let envelope = seal(&op, &signer).map_err(|e| e.to_string())?;
        let resolver = Steady::new(op.author(), std::slice::from_ref(&op));
        rows.push(unit_row(
            kind,
            content_len,
            name,
            Form::Canonical,
            envelope.encode().len(),
        ));
        let full = compress(&envelope).map_err(|e| e.to_string())?;
        same(
            &op,
            &open_compressed(&full, &resolver).map_err(|e| e.to_string())?,
        )?;
        rows.push(unit_row(
            kind,
            content_len,
            name,
            Form::Full,
            full.encode().len(),
        ));
        let short = compress_short(&envelope).map_err(|e| e.to_string())?;
        same(
            &op,
            &open_compressed(&short, &resolver).map_err(|e| e.to_string())?,
        )?;
        rows.push(unit_row(
            kind,
            content_len,
            name,
            Form::Short,
            short.encode().len(),
        ));
    }
    Ok(rows)
}

fn batch_row(kind: Kind, content_len: usize, form: Form, n: usize, envelope_len: usize) -> Row {
    Row {
        kind,
        content_len,
        name: NameLen::Reference,
        form,
        n,
        envelope_len,
        overhead: Share::new(
            envelope_len.saturating_sub(n.saturating_mul(content_len)),
            n,
        ),
        overhead_max: None,
        frames: Some(envelope_len.div_ceil(reference::threshold())),
    }
}

fn batch_rows(kind: Kind, content_len: usize, n: usize) -> Result<Vec<Row>, Failure> {
    let signer = reference::signer();
    let author = signer_key();
    let mut rows = Vec::new();
    let ops = reference::batch(kind, content_len, n);
    let envelope = seal_batch(&ops, &signer).map_err(|e| e.to_string())?;
    let resolver = Steady::new(author, &ops);
    let full = compress_batch(&envelope).map_err(|e| e.to_string())?;
    check_batch(
        &ops,
        &open_compressed_batch(&full, &resolver).map_err(|e| format!("{e:?}"))?,
    )?;
    rows.push(batch_row(
        kind,
        content_len,
        Form::BatchFull,
        n,
        full.encode().len(),
    ));
    let short = compress_batch_short(&envelope).map_err(|e| e.to_string())?;
    check_batch(
        &ops,
        &open_compressed_batch(&short, &resolver).map_err(|e| format!("{e:?}"))?,
    )?;
    rows.push(batch_row(
        kind,
        content_len,
        Form::BatchShort,
        n,
        short.encode().len(),
    ));
    if kind != Kind::Obs && n > 1 {
        let chain = reference::chain(kind, content_len, n, author);
        let envelope = seal_batch(&chain, &signer).map_err(|e| e.to_string())?;
        let resolver = Steady::new(author, &chain);
        let short = compress_batch_short(&envelope).map_err(|e| e.to_string())?;
        check_batch(
            &chain,
            &open_compressed_batch(&short, &resolver).map_err(|e| format!("{e:?}"))?,
        )?;
        rows.push(batch_row(
            kind,
            content_len,
            Form::ChainShort,
            n,
            short.encode().len(),
        ));
    }
    for (form, short) in [(Form::ProofFull, false), (Form::ProofShort, true)] {
        let mut overheads = Vec::new();
        for position in (0u32..).take(n) {
            let proof = seal_batch_proof(&ops, position, &signer).map_err(|e| e.to_string())?;
            let compressed = if short {
                compress_proof_short(&proof)
            } else {
                compress_proof(&proof)
            }
            .map_err(|e| e.to_string())?;
            let opened =
                open_compressed_proof(&compressed, &resolver).map_err(|e| e.to_string())?;
            let index = usize::try_from(position).map_err(|e| e.to_string())?;
            same(ops.get(index).ok_or("position hors du lot")?, &opened)?;
            overheads.push(compressed.encode().len().saturating_sub(content_len));
        }
        overheads.sort_unstable();
        let max = overheads.last().copied().unwrap_or(0);
        let (low, high) = middle(&overheads);
        rows.push(Row {
            kind,
            content_len,
            name: NameLen::Reference,
            form,
            n,
            envelope_len: max.saturating_add(content_len),
            overhead: Share::new(low.saturating_add(high), 2),
            overhead_max: Some(max),
            frames: None,
        });
    }
    Ok(rows)
}

fn signer_key() -> mx_core::PublicKey {
    use mx_ports::Signer;
    reference::signer().public_key()
}

fn check_batch(expected: &[Operation], opened: &[VerifiedOp]) -> Result<(), Failure> {
    if expected.len() != opened.len() {
        return Err("lot ouvert de taille différente".to_owned());
    }
    expected
        .iter()
        .zip(opened)
        .try_for_each(|(op, verified)| same(op, verified))
}

pub(crate) fn rows() -> Result<Vec<Row>, Failure> {
    let mut rows = Vec::new();
    for kind in [Kind::Obs, Kind::State, Kind::State2] {
        for content_len in CONTENT_LENS {
            rows.extend(unit_rows(kind, content_len)?);
            for n in BATCH_SIZES {
                rows.extend(batch_rows(kind, content_len, n)?);
            }
        }
    }
    Ok(rows)
}

/// Taille de l'enveloppe canonique et de la forme compressée à nom complet d'un `state` de
/// 32 o à `parents` parents.
fn state_sizes(parents: u8) -> Result<(usize, usize), Failure> {
    let signer = reference::signer();
    let op = reference::state_with_parents(32, parents);
    let envelope = seal(&op, &signer).map_err(|e| e.to_string())?;
    let full = compress(&envelope).map_err(|e| e.to_string())?;
    Ok((envelope.encode().len(), full.encode().len()))
}

pub(crate) struct Lever {
    pub(crate) author: usize,
    pub(crate) per_parent: usize,
}

/// Octets que chaque levier retire, isolés par différence : l'auteur sur un `state` sans parent,
/// un parent sur la différence entre deux et zéro parent, le nom entre forme complète et
/// identifiant court.
pub(crate) fn levers() -> Result<Lever, Failure> {
    let (canon0, full0) = state_sizes(0)?;
    let (canon2, full2) = state_sizes(2)?;
    let author = canon0.saturating_sub(full0);
    let both = canon2.saturating_sub(full2);
    let per_parent = both.saturating_sub(author) / 2;
    if canon2
        .saturating_sub(author)
        .saturating_sub(per_parent.saturating_mul(2))
        != full2
    {
        return Err("les leviers parent et auteur ne s'additionnent pas".to_owned());
    }
    Ok(Lever { author, per_parent })
}

pub(crate) fn render(rows: &[Row]) -> String {
    let mut out = String::from(
        "classe contenu nom   forme        N  enveloppe  surcoût/op  max  tient  trames\n\
         ------ ------- ----- ---------- --- ---------- ----------- ---- ------ ------\n",
    );
    for row in rows {
        let name = match row.name {
            NameLen::Reference => "ref",
            NameLen::Max => "40",
        };
        let max = row
            .overhead_max
            .map_or_else(|| "-".to_owned(), |max| max.to_string());
        let frames = row
            .frames
            .map_or_else(|| "-".to_owned(), |frames| frames.to_string());
        out.push_str(&format!(
            "{:<6} {:>7} {name:<5} {:<10} {:>3} {:>10} {:>11} {max:>4} {:<6} {frames:>6}\n",
            row.kind.label(),
            row.content_len,
            row.form.label(),
            row.n,
            row.envelope_len,
            row.overhead.to_string(),
            if row.fits() { "oui" } else { "non" },
        ));
    }
    out
}

fn size_of(
    rows: &[Row],
    kind: Kind,
    content_len: usize,
    form: Form,
    name: NameLen,
) -> Option<usize> {
    rows.iter()
        .find(|row| row.is(kind, content_len, form, name))
        .map(|row| row.envelope_len)
}

pub(crate) fn render_levers(rows: &[Row], levers: &Lever) -> String {
    let mut out = String::from(
        "\nLeviers, octets retirés (isolés par différence)\n\
         SHA-256 : aucun octet (condensat de 32 o) ; auteur et en-tête de forme : ",
    );
    out.push_str(&format!(
        "{} ; par parent : {}\n",
        levers.author, levers.per_parent
    ));
    out.push_str(
        "\nÉchelle des leviers (enveloppe en o, contenu et nom de référence)\n\
         opération              avant  +SHA-256  +parents  +auteur  +nom court\n",
    );
    for (kind, content_len, parents) in [
        (Kind::Obs, 64, 0usize),
        (Kind::State, 32, 1),
        (Kind::State2, 32, 2),
    ] {
        let before = size_of(rows, kind, content_len, Form::Canonical, NameLen::Reference);
        let after = size_of(rows, kind, content_len, Form::Short, NameLen::Reference);
        let Some(before) = before else { continue };
        let with_parents = before.saturating_sub(levers.per_parent.saturating_mul(parents));
        let with_author = with_parents.saturating_sub(levers.author);
        let name_lever = size_of(rows, kind, content_len, Form::Full, NameLen::Reference)
            .zip(after)
            .map_or(0, |(full, short)| full.saturating_sub(short));
        let with_name = with_author.saturating_sub(name_lever);
        let check = if Some(with_name) == after {
            ""
        } else {
            "  ÉCART"
        };
        out.push_str(&format!(
            "{:<6} {content_len:>3} o, {parents} parent(s) {before:>6}  {before:>8}  {with_parents:>8}  {with_author:>7}  {with_name:>10}  (nom : -{name_lever}){check}\n",
            kind.label(),
        ));
    }
    out
}

pub(crate) fn render_verdict(rows: &[Row]) -> String {
    let fits =
        |kind, len, form, name| size_of(rows, kind, len, form, name).is_some_and(reference::tient);
    let obs = size_of(
        rows,
        Kind::Obs,
        VERDICT_OBS_LEN,
        Form::Short,
        NameLen::Reference,
    );
    let state2 = size_of(
        rows,
        Kind::State2,
        VERDICT_STATE2_LEN,
        Form::Short,
        NameLen::Reference,
    );
    let reached = fits(Kind::Obs, VERDICT_OBS_LEN, Form::Short, NameLen::Reference)
        && fits(
            Kind::State2,
            VERDICT_STATE2_LEN,
            Form::Short,
            NameLen::Reference,
        );
    let full_ref = fits(Kind::Obs, VERDICT_OBS_LEN, Form::Full, NameLen::Reference);
    let full_max = fits(Kind::Obs, VERDICT_OBS_LEN, Form::Full, NameLen::Max);
    let word = |ok: bool| if ok { "atteinte" } else { "non atteinte" };
    format!(
        "\nVerdict : cible atteinte en régime établi (identifiant court, <= {} o) : {}\n  obs 64 o : {} o ; state 2 parents 32 o : {} o\nNom complet, obs 64 o : nom de référence {}, nom de 40 o {}\n",
        reference::threshold(),
        word(reached),
        obs.map_or_else(|| "?".to_owned(), |len| len.to_string()),
        state2.map_or_else(|| "?".to_owned(), |len| len.to_string()),
        word(full_ref),
        word(full_max),
    )
}
