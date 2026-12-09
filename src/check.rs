//! `girfan check`: how girfan reads statement files, without keeping them and without showing
//! what is in them.
//!
//! The files go into a database in memory that is never saved, as an import would put them.
//! The report says, for each file, what kind it is, the account it went to and why, how many
//! lines girfan read and why it left any out, how many months they cover, and, for a PDF
//! statement, whether its lines add up to its balances; across the files, how many Walmart
//! orders found the card charge that paid them. It shows no descriptions, names, amounts or
//! dates: what it quotes from a file has every letter and digit hidden (as x and 9), but for
//! the words statements use for columns and balances, and month names. The report can be
//! shared to get a file girfan misreads fixed.

use crate::import::{self, Check, Outcome, Target};
use crate::report as rp;
use crate::store::Database;
use crate::{csv, pdf, walmart};
use chrono::NaiveDate;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};

/// TEXT from a file, with every letter and digit hidden but for the words of columns and
/// balances, and month names.
fn hide(text: &str) -> String {
    pdf::layout(text)
}

/// girfan's own words with every digit hidden: for its messages, which may quote a date, an
/// amount or an account's last digits.
fn digits(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_digit() { '9' } else { c })
        .collect()
}

/// A line girfan left out, "line 12: why: what" (CSV) or "line 12: what (why)" (PDF), with
/// what the file holds hidden.
fn left_out(line: &str) -> String {
    let Some((n, rest)) = line
        .strip_prefix("line ")
        .and_then(|l| l.split_once(": "))
        .filter(|(n, _)| n.chars().all(|c| c.is_ascii_digit()))
    else {
        return hide(line);
    };
    let rest = match rest.rsplit_once(" (") {
        Some((what, why)) if why.ends_with(')') => format!("{} ({why}", hide(what)),
        _ => match rest.split_once(": ") {
            Some((why, what)) => format!("{why}: {}", hide(what)),
            None => rest.to_string(),
        },
    };
    format!("line {n}: {rest}")
}

/// A file's NAME with its letters and digits hidden, but for its extension.
fn file_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if (1..=4).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            format!("{}.{}", hide(stem), ext.to_lowercase())
        }
        _ => hide(name),
    }
}

