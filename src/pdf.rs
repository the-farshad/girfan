//! PDF statements, for the banks and cards that offer no other file.
//!
//! The text comes from `pdftotext` (Poppler) with the page layout kept, so each amount stays
//! under its column heading; the statement goes through a pipe and is never written to disk.
//! In the text, girfan looks for the statement period, the account's last digits, the opening
//! and closing balances, and the transaction lines: a date, a description and an amount.
//! Whether an amount is money in or out comes from its column (Deposits, Withdrawals …), else
//! from its sign, else from the section it is in (Payments and credits, Purchases …). The sum
//! of the lines is then checked against the opening and closing balances. A statement can hold
//! several accounts (a credit union's savings and checking), each under a heading with its id
//! and with its own opening and closing balances: each is then read and checked on its own.

use crate::csv::Row;
use chrono::{Datelike, Duration, NaiveDate};
use regex::Regex;
use std::borrow::Cow;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

/// How a statement marks an amount: by a column or section of money in or out, or only by
/// its sign (whose meaning differs between bank accounts and cards).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    In,
    Out,
    Minus,
    Plus,
}

#[derive(Debug, PartialEq)]
pub struct Line {
    pub date: NaiveDate,
    pub description: String,
    /// As printed, without its sign.
    pub amount: f64,
    pub side: Side,
    pub balance: Option<f64>,
    /// Which of the accounts the statement holds it is in, when it holds several.
    pub held: Option<usize>,
}

/// One of the accounts a statement holds, when it holds several: its id in the statement (such
/// as "ID 1" or "SUFX#1"), its name there, and its own opening and closing balances.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Held {
    pub id: String,
    pub name: String,
    pub opening: Option<f64>,
    pub closing: Option<f64>,
}

#[derive(Debug, Default)]
pub struct Statement {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// The account's last four digits.
    pub digits: Option<String>,
    /// The last digits of other accounts the statement names, as one statement can hold
    /// several accounts (a savings and a checking account).
    pub others: Vec<String>,
    pub opening: Option<f64>,
    pub closing: Option<f64>,
    /// It reads like a credit card statement (a minimum payment, a credit limit).
    pub card: bool,
    pub lines: Vec<Line>,
    /// The accounts it holds, when it holds several, each with its own balances.
    pub held: Vec<Held>,
    /// Lines with a date and an amount that are not read, and why.
    pub skipped: Vec<String>,
}

/// The text of a PDF file, with its layout.
pub fn text(data: &[u8]) -> Result<String, String> {
    let mut child = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "reading PDF statements needs pdftotext, from the poppler-utils package".to_string()
            } else {
                format!("pdftotext: {e}")
            }
        })?;
    let mut stdin = child.stdin.take().expect("a pipe");
    let data = data.to_vec();
    // written from another thread, so a long text out cannot block the file going in
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let out = child
        .wait_with_output()
        .map_err(|e| format!("pdftotext: {e}"))?;
    let _ = writer.join();
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(if why.to_lowercase().contains("password") {
            "the PDF has a password; save it without one first".to_string()
        } else {
            format!(
                "not a PDF that can be read ({})",
                why.lines().next().unwrap_or("").trim()
            )
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

const MONTH: &str = r"(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?";
const MONEY: &str = r"\(?(?:-\s?)?\$?\s?-?(?:\d{1,3}(?:,\d{3})+|\d+)\.\d{2}\)?(?:\s?(?:CR|DR|-))?";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// A date with its year: 11/30/2026, 11/30/26, 11-30-26, Nov 30, 2026.
static FULL: LazyLock<String> = LazyLock::new(|| {
    format!(
        r"(?:\d{{1,2}}/\d{{1,2}}/(?:\d{{4}}|\d{{2}})|\b\d{{1,2}}-\d{{1,2}}-(?:\d{{4}}|\d{{2}})\b|{MONTH}\s+\d{{1,2}},?\s+\d{{4}})"
    )
});
/// A date at the start of a line, with or without its year (11/30, Nov 30, NOV30), and a
/// second one (the posting date) after it.
static LEAD: LazyLock<Regex> = LazyLock::new(|| {
    let d = format!(
        r"(?:\d{{1,2}}/\d{{1,2}}(?:/(?:\d{{4}}|\d{{2}}))?|{MONTH}\s*\d{{1,2}}(?:,?\s+(?:19|20)\d{{2}})?)"
    );
    re(&format!(r"(?i)^(\s{{0,24}})({d})(?:\s+({d}))?\s+(\S.*)$"))
});
static TAIL: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?:^|\s)({MONEY})\s*$")));
static ANY_MONEY: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?:^|\s)({MONEY})(?:\s|$)")));
static PERIOD: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)({})\s*(?:-|–|—|to|through|thru)\s*({})",
        *FULL, *FULL
    ))
});
static DATED: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"(?i){}", *FULL)));
static OPENING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:(?:previous|beginning|opening|starting|prior)\s+(?:statement\s+)?balance|balance\s+(?:brought\s+)?forward)\b(?:\s+(?:on|as of)\s+\S+)?",
    )
});
static CLOSING: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(?:new|ending|closing)\s+(?:statement\s+)?balance\b(?:\s+(?:on|as of)\s+\S+)?")
});
static AFTER_LABEL: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"^[\s.:]*({MONEY})(?:\s|$)")));
static JUST_MONEY: LazyLock<Regex> = LazyLock::new(|| re(&format!(r"^{MONEY}$")));
static MONTH_WORD: LazyLock<Regex> = LazyLock::new(|| re(&format!("^{MONTH}$")));
static ENDING_IN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bending\s+in\s*:?\s*(\d{4})\b"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:account|acct|card|member)\s*(?:number|no\.?|#)\s*:?\s*([Xx*•.\- \d]{0,24}?\d{4})\b",
    )
});
/// The label of an account or member number whose number may be under it, in a table.
static NUMBER_LABEL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:account|member)\s*(?:number|no\.?|#)"));
/// The id of an account in the heading of its part of a statement that holds several: "ID
/// 0001" or "SUFX# 1".
static HELD: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(?:ID\s+(\d{1,6})|([A-Za-z]{2,6})#\s*(\d{1,4}))\b"));
/// A "-" printed after amounts and the headings of money columns that is no minus sign.
static DECOR_AMOUNT: LazyLock<Regex> = LazyLock::new(|| re(r"(\d\.\d\d)-"));
static DECOR_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"([A-Za-z])-(\s|$)"));
static DECOR_ALONE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(\s)-(\s+\$?(?:\d{1,3}(?:,\d{3})+|\d+)\.\d\d)"));
static CARD: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)minimum\s+payment|credit\s+limit|available\s+credit|payment\s+due\s+date")
});
static NOT_A_LINE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:(?:beginning|ending|opening|closing|previous|new|starting)\s+(?:daily\s+|statement\s+)?balance|balance\s+(?:brought\s+)?forward|total|subtotal)\b",
    )
});
static SECTION_IN: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:deposits|credits|additions|refunds|payments\s+and|payments,)"));
static SECTION_OUT: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)\b(?:withdrawals|debits|purchases|subtractions|fees|interest\s+charged|checks\s+paid|cash\s+advances)\b",
    )
});

