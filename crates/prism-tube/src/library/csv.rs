//! A small CSV reader for files of Google Takeout: quotes, line breaks inside of them, and `,`
//! or `;` between the cells (Excel saves the latter in many countries).

/// Rows and cells together. The lists of a whole Takeout have a few thousand; a file made only of
/// commas would take forty times its size in the memory.
const LIMIT: usize = 1_000_000;

/// Rows of trimmed cells. An empty line stays as a row without cells, it separates tables. None
/// for a table far larger than any list.
pub(super) fn rows(text: &str) -> Option<Vec<Vec<String>>> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().next().unwrap_or_default();
    let separator = [',', ';', '\t']
        .into_iter()
        .max_by_key(|s| (first.matches(*s).count(), *s == ','))
        .unwrap_or(',');

    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut count = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if !quoted && (c == '\n' || c == separator) {
            count += 1;
            if count > LIMIT {
                return None;
            }
        }
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            '\n' if !quoted => {
                end_cell(&mut row, &mut cell);
                rows.push(end_row(&mut row));
            }
            c if c == separator && !quoted => end_cell(&mut row, &mut cell),
            c => cell.push(c),
        }
    }
    if !cell.trim().is_empty() || !row.is_empty() {
        end_cell(&mut row, &mut cell);
        rows.push(end_row(&mut row));
    }
    Some(rows)
}

fn end_cell(row: &mut Vec<String>, cell: &mut String) {
    row.push(cell.trim().to_string());
    cell.clear();
}

fn end_row(row: &mut Vec<String>) -> Vec<String> {
    let mut row = std::mem::take(row);
    row.shrink_to_fit();
    if row.iter().all(String::is_empty) {
        Vec::new()
    } else {
        row
    }
}

#[cfg(test)]
mod tests {
    use super::LIMIT;

    fn rows(text: &str) -> Vec<Vec<String>> {
        super::rows(text).unwrap()
    }

    #[test]
    fn a_table_of_nothing_but_separators() {
        for cell in [",", "\n", "a\n"] {
            assert_eq!(super::rows(&cell.repeat(LIMIT + 1)), None);
        }
        assert_eq!(super::rows(&"1,2\n".repeat(50_000)).unwrap().len(), 50_000);
    }

    #[test]
    fn quotes_lines_and_separators() {
        assert_eq!(
            rows("\u{feff}a,b\r\n\"x, \"\"y\"\"\nz\", 2 \r\n\r\nlast"),
            vec![
                vec!["a", "b"],
                vec!["x, \"y\"\nz", "2"],
                vec![],
                vec!["last"]
            ]
        );
        assert_eq!(
            rows("a;b;c,d\n1;2"),
            vec![vec!["a", "b", "c,d"], vec!["1", "2"]]
        );
        assert_eq!(rows("\"never closed"), vec![vec!["never closed"]]);
        assert!(rows("").is_empty());
    }
}