/// "1 line" or "3 lines".
fn many(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// At most this many files in one check.
const MOST: usize = 2000;

/// The files of PATHS in the order given, each with the name of the folder it is in. A folder
/// stands for the files in it and in its folders, by name, as in the inbox, where a folder
/// named after an account holds that account's files (a file given, or right in a folder
/// given, is in none). Names starting with a dot, such as .git, are left out.
fn files(paths: &[PathBuf]) -> Result<Vec<(PathBuf, Option<String>)>, String> {
    fn walk(
        dir: &Path,
        top: bool,
        out: &mut Vec<(PathBuf, Option<String>)>,
    ) -> std::io::Result<()> {
        let mut inside: Vec<PathBuf> = fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect();
        inside.sort();
        for p in inside {
            if out.len() > MOST {
                break;
            }
            if p.is_dir() {
                walk(&p, false, out)?;
            } else if p.is_file() {
                let folder = dir
                    .file_name()
                    .filter(|_| !top)
                    .map(|n| n.to_string_lossy().into_owned());
                out.push((p, folder));
            }
        }
        Ok(())
    }
    let mut out = vec![];
    for (n, p) in paths.iter().enumerate() {
        if p.is_dir() {
            walk(p, true, &mut out).map_err(|e| format!("folder {}: {}", n + 1, e.kind()))?;
        } else {
            out.push((p.clone(), None));
        }
    }
    if out.len() > MOST {
        return Err(format!("more than {MOST} files: check fewer at a time"));
    }
    Ok(out)
}

/// Whether the file PATH is an accounts file: a header of "account,kind".
fn accounts_file(path: &Path) -> bool {
    fs::read(path).is_ok_and(|d| {
        String::from_utf8_lossy(&d).lines().next().is_some_and(|l| {
            l.trim()
                .trim_start_matches('\u{feff}')
                .eq_ignore_ascii_case("account,kind")
        })
    })
}

/// The names of the accounts the accounts file PATH lists.
fn listed_in(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    csv::rows(&text)
        .iter()
        .skip(1)
        .filter_map(|r| r.first().map(|n| n.trim().to_string()))
        .filter(|n| !n.is_empty())
        .collect()
}

/// The report on the files of PATHS (or folders of them). The accounts of the accounts files,
/// GIRFAN_ACCOUNTS's and those among the files, are set up first, as when girfan runs.
pub fn run(paths: &[PathBuf], today: NaiveDate) -> Result<String, String> {
    let files = files(paths)?;
    if files.is_empty() {
        return Err("no files to check".into());
    }
    let mut db = Database::scratch()?;
    let mut out = vec![format!(
        "girfan check: {}, read as an import reads them, into a database in memory that is not kept. \
         No descriptions, names, amounts or dates are shown: what is quoted from a file has its letters \
         as x and its digits as 9, but for the words of columns and balances, and month names.",
        many(files.len(), "file")
    )];
    let lists: Vec<PathBuf> = std::env::var_os("GIRFAN_ACCOUNTS")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .into_iter()
        .chain(
            files
                .iter()
                .map(|f| f.0.clone())
                .filter(|p| accounts_file(p)),
        )
        .collect();
    let mut listed = vec![];
    for f in &lists {
        import::accounts_file(None, &mut db, f);
        listed.extend(listed_in(f));
    }
    out.push(if lists.is_empty() {
        "No accounts file (GIRFAN_ACCOUNTS, or one among the files): the files go to accounts girfan finds \
         or makes by itself, as on a first import."
            .into()
    } else {
        format!(
            "Accounts first, from {}: {}.",
            many(lists.len(), "accounts file"),
            many(
                count(&db.conn, "SELECT COUNT(*) FROM accounts") as usize,
                "account"
            )
        )
    });
    let mut asked = 0;
    for (i, (f, folder)) in files.iter().enumerate() {
        let (report, ask) = file(&mut db, i + 1, f, folder.as_deref(), &listed, today);
        out.push(report);
        asked += usize::from(ask);
    }
    let gaps = import::gaps(&mut db, 0);
    if asked > 0 {
        out.push(format!(
            "Of these files, the Import page would ask about {}, once for each account girfan does not know \
             yet; answered there, the next statements of those accounts go in by themselves.",
            many(asked, "PDF statement")
        ));
    }
    let mut end = summary(&db.conn, &listed, today).map_err(|e| e.to_string())?;
    for (account, gap) in gaps {
        end += &format!("\n  gap: {}: {}", shown(&account, &listed), digits(&gap));
    }
    out.push(end);
    Ok(out.join("\n\n") + "\n")
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap_or(0)
}

/// The answer you would give on the Import page to a PDF statement (DATA) girfan asks about, so
/// that a check goes on as girfan would after it: a new account for the statement, named after
/// its FOLDER and its last digits, or, for a statement that holds several accounts, one for
/// each girfan does not know yet, named after its name in the statement too. Each is a card's
/// or a bank account's, as its lines add up; and money in and out are the other way round
/// when only that adds up.
fn answer(
    db: &Database,
    data: &[u8],
    folder: Option<&str>,
    today: NaiveDate,
) -> Option<(Target, import::Checked)> {
    let text = pdf::text(data).ok()?;
    let st = pdf::read(&text, today);
    let name = format!(
        "{} {}",
        folder.unwrap_or("Statement"),
        st.digits.as_deref().unwrap_or("")
    );
    let adds = |part, card, flip| {
        pdf::balanced(&st, part, &pdf::rows(&st, part, card, flip), card).is_some_and(|(ok, _)| ok)
    };
    // as the statement reads, unless only the other kind adds up
    let card = |part| {
        if adds(part, st.card, false) || !adds(part, !st.card, false) {
            st.card
        } else {
            !st.card
        }
    };
    let new = |name: &str, card: bool| match import::account_named(&db.conn, name) {
        Some(id) => Target::Account(id),
        None => Target::New {
            name: name.trim().to_string(),
            card,
        },
    };
    if st.held.is_empty() {
        let c = card(None);
        let flip = !adds(None, c, false) && adds(None, c, true);
        return Some((new(&name, c), import::Checked { flip, held: vec![] }));
    }
    let known = |h: &pdf::Held| {
        st.digits.as_ref().is_some_and(|d| {
            db.conn
                .query_row(
                    "SELECT 1 FROM settings WHERE key = ?1",
                    [format!("pdf_held:{d}:{}", h.id)],
                    |_| Ok(()),
                )
                .is_ok()
        })
    };
    let held = st
        .held
        .iter()
        .enumerate()
        .map(|(i, h)| {
            if known(h) {
                Target::Auto
            } else {
                new(&format!("{name} {}", h.name), card(Some(i)))
            }
        })
        .collect();
    Some((Target::Auto, import::Checked { flip: false, held }))
}

/// The report on one file, the Nth, in FOLDER; LISTED are the names of the accounts files.
/// Also says whether the Import page would ask about it.
fn file(
    db: &mut Database,
    n: usize,
    path: &Path,
    folder: Option<&str>,
    listed: &[String],
    today: NaiveDate,
) -> (String, bool) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = vec![format!(
        "file {n}: {}{}",
        folder
            .map(|f| format!("{}/", shown(f, listed)))
            .unwrap_or_default(),
        file_name(&name)
    )];
    let data = match fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            out.push(format!("  cannot be opened: {}", e.kind()));
            return (out.join("\n"), false);
        }
    };
    let text = String::from_utf8_lossy(&data);
    if accounts_file(path) {
        out.push("  an accounts file (account,kind): its accounts were set up first".into());
        return (out.join("\n"), false);
    }
    // as in the inbox: a folder named after an account holds its files
    let chosen = folder.and_then(|f| import::account_named(&db.conn, f));
    if folder.is_some() && chosen.is_none() {
        out.push(
            "  its folder is not named after an account: girfan finds the account by itself (the inbox \
             would leave the file there)"
                .into(),
        );
    }
    let target = chosen.clone().map_or(Target::Auto, Target::Account);
    let before = count(&db.conn, "SELECT COALESCE(MAX(id), 0) FROM imports");
    let accounts: Vec<String> = db
        .conn
        .prepare("SELECT account_id FROM accounts")
        .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
        .unwrap_or_default();
    // the name only helps find the account, as on an import; it is not shown
    let mut asked = false;
    let result = match import::statement(db, &name, &data, &target, None) {
        Ok(Outcome::Setup) if data.starts_with(b"%PDF") => {
            asked = true;
            out.push(
                "  not imported by itself: the Import page would show what girfan read and ask first; \
                 answered there with a new account for it, it goes in as below"
                    .into(),
            );
            match answer(db, &data, folder, today) {
                Some((t, checked)) => import::pdf_statement(db, &name, &data, &t, Some(&checked)),
                None => Ok(Outcome::Setup),
            }
        }
        r => r,
    };
    match result {
        Ok(Outcome::Done(_)) => {
            let ids: Vec<i64> = db
                .conn
                .prepare("SELECT id FROM imports WHERE id > ?1 ORDER BY id")
                .and_then(|mut st| st.query_map([before], |r| r.get(0))?.collect())
                .unwrap_or_default();
            if ids.is_empty() {
                out.push("  read, but girfan kept no record of it".into());
            }
            for id in ids {
                out.extend(imported(
                    &db.conn,
                    id,
                    &accounts,
                    chosen.is_some() && !asked,
                    listed,
                    today,
                ));
            }
        }
        Ok(Outcome::Setup) if asked => {}
        Ok(Outcome::Setup) => out.push(
            "  not imported by itself: the Import page would show what girfan read and ask first"
                .into(),
        ),
        Err(e) => out.push(format!(
            "  not read: {}",
            digits(&e.replace(&name, "the file"))
        )),
    }
    if data.starts_with(b"%PDF") {
        out.extend(pdf_part(&data, today));
    } else if csv::is_spreadsheet(&data) {
        match csv::sheets(&data) {
            Ok(sheets) => {
                out.push(format!(
                    "  a spreadsheet: {}, {} with a line of columns",
                    many(sheets.len(), "sheet"),
                    sheets
                        .iter()
                        .filter(|(_, r)| csv::header(r).is_some())
                        .count()
                ));
                for (name, rows) in &sheets {
                    out.push(format!(
                        "  sheet {}: {}",
                        hide(name),
                        many(rows.len(), "row")
                    ));
                    out.extend(csv_part(&db.conn, rows));
                }
            }
            Err(e) => out.push(format!("  {}", digits(&e))),
        }
    } else if !(text.trim_start().starts_with("OFXHEADER") || text.to_uppercase().contains("<OFX>"))
    {
        out.extend(csv_part(&db.conn, &csv::rows(&text)));
    }
    (out.join("\n"), asked)
}

