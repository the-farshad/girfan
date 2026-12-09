//! CSV statement files, as banks and card issuers export them.
//!
//! Banks name and order their columns in their own ways, so the columns of a header line are
//! matched to their roles once (girfan guesses from the names, you confirm on the Import page)
//! and kept as a layout for later files with the same header.

use crate::util::digest;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

/// The rows of a table, each a line of cells.
pub type Rows = Vec<Vec<String>>;

/// Whether DATA is a spreadsheet (xlsx or ods, which are zip files, or an older xls).
pub fn is_spreadsheet(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04") || data.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])
}

/// The sheets of the spreadsheet DATA, each with its name and rows, without empty rows: text as
/// it is, whole numbers without a decimal point, dates as 2026-11-30.
pub fn sheets(data: &[u8]) -> Result<Vec<(String, Rows)>, String> {
    use calamine::{Data, Reader};
    let mut book = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(data))
        .map_err(|e| format!("not a spreadsheet that can be read ({e})"))?;
    let cell = |d: &Data| match d {
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        Data::Float(f) => f.to_string(),
        Data::Bool(b) => b.to_string(),
        Data::DateTime(t) if t.is_datetime() => {
            let (y, m, d, h, min, s, _) = t.to_ymd_hms_milli();
            if (h, min, s) == (0, 0, 0) {
                format!("{y:04}-{m:02}-{d:02}")
            } else {
                format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}")
            }
        }
        Data::DateTime(t) => t.as_f64().to_string(),
        Data::Error(_) | Data::Empty => String::new(),
    };
    Ok(book
        .worksheets()
        .into_iter()
        .map(|(name, range)| {
            let rows: Vec<Vec<String>> = range
                .rows()
                .map(|r| r.iter().map(cell).collect::<Vec<_>>())
                .filter(|r| r.iter().any(|c| !c.trim().is_empty()))
                .collect();
            (name, rows)
        })
        .collect())
}

/// The rows of a statement file DATA: of its CSV text, or of the first sheet of a spreadsheet
/// with a line of columns.
pub fn table(data: &[u8]) -> Vec<Vec<String>> {
    if !is_spreadsheet(data) {
        return rows(&String::from_utf8_lossy(data));
    }
    sheets(data)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, rows)| rows)
        .find(|rows| header(rows).is_some())
        .unwrap_or_default()
}

/// The rows of a CSV text, without empty ones. Quoted cells may hold commas, line breaks and
/// doubled quotes.
pub fn rows(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (mut out, mut row, mut cell) = (vec![], vec![], String::new());
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, c) => cell.push(c),
            (false, '"') if cell.is_empty() => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\n') => {
                row.push(std::mem::take(&mut cell));
                out.push(std::mem::take(&mut row));
            }
            (false, '\r') => {}
            (false, c) => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        out.push(row);
    }
    out.retain(|r: &Vec<String>| r.iter().any(|c| !c.trim().is_empty()));
    out
}

/// Which column holds what. Amounts come from AMOUNT, or from DEBIT (out) and CREDIT (in).
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Layout {
    pub date: Option<usize>,
    pub description: Option<usize>,
    pub merchant: Option<usize>,
    pub category: Option<usize>,
    pub amount: Option<usize>,
    pub debit: Option<usize>,
    pub credit: Option<usize>,
    pub balance: Option<usize>,
    /// The kind of transaction, such as "Purchase" or "Payment".
    pub kind: Option<usize>,
    /// The bank's own id for each transaction, which tells repeated imports apart best.
    pub id: Option<usize>,
    /// Money going out is a positive number in AMOUNT (as on most card exports).
    pub out_positive: bool,
    /// The account the last file with this header went to.
    pub account: Option<String>,
}

fn find(header: &[String], names: &[&str]) -> Option<usize> {
    names
        .iter()
        .find_map(|n| header.iter().position(|h| h.trim().eq_ignore_ascii_case(n)))
}

impl Layout {
    /// A guess from the column names; money going out is taken to be positive.
    pub fn guess(header: &[String]) -> Self {
        Layout {
            date: find(
                header,
                &[
                    "transaction date",
                    "trans. date",
                    "trans date",
                    "date",
                    "posted date",
                    "post date",
                    "posting date",
                ],
            ),
            description: find(
                header,
                &[
                    "description",
                    "transaction description",
                    "payee",
                    "name",
                    "memo",
                ],
            ),
            merchant: find(header, &["merchant", "merchant name"]),
            category: find(header, &["category"]),
            amount: find(header, &["amount", "amount (usd)", "transaction amount"]),
            debit: find(
                header,
                &[
                    "debit",
                    "debits",
                    "debit amount",
                    "withdrawal",
                    "withdrawals",
                ],
            ),
            credit: find(
                header,
                &["credit", "credits", "credit amount", "deposit", "deposits"],
            ),
            balance: find(header, &["balance", "running balance"]),
            kind: find(header, &["type", "transaction type"]),
            id: find(
                header,
                &[
                    "reference",
                    "reference number",
                    "transaction id",
                    "transaction reference",
                ],
            ),
            out_positive: true,
            account: None,
        }
    }

