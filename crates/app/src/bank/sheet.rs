//! Reads a CSV or Excel file into plain rows, and finds the row with the column names.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto_from_rs};
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;

use super::mapping::{normal, recognised};
use super::values;
use crate::format;

const MAX_BYTES: u64 = 50 * 1024 * 1024;
const MAX_ROWS: usize = 50_000;
/// Banks put a few lines about the account above the table.
const HEADER_SEARCH: usize = 40;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    pub text: String,
    /// Set for a number cell of a spreadsheet, which needs no guess about its decimal separator.
    pub number: Option<Decimal>,
}

impl Field {
    pub fn text(text: impl Into<String>) -> Self {
        Field {
            text: text.into(),
            number: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// As counted in the file, from 1.
    pub number: usize,
    pub fields: Vec<Field>,
}

impl Line {
    /// The trimmed text of a column, or nothing if the row is too short.
    pub fn get(&self, column: usize) -> &str {
        self.fields.get(column).map_or("", |f| f.text.trim())
    }

    fn filled(&self) -> usize {
        self.fields
            .iter()
            .filter(|f| !f.text.trim().is_empty())
            .count()
    }
}

/// The table in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// One name per column; empty where the file gives none.
    pub headers: Vec<String>,
    pub lines: Vec<Line>,
}

impl Sheet {
    /// Recognises files of the same layout.
    pub fn signature(&self) -> String {
        let names: Vec<String> = self.headers.iter().map(|h| normal(h)).collect();
        names.join("|")
    }

    /// How to show a column in a list: its name and the first value in it.
    pub fn column_labels(&self) -> Vec<String> {
        self.headers
            .iter()
            .enumerate()
            .map(|(i, header)| {
                let name = match header.trim() {
                    "" => format!("Kolom {}", i + 1),
                    name => short(name, 30),
                };
                let example = self.lines.iter().map(|l| l.get(i)).find(|t| !t.is_empty());
                match example {
                    Some(example) => format!("{name} · {}", short(example, 20)),
                    None => format!("{name} · leeg"),
                }
            })
            .collect()
    }
}

fn short(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        return text;
    }
    let start: String = text.chars().take(max - 1).collect();
    format!("{}…", start.trim_end())
}

/// The message is Dutch and meant for the user.
pub fn read(path: &Path) -> Result<Sheet, String> {
    let failed = |e: std::io::Error| format!("Bestandsfout ({e}).");
    if std::fs::metadata(path).map_err(failed)?.len() > MAX_BYTES {
        return Err("Dit bestand is te groot (meer dan 50 MB).".into());
    }
    parse(std::fs::read(path).map_err(failed)?)
}

pub fn parse(bytes: Vec<u8>) -> Result<Sheet, String> {
    // banks name files .xls that hold something else, so the content decides
    let lines = if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"\xD0\xCF\x11\xE0") {
        workbook(bytes)?
    } else {
        text_file(&bytes)?
    };
    if lines.len() > MAX_ROWS {
        return Err(format!("Dit bestand heeft meer dan {MAX_ROWS} regels."));
    }
    table(lines)
}

fn workbook(bytes: Vec<u8>) -> Result<Vec<Line>, String> {
    let unreadable = |e: calamine::Error| {
        format!("Kon dit Excel-bestand niet lezen ({e}). Bewaar het als CSV en probeer opnieuw.")
    };
    let mut book = open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(unreadable)?;
    let mut best = Vec::new();
    for name in book.sheet_names() {
        let Ok(range) = book.worksheet_range(&name) else {
            continue; // a sheet with only a chart
        };
        let first = range.start().map_or(0, |(row, _)| row as usize);
        let lines: Vec<Line> = range
            .rows()
            .enumerate()
            .map(|(i, cells)| Line {
                number: first + i + 1,
                fields: cells.iter().map(excel_field).collect(),
            })
            .filter(|l| l.filled() > 0)
            .collect();
        if lines.len() > best.len() {
            best = lines;
        }
    }
    Ok(best)
}

