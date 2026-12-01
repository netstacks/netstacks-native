//! Converts the IEEE Registration Authority's MA-L, MA-M and MA-S CSV files
//! into `data/oui.tsv`, the table the local backend bundles.
//!
//! It does no networking. Download the three files by hand (the URLs are in
//! `data/OUI-PROVENANCE.md`), then run:
//!
//! ```text
//! cargo run -p nsn-backend-local --example oui_convert -- oui.csv mam.csv oui36.csv > data/oui.tsv
//! sha256sum oui.csv mam.csv oui36.csv oui.tsv
//! ```
//!
//! and record the date and the SHA-256 sums in the provenance file. The output
//! has one line per assignment, `PREFIX<TAB>ORGANISATION`, the prefix in upper
//! case hex (6, 7 or 9 digits for MA-L, MA-M and MA-S), sorted by prefix length
//! and then by prefix. Addresses are left out; only the vendor is wanted.

use std::process::ExitCode;

/// The prefix length in hex digits of each registry.
const REGISTRIES: [(&str, usize); 3] = [("MA-L", 6), ("MA-M", 7), ("MA-S", 9)];

fn main() -> ExitCode {
    let mut rows = Vec::new();
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("usage: oui_convert oui.csv mam.csv oui36.csv > oui.tsv");
        return ExitCode::FAILURE;
    }
    for file in files {
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("{file}: {error}");
                return ExitCode::FAILURE;
            }
        };
        match convert(&text) {
            Ok(mut file_rows) => rows.append(&mut file_rows),
            Err(error) => {
                eprintln!("{file}: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    print!("{}", render(rows));
    ExitCode::SUCCESS
}

/// The `(prefix, organisation)` pairs of one registry CSV.
fn convert(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut rows = Vec::new();
    for (number, line) in text.lines().enumerate().skip(1) {
        if line.trim().is_empty() {
            continue;
        }
        let fields = split_csv(line);
        let [registry, assignment, organisation, ..] = fields.as_slice() else {
            return Err(format!("line {}: fewer than three fields", number + 1));
        };
        let Some((_, length)) = REGISTRIES.iter().find(|(name, _)| name == registry) else {
            return Err(format!("line {}: unknown registry {registry}", number + 1));
        };
        let prefix = assignment.to_ascii_uppercase();
        if prefix.len() != *length || !prefix.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("line {}: bad assignment {assignment}", number + 1));
        }
        let organisation = organisation
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        rows.push((prefix, organisation));
    }
    Ok(rows)
}

/// The table: sorted by prefix length, then prefix, without duplicates.
fn render(mut rows: Vec<(String, String)>) -> String {
    rows.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
    rows.dedup_by(|a, b| a.0 == b.0);
    let mut out = String::new();
    for (prefix, organisation) in rows {
        out.push_str(&prefix);
        out.push('\t');
        out.push_str(&organisation);
        out.push('\n');
    }
    out
}

/// One CSV record: fields separated by commas, quoted fields may hold commas
/// and doubled quotes.
fn split_csv(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    fields.push(field);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_keep_commas_and_doubled_quotes() {
        assert_eq!(
            split_csv(r#"MA-L,286FB9,"Nokia, ""Bell"" Co.","No.388 Road""#),
            ["MA-L", "286FB9", r#"Nokia, "Bell" Co."#, "No.388 Road"]
        );
        assert_eq!(
            split_csv("MA-M,741AE09,Private,"),
            ["MA-M", "741AE09", "Private", ""]
        );
    }

    #[test]
    fn rows_are_checked_against_their_registry_and_sorted_by_length() {
        let csv = "Registry,Assignment,Organization Name,Organization Address\n\
                   MA-S,8c1f64afa,  Data   Devices ,x\n\
                   MA-S,8C1F649B9,Quercus,y\n";
        let rows = convert(csv).expect("rows");
        assert_eq!(
            render(rows),
            "8C1F649B9\tQuercus\n8C1F64AFA\tData Devices\n"
        );
        assert!(convert("h\nMA-L,12345,Short,\n").is_err());
        assert!(convert("h\nXX-L,123456,Odd,\n").is_err());
        assert!(convert("h\nMA-L,12GG56,Odd,\n").is_err());
    }

    #[test]
    fn mixed_lengths_sort_shortest_first_and_duplicates_collapse() {
        let rows = vec![
            ("0000001".to_owned(), "m".to_owned()),
            ("000000".to_owned(), "l".to_owned()),
            ("000000".to_owned(), "l".to_owned()),
        ];
        assert_eq!(render(rows), "000000\tl\n0000001\tm\n");
    }
}