    /// It names a date, a description and an amount column.
    pub fn complete(&self) -> bool {
        self.date.is_some()
            && self.description.is_some()
            && (self.amount.is_some() || self.debit.is_some() || self.credit.is_some())
    }
}

/// The exports of large card issuers that girfan knows by their columns (lowercase, joined
/// with commas): the card each comes from, and the words an account named after it has.
/// Money going out is positive in each.
#[rustfmt::skip]
const KNOWN: &[(&str, &str, &[&str])] = &[
    ("date,description,card member,account #,amount,extended details,appears on your statement as,\
      address,city/state,zip code,country,reference,category", "Amex", &["amex", "american express"]),
    ("transaction date,clearing date,description,merchant,category,type,amount (usd),purchased by",
     "Apple Card", &["apple"]),
    ("trans. date,post date,description,amount,category", "Discover", &["discover"]),
];

fn known_export(
    header: &[String],
) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    let names: Vec<String> = header.iter().map(|h| h.trim().to_lowercase()).collect();
    let joined = names.join(",");
    KNOWN.iter().find(|k| k.0 == joined)
}

/// The card of each known export, and its columns.
pub fn known_formats() -> Vec<(&'static str, String)> {
    KNOWN
        .iter()
        .map(|k| {
            (
                k.1,
                k.0.split(',').map(str::trim).collect::<Vec<_>>().join(", "),
            )
        })
        .collect()
}

/// The layout of a header girfan knows already: no setup page for it.
pub fn known(header: &[String]) -> Option<Layout> {
    known_export(header)?;
    Some(Layout::guess(header)).filter(Layout::complete)
}

