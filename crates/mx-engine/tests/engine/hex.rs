//! Blocs ```` ```hex <nom> ```` de `docs/FORMAT.md` : lignes `octets | commentaire`, `@nom` reprend
//! un autre bloc.

const FORMAT: &str = include_str!("../../../../docs/FORMAT.md");

pub(crate) fn block(tag: &str) -> Vec<u8> {
    let opening = format!("```hex {tag}");
    let mut lines = FORMAT.lines().skip_while(|line| line.trim_end() != opening);
    assert!(lines.next().is_some(), "bloc `{tag}` absent de FORMAT.md");
    let mut bytes = Vec::new();
    for line in lines.take_while(|line| !line.starts_with("```")) {
        let content = line.split('|').next().unwrap_or_default().trim();
        if let Some(included) = content.strip_prefix('@') {
            bytes.extend(block(included.trim()));
            continue;
        }
        let digits: String = content.split_whitespace().collect();
        assert!(
            digits.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
            "bloc `{tag}` : octets illisibles dans {line:?}"
        );
        bytes.extend(
            (0..digits.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hexadécimal")),
        );
    }
    bytes
}
