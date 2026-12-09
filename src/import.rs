//! Statement files into the database: OFX, QFX and QBO, and CSV once its layout is known. They
//! come from the Import page, the `import` command, or the inbox folder, and every import is
//! recorded.

use crate::csv::{self, Layout, Row};
use crate::ofx;
use crate::pdf;
use crate::report::CARD_PAYMENT;
use crate::store::{Ctx, Database};
use crate::util::{digest, money, now};
use crate::walmart;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// Which account a file goes to.
#[derive(Clone)]
pub enum Target {
    /// The account the file names (OFX), or the one the last CSV file with the same columns
    /// went to.
    Auto,
    /// An account girfan has, by id.
    Account(String),
    /// An account girfan has, by name; for OFX files, the name to show.
    Named(String),
    /// A new account.
    New { name: String, card: bool },
}

pub enum Outcome {
    /// What was imported, as a line to show.
    Done(String),
    /// A CSV file whose columns or account girfan has to be told first.
    Setup,
}

/// What the check of a PDF statement on the Import page settled: money in and out the other
/// way round (FLIP), and the account of each account the statement holds, when it holds several.
#[derive(Clone, Default)]
pub struct Checked {
    pub flip: bool,
    pub held: Vec<Target>,
}

/// The category and detail a statement row gets from its description alone: rows that are not
/// spending (card payments, transfers between your own accounts) or that are income. AMOUNT is
/// positive for money going out; CARD is true on a credit card. None leaves the row to the
/// bank's category, if any, and counts it as spending (or a refund, on a card).
pub fn classify(
    description: &str,
    amount: f64,
    card: bool,
) -> Option<(&'static str, &'static str)> {
    let d = description.to_lowercase();
    if card {
        // money coming in to a card that says "payment" is you paying the card
        return (amount < 0.0 && d.contains("payment")).then_some(("LOAN_PAYMENTS", CARD_PAYMENT));
    }
    let has = |words: &[&str]| words.iter().any(|w| d.contains(w));
    // moving money between your own accounts is neither spending nor income
    if has(&["transfer", "xfer"]) {
        return Some(if amount > 0.0 {
            ("TRANSFER_OUT", "TRANSFER_OUT_ACCOUNT_TRANSFER")
        } else {
            ("TRANSFER_IN", "TRANSFER_IN_ACCOUNT_TRANSFER")
        });
    }
    // paying a card from the bank: the card's purchases already count as spending
    let paying = has(&["payment", "pmt", "autopay", "epay"]);
    let card_words = [
        "card",
        "credit",
        "amex",
        "american express",
        "discover",
        "capital one",
        "chase",
        "citi",
        "barclays",
        "synchrony",
        "gsbank",
    ];
    if amount > 0.0 && paying && has(&card_words) {
        return Some(("LOAN_PAYMENTS", CARD_PAYMENT));
    }
    // any other money coming in to a bank account: pay, interest, refunds
    (amount < 0.0).then_some(("INCOME", "INCOME_OTHER_INCOME"))
}

/// The category for a bank's own category name, such as "Restaurants" or "Gas/Automotive".
fn category(bank: &str) -> Option<&'static str> {
    const WORDS: &[(&str, &str)] = &[
        ("grocer", "FOOD_AND_DRINK"),
        ("supermarket", "FOOD_AND_DRINK"),
        ("restaurant", "FOOD_AND_DRINK"),
        ("dining", "FOOD_AND_DRINK"),
        ("food", "FOOD_AND_DRINK"),
        ("travel", "TRAVEL"),
        ("airline", "TRAVEL"),
        ("hotel", "TRAVEL"),
        ("lodging", "TRAVEL"),
        ("gas", "TRANSPORTATION"),
        ("fuel", "TRANSPORTATION"),
        ("automotive", "TRANSPORTATION"),
        ("transport", "TRANSPORTATION"),
        ("entertainment", "ENTERTAINMENT"),
        ("medical", "MEDICAL"),
        ("health", "MEDICAL"),
        ("pharmac", "MEDICAL"),
        ("utilit", "RENT_AND_UTILITIES"),
        ("phone", "RENT_AND_UTILITIES"),
        ("internet", "RENT_AND_UTILITIES"),
        ("merchandise", "GENERAL_MERCHANDISE"),
        ("shopping", "GENERAL_MERCHANDISE"),
        ("department", "GENERAL_MERCHANDISE"),
        ("insurance", "GENERAL_SERVICES"),
        ("education", "GENERAL_SERVICES"),
        ("service", "GENERAL_SERVICES"),
        ("fee", "BANK_FEES"),
        ("interest", "BANK_FEES"),
    ];
    let b = bank.to_lowercase();
    WORDS.iter().find(|(w, _)| b.contains(w)).map(|(_, c)| *c)
}

/// What girfan found in a file, kept with it in the import history.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Check {
    /// The kind of file, and how girfan knew it.
    pub format: String,
    /// How girfan found the account.
    pub account: String,
    pub money_out: f64,
    pub money_in: f64,
    /// The first lines that could not be read, and why.
    pub skipped: Vec<String>,
    pub skipped_count: usize,
    /// What is worth a look: a gap before or after the file, dates after today.
    pub warnings: Vec<String>,
}

impl Check {
    /// FIRST, followed by the warnings and the number of lines that could not be read.
    pub fn message(&self, first: &str) -> String {
        let mut out = vec![first.to_string()];
        out.extend(self.warnings.iter().cloned());
        if self.skipped_count > 0 {
            out.push(format!(
                "{} line{} could not be read; see the file's check on the Import page.",
                self.skipped_count,
                if self.skipped_count == 1 { "" } else { "s" }
            ));
        }
        out.join("\n")
    }
}

/// "Nov 5, 2026" for 2026-11-05.
pub fn nice(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|d| d.format("%b %-d, %Y").to_string())
        .unwrap_or_else(|_| date.to_string())
}

fn days(from: &str, to: &str) -> i64 {
    match (
        chrono::NaiveDate::parse_from_str(from, "%Y-%m-%d"),
        chrono::NaiveDate::parse_from_str(to, "%Y-%m-%d"),
    ) {
        (Ok(a), Ok(b)) => (b - a).num_days(),
        _ => 0,
    }
}

/// Before the lines of a file go in: its DATES after today. (Gaps between files are said once
/// all the files of an import are in: see gaps().)
pub fn warnings(dates: &[&str]) -> Vec<String> {
    let today = chrono::Local::now().date_naive().to_string();
    let future = dates.iter().filter(|d| **d > today.as_str()).count();
    if future == 0 {
        return vec![];
    }
    vec![format!(
        "{future} line{} dated after today.",
        if future == 1 { " is" } else { "s are" }
    )]
}

const GAP: &str = "Nothing between ";

/// A gap of more than five weeks between the lines of an import of ACCOUNT, from FIRST to LAST,
/// and the account's other lines, before or after.
fn gaps_of(c: &Connection, account: &str, first: &str, last: &str) -> Vec<String> {
    let near = |sql: &str, date: &str| -> Option<String> {
        c.query_row(sql, [account, date], |r| r.get(0))
            .ok()
            .flatten()
    };
    let mut out = vec![];
    if let Some(before) = near(
        "SELECT MAX(date) FROM transactions WHERE account_id = ?1 AND date < ?2",
        first,
    ) && days(&before, first) > 35
    {
        out.push((before, first.to_string()));
    }
    if let Some(after) = near(
        "SELECT MIN(date) FROM transactions WHERE account_id = ?1 AND date > ?2",
        last,
    ) && days(last, &after) > 35
    {
        out.push((last.to_string(), after));
    }
    out.into_iter()
        .map(|(a, b)| {
            format!(
                "{GAP}{} and {}; a file for those weeks may be missing.",
                nice(&a),
                nice(&b)
            )
        })
        .collect()
}

/// The newest import's id, or 0: what gaps() takes to look at the imports after it.
pub fn last_import(c: &Connection) -> i64 {
    c.query_row("SELECT COALESCE(MAX(id), 0) FROM imports", [], |r| r.get(0))
        .unwrap_or(0)
}