/// What import ID of a file did; ACCOUNTS are the ids of the accounts before it, BY_FOLDER
/// whether its folder named its account, and LISTED the names of the accounts files.
fn imported(
    c: &Connection,
    id: i64,
    accounts: &[String],
    by_folder: bool,
    listed: &[String],
    today: NaiveDate,
) -> Vec<String> {
    let found = c.query_row(
        "SELECT COALESCE(account_id, ''), rows, added, COALESCE(notes, '') FROM imports WHERE id = ?1",
        [id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        },
    );
    let Ok((account, rows, added, notes)) = found else {
        return vec!["  read, but girfan kept no record of it".into()];
    };
    let check: Check = serde_json::from_str(&notes).unwrap_or_default();
    let mut out = vec![format!("  read as: {}", check.format)];
    if account == "Walmart" {
        out.push("  account: none, as Walmart's files need none".into());
    } else {
        let (name, card): (String, bool) = c
            .query_row(
                "SELECT COALESCE(name, ''), COALESCE(type IN ('credit', 'loan'), 0) FROM accounts \
                 WHERE account_id = ?1",
                [&account],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_default();
        out.push(format!(
            "  account: {} ({}{}), as {}",
            shown(&name, listed),
            if card { "credit card" } else { "bank account" },
            if accounts.contains(&account) {
                ""
            } else {
                ", new"
            },
            if by_folder {
                "its folder is named after it"
            } else {
                &check.account
            }
        ));
    }
    let earlier = rows - added;
    out.push(format!(
        "  lines: {} read{}, {} left out",
        rows,
        if earlier > 0 {
            format!(", {earlier} of them in files before")
        } else {
            String::new()
        },
        check.skipped_count
    ));
    for l in check.skipped.iter().take(10) {
        out.push(format!("    {}", left_out(l)));
    }
    if account != "Walmart" {
        // lines that add up to the statement's balances are the right way round
        let proven = check.format.contains("add up to");
        out.extend(lines(c, id, today, proven));
    }
    for w in &check.warnings {
        out.push(format!("  note: {}", digits(w)));
    }
    out
}

/// An account's name when it is the name of a card export girfan knows or a line of an
/// accounts file (LISTED, your own names); otherwise hidden, as it may come from a file.
fn shown(name: &str, listed: &[String]) -> String {
    let known = csv::known_formats().iter().any(|(card, _)| *card == name);
    if known || listed.iter().any(|l| l.eq_ignore_ascii_case(name.trim())) {
        digits(name)
    } else {
        hide(name)
    }
}

/// Counts of the transactions of import ID: money in and out, what kind, months, dates; and,
/// unless PROVEN right by the statement's balances, a look at a card with more money in than
/// out.
fn lines(c: &Connection, id: i64, today: NaiveDate, proven: bool) -> Vec<String> {
    let rows: Vec<(String, f64, Option<String>, Option<String>)> = c
        .prepare(
            "SELECT date, amount, category, detail FROM transactions WHERE 't:' || transaction_id IN \
             (SELECT row_id FROM import_rows WHERE import_id = ?1)",
        )
        .and_then(|mut st| {
            st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        return vec![];
    }
    let is = |cat: &[&str]| {
        rows.iter()
            .filter(|r| r.2.as_deref().is_some_and(|c| cat.contains(&c)))
            .count()
    };
    let out_n = rows.iter().filter(|r| r.1 > 0.0).count();
    let in_n = rows.iter().filter(|r| r.1 < 0.0).count();
    let payments = rows
        .iter()
        .filter(|r| r.3.as_deref() == Some(rp::CARD_PAYMENT))
        .count();
    let mut months: Vec<&str> = rows.iter().filter_map(|r| r.0.get(..7)).collect();
    months.sort();
    months.dedup();
    let date = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    let span = match (
        months.first().and_then(|m| date(&format!("{m}-01"))),
        months.last().and_then(|m| date(&format!("{m}-01"))),
    ) {
        (Some(a), Some(b)) => {
            use chrono::Datelike;
            ((b.year() - a.year()) * 12 + b.month() as i32 - a.month() as i32 + 1) as usize
        }
        _ => months.len(),
    };
    let newest = rows.iter().filter_map(|r| date(&r.0)).max();
    let later = rows
        .iter()
        .filter(|r| date(&r.0).is_some_and(|d| d > today))
        .count();
    let mut out = vec![
        format!(
            "  months: {}{}; the newest line {}{}",
            many(span, "month"),
            match span - months.len() {
                0 => String::new(),
                gaps => format!(", {} of them without any line", many(gaps, "month")),
            },
            match newest.map(|d| (today - d).num_days()) {
                Some(0) => "today".to_string(),
                Some(d) if d > 0 => format!("{} before today", many(d as usize, "day")),
                Some(d) => format!("{} after today", many(-d as usize, "day")),
                None => "has no date".to_string(),
            },
            if later > 0 {
                format!("; {} after today", many(later, "line"))
            } else {
                String::new()
            }
        ),
        format!(
            "  money: {} out, {} in; {} card payment{}, {} transfer{}, {} income",
            many(out_n, "line"),
            in_n,
            payments,
            if payments == 1 { "" } else { "s" },
            is(&["TRANSFER_IN", "TRANSFER_OUT"]),
            if is(&["TRANSFER_IN", "TRANSFER_OUT"]) == 1 {
                ""
            } else {
                "s"
            },
            is(&["INCOME"])
        ),
        format!(
            "  categories: {} without one",
            many(rows.iter().filter(|r| r.2.is_none()).count(), "line")
        ),
    ];
    let card: bool = c
        .query_row(
            "SELECT COALESCE(a.type IN ('credit', 'loan'), 0) FROM transactions t JOIN accounts a \
             ON a.account_id = t.account_id WHERE 't:' || t.transaction_id IN \
             (SELECT row_id FROM import_rows WHERE import_id = ?1) LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if card && in_n > out_n && !proven {
        out.push(
            "  look: more lines of money in than out, which is unusual for a card: are money in and out the \
             other way round?"
                .into(),
        );
    }
    out
}

/// What girfan sees in a PDF statement, as `girfan pdf-layout` says it, and the lines it could
/// not read; for one it does not read cleanly (lines left out, or lines that do not add up to
/// its balances), its whole layout with every letter and digit hidden.
fn pdf_part(data: &[u8], today: NaiveDate) -> Vec<String> {
    let text = match pdf::text(data) {
        Ok(t) => t,
        Err(e) => return vec![format!("  text: {}", digits(&e))],
    };
    let st = pdf::read(&text, today);
    let found = pdf::findings(&st, &text);
    let mut out: Vec<String> = found.lines().map(|l| format!("  {l}")).collect();
    for l in st.skipped.iter().take(10) {
        out.push(format!("    not read: {}", left_out(l)));
    }
    let adds_up = found
        .lines()
        .filter(|l| l.contains(" add up to "))
        .all(|l| l.contains(" balances: yes"));
    if !st.skipped.is_empty() || st.lines.is_empty() || !adds_up {
        out.push("  its layout:".into());
        out.extend(
            pdf::layout(&text)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| format!("  | {}", l.trim_end())),
        );
    }
    out
}

/// What a CSV file looks like with its contents hidden: the lines above its columns, the
/// columns, its first two lines, and the columns girfan reads (its guess, for new columns, and
/// how many lines that guess reads).
fn csv_part(c: &Connection, rows: &[Vec<String>]) -> Vec<String> {
    let Some(h) = csv::header(rows) else {
        return vec!["  looks like: no line of three cells or more, so not a CSV statement".into()];
    };
    let mut out: Vec<String> = rows[..h]
        .iter()
        .take(3)
        .map(|r| format!("  above the columns: {}", hide(&r.join(" "))))
        .collect();
    out.push(format!(
        "  columns: {}",
        rows[h]
            .iter()
            .map(|c| hide(c.trim()))
            .collect::<Vec<_>>()
            .join(" | ")
    ));
    for r in rows[h + 1..].iter().take(2) {
        out.push(format!(
            "  a line: {}",
            r.iter()
                .map(|c| hide(c.trim()))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    if walmart::kind(&rows[h]).is_some() || walmart::order_file(rows).is_some() {
        return out;
    }
    let kept = import::layout(c, &rows[h]).or_else(|| csv::known(&rows[h]));
    let layout = kept.clone().unwrap_or_else(|| {
        let mut l = csv::Layout::guess(&rows[h]);
        if let Some(a) = l.amount {
            l.out_positive = csv::out_positive(&rows[h + 1..], a);
        }
        l
    });
    let col = |i: Option<usize>| {
        i.map_or("none".to_string(), |i| {
            format!(
                "{} ({})",
                i + 1,
                hide(rows[h].get(i).map_or("", |c| c.trim()))
            )
        })
    };
    out.push(format!(
        "  {}: date {}, description {}, amount {}, money out {}, money in {}; out is {} in the amount",
        if kept.is_some() {
            "columns read"
        } else {
            "new columns; girfan's guess"
        },
        col(layout.date),
        col(layout.description),
        col(layout.amount),
        col(layout.debit),
        col(layout.credit),
        if layout.out_positive {
            "above 0"
        } else {
            "below 0"
        }
    ));
    if kept.is_none() && layout.complete() {
        let (read, left) = csv::read(&rows[h + 1..], &layout);
        out.push(format!(
            "  with that guess: {} read, {} left out",
            many(read.len(), "line"),
            left.len()
        ));
    }
    out
}

/// Across the files: each account, and how Walmart's orders and the card charges meet.
fn summary(c: &Connection, listed: &[String], today: NaiveDate) -> rusqlite::Result<String> {
    let mut out = vec!["Across the files".to_string()];
    let mut st = c.prepare(
        "SELECT COALESCE(a.name, ''), COALESCE(a.type IN ('credit', 'loan'), 0), COUNT(t.transaction_id), \
         COUNT(DISTINCT substr(t.date, 1, 7)), MIN(t.date), MAX(t.date) FROM accounts a \
         LEFT JOIN transactions t ON t.account_id = a.account_id GROUP BY a.account_id ORDER BY a.name",
    )?;
    type Account = (String, bool, i64, i64, Option<String>, Option<String>);
    let accounts: Vec<Account> = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let date = |d: &Option<String>| {
        d.as_deref()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    };
    for (name, card, n, months, oldest, newest) in &accounts {
        let age = date(newest)
            .map(|d| format!(", the newest {} days before today", (today - d).num_days()))
            .unwrap_or_default();
        // the months between its first line and its last without any line, after every file
        let gaps = match (date(oldest), date(newest)) {
            (Some(a), Some(b)) => {
                use chrono::Datelike;
                let span = (b.year() - a.year()) * 12 + b.month() as i32 - a.month() as i32 + 1;
                match span as i64 - months {
                    0 => String::new(),
                    g => format!(
                        " ({} in between without any line)",
                        many(g as usize, "month")
                    ),
                }
            }
            _ => String::new(),
        };
        out.push(format!(
            "  {} ({}): {} in {}{gaps}{age}",
            shown(name, listed),
            if *card { "credit card" } else { "bank account" },
            many(*n as usize, "line"),
            many(*months as usize, "month")
        ));
    }
    let orders = count(c, "SELECT COUNT(*) FROM orders");
    if orders > 0 {
        out.push(format!(
            "  Walmart: {} and {}; {} of orders not in these files; {} without a category, {} with a budget \
             category",
            many(orders as usize, "order"),
            many(
                count(c, "SELECT COUNT(*) FROM order_items") as usize,
                "item"
            ),
            many(
                count(
                    c,
                    "SELECT COUNT(*) FROM order_items WHERE order_id NOT IN (SELECT order_id FROM orders)"
                ) as usize,
                "item"
            ),
            count(
                c,
                "SELECT COUNT(*) FROM order_items WHERE COALESCE(category, '') = ''"
            ),
            count(
                c,
                "SELECT COUNT(*) FROM order_items WHERE COALESCE(budget, '') <> ''"
            )
        ));
        // where the items' categories come from, and how many each holds
        let mut st = c.prepare(
            "SELECT COALESCE(NULLIF(category, ''), 'Other'), COUNT(*) FROM order_items GROUP BY 1 ORDER BY 2 DESC, 1",
        )?;
        let by: Vec<String> = st
            .query_map([], |r| {
                Ok(format!(
                    "{} {}",
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        out.push(format!(
            "  Walmart item categories: {} from Walmart's files, {} guessed from their names; {}",
            count(
                c,
                "SELECT COUNT(*) FROM order_items WHERE COALESCE(source_category, '') <> ''"
            ),
            count(
                c,
                "SELECT COUNT(*) FROM order_items WHERE COALESCE(source_category, '') = '' \
                 AND COALESCE(category, '') <> ''"
            ),
            by.join(", ")
        ));
        // the orders while the statements run, and the Walmart charges whose order would be
        // in the files: from 10 days after the first order to 3 days before the last
        let (first, last): (Option<String>, Option<String>) =
            c.query_row("SELECT MIN(date), MAX(date) FROM transactions", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        if let (Some(first), Some(last)) = (first, last) {
            let mut st = c.prepare(
                "SELECT date, total, COALESCE(payment, ''), split FROM orders WHERE total > 0 \
                 AND date BETWEEN ?1 AND ?2",
            )?;
            type Due = (String, f64, String, Option<String>);
            let due: Vec<Due> = st
                .query_map([&first, &last], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            // every Walmart charge, to tell why an order found none
            let mut st = c.prepare(
                "SELECT date, amount, name || ' ' || COALESCE(merchant, '') FROM transactions WHERE amount > 0",
            )?;
            let walmart: Vec<(NaiveDate, f64)> = st
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .filter(|t| rp::is_walmart(&t.2))
                .filter_map(|(d, a, _)| Some((NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?, a)))
                .collect();
            let (mut paid, mut parts, mut unsaid, mut other, mut further, mut none) =
                (0, 0, 0, 0, 0, 0);
            for (date, total, payment, split) in &due {
                if !rp::walmart_charges(c, date, *total, split.as_deref())?.is_empty() {
                    paid += 1;
                    continue;
                }
                let Ok(day) = NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
                    continue;
                };
                let near = |from: i64, to: i64, same: bool| {
                    walmart.iter().any(|(d, a)| {
                        let days = (*d - day).num_days();
                        (from..=to).contains(&days) && (!same || (a - total).abs() < 0.005)
                    })
                };
                if payment.contains("||") && rp::order_parts(*total, split.as_deref()).len() < 2 {
                    unsaid += 1;
                } else if payment.contains("||") {
                    parts += 1;
                } else if near(-30, 30, true) {
                    further += 1;
                } else if near(-3, 10, false) {
                    other += 1;
                } else {
                    none += 1;
                }
            }
            out.push(format!(
                "  Walmart orders with the card charge that paid them: {paid} of the {} while the statements run",
                due.len()
            ));
            if paid < due.len() {
                out.push(format!(
                    "  the others: {unsaid} paid in parts the file does not give the amounts of; {parts} paid in parts \
                     without a charge of a part; {further} with a charge of their amount further than 3 days \
                     before or 10 after; {other} with a Walmart charge of another amount in those days; {none} \
                     with no Walmart charge near"
                ));
            }
            let mut st = c.prepare(
                "SELECT date, amount, name || ' ' || COALESCE(merchant, '') FROM transactions WHERE amount > 0 \
                 AND date BETWEEN (SELECT date(MIN(date), '+10 days') FROM orders) \
                 AND (SELECT date(MAX(date), '-3 days') FROM orders)",
            )?;
            let charges: Vec<(String, f64, String)> = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<Vec<(String, f64, String)>>>()?
                .into_iter()
                .filter(|t| rp::is_walmart(&t.2))
                .collect();
            if !charges.is_empty() {
                let mut matched = 0;
                for (date, amount, _) in &charges {
                    matched += usize::from(rp::walmart_order_paid(c, date, *amount)?.is_some());
                }
                out.push(format!(
                    "  Walmart charges with their order: {matched} of the {} while the orders run",
                    charges.len()
                ));
            }
        }
    }
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TempDir;

    #[test]
    fn a_report_without_what_the_files_hold() {
        let t = TempDir::new();
        let put = |name: &str, data: &[u8]| fs::write(t.0.join(name), data).unwrap();
        put(
            "Jane Doe discover 2026.csv",
            b"Trans. Date,Post Date,Description,Amount,Category\n\
              11/02/2026,11/02/2026,SECRETSHOP 123 ANYTOWN,12.34,Merchandise\n\
              11/03/2026,11/03/2026,INTERNET PAYMENT - THANK YOU,-50.00,Payments and Credits\n\
              11/05/2026,11/05/2026,WAL-MART #100,41.45,Supermarkets\n\
              TOTAL,,,,\n",
        );
        put(
            "bank.csv",
            b"Posting Date,Payee,Withdrawal,Deposit\n11/04/2026,HIDDEN PAYEE,20.00,\n11/06/2026,PAYROLL,,900.00\n",
        );
        put("orders.csv", walmart::tests::ORDERS.as_bytes());
        put("items.csv", walmart::tests::ITEMS.as_bytes());
        put("card.pdf", &pdf::tests::sample_pdf(pdf::tests::CARD_TEXT));
        put("notes.txt", b"hello");
        put("accounts.csv", b"account,kind\nTravel Card,card\n");
        // in a folder named after an account, and in one that is not
        for folder in ["Travel Card", "Other Stuff"] {
            fs::create_dir(t.0.join(folder)).unwrap();
        }
        put(
            "Travel Card/nov.csv",
            b"Trans. Date,Post Date,Description,Amount,Category\n11/09/2026,11/09/2026,FAR AWAY INN,88.10,Travel\n",
        );
        put(
            "Other Stuff/x.csv",
            b"Trans. Date,Post Date,Description,Amount,Category\n11/10/2026,11/10/2026,NEARBY CAFE,4.20,Restaurants\n",
        );
        let off = pdf::tests::CARD_TEXT.replace("$104.65", "$114.65");
        put("off.pdf", &pdf::tests::sample_pdf(&off));
        // statements that hold two accounts, the second in an older layout
        fs::create_dir(t.0.join("union")).unwrap();
        put(
            "union/oct.pdf",
            &pdf::tests::sample_pdf(pdf::tests::UNION_TEXT),
        );
        put(
            "union/sep.pdf",
            &pdf::tests::sample_pdf(pdf::tests::OLD_UNION_TEXT),
        );
        let today = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let report = run(std::slice::from_ref(&t.0), today).unwrap();
        // the files in order of their names, read with their contents hidden
        for part in [
            "girfan check: 12 files",
            "Accounts first, from 1 accounts file: 1 account.",
            "file 1: Xxxx Xxx xxxxxxxx 9999.csv\n  read as: Discover export (CSV), known by its columns\n  \
             account: Discover (credit card, new), as a new account for the card of this export\n  \
             lines: 3 read, 1 left out\n    line 5: a date girfan cannot read: TOTAL",
            "  months: 1 month; the newest line 15 days before today",
            "  money: 2 lines out, 1 in; 1 card payment, 0 transfers, 0 income",
            "  columns: Trans. Date | Post Date | Description | Amount | Category",
            "  a line: 99/99/9999 | 99/99/9999 | XXXXXXXXXX 999 XXXXXXX | 99.99 | Xxxxxxxxxxx",
            "file 5: xxxx.csv\n  not imported by itself",
            "new columns; girfan's guess: date 1 (Posting Date), description 2 (Payee), amount none, \
             money out 3 (Withdrawal), money in 4 (Deposit)",
            "  with that guess: 2 lines read, 0 left out",
            "file 6: card.pdf\n  not imported by itself",
            "  the lines add up to the balances: yes",
            "file 7: items.csv\n  read as: Walmart items (CSV), known by its columns",
            "file 8: xxxxx.txt\n  not read: the file: not an OFX, QFX or CSV statement",
            "file 4: accounts.csv\n  an accounts file (account,kind): its accounts were set up first",
            "file 9: xxx.pdf\n  not imported by itself",
            "file 2: Other Xxxxx/x.csv\n  its folder is not named after an account",
            "file 3: Travel Card/nov.csv\n  read as: Discover export (CSV), known by its columns\n  \
             account: Travel Card (credit card), as its folder is named after it",
            "  the lines add up to the balances: no\n  its layout:\n  |",
            "| Xxxxxxxx Card | Account ending in 9999",
            "  Discover (credit card): 4 lines in 1 month",
            "  Travel Card (credit card): 1 line in 1 month",
            "  Walmart: 1 order and 3 items; 0 items of orders not in these files; 0 without a category",
            "  Walmart item categories: 3 from Walmart's files, 0 guessed from their names; ",
            "  Walmart orders with the card charge that paid them: 1 of the 1 while the statements run",
            // asked on the Import page, answered with a new account; the next goes in by itself
            "file 6: card.pdf\n  not imported by itself: the Import page would show what girfan read and ask \
             first; answered there with a new account for it, it goes in as below\n  read as: PDF statement; its \
             lines add up to its opening and closing balances\n  account: Statement 9999 (credit card, new), as \
             a new account, made for the file",
            "file 11: xxxxx/oct.pdf\n  its folder is not named after an account",
            "  read as: PDF statement, account 1 of the 2 it holds; its lines add up to its opening and closing \
             balances\n  account: xxxxx 9999 SHARE SAVINGS (bank account, new), as a new account, made for the file\n  \
             lines: 2 read, 0 left out",
            "  read as: PDF statement, account 2 of the 2 it holds; its lines add up to its opening and closing \
             balances\n  account: xxxxx 9999 XXXXX CHECKING (bank account, new), as a new account, made for the \
             file\n  lines: 4 read, 0 left out",
            "file 12: xxxxx/sep.pdf\n  its folder is not named after an account: girfan finds the account by itself \
             (the inbox would leave the file there)\n  read as: PDF statement, account 1 of the 2 it holds",
            "  account: xxxxx 9999 SHARE SAVINGS (bank account), as the account's earlier statements went there",
            "account 2 of 2 (ID 99, Xxxxx Checking): 3 lines; they add up to its balances: yes, as a bank account's",
            "Of these files, the Import page would ask about 3 PDF statements, once for each account girfan \
             does not know yet",
        ] {
            assert!(report.contains(part), "{part}\n---\n{report}");
        }
        for secret in [
            "SECRETSHOP",
            "12.34",
            "41.45",
            "2026",
            "Jane",
            "HIDDEN",
            "PAYROLL",
            "900",
            "Milk",
            "Paper towels",
            "SOMEONE",
            "LEAVE AT DOOR",
            "4321",
            "785",
            "114",
            "Platinum",
            "FAR AWAY",
            "NEARBY",
            "88.10",
            "Stuff",
            "ANYTOWN",
            "COFFEE",
            "hello",
            "union",
            "BASIC",
            "3456",
            "1,230",
            "Employer",
        ] {
            assert!(!report.contains(secret), "{secret} shown:\n{report}");
        }
    }
}