fn excel_field(cell: &Data) -> Field {
    let number = match cell {
        Data::Int(value) => Some(Decimal::from(*value)),
        Data::Float(value) => Decimal::from_f64(*value).map(|d| d.round_dp(10).normalize()),
        _ => None,
    };
    if let Some(number) = number {
        return Field {
            text: format::plain(number),
            number: Some(number),
        };
    }
    Field::text(match cell {
        Data::DateTime(value) => value
            .as_datetime()
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default(),
        Data::Error(_) | Data::Empty => String::new(),
        other => other.to_string(),
    })
}

fn decode(bytes: &[u8]) -> String {
    // UTF-8 and UTF-16 with a byte order mark, then plain UTF-8, then what old Windows
    // software writes
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode(bytes).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

fn text_file(bytes: &[u8]) -> Result<Vec<Line>, String> {
    if bytes.starts_with(b"%PDF") {
        return Err("Dit is een pdf. Kies bij je bank een export als CSV of Excel.".into());
    }
    let text = decode(bytes);
    if text.contains('\0') {
        return Err("Dit is geen CSV- of Excel-bestand.".into());
    }
    if text.trim_start().starts_with('<') {
        return Err(
            "Dit is een webpagina met een andere naam. Open ze in Excel, bewaar ze als \
             xlsx of CSV en kies dat bestand."
                .into(),
        );
    }
    // Excel's own hint about the separator, on a line of its own
    let mut hint = text.lines().next().unwrap_or_default().trim().chars();
    if hint.by_ref().take(4).collect::<String>() == "sep="
        && let Some(separator) = hint.next().filter(char::is_ascii)
    {
        let rest = text.split_once('\n').map_or("", |(_, rest)| rest);
        let mut lines = split(rest, separator as u8);
        lines.iter_mut().for_each(|l| l.number += 1);
        return Ok(lines);
    }
    // the separator that cuts the most lines into the same number of columns
    let best = b";,\t|"
        .iter()
        .map(|separator| split(&text, *separator))
        .max_by_key(|lines| {
            let mut widths: HashMap<usize, usize> = HashMap::new();
            for line in lines {
                *widths.entry(line.fields.len()).or_default() += 1;
            }
            let cells = |(width, count): (&usize, &usize)| (width - 1) * count;
            widths.iter().map(cells).max()
        });
    Ok(best.unwrap_or_default())
}

fn split(text: &str, separator: u8) -> Vec<Line> {
    csv::ReaderBuilder::new()
        .delimiter(separator)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes())
        .records()
        .filter_map(Result::ok) // the text is valid UTF-8, so nothing is dropped
        .map(|record| Line {
            number: record.position().map_or(0, |p| p.line() as usize),
            fields: record.iter().map(Field::text).collect(),
        })
        .filter(|line| line.filled() > 0)
        .collect()
}

fn holds_values(line: &Line) -> bool {
    line.fields
        .iter()
        .any(|f| f.number.is_some() || values::looks_like_value(f.text.trim()))
}