/// Once all the files of an import are in (those after import SINCE): the gaps of more than
/// five weeks between the lines of each and its account's other lines, which a file for those
/// weeks may fill. A gap that another of the files filled is not one. Each is said once, with
/// the name of its account; the gaps kept with each import of those accounts are brought up to
/// date, as the new files may fill gaps that older ones were told of.
pub fn gaps(db: &mut Database, since: i64) -> Vec<(String, String)> {
    let result = db.write(|c| {
        let e = |e: rusqlite::Error| e.to_string();
        let mut st = c
            .prepare(
                "SELECT i.id, i.account_id, COALESCE(a.name, i.account_id), i.first_date, i.last_date, \
                 COALESCE(i.notes, '') FROM imports i JOIN accounts a USING (account_id) \
                 WHERE i.account_id IN (SELECT account_id FROM imports WHERE id > ?1) \
                 AND i.first_date IS NOT NULL ORDER BY i.id",
            )
            .map_err(e)?;
        type Import = (i64, String, String, String, String, String);
        let imports: Vec<Import> = st
            .query_map([since], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .and_then(|rows| rows.collect())
            .map_err(e)?;
        let mut out: Vec<(String, String)> = vec![];
        for (id, account, name, first, last, notes) in imports {
            let found = gaps_of(c, &account, &first, &last);
            let mut check: Check = serde_json::from_str(&notes).unwrap_or_default();
            check.warnings.retain(|w| !w.starts_with(GAP));
            check.warnings.extend(found.iter().cloned());
            c.execute(
                "UPDATE imports SET notes = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(&check).expect("JSON")],
            )
            .map_err(e)?;
            for w in found.into_iter().filter(|_| id > since) {
                if !out.iter().any(|(a, x)| *a == name && *x == w) {
                    out.push((name.clone(), w));
                }
            }
        }
        Ok(out)
    });
    result.unwrap_or_else(|e| vec![(String::new(), e)])
}

/// Adds a line to the import history: the file, its account, how many lines it held (DATES,
/// one per line) and added, what girfan found in it, and the lines it holds (IDS: "t:" and a
/// transaction's id, "o:" and an order's, "i:" and an order item's), so it can be taken out
/// again.
#[allow(clippy::too_many_arguments)]
pub fn record(
    c: &Connection,
    file: &str,
    account: &str,
    format: &str,
    dates: &[&str],
    ids: &[String],
    added: usize,
    check: &Check,
) -> Result<(), String> {
    let e = |e: rusqlite::Error| e.to_string();
    c.execute(
        "INSERT INTO imports (imported, file, account_id, format, rows, added, first_date, last_date, notes) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            now(),
            file,
            account,
            format,
            dates.len() as i64,
            added as i64,
            dates.iter().min(),
            dates.iter().max(),
            serde_json::to_string(check).expect("JSON")
        ],
    )
    .map_err(e)?;
    let id = c.last_insert_rowid();
    let mut st = c
        .prepare("INSERT OR IGNORE INTO import_rows (import_id, row_id) VALUES (?1, ?2)")
        .map_err(e)?;
    for row in ids {
        st.execute(params![id, row]).map_err(e)?;
    }
    Ok(())
}

/// What deleting an imported file takes out.
pub struct Removal {
    pub file: String,
    pub account: String,
    pub first: Option<String>,
    pub last: Option<String>,
    pub transactions: i64,
    pub orders: i64,
    pub items: i64,
    /// The file was imported before girfan kept the list of its lines: its account's lines of
    /// its period go, unless another file holds them.
    pub by_period: bool,
}

/// The lines of import ID that go with it, as SQL conditions on transactions, orders and
/// order_items: the lines only it holds, or for a file imported before girfan kept their list,
/// its account's lines of its period that no listed file holds.
fn removal_where(c: &Connection, id: i64) -> rusqlite::Result<(bool, [String; 3])> {
    let listed: bool = c
        .prepare("SELECT 1 FROM import_rows WHERE import_id = ?1")?
        .exists([id])?;
    let only = |prefix: &str, key: &str| {
        format!(
            "'{prefix}' || {key} IN (SELECT r.row_id FROM import_rows r WHERE r.import_id = {id} AND NOT EXISTS \
             (SELECT 1 FROM import_rows o WHERE o.row_id = r.row_id AND o.import_id <> {id}))"
        )
    };
    if listed {
        return Ok((
            false,
            [
                only("t:", "transaction_id"),
                only("o:", "order_id"),
                only("i:", "item_key"),
            ],
        ));
    }
    let free = |prefix: &str, key: &str| {
        format!("NOT EXISTS (SELECT 1 FROM import_rows r WHERE r.row_id = '{prefix}' || {key})")
    };
    let period = format!(
        "date BETWEEN (SELECT first_date FROM imports WHERE id = {id}) AND (SELECT last_date FROM imports WHERE id = {id})"
    );
    let format: String = c.query_row("SELECT format FROM imports WHERE id = ?1", [id], |r| {
        r.get(0)
    })?;
    let none = "0".to_string();
    Ok((
        true,
        [
            if format.starts_with("Walmart") {
                none.clone()
            } else {
                format!(
                    "account_id = (SELECT account_id FROM imports WHERE id = {id}) AND {period} AND {}",
                    free("t:", "transaction_id")
                )
            },
            if format == "Walmart orders" {
                format!("{period} AND {}", free("o:", "order_id"))
            } else {
                none.clone()
            },
            if format == "Walmart items" {
                format!("{period} AND {}", free("i:", "item_key"))
            } else {
                none
            },
        ],
    ))
}

/// What deleting import ID would take out, or None when there is no such import.
pub fn removal(c: &Connection, id: i64) -> Option<Removal> {
    let (file, account, first, last): (String, String, Option<String>, Option<String>) = c
        .query_row(
            "SELECT i.file, COALESCE(a.name, i.account_id), i.first_date, i.last_date FROM imports i \
             LEFT JOIN accounts a USING (account_id) WHERE i.id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok()?;
    let (by_period, [t, o, i]) = removal_where(c, id).ok()?;
    let count = |table: &str, cond: &str| -> i64 {
        c.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE {cond}"),
            [],
            |r| r.get(0),
        )
        .unwrap_or(0)
    };
    Some(Removal {
        file,
        account,
        first,
        last,
        transactions: count("transactions", &t),
        orders: count("orders", &o),
        items: count("order_items", &i),
        by_period,
    })
}

/// Deletes import ID and the lines that go with it (see removal()), and says what went.
pub fn delete_import(db: &mut Database, id: i64) -> Result<String, String> {
    db.write(|c| {
        let gone = removal(c, id).ok_or("That file is not in the import history.")?;
        let (_, [t, o, i]) = removal_where(c, id).map_err(|e| e.to_string())?;
        c.execute_batch(&format!(
            "DELETE FROM transactions WHERE {t}; DELETE FROM orders WHERE {o}; DELETE FROM order_items WHERE {i};
             DELETE FROM import_rows WHERE import_id = {id}; DELETE FROM imports WHERE id = {id};"
        ))
        .map_err(|e| e.to_string())?;
        let mut what = vec![];
        for (n, one) in [
            (gone.transactions, "transaction"),
            (gone.orders, "order"),
            (gone.items, "item"),
        ] {
            if n > 0 {
                what.push(format!("{n} {one}{}", if n == 1 { "" } else { "s" }));
            }
        }
        Ok(format!(
            "Deleted {}: {} taken out.",
            gone.file,
            if what.is_empty() {
                "nothing else".to_string()
            } else {
                what.join(", ")
            }
        ))
    })
}

/// The settings that are not data: the theme, the limits of the alerts, and the browser
/// extension's pairing code.
const KEPT_SETTINGS: &str = "'theme', 'big_charge', 'due_days', 'extension_code'";

/// Erases all data: every account, transaction, imported file, Walmart order and item, and
/// category rule and choice, and what girfan learned of files (their columns, where they went).
/// The theme and the alert limits stay. The saved database is rebuilt, so that nothing erased is
/// left in it. Says what was erased.
pub fn delete_all(db: &mut Database) -> Result<String, String> {
    db.write(|c| {
        let e = |e: rusqlite::Error| e.to_string();
        let count = |table: &str| -> Result<i64, String> {
            c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .map_err(e)
        };
        let (accounts, transactions, files, orders) = (
            count("accounts")?,
            count("transactions")?,
            count("imports")?,
            count("orders")?,
        );
        let tables: Vec<String> = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT IN ('settings') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'")
            .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
            .map_err(e)?;
        for table in &tables {
            c.execute(&format!("DELETE FROM {table}"), []).map_err(e)?;
        }
        c.execute(
            &format!("DELETE FROM settings WHERE key NOT IN ({KEPT_SETTINGS})"),
            [],
        )
        .map_err(e)?;
        c.execute_batch("VACUUM").map_err(e)?;
        let many = |n: i64, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        Ok(format!(
            "Deleted all data: {}, {}, {} and {}.",
            many(accounts, "account"),
            many(transactions, "transaction"),
            many(files, "imported file"),
            many(orders, "Walmart order")
        ))
    })
}

/// Deletes account ID with its transactions, card details and imported files.
pub fn delete_account(db: &mut Database, id: &str) -> Result<String, String> {
    db.write(|c| {
        let name: String = c
            .query_row(
                "SELECT COALESCE(name, '') FROM accounts WHERE account_id = ?1",
                [id],
                |r| r.get(0),
            )
            .map_err(|_| "That account is gone already.".to_string())?;
        let e = |e: rusqlite::Error| e.to_string();
        let n = c
            .execute("DELETE FROM transactions WHERE account_id = ?1", [id])
            .map_err(e)?;
        c.execute(
            "DELETE FROM import_rows WHERE import_id IN (SELECT id FROM imports WHERE account_id = ?1)",
            [id],
        )
        .map_err(e)?;
        let files = c
            .execute("DELETE FROM imports WHERE account_id = ?1", [id])
            .map_err(e)?;
        c.execute("DELETE FROM cards WHERE account_id = ?1", [id])
            .map_err(e)?;
        // its PDF statements were checked: a new account of the same name starts over
        c.execute("DELETE FROM settings WHERE key = 'pdf:' || ?1", [id])
            .map_err(e)?;
        c.execute(
            "DELETE FROM settings WHERE (key LIKE 'pdf\\_held:%' ESCAPE '\\' OR key LIKE 'ofx\\_account:%' ESCAPE '\\') \
             AND value = ?1",
            [id],
        )
        .map_err(e)?;
        c.execute("DELETE FROM accounts WHERE account_id = ?1", [id])
            .map_err(e)?;
        Ok(format!(
            "Deleted {name}: {n} transaction{} and {files} file{} taken out.",
            if n == 1 { "" } else { "s" },
            if files == 1 { "" } else { "s" }
        ))
    })
}