/// An amount as printed: its value without the sign, and whether it is marked negative (a
/// minus, parentheses, CR).
fn money(s: &str) -> Option<(f64, bool)> {
    let t = s.trim();
    let negative = t.starts_with('(') || t.contains('-') || t.to_uppercase().ends_with("CR");
    let digits: String = t
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    digits.parse().ok().map(|v| (v, negative))
}

/// The parts of LINE between runs of two spaces or more, with where each starts and ends (in
/// characters).
fn chunks(line: &str) -> Vec<(usize, usize, String)> {
    let mut out = vec![];
    let mut cur = String::new();
    let (mut start, mut gap) = (0, 0);
    for (i, c) in line.chars().enumerate() {
        if c.is_whitespace() {
            gap += 1;
            continue;
        }
        if gap >= 2 || cur.is_empty() {
            if !cur.is_empty() {
                out.push((start, start + cur.chars().count(), std::mem::take(&mut cur)));
            }
            start = i;
        } else if gap == 1 {
            cur.push(' ');
        }
        gap = 0;
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push((start, start + cur.chars().count(), cur));
    }
    out
}

/// The amount a balance LABEL names: right after it on its line, or under it on the next line
/// (as in a summary table).
fn labeled(lines: &[&str], label: &Regex) -> Option<f64> {
    let signed = |m: &str| money(m).map(|(v, neg)| if neg { -v } else { v });
    for (i, line) in lines.iter().enumerate() {
        let Some(m) = label.find(line) else {
            continue;
        };
        if let Some(c) = AFTER_LABEL.captures(&line[m.end()..]) {
            return signed(&c[1]);
        }
        let (s, e) = (
            line[..m.start()].chars().count(),
            line[..m.end()].chars().count(),
        );
        let next = lines[i + 1..]
            .iter()
            .take(2)
            .find(|l| !l.trim().is_empty())?;
        return chunks(next)
            .into_iter()
            .filter(|(a, b, t)| JUST_MONEY.is_match(t) && *a < e + 4 && *b + 4 > s)
            .find_map(|(_, _, t)| signed(&t));
    }
    None
}

/// The amounts at the end of LINE, after byte FROM: each as printed, marked negative or not,
/// with where it starts and ends (in characters); and where the text before them ends.
fn tail(line: &str, from: usize) -> (Vec<(f64, bool, usize, usize)>, usize) {
    let mut rest = line;
    let mut amounts = vec![];
    while amounts.len() < 4 {
        let Some(m) = TAIL.captures(rest).and_then(|c| c.get(1)) else {
            break;
        };
        if m.start() < from {
            break;
        }
        let Some((v, neg)) = money(m.as_str()) else {
            break;
        };
        let start = rest[..m.start()].chars().count();
        amounts.push((v, neg, start, start + m.as_str().chars().count()));
        rest = &rest[..m.start()];
    }
    amounts.reverse();
    (amounts, rest.len())
}

fn month_number(s: &str) -> Option<u32> {
    let m = s.get(..3)?.to_lowercase();
    let i = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|x| *x == m)?;
    Some(i as u32 + 1)
}

/// A date as month, day and year when it has one.
fn parts(s: &str) -> Option<(u32, u32, Option<i32>)> {
    let s = s.trim().trim_end_matches(',');
    if s.contains('/') || s.starts_with(|c: char| c.is_ascii_digit()) && s.contains('-') {
        let p: Vec<&str> = s.split(['/', '-']).collect();
        let year = match p.get(2) {
            Some(y) if y.len() == 2 => Some(2000 + y.parse::<i32>().ok()?),
            Some(y) => Some(y.parse().ok()?),
            None => None,
        };
        return Some((p[0].parse().ok()?, p.get(1)?.parse().ok()?, year));
    }
    // NOV30: the month and the day together
    let glued = s
        .find(|c: char| c.is_ascii_digit())
        .filter(|i| *i >= 3 && !s[..*i].contains(char::is_whitespace))
        .map(|i| format!("{} {}", &s[..i], &s[i..]));
    let s = glued.as_deref().unwrap_or(s);
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    let month = month_number(words.first()?)?;
    let day = words.get(1)?.parse().ok()?;
    let year = words.get(2).and_then(|y| y.parse().ok());
    Some((month, day, year))
}

fn full(s: &str) -> Option<NaiveDate> {
    let (m, d, y) = parts(s)?;
    NaiveDate::from_ymd_opt(y?, m, d)
}

/// The date of S, its year from the statement period FROM to TO when it has none: the year
/// that puts it in the period, or else the latest one not after its end.
fn date_in(s: &str, from: Option<NaiveDate>, to: NaiveDate) -> Option<NaiveDate> {
    let (m, d, y) = parts(s)?;
    if let Some(y) = y {
        return NaiveDate::from_ymd_opt(y, m, d);
    }
    let slack = Duration::days(10);
    let options: Vec<NaiveDate> = [to.year() + 1, to.year(), to.year() - 1]
        .iter()
        .filter_map(|y| NaiveDate::from_ymd_opt(*y, m, d))
        .collect();
    if let Some(from) = from
        && let Some(hit) = options
            .iter()
            .find(|x| **x >= from - slack && **x <= to + slack)
    {
        return Some(*hit);
    }
    options.into_iter().find(|x| *x <= to + slack)
}

/// What a column heading holds.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Col {
    In,
    Out,
    Amount,
    Balance,
}