/// Splits the lines into the column names and the rows under them.
fn table(mut lines: Vec<Line>) -> Result<Sheet, String> {
    let known = |line: &Line| recognised(line.fields.iter().map(|f| f.text.as_str()));
    let search = || lines.iter().take(HEADER_SEARCH).enumerate();
    // the first of equals, so counting down for max_by_key
    let named = search()
        .rev()
        .max_by_key(|(_, l)| known(l))
        .filter(|(_, l)| known(l) >= 2)
        .map(|(i, _)| (i, true));
    let widest = || {
        search()
            .rev()
            .max_by_key(|(_, l)| l.filled())
            .map(|(i, l)| (i, !holds_values(l)))
    };
    let (start, has_header) = named
        .or_else(widest)
        .ok_or("Dit bestand bevat geen tabel.")?;
    let rows = lines.split_off(start + usize::from(has_header));
    let mut headers: Vec<String> = Vec::new();
    if has_header && let Some(line) = lines.pop() {
        headers = line.fields.into_iter().map(|f| f.text).collect();
    }
    let width = rows.iter().map(|l| l.fields.len()).max().unwrap_or(0);
    if rows.is_empty() || width.max(headers.len()) < 3 {
        return Err("Dit bestand bevat geen tabel met transacties.".into());
    }
    headers.resize(width.max(headers.len()), String::new());
    Ok(Sheet {
        headers,
        lines: rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn sheet(text: &str) -> Sheet {
        parse(text.as_bytes().to_vec()).unwrap()
    }

    #[test]
    fn finds_the_table_under_the_account_details() {
        let sheet = sheet(
            "Rekening;Demo 123\nPeriode;2026\n\nDatum;ISIN;Aantal;Koers\n\
             03/02/2026;XX0000000001;5;104,50\n",
        );
        assert_eq!(sheet.headers, ["Datum", "ISIN", "Aantal", "Koers"]);
        assert_eq!(sheet.lines.len(), 1);
        assert_eq!(sheet.lines[0].number, 5);
        assert_eq!(sheet.lines[0].get(3), "104,50");
        assert_eq!(sheet.lines[0].get(9), "");
        assert_eq!(sheet.column_labels()[3], "Koers · 104,50");
    }

    #[test]
    fn decimal_commas_do_not_look_like_separators() {
        let sheet = sheet("Datum;Aantal;Koers;Kosten\n03/02/2026;5,5;104,50;1,20\n");
        assert_eq!(sheet.headers.len(), 4);
    }

    #[test]
    fn reads_quotes_tabs_and_the_separator_hint() {
        let quoted = sheet("Date,Name,Quantity\n2026-02-03,\"Demo, World\",\"1,000\"\n");
        assert_eq!(quoted.lines[0].get(1), "Demo, World");
        assert_eq!(sheet("Date\tISIN\tPrice\n1\t2\t3\n").headers.len(), 3);
        let hinted = sheet("sep=,\nDate,ISIN,Price\n1,2,3\n");
        assert_eq!(hinted.headers.len(), 3);
        assert_eq!(hinted.lines[0].number, 3);
    }

    #[test]
    fn reads_old_windows_and_utf16_text() {
        let windows = b"Datum;Omschrijving;Prijs\n1;caf\xe9;\x80 5\n".to_vec();
        let read = parse(windows).unwrap();
        assert_eq!(
            (read.lines[0].get(1), read.lines[0].get(2)),
            ("café", "€ 5")
        );
        let mut wide = vec![0xFF, 0xFE];
        for unit in "Datum;ISIN;Prijs\n1;é;3\n".encode_utf16() {
            wide.extend(unit.to_le_bytes());
        }
        assert_eq!(parse(wide).unwrap().lines[0].get(1), "é");
    }

    #[test]
    fn keeps_the_first_row_of_a_file_without_names() {
        let sheet = sheet("03/02/2026;Koop;5;104,50\n04/02/2026;Koop;6;105,50\n");
        assert_eq!(sheet.headers, ["", "", "", ""]);
        assert_eq!(sheet.lines.len(), 2);
        assert_eq!(sheet.column_labels()[0], "Kolom 1 · 03/02/2026");
    }

    #[test]
    fn reads_a_workbook_with_real_dates_and_numbers() {
        use rust_xlsxwriter::{ExcelDateTime, Format, Workbook};
        let mut book = Workbook::new();
        let page = book.add_worksheet();
        for (i, name) in ["Datum", "Aantal", "Koers"].iter().enumerate() {
            page.write(1, i as u16, *name).unwrap();
        }
        let date = ExcelDateTime::from_ymd(2026, 3, 9).unwrap();
        let format = Format::new().set_num_format("dd/mm/yyyy");
        page.write_with_format(2, 0, &date, &format).unwrap();
        page.write(2, 1, 1.234).unwrap();
        page.write(2, 2, 0.1 + 0.2).unwrap();
        let sheet = parse(book.save_to_buffer().unwrap()).unwrap();
        let line = &sheet.lines[0];
        assert_eq!((line.number, line.get(0)), (3, "2026-03-09"));
        assert_eq!(line.fields[1].number, Some(dec!(1.234)));
        assert_eq!(line.fields[2].number, Some(dec!(0.3)));
    }

    #[test]
    fn explains_files_it_cannot_use() {
        for (bytes, word) in [
            (&b"%PDF-1.7"[..], "pdf"),
            (b"<html><table>", "webpagina"),
            (b"", "geen tabel"),
            (b"a;b;c\n", "geen tabel"),
            (b"PK\x03\x04 broken", "Excel"),
        ] {
            let message = parse(bytes.to_vec()).unwrap_err();
            assert!(message.contains(word), "{message}");
        }
    }
}
