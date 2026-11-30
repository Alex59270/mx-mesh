use std::fmt;

use mx_core::Operation;
use mx_crypto::{seal, seal_batch, seal_batch_proof, SealError};

use crate::reference::{self, BATCH_SIZES, CONTENT_LENS};

const VERDICT_CONTENT_LEN: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Obs,
    State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Unit,
    Batch,
    Proof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Good,
    Bad,
}

/// Octets par opération, en fraction `num / den`, affichés avec une décimale.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Share {
    num: usize,
    den: usize,
}

impl fmt::Display for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tenths = self
            .num
            .saturating_mul(10)
            .saturating_add(self.den / 2)
            .checked_div(self.den)
            .unwrap_or(0);
        write!(f, "{}.{}", tenths / 10, tenths % 10)
    }
}

#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) kind: Kind,
    pub(crate) content_len: usize,
    pub(crate) form: Form,
    pub(crate) n: usize,
    /// Forme 0 : l'enveloppe ; lot entier : l'enveloppe du lot ; preuve : la plus grande
    /// enveloppe sur les positions.
    pub(crate) envelope_len: usize,
    /// Surcoût par opération ; pour une preuve, la médiane sur les positions.
    pub(crate) overhead: Share,
    pub(crate) overhead_max: Option<usize>,
    pub(crate) fits: bool,
    pub(crate) frames: Option<usize>,
}

pub(crate) fn rows() -> Result<Vec<Row>, SealError> {
    let signer = reference::signer();
    let mut rows = Vec::new();
    for kind in [Kind::Obs, Kind::State] {
        for content_len in CONTENT_LENS {
            let unit = match kind {
                Kind::Obs => reference::obs(content_len),
                Kind::State => reference::state(content_len),
            };
            let envelope_len = seal(&unit, &signer)?.encode().len();
            rows.push(Row {
                kind,
                content_len,
                form: Form::Unit,
                n: 1,
                envelope_len,
                overhead: Share {
                    num: envelope_len.saturating_sub(content_len),
                    den: 1,
                },
                overhead_max: None,
                fits: reference::tient(envelope_len),
                frames: None,
            });
            for n in BATCH_SIZES {
                let ops: Vec<Operation> = match kind {
                    Kind::Obs => reference::batch_obs(content_len, n),
                    Kind::State => reference::batch_state(content_len, n),
                };
                let envelope_len = seal_batch(&ops, &signer)?.encode().len();
                rows.push(Row {
                    kind,
                    content_len,
                    form: Form::Batch,
                    n,
                    envelope_len,
                    overhead: Share {
                        num: envelope_len.saturating_sub(n.saturating_mul(content_len)),
                        den: n,
                    },
                    overhead_max: None,
                    fits: reference::tient(envelope_len),
                    frames: Some(envelope_len.div_ceil(reference::threshold())),
                });
                let mut overheads = Vec::new();
                for position in (0u32..).take(n) {
                    let proof = seal_batch_proof(&ops, position, &signer)?.encode().len();
                    overheads.push(proof.saturating_sub(content_len));
                }
                overheads.sort_unstable();
                let max = overheads.last().copied().unwrap_or(0);
                let (low, high) = middle(&overheads);
                rows.push(Row {
                    kind,
                    content_len,
                    form: Form::Proof,
                    n,
                    envelope_len: max.saturating_add(content_len),
                    overhead: Share {
                        num: low.saturating_add(high),
                        den: 2,
                    },
                    overhead_max: Some(max),
                    fits: reference::tient(max.saturating_add(content_len)),
                    frames: None,
                });
            }
        }
    }
    Ok(rows)
}

/// Les deux valeurs centrales d'une suite triée non vide (la même deux fois si le nombre
/// de valeurs est impair).
fn middle(sorted: &[usize]) -> (usize, usize) {
    let half = sorted.len() / 2;
    let high = sorted.get(half).copied().unwrap_or(0);
    let low = if sorted.len().is_multiple_of(2) {
        sorted.get(half.saturating_sub(1)).copied().unwrap_or(0)
    } else {
        high
    };
    (low, high)
}

pub(crate) fn verdict(rows: &[Row]) -> Verdict {
    let fits = rows.iter().any(|row| {
        row.kind == Kind::Obs
            && row.content_len == VERDICT_CONTENT_LEN
            && row.form == Form::Unit
            && row.fits
    });
    if fits {
        Verdict::Good
    } else {
        Verdict::Bad
    }
}

pub(crate) fn render(rows: &[Row]) -> String {
    let mut out = String::from(
        "classe contenu forme   N  enveloppe  surcoût/op  max  tient  trames\n\
         ------ ------- ------ -- ---------- ----------- ---- ------ ------\n",
    );
    for row in rows {
        let kind = match row.kind {
            Kind::Obs => "obs",
            Kind::State => "state",
        };
        let form = match row.form {
            Form::Unit => "unit",
            Form::Batch => "lot",
            Form::Proof => "preuve",
        };
        let max = row
            .overhead_max
            .map_or_else(|| "-".to_owned(), |max| max.to_string());
        let frames = row
            .frames
            .map_or_else(|| "-".to_owned(), |frames| frames.to_string());
        out.push_str(&format!(
            "{kind:<6} {:>7} {form:<6} {:>2} {:>10} {:>11} {max:>4} {:<6} {frames:>6}\n",
            row.content_len,
            row.n,
            row.envelope_len,
            row.overhead.to_string(),
            if row.fits { "oui" } else { "non" },
        ));
    }
    let word = match verdict(rows) {
        Verdict::Good => "bon",
        Verdict::Bad => "mauvais",
    };
    out.push_str(&format!(
        "Verdict : l'enveloppe d'une obs de {VERDICT_CONTENT_LEN} o en signature unitaire tient-elle (<= {} o) ? {word}\n",
        reference::threshold()
    ));
    out
}