/// The layout kept for a CSV header, if any.
pub fn layout(c: &Connection, header: &[String]) -> Option<Layout> {
    c.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        [csv::key(header)],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|v| serde_json::from_str(&v).ok())
}

/// The account named NAME (in any case), if there is one.
pub fn account_named(c: &Connection, name: &str) -> Option<String> {
    c.query_row(
        "SELECT account_id FROM accounts WHERE name = ?1 COLLATE NOCASE ORDER BY rowid LIMIT 1",
        [name.trim()],
        |r| r.get(0),
    )
    .ok()
}

/// Lowercase words one space apart, with a space at each end, for finding a name in a text.
fn words(text: &str) -> String {
    let w: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    format!(" {} ", w.join(" "))
}

/// (id, words of the name) of every account.
fn account_words(c: &Connection) -> Vec<(String, String)> {
    let Ok(mut st) = c.prepare("SELECT account_id, COALESCE(name, '') FROM accounts") else {
        return vec![];
    };
    st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map(|rows| {
            rows.filter_map(Result::ok)
                .map(|(id, name)| (id, words(&name)))
                .filter(|(_, w)| !w.trim().is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// The account whose whole name is in CLUES (the file's name and the lines above its columns,
/// such as "Checking Transactions Jan 01 - Dec 06"); the longest name when several are.
pub fn named_in(c: &Connection, clues: &str) -> Option<String> {
    let clues = words(clues);
    let mut found: Vec<(String, String)> = account_words(c)
        .into_iter()
        .filter(|(_, w)| clues.contains(w.as_str()))
        .collect();
    found.sort_by_key(|(_, w)| std::cmp::Reverse(w.len()));
    match found.as_slice() {
        [one] => Some(one.0.clone()),
        [a, b, ..] if a.1.len() > b.1.len() => Some(a.0.clone()),
        _ => None,
    }
}

/// For a card's known export: the one account named after the card, or a new card account
/// with its name when there is none. None when several accounts are named after it.
fn of_card(c: &Connection, header: &[String]) -> Option<(String, Option<(String, bool)>)> {
    let (card, names) = csv::source(header)?;
    let found: Vec<(String, String)> = account_words(c)
        .into_iter()
        .filter(|(_, w)| names.iter().any(|n| w.contains(&words(n))))
        .collect();
    match found.as_slice() {
        [one] => Some((one.0.clone(), None)),
        [] => Some((account_id(card), Some((card.to_string(), true)))),
        _ => None,
    }
}

/// Imports one statement file. LAYOUT, given on the Import page, is used for a CSV file instead
/// of the kept one, and kept once the file is in.
pub fn statement(
    db: &mut Database,
    file: &str,
    data: &[u8],
    target: &Target,
    layout: Option<Layout>,
) -> Result<Outcome, String> {
    if data.starts_with(b"%PDF") {
        return pdf_statement(db, file, data, target, None);
    }
    let text = String::from_utf8_lossy(data);
    if let Some((orders, items)) = crate::walmart::json(&text) {
        return crate::walmart::import_json(db, file, &orders, &items).map(Outcome::Done);
    }
    if text.trim_start().starts_with("OFXHEADER") || text.to_uppercase().contains("<OFX>") {
        let (shown, added, total, check) = ofx::import(db, file, &text, target)?;
        return Ok(Outcome::Done(check.message(&format!(
            "{shown}: {added} new of {total} transactions in {file}"
        ))));
    }

    if !csv::is_spreadsheet(data) {
        return table(db, file, "CSV", &csv::rows(&text), target, layout);
    }
    // a spreadsheet: each sheet with a line of columns is read as a CSV file would be
    let sheets: Vec<(String, Vec<Vec<String>>)> = csv::sheets(data)
        .map_err(|e| format!("{file}: {e}"))?
        .into_iter()
        .filter(|(_, rows)| csv::header(rows).is_some())
        .collect();
    match &sheets[..] {
        [] => Err(format!("{file}: no sheet with a line of columns")),
        [(_, rows)] => table(db, file, "spreadsheet", rows, target, layout),
        many => {
            let mut out = vec![];
            for (sheet, rows) in many {
                let name = format!("{file}, sheet {sheet}");
                match table(db, &name, "spreadsheet", rows, target, layout.clone()) {
                    Ok(Outcome::Done(m)) => out.push(m),
                    Ok(Outcome::Setup) => out.push(format!(
                        "{name}: new columns; save the sheet as a file of its own to match them on the Import page"
                    )),
                    Err(e) => out.push(e),
                }
            }
            Ok(Outcome::Done(out.join("\n")))
        }
    }
}

/// Imports ROWS, the rows of FILE, a SOURCE (a CSV file or a spreadsheet's sheet): see
/// statement().
fn table(
    db: &mut Database,
    file: &str,
    source: &str,
    rows: &[Vec<String>],
    target: &Target,
    layout: Option<Layout>,
) -> Result<Outcome, String> {
    let h = csv::header(rows).ok_or_else(|| format!("{file}: not an OFX, QFX or CSV statement"))?;
    if let Some((order, items)) = walmart::order_file(rows) {
        return walmart::import_order(db, file, source, &order, &items).map(Outcome::Done);
    }
    if let Some(kind) = walmart::kind(&rows[h]) {
        return walmart::import(db, file, source, kind, &rows[h..]).map(Outcome::Done);
    }
    db.refresh()?;
    let card_export = csv::source(&rows[h]).map(|s| s.0);
    let format = match (card_export, layout.is_some()) {
        (Some(card), _) => format!("{card} export ({source}), known by its columns"),
        (None, true) => format!("{source}, with the columns you matched"),
        (None, false) => format!("{source}, with the columns matched for an earlier file"),
    };
    let Some(layout) = layout
        .or_else(|| self::layout(&db.conn, &rows[h]))
        .or_else(|| csv::known(&rows[h]))
    else {
        return Ok(Outcome::Setup);
    };
    if !layout.complete() {
        return Err(format!(
            "{file}: choose the date, description and amount columns"
        ));
    }
    let known = |id: &String| {
        db.conn
            .query_row("SELECT 1 FROM accounts WHERE account_id = ?1", [id], |_| {
                Ok(())
            })
            .optional()
            .ok()
            .flatten()
            .is_some()
    };
    // with no account chosen: one the file names, else the one these columns went to last
    // time, else the card a known export comes from
    let clues = std::iter::once(file.to_string())
        .chain(rows[..h].iter().map(|r| r.join(" ")))
        .collect::<Vec<_>>()
        .join(" ");
    let (account, new, how) = match target {
        Target::Auto => {
            if let Some(a) = named_in(&db.conn, &clues) {
                (a, None, "its name is in the file's name or title")
            } else if let Some(a) = layout.account.clone().filter(known) {
                (a, None, "files with these columns went there before")
            } else {
                match of_card(&db.conn, &rows[h]) {
                    Some((a, None)) => (a, None, "it is named after the card of this export"),
                    Some((a, new)) => (a, new, "a new account for the card of this export"),
                    None => return Ok(Outcome::Setup),
                }
            }
        }
        Target::Account(id) => (id.clone(), None, "chosen for the file"),
        Target::Named(n) => (
            account_named(&db.conn, n).ok_or_else(|| {
                format!("{file}: no account named {n}; add its first CSV file on the Import page of girfan web")
            })?,
            None,
            "given by name",
        ),
        Target::New { name, card } => (
            account_id(name),
            Some((name.trim().to_string(), *card)),
            "a new account, made for the file",
        ),
    };
    let (txns, skipped) = csv::read(&rows[h + 1..], &layout);
    if txns.is_empty() {
        return Err(format!("{file}: no transactions found with these columns"));
    }
    let key = csv::key(&rows[h]);
    let check = Check {
        format,
        account: how.to_string(),
        skipped_count: skipped.len(),
        skipped: skipped.iter().take(20).cloned().collect(),
        ..Check::default()
    };
    let kept = Layout {
        account: Some(account.clone()),
        ..layout
    };
    add_rows(db, file, &account, new, "CSV", check, &txns, |c| {
        c.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, serde_json::to_string(&kept).expect("JSON")],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    })
    .map(Outcome::Done)
}

/// The account TARGET names for FILE, with its name and kind when it is to be made, and how it
/// was found; None for Target::Auto.
#[allow(clippy::type_complexity)]
fn given(
    c: &Connection,
    file: &str,
    target: &Target,
) -> Result<Option<(String, Option<(String, bool)>, &'static str)>, String> {
    Ok(Some(match target {
        Target::Auto => return Ok(None),
        Target::Account(id) => (id.clone(), None, "chosen for the file"),
        Target::Named(n) => (
            account_named(c, n).ok_or_else(|| format!("{file}: no account named {n}"))?,
            None,
            "given by name",
        ),
        Target::New { name, card } => (
            account_id(name),
            Some((name.trim().to_string(), *card)),
            "a new account, made for the file",
        ),
    }))
}

/// Whether ACCOUNT, or NEW when it is to be made, is a credit card.
fn is_card(c: &Connection, account: &str, new: &Option<(String, bool)>) -> bool {
    match new {
        Some((_, card)) => *card,
        None => crate::report::is_debt(
            c.query_row(
                "SELECT type FROM accounts WHERE account_id = ?1",
                [account],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .as_deref(),
        ),
    }
}

/// The lines of PART of ST (None: all of it) for a card (CARD) or a bank account, and whether
/// they add up to its balances. Unless CHECKED, amounts marked only by their sign are read
/// the other way round when only that adds up (a bank that prints money out as positive);
/// amounts under a Deposits or Withdrawals column are not. Also says whether they were.
fn pdf_rows(
    st: &pdf::Statement,
    part: Option<usize>,
    card: bool,
    checked: Option<&Checked>,
) -> (Vec<Row>, Option<(bool, f64)>, bool) {
    let txns = pdf::rows(st, part, card, checked.is_some_and(|c| c.flip));
    let sum = pdf::balanced(st, part, &txns, card);
    if checked.is_none() && sum.is_some_and(|(ok, _)| !ok) {
        let other = pdf::rows(st, part, !card, false);
        if let Some(s) = pdf::balanced(st, part, &other, card).filter(|(ok, _)| *ok) {
            return (other, Some(s), true);
        }
    }
    (txns, sum, false)
}

/// A PDF statement. It goes in by itself when its lines add up to its opening and closing
/// balances, or, when it shows none, after a PDF statement of the same account went in;
/// otherwise the Import page shows what girfan read, for checking. CHECKED is what that check
/// settled. A statement that holds several accounts goes to several (see held_statement()).
pub fn pdf_statement(
    db: &mut Database,
    file: &str,
    data: &[u8],
    target: &Target,
    checked: Option<&Checked>,
) -> Result<Outcome, String> {
    let text = pdf::text(data).map_err(|e| format!("{file}: {e}"))?;
    let st = pdf::read(&text, chrono::Local::now().date_naive());
    // a statement without lines goes in only when its balances show nothing happened
    if st.lines.is_empty()
        && st.held.is_empty()
        && !pdf::balanced(&st, None, &[], st.card).is_some_and(|(ok, _)| ok)
    {
        return Err(format!(
            "{file}: no transaction lines found (a date, a description and an amount on one line)"
        ));
    }
    db.refresh()?;
    if !st.held.is_empty() {
        return held_statement(db, file, &st, checked);
    }
    let clues = std::iter::once(file)
        .chain(text.lines().take(40))
        .collect::<Vec<_>>()
        .join(" ");
    let (account, new, how) = match given(&db.conn, file, target)? {
        Some(chosen) => chosen,
        None => {
            if let Some(a) = named_in(&db.conn, &clues) {
                (a, None, "its name is in the file's name or first lines")
            } else if let Some(a) = st.digits.as_deref().and_then(|d| with_digits(&db.conn, d)) {
                (a, None, "its last digits are the statement's")
            } else {
                return Ok(Outcome::Setup);
            }
        }
    };
    let card = is_card(&db.conn, &account, &new);
    let before = db
        .conn
        .query_row(
            "SELECT 1 FROM settings WHERE key = ?1",
            [format!("pdf:{account}")],
            |_| Ok(()),
        )
        .is_ok();
    let (txns, sum, turned) = pdf_rows(&st, None, card, checked);
    let format = match (sum, checked) {
        (Some((true, _)), _) if turned => {
            "PDF statement; its lines add up to its opening and closing balances, with the signs \
             of its amounts read the other way round"
                .to_string()
        }
        (Some((true, _)), _) => {
            "PDF statement; its lines add up to its opening and closing balances".to_string()
        }
        (_, Some(_)) => "PDF statement, read as you checked it".to_string(),
        (None, None) if before => {
            "PDF statement, read as the account's earlier PDF statements".to_string()
        }
        _ => return Ok(Outcome::Setup),
    };
    let mut check = Check {
        format,
        account: how.to_string(),
        skipped_count: st.skipped.len(),
        skipped: st.skipped.iter().take(20).cloned().collect(),
        ..Check::default()
    };
    match sum {
        Some((false, miss)) => check.warnings.push(format!(
            "Its lines do not add up to the statement's opening and closing balances: {} apart.",
            money(Some(miss.abs()), false)
        )),
        None => check.warnings.push(
            "The statement shows no opening and closing balances to check its lines against."
                .into(),
        ),
        _ => {}
    }
    if !st.others.is_empty() {
        check.warnings.push(format!(
            "The statement also names the account{} ending in {}; girfan read all its lines into one account.",
            if st.others.len() == 1 { "" } else { "s" },
            st.others.join(", ")
        ));
    }
    let digits = st.digits.clone();
    add_rows(db, file, &account, new, "PDF", check, &txns, |c| {
        let e = |e: rusqlite::Error| e.to_string();
        c.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, '1')",
            [format!("pdf:{account}")],
        )
        .map_err(e)?;
        // the last digits find the account's next statements
        if let Some(d) = &digits {
            c.execute(
                "UPDATE accounts SET mask = ?2 WHERE account_id = ?1 AND mask IS NULL",
                params![account, d],
            )
            .map_err(e)?;
        }
        Ok(())
    })
    .map(Outcome::Done)
}

/// A PDF statement ST, read from FILE, that holds several accounts (a credit union's savings
/// and checking). Each goes to its own account: the one CHECKED chose for it on the Import
/// page, or the one it went to from an earlier statement. It goes in by itself when girfan
/// knows each account and the lines of each add up to its balances; otherwise the Import page
/// shows what girfan read and asks.
fn held_statement(
    db: &mut Database,
    file: &str,
    st: &pdf::Statement,
    checked: Option<&Checked>,
) -> Result<Outcome, String> {
    // an account of the statement is known by the statement's digits and its id in it
    let key = |h: &pdf::Held| st.digits.as_ref().map(|d| format!("pdf_held:{d}:{}", h.id));
    let mut each = vec![];
    for (i, h) in st.held.iter().enumerate() {
        let chosen = match checked.and_then(|c| c.held.get(i)) {
            Some(t) => given(&db.conn, file, t)?,
            None => None,
        };
        let earlier = || {
            let k = key(h)?;
            db.conn
                .query_row(
                    "SELECT a.account_id FROM settings s JOIN accounts a ON a.account_id = s.value \
                     WHERE s.key = ?1",
                    [k],
                    |r| r.get::<_, String>(0),
                )
                .ok()
        };
        let (account, new, how) = match chosen
            .or_else(|| earlier().map(|a| (a, None, "the account's earlier statements went there")))
        {
            Some(found) => found,
            None => return Ok(Outcome::Setup),
        };
        let card = is_card(&db.conn, &account, &new);
        let (txns, sum, turned) = pdf_rows(st, Some(i), card, checked);
        if checked.is_none() && !sum.is_some_and(|(ok, _)| ok) {
            return Ok(Outcome::Setup);
        }
        each.push((h, account, new, how, txns, sum, turned));
    }
    let mut out = vec![];
    for (i, (h, account, new, how, txns, sum, turned)) in each.into_iter().enumerate() {
        let of = format!(
            "PDF statement, account {} of the {} it holds",
            i + 1,
            st.held.len()
        );
        let format = match sum {
            Some((true, _)) if turned => format!(
                "{of}; its lines add up to its opening and closing balances, with the signs of its \
                 amounts read the other way round"
            ),
            Some((true, _)) => {
                format!("{of}; its lines add up to its opening and closing balances")
            }
            _ => format!("{of}, read as you checked it"),
        };
        let mut check = Check {
            format,
            account: how.to_string(),
            skipped_count: st.skipped.len(),
            skipped: st.skipped.iter().take(20).cloned().collect(),
            ..Check::default()
        };
        if let Some((false, miss)) = sum {
            check.warnings.push(format!(
                "Its lines do not add up to its opening and closing balances: {} apart.",
                money(Some(miss.abs()), false)
            ));
        }
        let remember = key(h);
        out.push(add_rows(
            db,
            file,
            &account,
            new,
            "PDF",
            check,
            &txns,
            |c| {
                let e = |e: rusqlite::Error| e.to_string();
                c.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, '1')",
                    [format!("pdf:{account}")],
                )
                .map_err(e)?;
                // the next statements' part for this account goes to it by itself
                if let Some(k) = &remember {
                    c.execute(
                        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                        params![k, account],
                    )
                    .map_err(e)?;
                }
                Ok(())
            },
        )?);
    }
    Ok(Outcome::Done(out.join("\n")))
}

