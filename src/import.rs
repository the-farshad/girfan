//! Statement files into the database: OFX, QFX and QBO, and CSV once its layout is known. They
//! come from the Import page, the `import` command, or the inbox folder, and every import is
//! recorded.

use crate::csv::{self, Layout};
use crate::ofx;
use crate::report::CARD_PAYMENT;
use crate::store::{Ctx, Database};
use crate::util::{digest, now};
use crate::walmart;
use rusqlite::{Connection, OptionalExtension, params};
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

/// Adds a line to the import history: the file, its account, and how many transactions it
/// held (DATES, one per transaction) and added.
pub fn record(
    c: &Connection,
    file: &str,
    account: &str,
    format: &str,
    dates: &[&str],
    added: usize,
) -> Result<(), String> {
    c.execute(
        "INSERT INTO imports (imported, file, account_id, format, rows, added, first_date, last_date) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            now(),
            file,
            account,
            format,
            dates.len() as i64,
            added as i64,
            dates.iter().min(),
            dates.iter().max()
        ],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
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

fn account_named(c: &Connection, name: &str) -> Option<String> {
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
fn named_in(c: &Connection, clues: &str) -> Option<String> {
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
        return Err(format!("{file}: PDF statements cannot be read yet"));
    }
    let text = String::from_utf8_lossy(data);
    if text.trim_start().starts_with("OFXHEADER") || text.to_uppercase().contains("<OFX>") {
        let name = match target {
            Target::Named(n) | Target::New { name: n, .. } => Some(n.as_str()),
            _ => None,
        };
        let (shown, added, total) = ofx::import(db, file, &text, name)?;
        return Ok(Outcome::Done(format!(
            "{shown}: {added} new of {total} transactions in {file}"
        )));
    }

    let rows = csv::rows(&text);
    let h =
        csv::header(&rows).ok_or_else(|| format!("{file}: not an OFX, QFX or CSV statement"))?;
    if let Some(kind) = walmart::kind(&rows[h]) {
        return walmart::import(db, file, kind, &rows[h..]).map(Outcome::Done);
    }
    db.refresh()?;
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
    let (account, new) = match target {
        Target::Auto => match named_in(&db.conn, &clues)
            .or_else(|| layout.account.clone().filter(known))
            .map(|a| (a, None))
            .or_else(|| of_card(&db.conn, &rows[h]))
        {
            Some(found) => found,
            None => return Ok(Outcome::Setup),
        },
        Target::Account(id) => (id.clone(), None),
        Target::Named(n) => (
            account_named(&db.conn, n).ok_or_else(|| {
                format!("{file}: no account named {n}; add its first CSV file on the Import page of girfan web")
            })?,
            None,
        ),
        Target::New { name, card } => (account_id(name), Some((name.trim().to_string(), *card))),
    };
    let txns = csv::read(&rows[h + 1..], &layout);
    if txns.is_empty() {
        return Err(format!("{file}: no transactions found with these columns"));
    }
    let key = csv::key(&rows[h]);
    db.write(|c| {
        let e = |e: rusqlite::Error| e.to_string();
        if let Some((name, card)) = new {
            c.execute(
                "INSERT OR IGNORE INTO accounts (account_id, institution, name, type, updated) VALUES (?1, ?2, ?2, ?3, ?4)",
                params![account, name, if card { "credit" } else { "depository" }, now()],
            )
            .map_err(e)?;
        }
        let (shown, card): (String, bool) = c
            .query_row(
                "SELECT COALESCE(name, ''), type = 'credit' FROM accounts WHERE account_id = ?1",
                [&account],
                |r| Ok((r.get(0)?, r.get::<_, Option<bool>>(1)?.unwrap_or(false))),
            )
            .map_err(|_| format!("{file}: that account is gone"))?;
        let latest: Option<String> = c
            .query_row(
                "SELECT MAX(date) FROM transactions WHERE account_id = ?1",
                [&account],
                |r| r.get(0),
            )
            .map_err(e)?;

        // the bank's id where the file has one; otherwise date, amount and description, where
        // the same three twice in one file are two transactions
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut added = 0;
        for t in &txns {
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
                     category, detail, pending) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
                    params![id, account, t.date, t.description, t.merchant, t.amount, cat, detail],
                )
                .map_err(e)?;
        }

        // the balance on the newest line, unless an older statement than one already read
        let newest = txns.iter().map(|t| t.date.as_str()).max().unwrap_or_default();
        let oldest_first = txns[0].date <= txns[txns.len() - 1].date;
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

        let dates: Vec<&str> = txns.iter().map(|t| t.date.as_str()).collect();
        record(c, file, &account, "CSV", &dates, added)?;
        let kept = Layout {
            account: Some(account.clone()),
            ..layout
        };
        c.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            params![key, serde_json::to_string(&kept).expect("JSON")],
        )
        .map_err(e)?;
        Ok(Outcome::Done(format!(
            "{shown}: {added} new of {} transactions in {file}",
            txns.len()
        )))
    })
}

/// The id of the account girfan makes for NAME (on the Import page, or from an accounts file).
fn account_id(name: &str) -> String {
    format!("csv:{}", digest(&name.trim().to_lowercase(), 16))
}

/// What girfan does when it starts and when a page opens: the accounts of the file
/// GIRFAN_ACCOUNTS names, when there is one, then the inbox.
pub fn refresh(ctx: &Ctx, db: &mut Database) -> Vec<String> {
    let file = std::env::var_os("GIRFAN_ACCOUNTS").filter(|p| Path::new(p).is_file());
    let mut out = file
        .map(|f| accounts_file(ctx, db, Path::new(&f)))
        .unwrap_or_default();
    out.extend(inbox(ctx, db));
    out
}

/// Sets up the accounts listed in FILE, a CSV file with a header and lines of "account,kind",
/// kind "card" or "bank": each is added when missing, and gets its inbox folder.
pub fn accounts_file(ctx: &Ctx, db: &mut Database, file: &Path) -> Vec<String> {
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
    for (name, _) in &wanted {
        let _ = fs::create_dir_all(ctx.dir.join("inbox").join(name));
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
            Ok(Outcome::Setup) => out.push(format!(
                "inbox: {file}: girfan cannot tell its columns or its account; add it on the Import page of girfan \
                 web, or put it in the folder of its account"
            )),
            Err(e) => out.push(e),
        }
    }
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
            accounts_file(&ctx, &mut db, &file),
            vec![format!("2 accounts set up from {}", file.display())]
        );
        assert!(accounts_file(&ctx, &mut db, &file).is_empty()); // nothing new, nothing saved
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
        accounts_file(&ctx, &mut db, &file);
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
