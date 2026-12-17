//! `compare-sessions` : tableau comparatif entre séances de mesure (médiane et p99 de chaque
//! séance, écart max - min entre séances). Une séance est la sortie texte d'un banc, une ligne
//! par mesure : `<libellé> médiane <x> us  p99 <y> us [| ...]`. L'écart entre séances est le
//! bruit de la mesure : voir `.claude/agents/mesures.md`.

use std::fs;
use std::process::ExitCode;

struct Measure {
    label: String,
    median: f64,
    p99: f64,
}

fn number_after(text: &str, key: &str) -> Option<f64> {
    let rest = text.split_once(key)?.1;
    rest.split_whitespace().next()?.parse().ok()
}

fn parse_line(line: &str) -> Option<Measure> {
    let head = line.split(" |").next().unwrap_or(line);
    let label = head.split_once("médiane")?.0.trim_end();
    let label = label.strip_suffix(" :").unwrap_or(label).trim();
    if label.is_empty() {
        return None;
    }
    Some(Measure {
        label: label.to_owned(),
        median: number_after(head, "médiane")?,
        p99: number_after(head, "p99")?,
    })
}

fn parse_session(text: &str) -> Vec<Measure> {
    text.lines().filter_map(parse_line).collect()
}

fn spread(values: &[f64]) -> f64 {
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    max - min
}

/// Tableau Markdown, lignes dans l'ordre de la première séance ; erreur si une mesure de la
/// première séance manque à une autre, ou si une séance n'a aucune mesure.
fn table(sessions: &[Vec<Measure>]) -> Result<String, String> {
    let first = sessions.first().ok_or("aucune séance")?;
    if let Some(index) = sessions.iter().position(Vec::is_empty) {
        return Err(format!("la séance {} ne contient aucune mesure", index + 1));
    }
    let count = sessions.len();
    let columns = |prefix: &str| {
        (1..=count)
            .map(|n| format!("{prefix} S{n}"))
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let mut out = format!(
        "| mesure | {} | écart méd | {} | écart p99 |\n|{}\n",
        columns("méd"),
        columns("p99"),
        "---|".repeat(2 * count + 3),
    );
    for measure in first {
        let mut rows = Vec::with_capacity(count);
        for (index, session) in sessions.iter().enumerate() {
            let found = session
                .iter()
                .find(|other| other.label == measure.label)
                .ok_or_else(|| {
                    format!(
                        "mesure « {} » absente de la séance {}",
                        measure.label,
                        index + 1
                    )
                })?;
            rows.push(found);
        }
        let medians: Vec<f64> = rows.iter().map(|row| row.median).collect();
        let p99s: Vec<f64> = rows.iter().map(|row| row.p99).collect();
        let cells = |values: &[f64]| {
            values
                .iter()
                .map(|value| format!("{value:.2}"))
                .collect::<Vec<_>>()
                .join(" | ")
        };
        out.push_str(&format!(
            "| {} | {} | {:.2} | {} | {:.2} |\n",
            measure.label,
            cells(&medians),
            spread(&medians),
            cells(&p99s),
            spread(&p99s),
        ));
    }
    Ok(out)
}

pub(crate) fn run(files: &[&str]) -> ExitCode {
    let mut sessions = Vec::with_capacity(files.len());
    for file in files {
        match fs::read_to_string(file) {
            Ok(text) => sessions.push(parse_session(&text)),
            Err(error) => {
                eprintln!("compare-sessions : lecture de {file} : {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    match table(&sessions) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("compare-sessions : {error}");
            ExitCode::FAILURE
        }
    }
}