/// The one account whose last digits are DIGITS.
fn with_digits(c: &Connection, digits: &str) -> Option<String> {
    let mut st = c
        .prepare("SELECT account_id FROM accounts WHERE mask = ?1 LIMIT 2")
        .ok()?;
    let ids: Vec<String> = st
        .query_map([digits], |r| r.get(0))
        .ok()?
        .flatten()
        .collect();
    match &ids[..] {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// Adds TXNS, the transactions of FILE (a KIND file), to ACCOUNT, made first when NEW, with
/// CHECK, what girfan found in the file; THEN runs last, in the same write.
#[allow(clippy::too_many_arguments)]
fn add_rows(
    db: &mut Database,
    file: &str,
    account: &str,
    new: Option<(String, bool)>,
    kind: &str,
    mut check: Check,
    txns: &[Row],
    then: impl FnOnce(&Connection) -> Result<(), String>,
) -> Result<String, String> {
    db.write(|c| {
        let e = |e: rusqlite::Error| e.to_string();
        if let Some((name, card)) = &new {
            c.execute(
                "INSERT OR IGNORE INTO accounts (account_id, institution, name, type, updated) VALUES (?1, ?2, ?2, ?3, ?4)",
                params![account, name, if *card { "credit" } else { "depository" }, now()],
            )
            .map_err(e)?;
        }
        let (shown, card): (String, bool) = c
            .query_row(
                "SELECT COALESCE(name, ''), type = 'credit' FROM accounts WHERE account_id = ?1",
                [account],
                |r| Ok((r.get(0)?, r.get::<_, Option<bool>>(1)?.unwrap_or(false))),
            )
            .map_err(|_| format!("{file}: that account is gone"))?;
        let latest: Option<String> = c
            .query_row(
                "SELECT MAX(date) FROM transactions WHERE account_id = ?1",
                [account],
                |r| r.get(0),
            )
            .map_err(e)?;
        let dates: Vec<&str> = txns.iter().map(|t| t.date.as_str()).collect();
        check.warnings.extend(warnings(&dates));

        // the bank's id where the file has one; otherwise date, amount and description, where
        // the same three twice in one file are two transactions
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut added = 0;
        let mut ids = vec![];
        for t in txns {
            let id = match &t.id {
                Some(own) => format!("csv:{}", digest(&format!("{account}|id|{own}"), 20)),
                None => {
                    let same = format!("{account}|{}|{:.2}|{}", t.date, t.amount, t.description);
                    let n = seen.entry(same.clone()).or_insert(0);
                    *n += 1;
                    format!("csv:{}", digest(&format!("{same}|{}", *n - 1), 20))
                }
            };
            // a card's own "Payment" type (some cards' payment lines do not say so in words)
            let paid = card
                && t.amount < 0.0
                && t.kind
                    .as_deref()
                    .is_some_and(|k| k.to_lowercase().contains("payment"));
            let rule = if paid {
                Some(("LOAN_PAYMENTS", CARD_PAYMENT))
            } else {
                classify(&t.description, t.amount, card)
            };
            let (cat, detail) = match rule {
                Some((cat, detail)) => (Some(cat), Some(detail)),
                None => (t.category.as_deref().and_then(category), None),
            };
            added += c
                .execute(
                    "INSERT OR IGNORE INTO transactions (transaction_id, account_id, date, name, merchant, amount, \
                     category, detail, pending, source_category) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?7)",
                    params![id, account, t.date, t.description, t.merchant, t.amount, cat, detail],
                )
                .map_err(e)?;
            if t.amount > 0.0 {
                check.money_out += t.amount;
            } else {
                check.money_in -= t.amount;
            }
            ids.push(format!("t:{id}"));
        }

        // the balance on the newest line, unless an older statement than one already read
        let newest = txns.iter().map(|t| t.date.as_str()).max().unwrap_or_default();
        let oldest_first = txns
            .first()
            .zip(txns.last())
            .is_none_or(|(a, b)| a.date <= b.date);
        let mut on_newest = txns.iter().filter(|t| t.date == newest);
        let last = if oldest_first { on_newest.next_back() } else { on_newest.next() };
        if let Some(b) = last.and_then(|t| t.balance)
            && latest.as_deref().is_none_or(|l| newest >= l)
        {
            c.execute(
                "UPDATE accounts SET current = ?2, updated = ?3 WHERE account_id = ?1",
                params![account, b, now()],
            )
            .map_err(e)?;
        }

        record(c, file, account, kind, &dates, &ids, added, &check)?;
        crate::category::apply(c).map_err(e)?;
        then(c)?;
        Ok(check.message(&format!(
            "{shown}: {added} new of {} transactions in {file}",
            txns.len()
        )))
    })
}

/// The id of the account girfan makes for NAME (on the Import page, or from an accounts file).
pub fn account_id(name: &str) -> String {
    format!("csv:{}", digest(&name.trim().to_lowercase(), 16))
}

/// Whether the accounts file GIRFAN_ACCOUNTS names, if any, lists NAME.
pub fn in_accounts_file(name: &str) -> bool {
    std::env::var_os("GIRFAN_ACCOUNTS")
        .and_then(|p| fs::read_to_string(p).ok())
        .is_some_and(|text| {
            csv::rows(&text).iter().skip(1).any(|r| {
                r.first()
                    .is_some_and(|n| n.trim().eq_ignore_ascii_case(name.trim()))
            })
        })
}

/// What girfan does when it starts and when a page opens: the accounts of the file
/// GIRFAN_ACCOUNTS names, when there is one, then the inbox.
pub fn refresh(ctx: &Ctx, db: &mut Database) -> Vec<String> {
    let file = std::env::var_os("GIRFAN_ACCOUNTS").filter(|p| Path::new(p).is_file());
    let mut out = file
        .map(|f| accounts_file(Some(&ctx.dir.join("inbox")), db, Path::new(&f)))
        .unwrap_or_default();
    out.extend(inbox(ctx, db));
    // categories as the rules say, also for transactions imported before a rule was there
    if crate::category::changes(&db.conn).is_ok_and(|c| !c.is_empty())
        && let Err(e) = db.write(|c| crate::category::apply(c).map_err(|e| e.to_string()))
    {
        out.push(e);
    }
    // and Walmart items' categories, also after girfan's words for them change
    if crate::walmart::changes(&db.conn).is_ok_and(|c| !c.is_empty())
        && let Err(e) = db.write(|c| crate::walmart::apply(c).map_err(|e| e.to_string()))
    {
        out.push(e);
    }
    out
}

/// Sets up the accounts listed in FILE, a CSV file with a header and lines of "account,kind",
/// kind "card" or "bank": each is added when missing, and gets a folder in INBOX, if given.
pub fn accounts_file(inbox: Option<&Path>, db: &mut Database, file: &Path) -> Vec<String> {
    let text = match fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) => return vec![format!("{}: {e}", file.display())],
    };
    let wanted: Vec<(String, &str)> = csv::rows(&text)
        .iter()
        .skip(1)
        .filter_map(|r| {
            let name = r.first()?.trim();
            let kind = r
                .get(1)
                .map(|k| k.trim().to_lowercase())
                .unwrap_or_default();
            (!name.is_empty() && !name.contains('/')).then(|| {
                let kind = if kind == "card" {
                    "credit"
                } else {
                    "depository"
                };
                (name.to_string(), kind)
            })
        })
        .collect();
    if let Some(inbox) = inbox {
        for (name, _) in &wanted {
            let _ = fs::create_dir_all(inbox.join(name));
        }
    }
    let new: Vec<&(String, &str)> = wanted
        .iter()
        .filter(|(name, kind)| {
            let have: Option<String> = db
                .conn
                .query_row(
                    "SELECT type FROM accounts WHERE account_id = ?1",
                    [account_id(name)],
                    |r| r.get(0),
                )
                .ok();
            have.as_deref() != Some(*kind)
        })
        .collect();
    if new.is_empty() {
        return vec![];
    }
    let saved = db.write(|c| {
        for (name, kind) in &new {
            c.execute(
                "INSERT INTO accounts (account_id, institution, name, type, updated) VALUES (?1, ?2, ?2, ?3, ?4) \
                 ON CONFLICT (account_id) DO UPDATE SET type = excluded.type",
                params![account_id(name), name, kind, now()],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    match saved {
        Ok(()) => vec![format!(
            "{} account{} set up from {}",
            new.len(),
            if new.len() == 1 { "" } else { "s" },
            file.display()
        )],
        Err(e) => vec![e],
    }
}

/// Imports the files in the inbox folder, then deletes them. CSV files go in a folder named
/// after their account, or straight in the inbox when their layout knows the account. Files
/// that cannot be read stay, and a line says why.
pub fn inbox(ctx: &Ctx, db: &mut Database) -> Vec<String> {
    let dir = ctx.dir.join("inbox");
    let _ = fs::create_dir_all(&dir);
    let mut files = vec![];
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            let folder = entry.file_name().to_string_lossy().into_owned();
            for f in fs::read_dir(&path).into_iter().flatten().flatten() {
                if f.path().is_file() {
                    files.push((f.path(), Some(folder.clone())));
                }
            }
        } else if path.is_file() {
            files.push((path, None));
        }
    }
    files.sort();
    let mut out = vec![];
    let since = last_import(&db.conn);
    for (path, folder) in files {
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if file.starts_with('.') {
            continue;
        }
        let target = match &folder {
            None => Target::Auto,
            Some(f) => match account_named(&db.conn, f) {
                Some(id) => Target::Account(id),
                None => {
                    out.push(format!(
                        "inbox/{f}/{file}: no account named {f}; name the folder after an account girfan shows"
                    ));
                    continue;
                }
            },
        };
        let result = fs::read(&path)
            .map_err(|e| format!("inbox: {file}: {e}"))
            .and_then(|data| statement(db, &file, &data, &target, None));
        match result {
            Ok(Outcome::Done(m)) => {
                let _ = fs::remove_file(&path);
                out.push(m);
            }
            Ok(Outcome::Setup) if file.to_lowercase().ends_with(".pdf") => out.push(format!(
                "inbox: {file}: add it on the Import page of girfan web, to check what girfan read in it and \
                 choose its account"
            )),
            Ok(Outcome::Setup) => out.push(format!(
                "inbox: {file}: girfan cannot tell its columns or its account; add it on the Import page of girfan \
                 web, or put it in the folder of its account"
            )),
            Err(e) => out.push(e),
        }
    }
    out.extend(
        gaps(db, since)
            .into_iter()
            .map(|(a, w)| format!("{a}: {w}")),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Secrets;
    use crate::store::tests::TempDir;

    const CARD_CSV: &str = "Trans. Date,Post Date,Description,Amount,Category,Notes\n\
        11/02/2026,11/03/2026,COFFEE PLACE,4.50,Restaurants\n\
        11/02/2026,11/03/2026,COFFEE PLACE,4.50,Restaurants\n\
        11/04/2026,11/04/2026,FUEL STOP,40.00,Gasoline\n\
        11/05/2026,11/05/2026,INTERNET PAYMENT - THANK YOU,-300.00,Payments and Credits\n";

    fn count(db: &Database, sql: &str) -> i64 {
        db.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn csv_needs_setup_once_then_imports_without_duplicates() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let file = CARD_CSV.as_bytes();
        let new = Target::New {
            name: "Disco Card".into(),
            card: true,
        };
        assert!(matches!(
            statement(&mut db, "a.csv", file, &new, None),
            Ok(Outcome::Setup)
        ));
        let rows = csv::rows(CARD_CSV);
        let layout = Layout::guess(&rows[0]);
        match statement(&mut db, "a.csv", file, &new, Some(layout)).unwrap() {
            Outcome::Done(m) => assert_eq!(m, "Disco Card: 4 new of 4 transactions in a.csv"),
            Outcome::Setup => panic!("set up"),
        }
        // the layout now knows the columns and the account
        match statement(&mut db, "b.csv", file, &Target::Auto, None).unwrap() {
            Outcome::Done(m) => assert_eq!(m, "Disco Card: 0 new of 4 transactions in b.csv"),
            Outcome::Setup => panic!("set up again"),
        }
        assert_eq!(count(&db, "SELECT COUNT(*) FROM transactions"), 4);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM imports"), 2);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM transactions WHERE category = 'FOOD_AND_DRINK'"
            ),
            2
        );
        let detail: String = db
            .conn
            .query_row(
                "SELECT detail FROM transactions WHERE amount < 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(detail, CARD_PAYMENT);
        assert!(matches!(
            statement(&mut db, "c.pdf", b"%PDF-1.7", &Target::Auto, None),
            Err(e) if e.contains("PDF")
        ));
    }

    #[test]
    fn all_data_can_be_deleted() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let csv = "Date,Description,Amount\n11/02/2026,ERASED-MARKER COFFEE,-4.50\n";
        statement(
            &mut db,
            "card.csv",
            csv.as_bytes(),
            &Target::New {
                name: "Card".into(),
                card: true,
            },
            Some(csv::Layout::guess(&csv::rows(csv)[0])),
        )
        .unwrap();
        db.write(|c| {
            c.execute_batch(
                "INSERT INTO settings VALUES ('theme', 'plum'), ('big_charge', '700');
                 INSERT INTO rules VALUES ('erased marker coffee', 'FOOD_AND_DRINK');
                 INSERT INTO orders (order_id, date, total) VALUES ('1', '2026-11-02', 9.0);
                 INSERT INTO order_items (item_key, order_id, name) VALUES ('i', '1', 'ERASED-MARKER TEA');
                 INSERT INTO item_categories VALUES ('ERASED-MARKER TEA', 'Food');",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(
            delete_all(&mut db),
            Ok(
                "Deleted all data: 1 account, 1 transaction, 1 imported file and 1 Walmart order."
                    .into()
            )
        );
        let tables: Vec<(String, i64)> = db
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name <> 'settings'")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|t| {
                let t = t.unwrap();
                let n = db
                    .conn
                    .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
                    .unwrap();
                (t, n)
            })
            .collect();
        assert!(
            tables.len() >= 9 && tables.iter().all(|(_, n)| *n == 0),
            "{tables:?}"
        );
        let kept: Vec<String> = db
            .conn
            .prepare("SELECT key FROM settings ORDER BY key")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(kept, ["big_charge", "theme"]);
        // nothing deleted is left in the database that is saved
        let saved = db.conn.serialize("main").unwrap();
        assert!(!saved.windows(13).any(|w| w == b"ERASED-MARKER"));
        // and the saved file reads back empty
        let again = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let n: i64 = again
            .conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn known_exports_and_accounts_from_a_file() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let file = t.0.join("accounts.csv");
        fs::write(
            &file,
            "account,kind\nCard A,card\nBank B Checking,bank\nbad/name,bank\n",
        )
        .unwrap();
        assert_eq!(
            accounts_file(Some(&ctx.dir.join("inbox")), &mut db, &file),
            vec![format!("2 accounts set up from {}", file.display())]
        );
        assert!(accounts_file(Some(&ctx.dir.join("inbox")), &mut db, &file).is_empty()); // nothing new, nothing saved
        assert!(ctx.dir.join("inbox/Bank B Checking").is_dir());
        let kind: String = db
            .conn
            .query_row("SELECT type FROM accounts WHERE name = 'Card A'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(kind, "credit");

        // a known export needs no setup: into the folder's account straight from the inbox
        let known = "Trans. Date,Post Date,Description,Amount,Category\n11/02/2026,11/03/2026,COFFEE,4.50,Restaurants\n";
        fs::write(ctx.dir.join("inbox/Card A/x.csv"), known).unwrap();
        assert_eq!(
            inbox(&ctx, &mut db),
            vec!["Card A: 1 new of 1 transactions in x.csv"]
        );
    }

    #[test]
    fn accounts_are_found_from_the_file() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let file = t.0.join("accounts.csv");
        fs::write(
            &file,
            "account,kind\nAmex,card\nAmex Business,card\nTravel Checking,bank\nChecking,bank\n",
        )
        .unwrap();
        accounts_file(Some(&ctx.dir.join("inbox")), &mut db, &file);
        let run = |db: &mut Database, file: &str, text: &str| match statement(
            db,
            file,
            text.as_bytes(),
            &Target::Auto,
            None,
        )
        .unwrap()
        {
            Outcome::Done(m) => m,
            Outcome::Setup => "asks".into(),
        };

        // a card's known export, and no account named after the card: a new account for it
        let apple = "Transaction Date,Clearing Date,Description,Merchant,Category,Type,Amount (USD),Purchased By\n\
                     11/02/2026,11/03/2026,COFFEE 12,Coffee Place,Restaurants,Purchase,4.50,Someone\n";
        assert_eq!(
            run(&mut db, "export.csv", apple),
            "Apple Card: 1 new of 1 transactions in export.csv"
        );

        // two accounts named after the card: girfan asks, unless the file's name names one
        let amex = "Date,Description,Card Member,Account #,Amount,Extended Details,Appears On Your Statement As,\
                    Address,City/State,Zip Code,Country,Reference,Category\n\
                    11/05/2026,MOBILE PAYMENT - THANK YOU,A MEMBER,-11111,-50.00,,,,,,,'000000000009',\n";
        assert_eq!(run(&mut db, "activity.csv", amex), "asks");
        assert_eq!(
            run(&mut db, "Amex Business activity.csv", amex),
            "Amex Business: 1 new of 1 transactions in Amex Business activity.csv"
        );

        // a title above the columns names the account; of two names in it, the longer
        let titled = "Travel Checking Transactions Jan 01 2026 - Dec 06 2026\n\
                      Trans. Date,Post Date,Description,Amount,Category\n\
                      11/04/2026,11/04/2026,CORNER MARKET,25.00,Groceries\n";
        assert_eq!(
            run(&mut db, "download.csv", titled),
            "Travel Checking: 1 new of 1 transactions in download.csv"
        );
    }

    #[test]
    fn a_statement_that_holds_several_accounts() {
        use crate::pdf::tests::{OLD_UNION_TEXT, UNION_TEXT, sample_pdf};
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let (oct, sep) = (sample_pdf(UNION_TEXT), sample_pdf(OLD_UNION_TEXT));
        let done = |o: Result<Outcome, String>| match o.unwrap() {
            Outcome::Done(m) => m,
            Outcome::Setup => panic!("set up"),
        };
        let lines = |db: &Database, name: &str| {
            count(
                db,
                &format!(
                    "SELECT COUNT(*) FROM transactions t JOIN accounts a USING (account_id) WHERE a.name = '{name}'"
                ),
            )
        };

        // girfan knows neither account yet, and one account chosen for the file is not enough
        let o = pdf_statement(&mut db, "oct.pdf", &oct, &Target::Auto, None).unwrap();
        assert!(matches!(o, Outcome::Setup));
        let checking = Target::New {
            name: "Checking".into(),
            card: false,
        };
        let o = pdf_statement(&mut db, "oct.pdf", &oct, &checking, None).unwrap();
        assert!(matches!(o, Outcome::Setup));

        // checked on the Import page: each account of the statement goes to its own
        let checked = Checked {
            flip: false,
            held: vec![
                Target::New {
                    name: "Savings".into(),
                    card: false,
                },
                checking,
            ],
        };
        let m = done(pdf_statement(
            &mut db,
            "oct.pdf",
            &oct,
            &Target::Auto,
            Some(&checked),
        ));
        assert_eq!(
            m,
            "Savings: 2 new of 2 transactions in oct.pdf\nChecking: 4 new of 4 transactions in oct.pdf"
        );
        assert_eq!((lines(&db, "Savings"), lines(&db, "Checking")), (2, 4));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM imports"), 2);

        // the next statement, in the older layout, goes to the same accounts by itself
        let m = done(statement(&mut db, "sep.pdf", &sep, &Target::Auto, None));
        assert_eq!(
            m,
            "Savings: 2 new of 2 transactions in sep.pdf\nChecking: 3 new of 3 transactions in sep.pdf"
        );
        let notes: String = db
            .conn
            .query_row(
                "SELECT notes FROM imports WHERE file = 'sep.pdf' ORDER BY id LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let check: Check = serde_json::from_str(&notes).unwrap();
        assert_eq!(check.account, "the account's earlier statements went there");
        assert!(
            check
                .format
                .starts_with("PDF statement, account 1 of the 2 it holds; its lines add up"),
            "{}",
            check.format
        );
        // the dividend is income; the transfers between the two are neither spending nor income
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM transactions WHERE category = 'TRANSFER_OUT' OR category = 'TRANSFER_IN'"
            ),
            4
        );

        // a deleted account is forgotten: its part of the next statement asks again
        delete_account(&mut db, &account_id("Savings")).unwrap();
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM settings WHERE key LIKE 'pdf_held:%'"
            ),
            1
        );
        let o = pdf_statement(&mut db, "sep.pdf", &sep, &Target::Auto, None).unwrap();
        assert!(matches!(o, Outcome::Setup));
    }

    #[test]
    fn pdf_statements() {
        use crate::pdf::tests::{BANK_TEXT, CARD_TEXT, sample_pdf};
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let (card, bank) = (sample_pdf(CARD_TEXT), sample_pdf(BANK_TEXT));
        let done = |o: Result<Outcome, String>| match o.unwrap() {
            Outcome::Done(m) => m,
            Outcome::Setup => panic!("set up"),
        };

        // no account has its last digits yet: girfan asks
        let o = pdf_statement(&mut db, "nov.pdf", &card, &Target::Auto, None).unwrap();
        assert!(matches!(o, Outcome::Setup));
        // checked on the Import page, into a new card account
        let new = Target::New {
            name: "Travel Card".into(),
            card: true,
        };
        let m = done(pdf_statement(
            &mut db,
            "nov.pdf",
            &card,
            &new,
            Some(&Checked::default()),
        ));
        assert_eq!(m, "Travel Card: 5 new of 5 transactions in nov.pdf");
        let (mask, out, came): (String, f64, f64) = db
            .conn
            .query_row(
                "SELECT a.mask, SUM(MAX(t.amount, 0)), -SUM(MIN(t.amount, 0)) FROM accounts a \
                 JOIN transactions t ON t.account_id = a.account_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((mask.as_str(), out, came), ("4321", 310.4, 525.0));
        assert_eq!(
            count(
                &db,
                &format!("SELECT COUNT(*) FROM transactions WHERE detail = '{CARD_PAYMENT}'")
            ),
            1
        );

        // the next file of the account is found by its digits, and adds up: in by itself
        let m = done(statement(&mut db, "again.pdf", &card, &Target::Auto, None));
        assert_eq!(m, "Travel Card: 0 new of 5 transactions in again.pdf");
        let notes: String = db
            .conn
            .query_row(
                "SELECT notes FROM imports WHERE file = 'again.pdf'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let check: Check = serde_json::from_str(&notes).unwrap();
        assert_eq!(check.account, "its last digits are the statement's");
        assert!(
            check
                .format
                .contains("add up to its opening and closing balances")
        );

        // a bank statement into a card account does not add up: girfan asks again
        let id = account_id("Travel Card");
        let o = pdf_statement(&mut db, "bank.pdf", &bank, &Target::Account(id), None).unwrap();
        assert!(matches!(o, Outcome::Setup));
        assert!(
            statement(&mut db, "x.pdf", b"%PDF-1.4 broken", &Target::Auto, None)
                .is_err_and(|e| e.starts_with("x.pdf: "))
        );

        // a bank that prints money out as positive: its balances tell
        let plus_out = sample_pdf(
            "Sample Savings Bank          Account number: 5555\n\
             Opening balance               $500.00\n\
             Closing balance               $560.00\n\n\
             Date          Description                       Amount\n\
             11/01/2026    INTEREST PAID                     -10.00\n\
             11/03/2026    TRANSFER FROM CHECKING           -100.00\n\
             11/09/2026    SERVICE CHARGE                     50.00\n",
        );
        let savings = Target::New {
            name: "Savings".into(),
            card: false,
        };
        let m = done(pdf_statement(&mut db, "s.pdf", &plus_out, &savings, None));
        assert_eq!(m, "Savings: 3 new of 3 transactions in s.pdf");
        delete_account(&mut db, &account_id("Travel Card")).unwrap();
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM settings WHERE key LIKE 'pdf:%'"),
            1
        );
        assert_eq!(
            count(
                &db,
                "SELECT CAST(SUM(amount) AS INTEGER) FROM transactions WHERE name = 'SERVICE CHARGE'"
            ),
            50
        );
    }

    #[test]
    fn gaps_are_said_once_the_files_are_in() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let card = Target::New {
            name: "Card A".into(),
            card: true,
        };
        let file = |db: &mut Database, name: &str, date: &str| {
            let text = format!(
                "Trans. Date,Post Date,Description,Amount,Category\n{date},{date},{name},5.00,Shopping\n"
            );
            statement(db, name, text.as_bytes(), &card, None).unwrap();
        };
        // a file weeks after the other: a gap
        file(&mut db, "sep", "09/10/2026");
        let since = last_import(&db.conn);
        file(&mut db, "nov", "11/20/2026");
        let gap =
            "Nothing between Sep 10, 2026 and Nov 20, 2026; a file for those weeks may be missing.";
        assert_eq!(
            gaps(&mut db, since),
            [("Card A".to_string(), gap.to_string())]
        );
        // the files of those weeks, newer first, in one import: no gap is said, and the one
        // kept with the earlier file is gone
        let since = last_import(&db.conn);
        file(&mut db, "oct", "10/20/2026");
        file(&mut db, "sep2", "09/20/2026");
        assert!(gaps(&mut db, since).is_empty());
        let notes: Vec<String> = db
            .conn
            .prepare("SELECT notes FROM imports")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(notes.iter().all(|n| !n.contains(GAP)), "{notes:?}");
    }

    #[test]
    fn files_are_checked_and_can_be_deleted() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let card = Target::New {
            name: "Card A".into(),
            card: true,
        };
        let head = "Trans. Date,Post Date,Description,Amount,Category\n";
        let run = |db: &mut Database, file: &str, text: &str| match statement(
            db,
            file,
            text.as_bytes(),
            &card,
            None,
        )
        .unwrap()
        {
            Outcome::Done(m) => m,
            Outcome::Setup => panic!("set up"),
        };
        let line = |d: &str, what: &str, v: f64| format!("{d},{d},{what},{v:.2},Shopping\n");
        let a = format!(
            "{head}{}{}{}Total,,,32.50,\n",
            line("11/02/2026", "ONE", 10.0),
            line("11/03/2026", "TWO", 12.5),
            line("11/04/2026", "THREE", 10.0)
        );
        assert_eq!(
            run(&mut db, "a.csv", &a),
            "Card A: 3 new of 3 transactions in a.csv\n1 line could not be read; see the file's check on the Import page."
        );
        let b = format!(
            "{head}{}{}{}",
            line("11/03/2026", "TWO", 12.5),
            line("11/04/2026", "THREE", 10.0),
            line("11/06/2026", "FOUR", 7.0)
        );
        assert_eq!(
            run(&mut db, "b.csv", &b),
            "Card A: 1 new of 3 transactions in b.csv"
        );
        // a file weeks after the others: a gap, said once the files are in
        let since = last_import(&db.conn);
        let c = format!("{head}{}", line("01/20/2027", "LATER", 5.0));
        let m = run(&mut db, "c.csv", &c);
        assert!(
            m.starts_with("Card A: 1 new of 1 transactions in c.csv") && !m.contains("Nothing"),
            "{m}"
        );
        let gap =
            "Nothing between Nov 6, 2026 and Jan 20, 2027; a file for those weeks may be missing.";
        assert_eq!(
            gaps(&mut db, since),
            [("Card A".to_string(), gap.to_string())]
        );

        let id = |db: &Database, file: &str| -> i64 {
            db.conn
                .query_row("SELECT id FROM imports WHERE file = ?1", [file], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        let check: Check = serde_json::from_str(
            &db.conn
                .query_row("SELECT notes FROM imports WHERE file = 'a.csv'", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            check.skipped,
            vec!["line 5: a date girfan cannot read: Total"]
        );
        assert_eq!((check.money_out, check.money_in), (32.5, 0.0));
        assert_eq!(check.account, "a new account, made for the file");

        // deleting a.csv takes out only the line no other file holds
        let (ia, ib) = (id(&db, "a.csv"), id(&db, "b.csv"));
        let gone = removal(&db.conn, ia).unwrap();
        assert_eq!((gone.transactions, gone.by_period), (1, false));
        assert_eq!(
            delete_import(&mut db, ia).unwrap(),
            "Deleted a.csv: 1 transaction taken out."
        );
        assert_eq!(count(&db, "SELECT COUNT(*) FROM transactions"), 4);
        delete_import(&mut db, ib).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM transactions"), 1);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM imports"), 1);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM import_rows"), 1);

        // a file imported before girfan kept its lines: its account's lines of its period
        db.write(|c| {
            c.execute_batch(
                "INSERT INTO imports (file, account_id, format, rows, added, first_date, last_date) \
                 VALUES ('old.csv', (SELECT account_id FROM accounts), 'CSV', 1, 1, '2026-10-01', '2026-10-31');
                 INSERT INTO transactions (transaction_id, account_id, date, name, amount) \
                 VALUES ('x1', (SELECT account_id FROM accounts), '2026-10-15', 'OLD', 3);",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        let old = id(&db, "old.csv");
        assert_eq!(
            (
                removal(&db.conn, old).unwrap().transactions,
                removal(&db.conn, old).unwrap().by_period
            ),
            (1, true)
        );
        delete_import(&mut db, old).unwrap();
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM transactions WHERE name = 'OLD'"),
            0
        );

        // Walmart's orders go with their file
        match statement(
            &mut db,
            "orders.csv",
            walmart::tests::ORDERS.as_bytes(),
            &Target::Auto,
            None,
        )
        .unwrap()
        {
            Outcome::Done(_) => {}
            Outcome::Setup => panic!("set up"),
        }
        let w = id(&db, "orders.csv");
        assert_eq!(removal(&db.conn, w).unwrap().orders, 1);
        delete_import(&mut db, w).unwrap();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM orders"), 0);

        // an account, with its transactions and files
        let acct: String = db
            .conn
            .query_row("SELECT account_id FROM accounts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            delete_account(&mut db, &acct).unwrap(),
            "Deleted Card A: 1 transaction and 1 file taken out."
        );
        assert_eq!(count(&db, "SELECT COUNT(*) FROM accounts"), 0);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM import_rows"), 0);
    }

    #[test]
    fn bank_rows_are_told_apart() {
        let k = |d: &str, a: f64| classify(d, a, false).map(|r| r.0);
        assert_eq!(k("PAYROLL SAMPLE EMPLOYER", -2000.0), Some("INCOME"));
        assert_eq!(k("TRANSFER TO SAVINGS", 300.0), Some("TRANSFER_OUT"));
        assert_eq!(k("ONLINE XFER FROM SAVINGS", -300.0), Some("TRANSFER_IN"));
        assert_eq!(k("CARD ONE ONLINE PAYMENT", 650.0), Some("LOAN_PAYMENTS"));
        assert_eq!(k("CITY WATER PAYMENT", 40.0), None); // a bill is spending
        assert_eq!(k("CORNER MARKET", 25.0), None);
        assert_eq!(classify("CORNER MARKET", -5.0, true), None); // a refund on a card
    }

    #[test]
    fn bank_ids_and_payment_types() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let card = |name: &str| Target::New {
            name: name.into(),
            card: true,
        };
        let run = |db: &mut Database, file: &str, text: &str, target: &Target| {
            let rows = csv::rows(text);
            let l = Layout::guess(&rows[csv::header(&rows).unwrap()]);
            match statement(db, file, text.as_bytes(), target, Some(l)).unwrap() {
                Outcome::Done(m) => m,
                Outcome::Setup => panic!("set up"),
            }
        };

        // a card export whose Reference column is the bank's id for each transaction
        let refs = "Date,Description,Card Member,Account #,Amount,Extended Details,Appears On Your Statement As,\
                    Address,City/State,Zip Code,Country,Reference,Category\n\
            11/02/2026,COFFEE PLACE,A MEMBER,-11111,4.50,,COFFEE PLACE,1 MAIN ST,\"ANYTOWN, ST\",00000,UNITED STATES,'000000000001',Restaurant-Restaurant\n\
            11/02/2026,COFFEE PLACE,A MEMBER,-11111,4.50,,COFFEE PLACE,1 MAIN ST,\"ANYTOWN, ST\",00000,UNITED STATES,'000000000002',Restaurant-Restaurant\n\
            11/05/2026,AUTOPAY PAYMENT - THANK YOU,A MEMBER,-11111,-100.00,,AUTOPAY,,,,,'000000000003',\n";
        let rows = csv::rows(refs);
        let l = Layout::guess(&rows[0]);
        assert_eq!(
            (l.date, l.description, l.amount, l.id, l.category, l.kind),
            (Some(0), Some(1), Some(4), Some(11), Some(12), None)
        );
        assert_eq!(
            run(&mut db, "a.csv", refs, &card("Card A")),
            "Card A: 3 new of 3 transactions in a.csv"
        );
        // the same transactions with reworded descriptions add nothing
        let reworded = refs.replace(",COFFEE PLACE,A MEMBER", ",COFFEE PLACE #12,A MEMBER");
        assert_eq!(
            run(&mut db, "a2.csv", &reworded, &card("Card A")),
            "Card A: 0 new of 3 transactions in a2.csv"
        );

        // a card export whose Type column marks payments, whatever the description says
        let types = "Transaction Date,Clearing Date,Description,Merchant,Category,Type,Amount (USD),Purchased By\n\
            11/02/2026,11/03/2026,COFFEE 12,Coffee Place,Restaurants,Purchase,4.50,Someone\n\
            11/05/2026,11/05/2026,ACH DEPOSIT INTERNET TRANSFER,Ach Deposit,Payment,Payment,-300.00,Someone\n";
        run(&mut db, "b.csv", types, &card("Card B"));
        let detail: String = db
            .conn
            .query_row(
                "SELECT detail FROM transactions WHERE amount = -300",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(detail, CARD_PAYMENT);
        // spending: 4.50 twice on card A and 4.50 on card B; both card payments left out
        let m = crate::report::months(
            &db.conn,
            chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
            1,
        )
        .unwrap();
        assert_eq!(m[0].1, 13.5);
    }

    #[test]
    fn the_inbox_imports_known_files_and_keeps_the_rest() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let dir = ctx.dir.join("inbox");
        fs::create_dir_all(dir.join("Nobody")).unwrap();
        fs::write(dir.join("card.ofx"), ofx::tests::CARD_OFX).unwrap();
        fs::write(dir.join("new.csv"), CARD_CSV).unwrap();
        fs::write(dir.join("Nobody/x.csv"), CARD_CSV).unwrap();
        let log = inbox(&ctx, &mut db);
        assert_eq!(log.len(), 3, "{log:?}");
        assert!(log.iter().any(|m| m.starts_with("Apple Card: 2 new")));
        assert!(!dir.join("card.ofx").exists());
        assert!(dir.join("new.csv").exists() && dir.join("Nobody/x.csv").exists());

        // after one file of the kind is set up, the inbox reads such files into the folder's account
        let rows = csv::rows(CARD_CSV);
        let new = Target::New {
            name: "Nobody".into(),
            card: true,
        };
        statement(
            &mut db,
            "first.csv",
            CARD_CSV.as_bytes(),
            &new,
            Some(Layout::guess(&rows[0])),
        )
        .unwrap();
        fs::write(
            dir.join("Nobody/x.csv"),
            CARD_CSV.replace("FUEL STOP", "FUEL TWO"),
        )
        .unwrap();
        let log = inbox(&ctx, &mut db);
        assert!(
            log.iter()
                .any(|m| m == "Nobody: 1 new of 4 transactions in x.csv"),
            "{log:?}"
        );
        assert!(!dir.join("Nobody/x.csv").exists());
    }
}