/// The card a known export comes from, and the words an account named after it has.
pub fn source(header: &[String]) -> Option<(&'static str, &'static [&'static str])> {
    known_export(header).map(|k| (k.1, k.2))
}

/// The header line: the first of the first 20 rows that names a date and an amount column, or
/// else the first row with three or more cells (its columns are then chosen by hand).
pub fn header(rows: &[Vec<String>]) -> Option<usize> {
    rows.iter()
        .take(20)
        .position(|r| {
            let l = Layout::guess(r);
            l.date.is_some() && (l.amount.is_some() || l.debit.is_some() || l.credit.is_some())
        })
        .or_else(|| rows.iter().take(20).position(|r| r.len() >= 3))
}

/// The settings key of the layout for HEADER.
pub fn key(header: &[String]) -> String {
    let names: Vec<String> = header.iter().map(|h| h.trim().to_lowercase()).collect();
    format!("csv_layout:{}", digest(&names.join("\u{1f}"), 16))
}

/// 2026-11-02 from 11/02/2026, 11/2/26, 2026-11-02, 2026-11-02 00:00:00 (US order), Nov 02, 2026
/// or November 2 2026.
pub fn parse_date(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some(d) = ["%B %d, %Y", "%B %d %Y"]
        .iter()
        .find_map(|f| NaiveDate::parse_from_str(s, f).ok())
    {
        return Some(d.to_string());
    }
    let s = s.split_whitespace().next()?;
    let p: Vec<&str> = s.split(['/', '-', '.']).collect();
    let n: Vec<u32> = p.iter().map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let (y, m, d) = match (p.len(), p[0].len()) {
        (3, 4) => (n[0], n[1], n[2]),
        (3, _) if n[2] < 100 => (2000 + n[2], n[0], n[1]),
        (3, _) => (n[2], n[0], n[1]),
        _ => return None,
    };
    NaiveDate::from_ymd_opt(y as i32, m, d).map(|d| d.to_string())
}

/// -12.5 from -12.50, $-12.50, -$12.50 or (12.50); 1234.5 from $1,234.50.
pub fn parse_amount(s: &str) -> Option<f64> {
    let s = s.trim();
    let v: f64 = s
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
        .collect::<String>()
        .parse()
        .ok()?;
    Some(if s.starts_with('(') && s.ends_with(')') {
        -v.abs()
    } else {
        v
    })
}

/// Most rows of a statement are money going out, so the more common sign in column AMOUNT is
/// taken to mean out.
pub fn out_positive(rows: &[Vec<String>], amount: usize) -> bool {
    let signs: Vec<bool> = rows
        .iter()
        .filter_map(|r| r.get(amount).and_then(|c| parse_amount(c)))
        .filter(|v| *v != 0.0)
        .map(|v| v > 0.0)
        .collect();
    signs.iter().filter(|p| **p).count() * 2 >= signs.len()
}

pub struct Row {
    pub date: String,
    pub description: String,
    pub merchant: Option<String>,
    pub category: Option<String>,
    /// As stored: positive for money going out.
    pub amount: f64,
    pub balance: Option<f64>,
    pub kind: Option<String>,
    pub id: Option<String>,
}

/// The transactions in ROWS (the lines after the header), and the lines that are not
/// transactions with why, such as a total without a date.
pub fn read(rows: &[Vec<String>], l: &Layout) -> (Vec<Row>, Vec<String>) {
    let cell = |r: &Vec<String>, i: Option<usize>| {
        i.and_then(|i| r.get(i))
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
    };
    let (mut out, mut skipped) = (vec![], vec![]);
    for (n, r) in rows.iter().enumerate() {
        // the line number as a spreadsheet shows it, with the header as line 1
        let line = n + 2;
        let row = (|| {
            let date = cell(r, l.date).ok_or("no date")?;
            let date =
                parse_date(&date).ok_or_else(|| format!("a date girfan cannot read: {date}"))?;
            let amount = if l.amount.is_some() {
                let a = cell(r, l.amount).ok_or("no amount")?;
                let v =
                    parse_amount(&a).ok_or_else(|| format!("an amount girfan cannot read: {a}"))?;
                if l.out_positive { v } else { -v }
            } else {
                let out = cell(r, l.debit).and_then(|c| parse_amount(&c));
                let came = cell(r, l.credit).and_then(|c| parse_amount(&c));
                if out.is_none() && came.is_none() {
                    return Err("no amount".to_string());
                }
                out.unwrap_or(0.0).abs() - came.unwrap_or(0.0).abs()
            };
            Ok(Row {
                date,
                description: cell(r, l.description).unwrap_or_else(|| "?".into()),
                merchant: cell(r, l.merchant),
                category: cell(r, l.category),
                amount,
                balance: cell(r, l.balance).and_then(|c| parse_amount(&c)),
                kind: cell(r, l.kind),
                id: cell(r, l.id)
                    .map(|c| c.trim_matches(['\'', '"']).to_string())
                    .filter(|c| !c.is_empty()),
            })
        })();
        match row {
            Ok(row) => out.push(row),
            Err(why) => skipped.push(format!("line {line}: {why}")),
        }
    }
    (out, skipped)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An xlsx file of SHEETS, each a name and rows of cells: numbers as numbers, the rest (and
    /// numbers too long for one, such as order numbers) as text.
    pub fn xlsx(sheets: &[(&str, Vec<Vec<&str>>)]) -> Vec<u8> {
        use std::io::Write;
        let esc = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let mut files = vec![
            (
                "[Content_Types].xml".to_string(),
                format!(
                    "<?xml version=\"1.0\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
                     <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
                     <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
                     <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>{}</Types>",
                    (1..=sheets.len())
                        .map(|i| format!(
                            "<Override PartName=\"/xl/worksheets/sheet{i}.xml\" \
                             ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
                        ))
                        .collect::<String>()
                ),
            ),
            (
                "_rels/.rels".to_string(),
                "<?xml version=\"1.0\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
                 <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" \
                 Target=\"xl/workbook.xml\"/></Relationships>"
                    .to_string(),
            ),
            (
                "xl/workbook.xml".to_string(),
                format!(
                    "<?xml version=\"1.0\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{}</sheets></workbook>",
                    sheets
                        .iter()
                        .enumerate()
                        .map(|(i, (name, _))| format!(
                            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
                            esc(name),
                            i + 1,
                            i + 1
                        ))
                        .collect::<String>()
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels".to_string(),
                format!(
                    "<?xml version=\"1.0\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{}</Relationships>",
                    (1..=sheets.len())
                        .map(|i| format!(
                            "<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" \
                             Target=\"worksheets/sheet{i}.xml\"/>"
                        ))
                        .collect::<String>()
                ),
            ),
        ];
        for (i, (_, rows)) in sheets.iter().enumerate() {
            let data: String = rows
                .iter()
                .enumerate()
                .map(|(r, cells)| {
                    let cells: String = cells
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| !v.is_empty())
                        .map(|(c, v)| {
                            let at = format!("{}{}", (b'A' + c as u8) as char, r + 1);
                            if v.len() <= 15 && v.parse::<f64>().is_ok() {
                                format!("<c r=\"{at}\"><v>{v}</v></c>")
                            } else {
                                format!(
                                    "<c r=\"{at}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                                    esc(v)
                                )
                            }
                        })
                        .collect();
                    format!("<row r=\"{}\">{cells}</row>", r + 1)
                })
                .collect();
            files.push((
                format!("xl/worksheets/sheet{}.xml", i + 1),
                format!(
                    "<?xml version=\"1.0\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
                     <sheetData>{data}</sheetData></worksheet>"
                ),
            ));
        }
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            z.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn spreadsheets() {
        let book = xlsx(&[
            ("Notes", vec![vec!["just a note"]]),
            (
                "Card",
                vec![
                    vec!["Date", "Description", "Amount"],
                    vec!["2026-11-02", "COFFEE <PLACE> & CO", "4.5"],
                    vec!["2026-11-03", "", "20"],
                ],
            ),
        ]);
        assert!(is_spreadsheet(&book) && !is_spreadsheet(b"Date,Amount\n"));
        let sheets = sheets(&book).unwrap();
        assert_eq!(sheets[0].0, "Notes");
        assert_eq!(
            sheets[1].1,
            [
                vec!["Date", "Description", "Amount"],
                vec!["2026-11-02", "COFFEE <PLACE> & CO", "4.5"],
                vec!["2026-11-03", "", "20"]
            ]
        );
        // the first sheet with a line of columns
        assert_eq!(table(&book)[0], ["Date", "Description", "Amount"]);
        assert!(super::sheets(b"PK\x03\x04 not really").is_err());
    }

    #[test]
    fn cells_quotes_and_line_breaks() {
        let r = rows(
            "\u{feff}Date,Description,Amount\r\n11/02/2026,\"Shop, \"\"Main\"\"\nSt\",-4.50\r\n\r\n,,\n",
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[1], vec!["11/02/2026", "Shop, \"Main\"\nSt", "-4.50"]);
    }

    #[test]
    fn dates_and_amounts() {
        assert_eq!(parse_date("11/2/26").as_deref(), Some("2026-11-02"));
        assert_eq!(
            parse_date("2026-11-02 00:00:00").as_deref(),
            Some("2026-11-02")
        );
        assert_eq!(parse_date("13/02/2026"), None);
        assert_eq!(parse_date("Dec 06, 2026").as_deref(), Some("2026-12-06"));
        assert_eq!(parse_date("December 6 2026").as_deref(), Some("2026-12-06"));
        assert_eq!(parse_date("Total"), None);
        assert_eq!(parse_amount("$1,234.50"), Some(1234.5));
        assert_eq!(parse_amount("-$12.50"), Some(-12.5));
        assert_eq!(parse_amount("(12.50)"), Some(-12.5));
        assert_eq!(parse_amount(""), None);
    }

    #[test]
    fn layouts_are_guessed_after_a_preamble() {
        let card = rows(
            "Transaction Date,Clearing Date,Description,Merchant,Category,Type,Amount (USD)\n\
             11/02/2026,11/03/2026,COFFEE 12,Coffee Place,Restaurants,Purchase,4.50\n\
             11/05/2026,11/05/2026,PAYMENT THANK YOU,Payment,Payment,Payment,-300.00\n",
        );
        let h = header(&card).unwrap();
        let l = Layout::guess(&card[h]);
        assert!(l.complete());
        assert_eq!((l.date, l.merchant, l.amount), (Some(0), Some(3), Some(6)));
        assert!(out_positive(&card[h + 1..], 6));
        let (got, skipped) = read(&card[h + 1..], &l);
        assert!(skipped.is_empty());
        assert_eq!(
            got.iter().map(|r| r.amount).collect::<Vec<_>>(),
            vec![4.5, -300.0]
        );
        assert_eq!(got[0].merchant.as_deref(), Some("Coffee Place"));

        let bank = rows(
            "Account summary,,,\nEnding balance,,,1000.00\n\n\
             Posting Date,Description,Debit,Credit,Balance\n\
             11/01/2026,Payroll,,2000.00,2500.00\n11/03/2026,Grocery,50.00,,2450.00\nTotal,,50.00,2000.00,\n",
        );
        let h = header(&bank).unwrap();
        assert_eq!(h, 2);
        let l = Layout::guess(&bank[h]);
        let (got, skipped) = read(&bank[h + 1..], &l);
        assert_eq!(
            got.iter().map(|r| r.amount).collect::<Vec<_>>(),
            vec![-2000.0, 50.0]
        );
        assert_eq!(skipped, vec!["line 4: a date girfan cannot read: Total"]);
        assert_eq!(got[1].balance, Some(2450.0));
        assert_ne!(key(&bank[h]), key(&card[0]));
    }
}