/// The money columns of a heading line, with where each heading ends (in characters), when the
/// line names a date and at least one of them, and holds no amount.
fn columns(line: &str) -> Option<Vec<(Col, usize, usize)>> {
    let low = line.to_lowercase();
    if !low.contains("date") || ANY_MONEY.is_match(line) {
        return None;
    }
    // headings: words one space apart, such as "Ending daily balance" or "Deposits/Additions"
    let mut out = vec![];
    let chars: Vec<char> = low.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ' ' {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !(chars[i] == ' ' && chars.get(i + 1).is_none_or(|c| *c == ' ')) {
            i += 1;
        }
        let words: String = chars[start..i].iter().collect();
        let kind = if words.contains("balance") {
            Some(Col::Balance)
        } else if ["withdrawal", "debit", "subtraction", "charges"]
            .iter()
            .any(|w| words.contains(w))
        {
            Some(Col::Out)
        } else if ["deposit", "credit", "addition"]
            .iter()
            .any(|w| words.contains(w))
        {
            Some(Col::In)
        } else if words.contains("amount") {
            Some(Col::Amount)
        } else {
            None
        };
        if let Some(k) = kind {
            out.push((k, start, i));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The column of an amount from START to END (in characters): the heading whose end or middle
/// is nearest, within a few characters.
fn column_of(cols: &[(Col, usize, usize)], start: usize, end: usize) -> Option<Col> {
    cols.iter()
        .map(|(k, s, e)| {
            let ends = end.abs_diff(*e);
            let middles = (start + end).abs_diff(s + e) / 2;
            (ends.min(middles), *k)
        })
        .filter(|(d, _)| *d <= 12)
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k)
}

/// An amount with its sign, as printed.
fn signed(s: &str) -> Option<f64> {
    money(s).map(|(v, neg)| if neg { -v } else { v })
}

/// The last four digits of an account or member number printed under its label, as in a table
/// heading, in LINES.
fn number_under(lines: &[&str]) -> Option<String> {
    for (i, line) in lines.iter().enumerate() {
        let Some(m) = NUMBER_LABEL.find(line) else {
            continue;
        };
        let (s, e) = (
            line[..m.start()].chars().count(),
            line[..m.end()].chars().count(),
        );
        let Some(next) = lines[i + 1..].iter().take(2).find(|l| !l.trim().is_empty()) else {
            continue;
        };
        let found = chunks(next).into_iter().find_map(|(a, b, t)| {
            let digits: String = t.chars().filter(char::is_ascii_digit).collect();
            (a < e + 4
                && b + 4 > s
                && digits.len() >= 4
                && t.chars()
                    .all(|c| c.is_ascii_digit() || "Xx*•.-".contains(c)))
            .then(|| digits[digits.len() - 4..].to_string())
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The id and name of the account whose part of a statement LINE heads, when the statement
/// holds several: "ID 1" and "SHARE SAVINGS" for "ID 0001 - SHARE SAVINGS" or "SHARE SAVINGS ID
/// 0001", "SUFX#1" and "PRIMARY SAVINGS" for "PRIMARY SAVINGS     SUFX# 1". The id starts or
/// ends one of the line's parts, or is all of it, so an id inside a description is none.
fn held_heading(line: &str) -> Option<(String, String)> {
    let parts = chunks(line);
    let (n, c) = parts.iter().enumerate().find_map(|(n, (_, _, t))| {
        let c = HELD.captures(t)?;
        let m = c.get(0)?;
        (m.start() == 0 || m.end() == t.len()).then_some((n, c))
    })?;
    let number = |m: regex::Match| m.as_str().parse::<u32>().ok();
    let id = match (c.get(1), c.get(2), c.get(3)) {
        (Some(d), _, _) => format!("ID {}", number(d)?),
        (None, Some(w), Some(d)) => format!("{}#{}", w.as_str().to_uppercase(), number(d)?),
        _ => return None,
    };
    let first = &parts[0].2;
    let name = if n == 0 {
        first.replacen(c.get(0)?.as_str(), " ", 1)
    } else {
        first.clone()
    };
    let name = name
        .trim_matches(|c: char| c == '-' || c.is_whitespace())
        .to_string();
    Some((id, name))
}

/// The opening or closing balance LINE gives after its label, for PART when it has none yet.
fn part_balances(part: &mut Held, line: &str) {
    for (label, slot) in [
        (&*OPENING, &mut part.opening),
        (&*CLOSING, &mut part.closing),
    ] {
        if slot.is_none()
            && let Some(m) = label.find(line)
            && let Some(c) = AFTER_LABEL.captures(&line[m.end()..])
        {
            *slot = signed(&c[1]);
        }
    }
}

/// The statement in TEXT, the text of a PDF statement with its layout; TODAY settles the year
/// of dates when the statement gives none.
pub fn read(text: &str, today: NaiveDate) -> Statement {
    // some statements print a "-" after every amount and money heading, which is no minus sign;
    // it is taken out, keeping each amount where it is
    let text: Cow<str> = if text
        .lines()
        .any(|l| columns(l).is_some() && DECOR_WORD.is_match(l))
    {
        let t = DECOR_AMOUNT.replace_all(text, "${1} ");
        Cow::Owned(DECOR_ALONE.replace_all(&t, "${1} ${2}").into_owned())
    } else {
        Cow::Borrowed(text)
    };
    let text = text.as_ref();
    let head: String = text.lines().take(80).collect::<Vec<_>>().join("\n");
    let mut st = Statement {
        card: CARD.is_match(text),
        ..Statement::default()
    };
    if let Some(c) = PERIOD.captures(&head) {
        st.from = full(&c[1]);
        st.to = full(&c[2]);
    }
    if st.to.is_none() {
        st.to = DATED
            .find_iter(&head)
            .filter_map(|m| full(m.as_str()))
            .max();
    }
    let last4 = |c: regex::Captures| {
        let d: String = c[1].chars().filter(char::is_ascii_digit).collect();
        d[d.len() - 4..].to_string()
    };
    st.digits = ENDING_IN
        .captures(&head)
        .map(last4)
        .or_else(|| NUMBER.captures(&head).map(last4))
        .or_else(|| number_under(&text.lines().take(80).collect::<Vec<_>>()));
    for d in ENDING_IN
        .captures_iter(text)
        .chain(NUMBER.captures_iter(text))
        .map(last4)
    {
        if st.digits.as_ref() != Some(&d) && !st.others.contains(&d) {
            st.others.push(d);
        }
    }
    let all: Vec<&str> = text.lines().collect();
    st.opening = labeled(&all, &OPENING);
    st.closing = labeled(&all, &CLOSING);
    let to = st.to.unwrap_or(today);

    let mut cols: Vec<(Col, usize, usize)> = vec![];
    // in a statement with column headings, the dated lines above the first are no transactions
    // (a summary beside a due date, laid out on one line)
    let mut headed = !text
        .lines()
        .any(|l| columns(l).is_some() && !LEAD.is_match(l));
    let mut section: Option<Side> = None;
    // the parts of a statement that holds several accounts, each under a heading with its id,
    // and the one the lines are in now (none after its closing balance)
    let mut parts: Vec<Held> = vec![];
    let mut part: Option<usize> = None;
    // where each line read is, for the lines outside every part
    let mut wheres: Vec<String> = vec![];
    // where the description of the line read last starts (in characters), while the next
    // lines may carry it on
    let mut open: Option<usize> = None;
    // a dated line without an amount, whose amount may come on a line below: its date, its
    // description so far, where that starts, and the line
    let mut waiting: Option<(String, String, usize, String)> = None;
    let indent = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
    let tidy = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    for (n, line) in text.lines().enumerate() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            (open, waiting) = (None, None);
            continue;
        }
        if let Some(c) = columns(line).filter(|_| !LEAD.is_match(line)) {
            (cols, open, waiting, headed) = (c, None, None, true);
            continue;
        }
        let lead = LEAD.captures(line);
        if lead.is_none()
            && let Some((id, name)) = held_heading(line)
        {
            let i = parts.iter().position(|p| p.id == id).unwrap_or_else(|| {
                parts.push(Held {
                    id,
                    name,
                    ..Held::default()
                });
                parts.len() - 1
            });
            part_balances(&mut parts[i], line);
            (part, open, waiting) = (Some(i), None, None);
            continue;
        }
        if lead.is_none()
            && let Some(i) = part
        {
            part_balances(&mut parts[i], line);
        }
        let (date, from, before, at) = match &lead {
            Some(cap) => {
                let body = cap.get(4).expect("a description");
                let at = line[..body.start()].chars().count();
                (cap[2].to_string(), body.start(), String::new(), at)
            }
            None => {
                let trimmed = line.trim();
                let has_money = ANY_MONEY.is_match(trimmed);
                let near = |start: usize| indent(line) + 2 >= start && indent(line) <= start + 4;
                match waiting.take() {
                    // the amount line of a transaction whose description began above
                    Some((date, desc, at, _)) if has_money && near(at) => {
                        let first = line.len() - line.trim_start().len();
                        (date, first, desc, at)
                    }
                    // more of a description still waiting for its amount
                    Some((date, desc, at, raw)) if near(at) => {
                        waiting = Some((date, format!("{desc} {trimmed}"), at, raw));
                        continue;
                    }
                    w => {
                        if let Some((_, _, _, raw)) = w
                            && ANY_MONEY.is_match(&raw)
                        {
                            st.skipped
                                .push(format!("{raw} (the amount is not at the end)"));
                        }
                        // more of the description of the line above
                        if let Some(start) = open
                            && !has_money
                            && near(start)
                            && let Some(last) = st.lines.last_mut()
                        {
                            last.description = format!("{} {trimmed}", last.description);
                            continue;
                        }
                        open = None;
                        if trimmed.split_whitespace().count() <= 6
                            && !trimmed.chars().any(|c| c.is_ascii_digit())
                        {
                            section =
                                match (SECTION_IN.is_match(trimmed), SECTION_OUT.is_match(trimmed))
                                {
                                    (true, false) => Some(Side::In),
                                    (false, true) => Some(Side::Out),
                                    _ if trimmed.to_lowercase().contains("transaction") => None,
                                    _ => section,
                                };
                        }
                        continue;
                    }
                }
            }
        };
        open = None;
        if lead.is_some()
            && let Some((_, _, _, raw)) = waiting.take()
            && ANY_MONEY.is_match(&raw)
        {
            st.skipped
                .push(format!("{raw} (the amount is not at the end)"));
        }
        let (amounts, cut) = tail(line, from);
        let description = tidy(&format!("{before} {}", &line[from..cut.max(from)]));
        let where_ = format!("line {}: {}", n + 1, tidy(line));
        if amounts.is_empty() {
            if description.chars().filter(|c| c.is_alphabetic()).count() >= 2 {
                waiting = Some((date, description, at, where_));
            }
            continue;
        }
        if description.chars().filter(|c| c.is_alphabetic()).count() < 2 {
            continue;
        }
        if NOT_A_LINE.is_match(&description) {
            // a part's balance forward and ending balance, as dated lines: its last amount
            if let Some(i) = part
                && let Some((v, neg, _, _)) = amounts.last()
            {
                let v = Some(if *neg { -v } else { *v });
                let p = &mut parts[i];
                if OPENING.find(&description).is_some_and(|m| m.start() == 0) {
                    p.opening = p.opening.or(v);
                } else if CLOSING.find(&description).is_some_and(|m| m.start() == 0) {
                    p.closing = p.closing.or(v);
                    part = None;
                }
            }
            continue;
        }
        if !headed {
            continue;
        }
        let Some(date) = date_in(&date, st.from, to) else {
            st.skipped.push(format!("{where_} (no such date)"));
            continue;
        };
        // each amount by its column: the money, and the balance after it
        let mut money_cols = vec![];
        let mut balance = None;
        for (i, (v, neg, s, e)) in amounts.iter().enumerate() {
            let col = if cols.is_empty() {
                // without headings: an amount, then the balance
                (amounts.len() == 2 && i == 1).then_some(Col::Balance)
            } else {
                column_of(&cols, *s, *e)
            };
            match col {
                Some(Col::Balance) => balance = Some(if *neg { -v } else { *v }),
                c => money_cols.push((*v, *neg, c)),
            }
        }
        let [(amount, negative, col)] = money_cols[..] else {
            // a line with only its balance moves no money (an account opened)
            if money_cols.is_empty() && balance.is_some() {
                continue;
            }
            st.skipped.push(format!(
                "{where_} ({} amounts where one was expected)",
                money_cols.len()
            ));
            continue;
        };
        let side = match col {
            Some(Col::In) => Side::In,
            Some(Col::Out) => Side::Out,
            _ if negative => Side::Minus,
            _ => section.unwrap_or(Side::Plus),
        };
        st.lines.push(Line {
            date,
            description,
            amount,
            side,
            balance,
            held: part,
        });
        wheres.push(where_);
        open = Some(at);
    }
    // a dated line at the very end still waiting for its amount
    if let Some((_, _, _, raw)) = waiting
        && ANY_MONEY.is_match(&raw)
    {
        st.skipped
            .push(format!("{raw} (the amount is not at the end)"));
    }
    // several accounts, each with its own balances: each line goes to the one it is under
    let held: Vec<usize> = (0..parts.len())
        .filter(|i| parts[*i].opening.is_some() && parts[*i].closing.is_some())
        .collect();
    let lines = std::mem::take(&mut st.lines);
    for (l, where_) in lines.into_iter().zip(wheres) {
        if held.len() < 2 {
            st.lines.push(Line { held: None, ..l });
        } else if let Some(i) = l.held.and_then(|h| held.iter().position(|k| *k == h)) {
            st.lines.push(Line { held: Some(i), ..l });
        } else {
            st.skipped
                .push(format!("{where_} (outside the part of each account)"));
        }
    }
    if held.len() >= 2 {
        st.held = held.iter().map(|i| parts[*i].clone()).collect();
    }
    st
}

/// Words statements and the CSV files of banks, cards and Walmart use for their columns,
/// sections and balances, kept when a file's layout is shown with its contents hidden.
const LAYOUT_WORDS: &[&str] = &[
    "account",
    "accounts",
    "activity",
    "additions",
    "address",
    "adjustments",
    "advances",
    "amount",
    "and",
    "appears",
    "as",
    "available",
    "balance",
    "balances",
    "beginning",
    "by",
    "card",
    "cash",
    "category",
    "charge",
    "charged",
    "charges",
    "check",
    "checking",
    "checks",
    "city",
    "clearing",
    "closing",
    "code",
    "country",
    "cr",
    "credit",
    "credits",
    "daily",
    "date",
    "dates",
    "debit",
    "debits",
    "delivered",
    "delivery",
    "deposit",
    "deposits",
    "description",
    "details",
    "dividend",
    "dividends",
    "dr",
    "due",
    "each",
    "ending",
    "extended",
    "fee",
    "fees",
    "for",
    "from",
    "history",
    "id",
    "in",
    "interest",
    "item",
    "items",
    "limit",
    "member",
    "memo",
    "merchant",
    "method",
    "minimum",
    "name",
    "new",
    "no",
    "number",
    "of",
    "on",
    "opening",
    "order",
    "other",
    "page",
    "paid",
    "payee",
    "payment",
    "payments",
    "period",
    "post",
    "posted",
    "posting",
    "previous",
    "price",
    "product",
    "purchase",
    "purchases",
    "quantity",
    "reference",
    "refunds",
    "returns",
    "running",
    "savings",
    "share",
    "split",
    "starting",
    "state",
    "statement",
    "status",
    "store",
    "subtotal",
    "subtractions",
    "summary",
    "tax",
    "the",
    "this",
    "through",
    "thru",
    "tip",
    "to",
    "total",
    "totals",
    "trans",
    "transaction",
    "transactions",
    "type",
    "usd",
    "withdrawal",
    "withdrawals",
    "year",
    "your",
    "zip",
];

/// TEXT with every letter and digit hidden (letters as x or X, digits as 9), except month
/// names and the words statements use for their columns, sections and balances: the layout of
/// a statement without what is in it.
pub fn layout(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        let low = word.to_lowercase();
        if LAYOUT_WORDS.contains(&low.as_str()) || MONTH_WORD.is_match(&low) {
            out.push_str(word);
        } else {
            out.extend(
                word.chars()
                    .map(|c| if c.is_uppercase() { 'X' } else { 'x' }),
            );
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_alphabetic() {
            word.push(c);
            continue;
        }
        flush(&mut word, &mut out);
        out.push(if c.is_ascii_digit() { '9' } else { c });
    }
    flush(&mut word, &mut out);
    out
}

/// Whether the lines of PART of ST (None: all of it) add up to its balances, read as a card's
/// or a bank account's statement; and, when they do not, the lines of TEXT, its text, with an
/// amount the size of the gap, with their contents hidden.
fn adds_up(st: &Statement, part: Option<usize>, text: &str) -> String {
    let (open, close) = st.balances(part);
    if open.is_none() || close.is_none() {
        return "no balances to check against".into();
    }
    let fits = |card: bool| {
        [card, !card].iter().any(|signs| {
            balanced(st, part, &rows(st, part, *signs, false), card).is_some_and(|(ok, _)| ok)
        })
    };
    let said = match (fits(true), fits(false)) {
        (true, true) => "yes",
        (true, false) => "yes, as a credit card's",
        (false, true) => "yes, as a bank account's",
        (false, false) => "no",
    };
    if said != "no" {
        return said.into();
    }
    let Some((_, miss)) = balanced(st, part, &rows(st, part, st.card, false), st.card) else {
        return said.into();
    };
    let gap: Vec<String> = text
        .lines()
        .filter(|l| {
            l.split_whitespace().any(|w| {
                JUST_MONEY.is_match(w)
                    && money(w).is_some_and(|(v, _)| (v - miss.abs()).abs() < 0.005)
            })
        })
        .take(4)
        .map(|l| {
            format!(
                "\n    the gap is the amount on: {}",
                layout(&l.split_whitespace().collect::<Vec<_>>().join(" "))
            )
        })
        .collect();
    format!("no{}", gap.concat())
}

/// What girfan found in ST, read from TEXT, without any of its contents: whether it found each
/// part, how many lines, and for each account it holds, when it holds several, whether its
/// lines add up.
pub fn findings(st: &Statement, text: &str) -> String {
    let found = |b: bool| if b { "found" } else { "not found" };
    let period = match (st.from, st.to) {
        (Some(_), Some(_)) => "found",
        (None, Some(_)) => "only a date (its end, or the statement date)",
        _ => "not found",
    };
    let sides = |s: Side| st.lines.iter().filter(|l| l.side == s).count();
    let accounts: String = st
        .held
        .iter()
        .enumerate()
        .map(|(i, h)| {
            format!(
                "\naccount {} of {} ({}, {}): {} lines; they add up to its balances: {}",
                i + 1,
                st.held.len(),
                layout(&h.id),
                layout(&h.name),
                st.lines.iter().filter(|l| l.held == Some(i)).count(),
                adds_up(st, Some(i), text)
            )
        })
        .collect();
    let whole = if st.held.is_empty() {
        format!(
            "\nthe lines add up to the balances: {}",
            adds_up(st, None, text)
        )
    } else {
        accounts
    };
    format!(
        "period: {period}\nlast digits: {}{}\nopening balance: {}\nclosing balance: {}\n\
         reads like a credit card statement: {}\ntransaction lines: {} (by their column: {} in, {} out; \
         by their sign: {} negative, {} not)\nlines with a date and an amount not read: {}{whole}",
        found(st.digits.is_some()),
        if st.others.is_empty() {
            String::new()
        } else {
            format!(
                " (and {} other account{})",
                st.others.len(),
                if st.others.len() == 1 { "" } else { "s" }
            )
        },
        found(st.opening.is_some()),
        found(st.closing.is_some()),
        if st.card { "yes" } else { "no" },
        st.lines.len(),
        sides(Side::In),
        sides(Side::Out),
        sides(Side::Minus),
        sides(Side::Plus),
        st.skipped.len()
    )
}

impl Statement {
    /// The opening and closing balances of PART of the statement, or of the whole when None.
    pub fn balances(&self, part: Option<usize>) -> (Option<f64>, Option<f64>) {
        match part.and_then(|i| self.held.get(i)) {
            Some(h) => (h.opening, h.closing),
            None => (self.opening, self.closing),
        }
    }
}

/// The lines of PART of ST (None: all of a statement that holds one account) as transactions
/// of a card (CARD) or a bank account: positive for money out, as girfan keeps them, or the
/// other way round with FLIP.
pub fn rows(st: &Statement, part: Option<usize>, card: bool, flip: bool) -> Vec<Row> {
    st.lines
        .iter()
        .filter(|l| l.held == part)
        .map(|l| {
            let out = match l.side {
                Side::Out => true,
                Side::In => false,
                Side::Plus => card,
                Side::Minus => !card,
            };
            Row {
                date: l.date.to_string(),
                description: l.description.clone(),
                merchant: None,
                category: None,
                amount: if out != flip { l.amount } else { -l.amount },
                balance: l.balance,
                kind: None,
                id: None,
            }
        })
        .collect()
}

/// Whether ROWS add up to the change between the opening and closing balances of PART of the
/// statement, or of the whole when None (a card's balance is what you owe), and by how much
/// they miss; None when the statement shows no such balances.
pub fn balanced(
    st: &Statement,
    part: Option<usize>,
    rows: &[Row],
    card: bool,
) -> Option<(bool, f64)> {
    let (open, close) = st.balances(part);
    let (open, close) = (open?, close?);
    let out: f64 = rows.iter().map(|r| r.amount).sum();
    let change = if card { out } else { -out };
    let miss = (close - open) - change;
    Some((miss.abs() < 0.005, miss))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A one-page PDF of TEXT, each line printed in a fixed-width font as it is.
    pub fn sample_pdf(text: &str) -> Vec<u8> {
        let esc = |l: &str| {
            l.replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)")
        };
        let content: String = std::iter::once("BT /F1 8 Tf\n".to_string())
            .chain(
                text.lines()
                    .enumerate()
                    .map(|(i, l)| format!("1 0 0 1 30 {} Tm ({}) Tj\n", 760 - 11 * i, esc(l))),
            )
            .chain(std::iter::once("ET\n".to_string()))
            .collect();
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_string(),
        ];
        let mut out = String::from("%PDF-1.4\n");
        let mut at = vec![];
        for (i, o) in objects.iter().enumerate() {
            at.push(out.len());
            out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let xref = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for a in at {
            out += &format!("{a:010} 00000 n \n");
        }
        out += &format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        );
        out.into_bytes()
    }

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    pub const CARD_TEXT: &str = "
                                             Sample Card Services
   Platinum Card | Account ending in 4321                         Oct 15, 2026 - Nov 14, 2026

   Previous Balance       Payments      Other Credits    Transactions    New Balance
   $1,000.00              - $500.00     - $25.00         $310.40         $785.40

   Payment Due Date: Dec 9, 2026          Minimum Payment Due: $25.00

   Payments, Credits and Adjustments
   Trans Date    Post Date    Description                                          Amount
   Oct 28        Oct 28       ONLINE PAYMENT THANK YOU                           - $500.00
   Nov 2         Nov 3        RETURN SAMPLE OUTDOOR STORE                         - $25.00

   Transactions
   Trans Date    Post Date    Description                                          Amount
   Oct 16        Oct 17       COFFEE ROASTERS ANYTOWN ST                             $5.75
   Oct 30        Oct 31       GROCERY MARKET #221 ANYTOWN ST                       $104.65
   Nov 12        Nov 13       AIRLINE TICKET 0012345678                            $200.00
                              PASSENGER: SAMPLE TRAVELER

   Total Transactions for This Period                                              $310.40
";

    pub const BANK_TEXT: &str = "
   Sample Credit Union                                      Statement period 11/01/2026 to 11/30/2026
   Everyday Checking   Account number: XXXXXX9876

   Beginning balance on 11/1                                    $2,000.00
   Ending balance on 11/30                                      $3,190.00

   Transaction history
                                                      Deposits/       Withdrawals/      Ending daily
   Date      Number  Description                      Additions       Subtractions          balance
   11/3              PAYROLL SAMPLE EMPLOYER          1,500.00                              3,500.00
   11/5      1201    Check                                                 300.00           3,200.00
   11/20             POWER COMPANY AUTOPAY                                  10.00           3,190.00
                     REF 99812
   11/30             Ending balance                                                          3,190.00

   Totals                                             $1,500.00          $310.00
";

    /// A credit union's statement holding a savings and a checking account, each with its own
    /// balances; the checking account goes on over a page.
    pub const UNION_TEXT: &str = "
                                                                      Account Number:         0000123456
Statement Period: 10/01/2026 thru 10/31/2026                                                        Page 1 of 2
Account Summary
Type                                    Starting Balance   Total Deposits Total Withdrawals Ending Balance
0001 SHARE SAVINGS                                 50.00             0.12            -20.00          30.12
0010 BASIC CHECKING                               400.00         1,250.00         -1,100.00         550.00
ID 0001 - SHARE SAVINGS                                                              Dividends Paid YTD: 1.05
Date         Transaction Description                              Withdrawal            Deposit       Balance
10/01/2026   Balance Forward                                                                            50.00
10/05/2026   Withdrawal Home Banking Transfer                         -20.00                            30.00
             To SAMPLE CHECKING Share
             0010
10/31/2026   Deposit Dividend 0.500%                                                       0.12         30.12
                 Annual Percentage Yield Earned 0.500% from 10/1/2026 through 10/31/2026
10/31/2026   Ending Balance                                                                             30.12
ID 0010 - BASIC CHECKING                                                             Dividends Paid YTD: 0.00
Date         Transaction Description                              Withdrawal            Deposit       Balance
10/01/2026   Balance Forward                                                                           400.00
10/03/2026   Deposit ACH Sample Employer                                               1,230.00      1,630.00
             TYPE: PAYROLL ID: 1234567890
10/09/2026   Draft 101                                               -600.00                         1,030.00
                                                Account Number:                Statement Period:
                                                  0000123456               10/01/2026 - 10/31/2026
                                                                                                    Page 2 of 2
ID 0010 - BASIC CHECKING (Continued)
Date         Transaction Description                              Withdrawal            Deposit       Balance
10/12/2026   Deposit Home Banking Transfer                                                20.00      1,050.00
             From SAMPLE SAVINGS Share
10/20/2026   Withdrawal ACH Power Company                            -500.00                           550.00
10/31/2026   Ending Balance                                                                            550.00
Draft Summary
 Number Date             Amount
 101        10-09        600.00
";

    /// The same credit union's older layout, with a "-" after every amount and money heading.
    pub const OLD_UNION_TEXT: &str = "
                                                            Member Statement
                                                            Member Number: xxxxxx3456
                                                            Statement For: 09/01/2026 - 09/30/2026
Your Account Balances as of 09/30
Share Savings ID 0001                        $30.12-
Basic Checking ID 0010                       550.00-
Account Balance Total                       $580.12-
SHARE SAVINGS ID 0001                                                           Beginning Balance        $40.00-
                                                                              1 Total Deposits for         0.12-
                                                                              1 Total Withdrawals for     10.00-
Annual Percentage Yield Earned 0.500% from 09/01/2026 through 09/30/2026           Ending Balance        $30.12-
Date   Transaction Description                                                  Withdrawal-        Deposit    Balance-
09/05  Withdrawal Home Banking Transfer To Share 0010                               $10.00-                    $30.00-
09/30  Deposit Dividend 0.500%                                                            -           0.12      30.12-
BASIC CHECKING ID 0010                                                          Beginning Balance       $300.00-
                                                                              2 Total Deposits for       310.00-
                                                                              1 Total Withdrawals for     60.00-
                                                                                   Ending Balance       $550.00-
Date   Transaction Description                                                  Withdrawal-        Deposit    Balance-
09/05  Deposit Home Banking Transfer From Share 0001                                      -          10.00     310.00-
09/15  Withdrawal ACH Phone Company TYPE: PAYMENT ID: 1234567890                     60.00-                    250.00-
       NAME: SAMPLE MEMBER
09/25  Deposit ACH Sample Employer TYPE: PAYROLL                                          -         300.00     550.00-
";

    /// A statement holding two accounts, with dates such as SEP14 and the member number under
    /// its label, and a table of the deposits after the accounts.
    const FEDERAL_TEXT: &str = "
                                                         Account Statement
                                              MEMBER #             STATEMENT PERIOD                     PAGE
                                                7654321              09-01-26 to 09-30-26             1 of 1
Sample Federal Credit Union
 PRIMARY SAVINGS                                                SUFX# 1
DATE      TRANSACTION DESCRIPTION                      WITHDRAWALS          DEPOSITS         BALANCE
          PREVIOUS BALANCE                                                                      0.00
SEP14     NEW ACCOUNT                                                                           0.00
SEP14     DEPOSIT                                                             100.00          100.00
SEP15     TRANSFER FROM/TO 2                                -25.00                             75.00
SEP30     DIVIDEND                                                              0.05           75.05
          *** ANNUAL PERCENTAGE YIELD EARNED FROM 09-01-26 THRU 09-30-26 IS 0.10% ***
SEP30     NEW BALANCE                                                                          75.05
 FREE CHECKING                                                  SUFX# 2
DATE      TRANSACTION DESCRIPTION                      WITHDRAWALS          DEPOSITS         BALANCE
          PREVIOUS BALANCE                                                                      0.00
SEP14     NEW ACCOUNT                                                                           0.00
SEP15     TRANSFER FROM/TO 1                                                   25.00           25.00
SEP20     POS SAMPLE GROCERY                                -12.50                             12.50
          SAMPLE GROCERY ANYTOWN ST 123456
SEP30     NEW BALANCE                                                                          12.50
DEPOSITS, DIVIDENDS AND OTHER CREDITS
   DATE        AMOUNT              DATE         AMOUNT
  SEP14        100.00             SEP15          25.00
TOTAL DEPOSITS AND OTHER CREDITS            2        125.00
";

    /// A card statement whose summary is laid out beside its due date.
    const BESIDE_TEXT: &str = "
                                        Sample Card | Account ending in 2468
                                                  Nov 1, 2026 - Nov 30, 2026
   Payment Due Date           For online payments, the        Previous Balance               $100.00
   Dec 25, 2026               cutoff is 8 p.m. ET             Payments                     - $100.00
   New Balance                Minimum Payment Due             Transactions                  + $42.00
   $42.00                     $25.00                          New Balance                   = $42.00
   Trans Date    Post Date    Description                                                     Amount
   Nov 20        Nov 20       ONLINE PAYMENT                                               - $100.00
   Nov 21        Nov 22       SAMPLE BOOKSTORE                                                $42.00
";

    const SIGNED_TEXT: &str = "
Sample Bank                     STATEMENT DATE 12/31/2026
Date         Description                          Amount        Balance
12/02/2026   DEPOSIT MOBILE                        250.00        750.00
12/04/2026   DEBIT CARD COFFEE                      -4.25        745.75
12/09/2026   ATM WITHDRAWAL                        -40.00        705.75
12/11/2026   DEBIT CARD 12/10 BOOKS (online)      (12.00)        693.75
";

    #[test]
    fn a_card_statement() {
        let st = read(CARD_TEXT, d("2026-12-07"));
        assert_eq!(
            (st.from, st.to),
            (Some(d("2026-10-15")), Some(d("2026-11-14")))
        );
        assert_eq!(st.digits.as_deref(), Some("4321"));
        assert_eq!((st.opening, st.closing), (Some(1000.0), Some(785.40)));
        assert!(st.card && st.skipped.is_empty(), "{:?}", st.skipped);
        let shown: Vec<String> = rows(&st, None, true, false)
            .iter()
            .map(|r| format!("{} {} {:.2}", r.date, r.description, r.amount))
            .collect();
        assert_eq!(
            shown,
            [
                "2026-10-28 ONLINE PAYMENT THANK YOU -500.00",
                "2026-11-02 RETURN SAMPLE OUTDOOR STORE -25.00",
                "2026-10-16 COFFEE ROASTERS ANYTOWN ST 5.75",
                "2026-10-30 GROCERY MARKET #221 ANYTOWN ST 104.65",
                "2026-11-12 AIRLINE TICKET 0012345678 PASSENGER: SAMPLE TRAVELER 200.00",
            ]
        );
        assert_eq!(
            balanced(&st, None, &rows(&st, None, true, false), true).map(|b| b.0),
            Some(true)
        );
        // read the other way round, they do not add up
        assert_eq!(
            balanced(&st, None, &rows(&st, None, true, true), true).map(|b| b.0),
            Some(false)
        );
    }

    #[test]
    fn a_bank_statement_with_columns() {
        let st = read(BANK_TEXT, d("2026-12-07"));
        assert_eq!(st.digits.as_deref(), Some("9876"));
        assert_eq!((st.opening, st.closing), (Some(2000.0), Some(3190.0)));
        assert!(!st.card);
        let r = rows(&st, None, false, false);
        let shown: Vec<String> = r
            .iter()
            .map(|r| {
                format!(
                    "{} {} {:.2} {:?}",
                    r.date, r.description, r.amount, r.balance
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                "2026-11-03 PAYROLL SAMPLE EMPLOYER -1500.00 Some(3500.0)",
                "2026-11-05 1201 Check 300.00 Some(3200.0)",
                "2026-11-20 POWER COMPANY AUTOPAY REF 99812 10.00 Some(3190.0)",
            ]
        );
        assert_eq!(balanced(&st, None, &r, false).map(|b| b.0), Some(true));
    }

    #[test]
    fn signed_amounts_and_a_statement_date() {
        let st = read(SIGNED_TEXT, d("2027-01-05"));
        assert_eq!(st.to, Some(d("2026-12-31")));
        assert_eq!((st.opening, st.closing), (None, None));
        let r = rows(&st, None, false, false);
        let amounts: Vec<f64> = r.iter().map(|r| r.amount).collect();
        assert_eq!(amounts, [-250.0, 4.25, 40.0, 12.0]);
        assert_eq!(r[3].description, "DEBIT CARD 12/10 BOOKS (online)");
        assert_eq!(r[3].balance, Some(693.75));
        assert_eq!(balanced(&st, None, &r, false), None);
    }

    const WRAPPED_TEXT: &str = "
   Opening balance                  $1,000.00
   Closing balance                  $1,092.25

   Date    Description                                     Deposits    Withdrawals        Balance
   11/3    Purchase authorized on 11/01 Sample Coffee Store
           12345 Anytown ST S386305570123456 Card 1234                        5.75         994.25
   11/4    Online transfer from Savings ref #IB0X            100.00                      1,094.25
   11/6    Fee 2.00 for paper statement
   11/7    ATM fee                                                            2.00       1,092.25
";

    #[test]
    fn amounts_below_their_description() {
        let st = read(WRAPPED_TEXT, d("2026-12-07"));
        let r = rows(&st, None, false, false);
        let shown: Vec<String> = r
            .iter()
            .map(|r| format!("{} {} {:.2}", r.date, r.description, r.amount))
            .collect();
        assert_eq!(
            shown,
            [
                "2026-11-03 Purchase authorized on 11/01 Sample Coffee Store 12345 Anytown ST S386305570123456 Card 1234 5.75",
                "2026-11-04 Online transfer from Savings ref #IB0X -100.00",
                "2026-11-07 ATM fee 2.00",
            ]
        );
        assert_eq!(st.skipped.len(), 1);
        assert!(
            st.skipped[0]
                .ends_with("11/6 Fee 2.00 for paper statement (the amount is not at the end)")
        );
        assert_eq!(balanced(&st, None, &r, false).map(|b| b.0), Some(true));
    }

    #[test]
    fn the_text_of_a_pdf() {
        // pdftotext lays the columns out again; the same transactions come out
        let text = super::text(&sample_pdf(BANK_TEXT)).unwrap();
        let st = read(&text, d("2026-12-07"));
        let from_text = read(BANK_TEXT, d("2026-12-07"));
        let shown = |st: &Statement| -> Vec<String> {
            rows(st, None, false, false)
                .iter()
                .map(|r| format!("{} {} {:.2}", r.date, r.description, r.amount))
                .collect()
        };
        assert_eq!(shown(&st), shown(&from_text));
        assert_eq!(
            (st.digits, st.opening, st.closing),
            (Some("9876".into()), Some(2000.0), Some(3190.0))
        );
        assert!(super::text(b"%PDF-1.4 not really").is_err());
    }

    #[test]
    fn statements_that_hold_several_accounts() {
        let shown = |st: &Statement, part: usize| -> Vec<String> {
            rows(st, Some(part), false, false)
                .iter()
                .map(|r| format!("{} {} {:.2}", r.date, r.description, r.amount))
                .collect()
        };
        let held = |st: &Statement| -> Vec<String> {
            st.held
                .iter()
                .map(|h| format!("{} {} {:?} {:?}", h.id, h.name, h.opening, h.closing))
                .collect()
        };
        let adds_up = |st: &Statement| {
            (0..st.held.len()).all(|i| {
                balanced(st, Some(i), &rows(st, Some(i), false, false), false).is_some_and(|b| b.0)
            })
        };

        let st = read(UNION_TEXT, d("2026-12-07"));
        assert_eq!(st.digits.as_deref(), Some("3456"));
        assert_eq!(
            held(&st),
            [
                "ID 1 SHARE SAVINGS Some(50.0) Some(30.12)",
                "ID 10 BASIC CHECKING Some(400.0) Some(550.0)"
            ]
        );
        assert_eq!(
            shown(&st, 0),
            [
                "2026-10-05 Withdrawal Home Banking Transfer To SAMPLE CHECKING Share 0010 20.00",
                "2026-10-31 Deposit Dividend 0.500% Annual Percentage Yield Earned 0.500% from \
                 10/1/2026 through 10/31/2026 -0.12"
            ]
        );
        // the checking account goes on after the page break, under its "(Continued)" heading
        assert_eq!(
            shown(&st, 1),
            [
                "2026-10-03 Deposit ACH Sample Employer TYPE: PAYROLL ID: 1234567890 -1230.00",
                "2026-10-09 Draft 101 600.00",
                "2026-10-12 Deposit Home Banking Transfer From SAMPLE SAVINGS Share -20.00",
                "2026-10-20 Withdrawal ACH Power Company 500.00"
            ]
        );
        assert!(adds_up(&st) && st.skipped.is_empty(), "{:?}", st.skipped);

        // a "-" after each amount is no minus sign; the balances are in a box above the lines
        let st = read(OLD_UNION_TEXT, d("2026-12-07"));
        assert_eq!(
            (st.from, st.to),
            (Some(d("2026-09-01")), Some(d("2026-09-30")))
        );
        assert_eq!(st.digits.as_deref(), Some("3456"));
        assert_eq!(
            held(&st),
            [
                "ID 1 Share Savings Some(40.0) Some(30.12)",
                "ID 10 Basic Checking Some(300.0) Some(550.0)"
            ]
        );
        assert_eq!(
            shown(&st, 0),
            [
                "2026-09-05 Withdrawal Home Banking Transfer To Share 0010 10.00",
                "2026-09-30 Deposit Dividend 0.500% -0.12"
            ]
        );
        assert_eq!(shown(&st, 1).len(), 3);
        assert!(adds_up(&st) && st.skipped.is_empty(), "{:?}", st.skipped);

        // dates such as SEP14, the member number under its label; a line with only a balance
        // moves no money, and the table of deposits after the accounts is in neither
        let st = read(FEDERAL_TEXT, d("2026-12-07"));
        assert_eq!(
            (st.from, st.to),
            (Some(d("2026-09-01")), Some(d("2026-09-30")))
        );
        assert_eq!(st.digits.as_deref(), Some("4321"));
        assert_eq!(
            held(&st),
            [
                "SUFX#1 PRIMARY SAVINGS Some(0.0) Some(75.05)",
                "SUFX#2 FREE CHECKING Some(0.0) Some(12.5)"
            ]
        );
        assert_eq!(
            shown(&st, 1),
            [
                "2026-09-15 TRANSFER FROM/TO 1 -25.00",
                "2026-09-20 POS SAMPLE GROCERY SAMPLE GROCERY ANYTOWN ST 123456 12.50"
            ]
        );
        assert_eq!(shown(&st, 0).len(), 3);
        assert!(adds_up(&st));
        assert_eq!(st.skipped.len(), 1);
        assert!(
            st.skipped[0].ends_with("SEP14 100.00 SEP15 25.00 (outside the part of each account)"),
            "{:?}",
            st.skipped
        );
        let found = findings(&st, FEDERAL_TEXT);
        assert!(
            found.contains(
                "account 2 of 2 (XXXX#9, XXXX CHECKING): 2 lines; they add up to its balances: \
                 yes, as a bank account's"
            ),
            "{found}"
        );

        // statements of one account are read as before
        assert!(read(BANK_TEXT, d("2026-12-07")).held.is_empty());
        assert!(read(CARD_TEXT, d("2026-12-07")).held.is_empty());
    }

    #[test]
    fn a_summary_beside_the_due_date_is_no_line() {
        let st = read(BESIDE_TEXT, d("2026-12-07"));
        assert_eq!((st.opening, st.closing), (Some(100.0), Some(42.0)));
        let r = rows(&st, None, true, false);
        assert_eq!(
            r.iter()
                .map(|r| format!("{} {:.2}", r.description, r.amount))
                .collect::<Vec<_>>(),
            ["ONLINE PAYMENT -100.00", "SAMPLE BOOKSTORE 42.00"]
        );
        assert_eq!(balanced(&st, None, &r, true).map(|b| b.0), Some(true));
        assert!(st.skipped.is_empty(), "{:?}", st.skipped);
        // without its payment, findings name the masked lines with an amount the gap's size
        let off: String = BESIDE_TEXT
            .lines()
            .filter(|l| !l.contains("ONLINE PAYMENT"))
            .map(|l| format!("{l}\n"))
            .collect();
        let found = findings(&read(&off, d("2026-12-07")), &off);
        assert!(
            found.contains(
                "the gap is the amount on: Dec 99, 9999 xxxxxx xx 9 x.x. XX Payments - $999.99"
            ),
            "{found}"
        );
        assert!(
            !found.contains("100") && !found.contains("cutoff"),
            "{found}"
        );
    }

    #[test]
    fn several_accounts_in_one_statement() {
        let text = format!("{BANK_TEXT}\n   Share Savings   Account number: XXXXXX5555\n");
        let st = read(&text, d("2026-12-07"));
        assert_eq!(
            (st.digits.as_deref(), st.others.clone()),
            (Some("9876"), vec!["5555".to_string()])
        );
        assert!(read(CARD_TEXT, d("2026-12-07")).others.is_empty());
    }

    #[test]
    fn layout_without_contents() {
        let shown =
            layout("Nov 3  COFFEE Roasters #221   Amount $1,204.50\nAccount ending in 4321");
        assert_eq!(
            shown,
            "Nov 9  XXXXXX Xxxxxxxx #999   Amount $9,999.99\nAccount ending in 9999"
        );
        let found = findings(&read(CARD_TEXT, d("2026-12-07")), CARD_TEXT);
        assert!(found.contains(
            "transaction lines: 5 (by their column: 0 in, 0 out; by their sign: 2 negative, 3 not)"
        ));
        // a card's statement adds up read as a bank account's with its signs the other way round
        assert!(
            found.ends_with("the lines add up to the balances: yes"),
            "{found}"
        );
        let found = findings(&read(BANK_TEXT, d("2026-12-07")), BANK_TEXT);
        assert!(
            found.ends_with("the lines add up to the balances: yes, as a bank account's"),
            "{found}"
        );
        assert!(!found.contains("4321") && !found.contains("785"));
    }

    #[test]
    fn dates_take_the_year_of_the_period() {
        let (from, to) = (Some(d("2026-12-15")), d("2027-01-14"));
        assert_eq!(date_in("Dec 20", from, to), Some(d("2026-12-20")));
        assert_eq!(date_in("1/3", from, to), Some(d("2027-01-03")));
        assert_eq!(date_in("12/20/25", from, to), Some(d("2025-12-20")));
        assert_eq!(date_in("2/30", from, to), None);
        assert_eq!(money("- $1,200.50"), Some((1200.5, true)));
        assert_eq!(money("15.00 CR"), Some((15.0, true)));
        assert_eq!(money("$9.99"), Some((9.99, false)));
    }
}
