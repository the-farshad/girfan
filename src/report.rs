//! What the dashboards show, worked out from the database.
//!
//! Amounts: positive is money going out, negative is money coming in. Spending is
//! everything going out except transfers between your own accounts, income, and credit card
//! payments (the card purchases themselves are already counted).

use crate::util::money;
use chrono::{Datelike, Duration, NaiveDate};
use rusqlite::{Connection, Row};

pub const CARD_PAYMENT: &str = "LOAN_PAYMENTS_CREDIT_CARD_PAYMENT";
const NOT_SPENDING: &[&str] = &["INCOME", "TRANSFER_IN", "TRANSFER_OUT"];
pub const BIG_CHARGE: f64 = 500.0;
pub const DUE_DAYS: f64 = 5.0;

type R<T> = rusqlite::Result<T>;

pub fn is_spending(category: Option<&str>, detail: Option<&str>) -> bool {
    !category.is_some_and(|c| NOT_SPENDING.contains(&c)) && detail != Some(CARD_PAYMENT)
}

pub fn is_debt(kind: Option<&str>) -> bool {
    matches!(kind, Some("credit" | "loan"))
}

/// FOOD_AND_DRINK -> "Food and drink".
pub fn label(category: Option<&str>) -> String {
    let s = category
        .unwrap_or("UNCATEGORIZED")
        .replace('_', " ")
        .to_lowercase();
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

pub fn when(days: i64) -> String {
    match days {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        d if d > 0 => format!("in {d} days"),
        d => format!("{} days ago", -d),
    }
}

pub struct Account {
    pub id: Option<String>,
    pub institution: Option<String>,
    pub name: Option<String>,
    pub mask: Option<String>,
    pub kind: Option<String>,
    pub subtype: Option<String>,
    pub current: Option<f64>,
    pub available: Option<f64>,
    pub limit: Option<f64>,
}

impl Account {
    fn from(r: &Row) -> R<Self> {
        Ok(Account {
            id: r.get("account_id").ok(),
            institution: r.get("institution")?,
            name: r.get("name")?,
            mask: r.get("mask")?,
            kind: r.get("type")?,
            subtype: r.get("subtype")?,
            current: r.get("current")?,
            available: r.get("available")?,
            limit: r.get("credit_limit")?,
        })
    }

    /// "Bank Card ··1234", without repeating a name that is also the bank's.
    pub fn title(&self) -> String {
        let (i, n) = (
            self.institution.as_deref().unwrap_or(""),
            self.name.as_deref().unwrap_or(""),
        );
        let base = if i == n || i.is_empty() {
            n.to_string()
        } else if n.is_empty() {
            i.to_string()
        } else {
            format!("{i} {n}")
        };
        match &self.mask {
            Some(m) => format!("{base} ··{m}"),
            None => base,
        }
    }

    pub fn short(&self) -> String {
        let n = self.name.as_deref().unwrap_or("");
        match &self.mask {
            Some(m) => format!("{n} ··{m}"),
            None => n.to_string(),
        }
    }
}

pub fn balances(c: &Connection) -> R<(Vec<Account>, f64, f64)> {
    let rows: Vec<Account> = c
        .prepare("SELECT * FROM accounts ORDER BY institution, type, name")?
        .query_map([], Account::from)?
        .collect::<R<_>>()?;
    let assets = rows
        .iter()
        .filter(|a| !is_debt(a.kind.as_deref()))
        .filter_map(|a| a.current)
        .sum();
    let debts = rows
        .iter()
        .filter(|a| is_debt(a.kind.as_deref()))
        .filter_map(|a| a.current)
        .sum();
    Ok((rows, assets, debts))
}

pub struct Card {
    pub account: Account,
    pub statement_balance: Option<f64>,
    pub minimum: Option<f64>,
    pub due_date: Option<String>,
    pub overdue: bool,
    pub days: Option<i64>,
    pub paid: bool,
    pub used: Option<f64>,
}

pub fn cards(c: &Connection, today: NaiveDate) -> R<Vec<Card>> {
    let mut st = c.prepare(
        "SELECT a.*, k.statement_balance, k.statement_date, k.minimum_payment, k.due_date, k.last_payment, \
         k.last_payment_date, k.overdue FROM accounts a LEFT JOIN cards k USING (account_id) \
         WHERE a.type = 'credit' ORDER BY a.institution, a.name")?;
    let rows = st.query_map([], |r| {
        let account = Account::from(r)?;
        let due: Option<String> = r.get("due_date")?;
        let (statement_date, last_date): (Option<String>, Option<String>) =
            (r.get("statement_date")?, r.get("last_payment_date")?);
        let (minimum, last): (Option<f64>, Option<f64>) =
            (r.get("minimum_payment")?, r.get("last_payment")?);
        let paid = matches!((&last_date, &statement_date), (Some(l), Some(s)) if l >= s)
            && last.unwrap_or(0.0) >= minimum.unwrap_or(0.0);
        let days = due
            .as_deref()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .map(|d| (d - today).num_days());
        let used = match (account.current, account.limit) {
            (Some(cur), Some(lim)) if lim > 0.0 => Some(cur / lim),
            _ => None,
        };
        Ok(Card {
            statement_balance: r.get("statement_balance")?,
            minimum,
            due_date: due,
            overdue: r.get::<_, Option<bool>>("overdue")?.unwrap_or(false),
            days,
            paid,
            used,
            account,
        })
    })?;
    rows.collect()
}

pub fn setting(c: &Connection, key: &str, default: f64) -> f64 {
    c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or(default)
}

impl Card {
    pub fn due_soon(&self, due_days: f64) -> bool {
        self.days.is_some_and(|d| d >= 0 && (d as f64) <= due_days)
            && !self.paid
            && self.minimum.unwrap_or(0.0) > 0.0
    }
}

#[derive(PartialEq, Debug)]
pub enum Level {
    Red,
    Yellow,
}

/// What needs your attention: Red needs action now, Yellow is worth a look.
pub fn alerts(c: &Connection, today: NaiveDate) -> R<Vec<(Level, String)>> {
    let (big, due_days) = (
        setting(c, "big_charge", BIG_CHARGE),
        setting(c, "due_days", DUE_DAYS),
    );
    let mut out = vec![];
    for k in cards(c, today)? {
        if k.overdue {
            out.push((
                Level::Red,
                format!("{}: payment overdue", k.account.title()),
            ));
        } else if k.due_soon(due_days) {
            out.push((
                Level::Yellow,
                format!(
                    "{}: minimum {} due {} ({})",
                    k.account.title(),
                    money(k.minimum, false),
                    when(k.days.unwrap_or(0)),
                    k.due_date.as_deref().unwrap_or("")
                ),
            ));
        }
        if k.used.is_some_and(|u| u >= 0.9) {
            out.push((
                Level::Yellow,
                format!(
                    "{}: {:.0}% of the limit used",
                    k.account.title(),
                    k.used.unwrap_or(0.0) * 100.0
                ),
            ));
        }
    }
    // a bill or subscription of about its usual amount is no surprise
    let regular = recurring(c, today)?;
    let usual = |t: &Tx| {
        let words = payee(t.merchant.as_deref().unwrap_or(&t.name));
        regular
            .iter()
            .any(|r| r.active && r.words == words && (t.amount - r.amount).abs() <= 0.15 * r.amount)
    };
    let since = (today - Duration::days(7)).to_string();
    for t in transactions(
        c,
        &Filter {
            since: Some(since),
            min_amount: Some(big),
            limit: 100,
            ..Filter::default()
        },
    )? {
        if is_spending(t.category.as_deref(), t.detail.as_deref()) && !usual(&t) {
            let place = t
                .account
                .as_ref()
                .map(|a| format!(" ({})", a.title()))
                .unwrap_or_default();
            out.push((
                Level::Yellow,
                format!(
                    "large charge: {} at {} on {}{place}",
                    money(Some(t.amount), false),
                    t.description(),
                    t.date
                ),
            ));
        }
    }
    for r in regular {
        if let Some(was) = r
            .was
            .filter(|w| r.active && r.amount > *w && (today - r.last).num_days() <= 45)
        {
            out.push((
                Level::Yellow,
                format!(
                    "{} went up from {} to {} ({})",
                    r.name,
                    money(Some(was), false),
                    money(Some(r.amount), false),
                    r.every.to_lowercase()
                ),
            ));
        }
    }
    Ok(out)
}

/// "2026-06" … "2026-11": the last N months, this month last.
pub fn month_keys(today: NaiveDate, n: usize) -> Vec<String> {
    let (mut y, mut m) = (today.year(), today.month());
    let mut keys = vec![];
    for _ in 0..n {
        keys.push(format!("{y:04}-{m:02}"));
        (y, m) = if m > 1 { (y, m - 1) } else { (y - 1, 12) };
    }
    keys.reverse();
    keys
}

fn spending_by(c: &Connection, sql: &str, arg: &str) -> R<Vec<(String, f64)>> {
    let mut st = c.prepare(sql)?;
    let rows = st.query_map([arg], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, f64>(3)?,
        ))
    })?;
    let mut out: Vec<(String, f64)> = vec![];
    for row in rows {
        let (key, category, detail, sum) = row?;
        if is_spending(category.as_deref(), detail.as_deref()) {
            match out.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => *v += sum,
                None => out.push((key, sum)),
            }
        }
    }
    Ok(out)
}

/// Spending per month for the last N months (this month included).
pub fn months(c: &Connection, today: NaiveDate, n: usize) -> R<Vec<(String, f64)>> {
    let keys = month_keys(today, n);
    let found = spending_by(
        c,
        "SELECT substr(date, 1, 7), category, detail, SUM(amount) FROM transactions \
                               WHERE date >= ?1 GROUP BY 1, 2, 3",
        &format!("{}-01", keys[0]),
    )?;
    Ok(keys
        .into_iter()
        .map(|k| {
            let v = found.iter().find(|(m, _)| *m == k).map_or(0.0, |(_, v)| *v);
            (k, v)
        })
        .collect())
}

/// Money that came in during MONTH ("2026-11"): income, not transfers between your accounts.
pub fn income(c: &Connection, month: &str) -> R<f64> {
    c.query_row(
        "SELECT COALESCE(-SUM(amount), 0) FROM transactions WHERE category = 'INCOME' AND substr(date, 1, 7) = ?1",
        [month],
        |r| r.get(0),
    )
}

/// Spending by category in MONTH ("2026-11"), largest first.
pub fn categories(c: &Connection, month: &str) -> R<Vec<(String, f64)>> {
    let mut out: Vec<(String, f64)> = vec![];
    for (cat, v) in spending_by(
        c,
        "SELECT COALESCE(category, 'UNCATEGORIZED'), category, detail, SUM(amount) FROM transactions \
                                    WHERE substr(date, 1, 7) = ?1 GROUP BY 1, 2, 3",
        month,
    )? {
        let name = label(Some(&cat));
        match out.iter_mut().find(|(k, _)| *k == name) {
            Some((_, x)) => *x += v,
            None => out.push((name, v)),
        }
    }
    out.retain(|(_, v)| v.abs() >= 0.005);
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(out)
}

pub struct Tx {
    pub date: String,
    pub name: String,
    pub merchant: Option<String>,
    pub amount: f64,
    pub category: Option<String>,
    pub detail: Option<String>,
    pub pending: bool,
    pub account: Option<Account>,
}

impl Tx {
    pub fn description(&self) -> String {
        self.merchant.clone().unwrap_or_else(|| self.name.clone())
            + if self.pending { " (pending)" } else { "" }
    }
}

#[derive(Default)]
pub struct Filter {
    pub text: Option<String>,
    pub since: Option<String>,
    pub account: Option<String>,
    pub account_id: Option<String>,
    /// As stored, such as FOOD_AND_DRINK, or UNCATEGORIZED.
    pub category: Option<String>,
    pub min_amount: Option<f64>,
    pub limit: usize,
}

/// The latest transactions matching F: words in the description, merchant or category, a
/// first date, an account (bank, name or last 4 digits), and a smallest amount.
pub fn transactions(c: &Connection, f: &Filter) -> R<Vec<Tx>> {
    let mut sql = String::from(
        "SELECT t.date, t.name AS tname, t.merchant, t.amount, t.category, t.detail, t.pending, a.institution, a.name, \
         a.mask, a.type, a.subtype, a.current, a.available, a.credit_limit, t.account_id IN (SELECT account_id FROM accounts) AS known \
         FROM transactions t LEFT JOIN accounts a USING (account_id) WHERE 1 = 1",
    );
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![];
    if let Some(text) = f.text.as_deref().filter(|t| !t.trim().is_empty()) {
        let like = format!(
            "%{}%",
            text.split_whitespace().collect::<Vec<_>>().join("%")
        );
        sql += " AND (t.name LIKE ? OR t.merchant LIKE ? OR replace(t.category, '_', ' ') LIKE ?)";
        args.extend([
            Box::new(like.clone()) as Box<dyn rusqlite::ToSql>,
            Box::new(like.clone()),
            Box::new(like),
        ]);
    }
    if let Some(since) = &f.since {
        sql += " AND t.date >= ?";
        args.push(Box::new(since.clone()));
    }
    if let Some(acct) = f.account.as_deref().filter(|a| !a.trim().is_empty()) {
        sql += " AND (a.name LIKE ? OR a.institution LIKE ? OR a.mask = ?)";
        args.extend([
            Box::new(format!("%{acct}%")) as Box<dyn rusqlite::ToSql>,
            Box::new(format!("%{acct}%")),
            Box::new(acct.to_string()),
        ]);
    }
    if let Some(id) = &f.account_id {
        sql += " AND t.account_id = ?";
        args.push(Box::new(id.clone()));
    }
    if let Some(cat) = &f.category {
        sql += " AND COALESCE(t.category, 'UNCATEGORIZED') = ?";
        args.push(Box::new(cat.clone()));
    }
    if let Some(min) = f.min_amount {
        sql += " AND t.amount >= ?";
        args.push(Box::new(min));
    }
    sql += " ORDER BY t.date DESC, t.rowid DESC LIMIT ?";
    args.push(Box::new(f.limit as i64));
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
        let known: bool = r.get("known")?;
        Ok(Tx {
            date: r.get("date")?,
            name: r.get::<_, Option<String>>("tname")?.unwrap_or_default(),
            merchant: r.get("merchant")?,
            amount: r.get("amount")?,
            category: r.get("category")?,
            detail: r.get("detail")?,
            pending: r.get::<_, Option<bool>>("pending")?.unwrap_or(false),
            account: if known { Some(Account::from(r)?) } else { None },
        })
    })?;
    rows.collect()
}

pub struct Import {
    pub imported: String,
    pub file: String,
    pub account: String,
    pub format: String,
    pub rows: i64,
    pub added: i64,
    pub first: Option<String>,
    pub last: Option<String>,
}

/// The latest LIMIT imports of statement files, newest first.
pub fn imports(c: &Connection, limit: usize) -> R<Vec<Import>> {
    let mut st = c.prepare(
        "SELECT i.imported, i.file, COALESCE(a.name, ''), i.format, i.rows, i.added, i.first_date, i.last_date \
         FROM imports i LEFT JOIN accounts a USING (account_id) ORDER BY i.id DESC LIMIT ?1",
    )?;
    let rows = st.query_map([limit as i64], |r| {
        Ok(Import {
            imported: r.get(0)?,
            file: r.get(1)?,
            account: r.get(2)?,
            format: r.get(3)?,
            rows: r.get(4)?,
            added: r.get(5)?,
            first: r.get(6)?,
            last: r.get(7)?,
        })
    })?;
    rows.collect()
}

/// Walmart items that were not canceled or returned.
const KEPT: &str = "COALESCE(status, '') NOT LIKE '%cancel%' AND COALESCE(status, '') NOT LIKE '%return%' \
                    AND COALESCE(status, '') NOT LIKE '%refund%'";

/// Walmart since SINCE: (orders, their totals, savings, fees, tips).
pub fn walmart_totals(c: &Connection, since: &str) -> R<(i64, f64, f64, f64, f64)> {
    c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(total), 0), COALESCE(SUM(savings), 0), COALESCE(SUM(fees), 0), \
         COALESCE(SUM(tip), 0) FROM orders WHERE date >= ?1",
        [since],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )
}

/// Walmart items since SINCE grouped by BY ("category" or "name"): (group, quantity, spent),
/// most spent first.
pub fn walmart_by(
    c: &Connection,
    by: &str,
    since: &str,
    limit: usize,
) -> R<Vec<(String, f64, f64)>> {
    let group = if by == "name" { "name" } else { "category" };
    let mut st = c.prepare(&format!(
        "SELECT COALESCE(NULLIF({group}, ''), 'Other'), SUM(quantity), SUM(price) FROM order_items \
         WHERE date >= ?1 AND {KEPT} GROUP BY 1 ORDER BY 3 DESC LIMIT ?2"
    ))?;
    let rows = st.query_map(rusqlite::params![since, limit as i64], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })?;
    rows.collect()
}

pub struct Order {
    pub date: String,
    pub id: String,
    pub kind: Option<String>,
    pub items: i64,
    pub total: Option<f64>,
    pub payment: Option<String>,
    pub status: Option<String>,
}

/// The latest LIMIT Walmart orders.
pub fn walmart_orders(c: &Connection, limit: usize) -> R<Vec<Order>> {
    let mut st = c.prepare(
        "SELECT o.date, o.order_id, o.type, (SELECT COUNT(*) FROM order_items i WHERE i.order_id = o.order_id), \
         o.total, o.payment, o.status FROM orders o ORDER BY o.date DESC LIMIT ?1",
    )?;
    let rows = st.query_map([limit as i64], |r| {
        Ok(Order {
            date: r.get(0)?,
            id: r.get(1)?,
            kind: r.get(2)?,
            items: r.get(3)?,
            total: r.get(4)?,
            payment: r.get(5)?,
            status: r.get(6)?,
        })
    })?;
    rows.collect()
}

/// How often a charge comes back: its usual number of days (or months) apart, the range of days
/// allowed between two charges, how many charges show it, and how many come in a year.
struct Cadence {
    name: &'static str,
    days: i64,
    months: u32,
    min: i64,
    max: i64,
    needed: usize,
    per_year: f64,
}

#[rustfmt::skip]
const CADENCES: &[Cadence] = &[
    Cadence { name: "Weekly", days: 7, months: 0, min: 6, max: 8, needed: 4, per_year: 52.0 },
    Cadence { name: "Every two weeks", days: 14, months: 0, min: 12, max: 16, needed: 4, per_year: 26.0 },
    Cadence { name: "Monthly", days: 30, months: 1, min: 26, max: 35, needed: 3, per_year: 12.0 },
    Cadence { name: "Every three months", days: 91, months: 3, min: 80, max: 100, needed: 3, per_year: 4.0 },
    Cadence { name: "Every six months", days: 182, months: 6, min: 165, max: 200, needed: 2, per_year: 2.0 },
    Cadence { name: "Yearly", days: 365, months: 12, min: 350, max: 380, needed: 2, per_year: 1.0 },
];

/// Words that banks and payment services put before the payee's name.
const NOT_PAYEE: &[&str] = &[
    "purchase",
    "authorized",
    "on",
    "recurring",
    "pos",
    "debit",
    "card",
    "ach",
    "checkcard",
    "sq",
    "tst",
    "paypal",
];

/// The words that name who was paid, the same each time: "NETFLIX.COM 866-579-7172 CA" and
/// "Netflix.com 8665797172 CA" both give "netflix com ca". Words with digits (phone, store and
/// reference numbers) are left out.
pub fn payee(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| {
            !w.is_empty()
                && !w.chars().any(|c| c.is_ascii_digit())
                && !NOT_PAYEE.contains(&w.as_str())
        })
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A charge that comes back on a schedule: a subscription, a bill, a membership.
pub struct Recurring {
    /// As the latest charge names it.
    pub name: String,
    /// Words that find its charges among the transactions.
    pub words: String,
    pub every: &'static str,
    /// What one charge costs now: the latest, or the average of the last year's when it varies.
    pub amount: f64,
    pub varies: bool,
    /// The amount before the latest charge, when the latest changed it.
    pub was: Option<f64>,
    pub last: NaiveDate,
    pub next: NaiveDate,
    /// Still charged: the account's statements since the last charge are not long enough to
    /// have missed one.
    pub active: bool,
    pub yearly: f64,
    pub account: Option<String>,
    pub category: Option<String>,
}

struct Charge {
    date: NaiveDate,
    amount: f64,
    name: String,
    account_id: Option<String>,
    account: Option<String>,
    category: Option<String>,
}

fn middle(values: &[f64]) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// CHARGES (by date) as a recurring charge, when they come back on a schedule. ENDS holds the
/// last date in each account's statements.
fn series(
    words: &str,
    charges: &[&Charge],
    ends: &std::collections::HashMap<String, NaiveDate>,
) -> Option<Recurring> {
    // charges on the same day count as one
    let mut days: Vec<(NaiveDate, f64)> = vec![];
    for ch in charges {
        match days.last_mut() {
            Some((d, a)) if *d == ch.date => *a += ch.amount,
            _ => days.push((ch.date, ch.amount)),
        }
    }
    if days.len() < 2 {
        return None;
    }
    let gaps: Vec<i64> = days
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).num_days())
        .collect();
    let mut sorted = gaps.clone();
    sorted.sort();
    let typical = sorted[sorted.len() / 2];
    let cad = CADENCES
        .iter()
        .find(|c| (c.min..=c.max).contains(&typical))?;
    let fit = gaps
        .iter()
        .filter(|g| (cad.min..=cad.max).contains(*g))
        .count();
    if days.len() < cad.needed || (fit as f64) < 0.75 * gaps.len() as f64 {
        return None;
    }
    let amounts: Vec<f64> = days.iter().map(|d| d.1).collect();
    let near = |share: f64| {
        let m = middle(&amounts);
        amounts
            .iter()
            .filter(|a| (*a - m).abs() <= share * m)
            .count() as f64
            >= 0.75 * amounts.len() as f64
    };
    // two charges, or charges every week or two (as groceries can be), must cost about the same
    if (days.len() == 2 && !near(0.05)) || (cad.days < 30 && !near(0.15)) {
        return None;
    }
    let n = amounts.len();
    let recent = &amounts[n.saturating_sub(cad.per_year as usize)..];
    let changes = recent
        .windows(2)
        .filter(|w| (w[1] - w[0]).abs() >= 0.01)
        .count();
    let varies = changes > 1;
    let latest = amounts[n - 1];
    let amount = if varies {
        recent.iter().sum::<f64>() / recent.len() as f64
    } else {
        latest
    };
    let was =
        (!varies && n >= 2 && (latest - amounts[n - 2]).abs() >= 0.01).then(|| amounts[n - 2]);
    let last = days[n - 1].0;
    let next = if cad.months > 0 {
        last.checked_add_months(chrono::Months::new(cad.months))?
    } else {
        last + Duration::days(cad.days)
    };
    let end = charges
        .iter()
        .filter_map(|c| c.account_id.as_ref().and_then(|a| ends.get(a)))
        .max()
        .copied()
        .unwrap_or(last);
    let newest = charges.last()?;
    Some(Recurring {
        name: newest.name.clone(),
        words: words.to_string(),
        every: cad.name,
        amount,
        varies,
        was,
        last,
        next,
        active: end <= last + Duration::days(cad.max + (cad.days / 4).max(3)),
        yearly: amount * cad.per_year,
        account: newest.account.clone(),
        category: newest.category.clone(),
    })
}

/// The charges of the last three years that come back on a schedule, still charged first, those
/// costing most in a year first.
pub fn recurring(c: &Connection, today: NaiveDate) -> R<Vec<Recurring>> {
    let since = (today - Duration::days(3 * 365)).to_string();
    let mut st = c.prepare(
        "SELECT t.date, COALESCE(NULLIF(t.merchant, ''), t.name), t.amount, t.category, t.detail, t.account_id, \
         a.name, a.mask FROM transactions t LEFT JOIN accounts a USING (account_id) \
         WHERE t.amount > 0 AND t.date >= ?1 ORDER BY t.date, t.rowid",
    )?;
    let rows = st.query_map([&since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, f64>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })?;
    let mut groups: std::collections::BTreeMap<String, Vec<Charge>> = Default::default();
    for row in rows {
        let (date, name, amount, category, detail, account_id, account, mask) = row?;
        let (Ok(date), Some(name)) = (NaiveDate::parse_from_str(&date, "%Y-%m-%d"), name) else {
            continue;
        };
        let words = payee(&name);
        if words.is_empty() || !is_spending(category.as_deref(), detail.as_deref()) {
            continue;
        }
        groups.entry(words).or_default().push(Charge {
            date,
            amount,
            name,
            account_id,
            account: account.map(|a| a + &mask.map(|m| format!(" ··{m}")).unwrap_or_default()),
            category: category.map(|k| label(Some(&k))),
        });
    }
    let ends: std::collections::HashMap<String, NaiveDate> = c
        .prepare("SELECT account_id, MAX(date) FROM transactions WHERE account_id IS NOT NULL GROUP BY 1")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(Result::ok)
        .filter_map(|(a, d)| Some((a, NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?)))
        .collect();
    let mut out = vec![];
    for (words, charges) in &groups {
        let all: Vec<&Charge> = charges.iter().collect();
        if let Some(r) = series(words, &all, &ends) {
            out.push(r);
            continue;
        }
        // one payee with several plans, such as an app store: each amount on its own
        let mut plans: std::collections::BTreeMap<i64, Vec<&Charge>> = Default::default();
        for ch in charges {
            plans
                .entry((ch.amount * 100.0).round() as i64)
                .or_default()
                .push(ch);
        }
        out.extend(plans.values().filter_map(|p| series(words, p, &ends)));
    }
    out.sort_by(|a, b| b.active.cmp(&a.active).then(b.yearly.total_cmp(&a.yearly)));
    Ok(out)
}

/// The categories the transactions have, UNCATEGORIZED for none.
pub fn category_keys(c: &Connection) -> R<Vec<String>> {
    let mut st = c.prepare(
        "SELECT DISTINCT COALESCE(category, 'UNCATEGORIZED') FROM transactions ORDER BY 1",
    )?;
    let rows = st.query_map([], |r| r.get(0))?;
    rows.collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::store::tests::TempDir;
    use crate::store::{Database, Secrets};

    pub fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 13).unwrap()
    }

    pub fn fill(db: &mut Database) {
        db.write(|c| {
            c.execute_batch(&format!(
                "INSERT INTO accounts (account_id, institution, name, mask, type, current, available, credit_limit) VALUES
                   ('chk', 'Bank A', 'Checking', '1111', 'depository', 1000, 950, NULL),
                   ('sav', 'Bank A', 'Savings', '2222', 'depository', 5000, 5000, NULL),
                   ('card', 'Card Co', 'Rewards', '3333', 'credit', 300, 700, 1000);
                 INSERT INTO transactions (transaction_id, account_id, date, name, category, detail, amount, pending) VALUES
                   ('t1', 'chk', '2026-11-03', 'Groceries', 'FOOD_AND_DRINK', 'FOOD_AND_DRINK_GROCERIES', 50, 0),
                   ('t2', 'chk', '2026-11-04', 'To savings', 'TRANSFER_OUT', 'TRANSFER_OUT_ACCOUNT_TRANSFER', 1000, 0),
                   ('t3', 'chk', '2026-11-05', 'Card payment', 'LOAN_PAYMENTS', '{CARD_PAYMENT}', 200, 0),
                   ('t4', 'chk', '2026-11-06', 'Payroll', 'INCOME', 'INCOME_WAGES', -2000, 0),
                   ('t5', 'card', '2026-11-07', 'Refund', 'FOOD_AND_DRINK', 'FOOD_AND_DRINK_GROCERIES', -10, 0),
                   ('t6', 'card', '2026-11-10', '<script>alert(1)</script> TV', 'GENERAL_MERCHANDISE', 'GENERAL_MERCHANDISE_ELECTRONICS', 600, 0),
                   ('t7', 'chk', '2026-10-15', 'Rent', 'RENT_AND_UTILITIES', 'RENT_AND_UTILITIES_RENT', 1200, 0);
                 INSERT INTO cards (account_id, statement_balance, statement_date, minimum_payment, due_date)
                   VALUES ('card', 280, '2026-10-20', 25, '2026-11-15');"))
                .map_err(|e| e.to_string())
        })
        .unwrap();
    }

    fn db(t: &TempDir) -> Database {
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        fill(&mut db);
        db
    }

    #[test]
    fn balances_and_spending() {
        let t = TempDir::new();
        let db = db(&t);
        let (_, assets, debts) = balances(&db.conn).unwrap();
        assert_eq!((assets, debts), (6000.0, 300.0));
        let m = months(&db.conn, today(), 6).unwrap();
        assert_eq!(m.last().unwrap(), &("2026-11".to_string(), 640.0)); // 50 - 10 + 600: no transfers, income or card payments
        assert_eq!(m[4], ("2026-10".to_string(), 1200.0));
        assert_eq!(
            categories(&db.conn, "2026-11").unwrap()[0],
            ("General merchandise".to_string(), 600.0)
        );
    }

    #[test]
    fn alerts_and_settings() {
        let t = TempDir::new();
        let mut db = db(&t);
        let texts: Vec<String> = alerts(&db.conn, today())
            .unwrap()
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert!(
            texts
                .iter()
                .any(|s| s.contains("minimum $25.00 due in 2 days")),
            "{texts:?}"
        );
        assert!(
            texts.iter().any(|s| s.contains("large charge: $600.00")),
            "{texts:?}"
        );
        db.write(|c| {
            c.execute("INSERT INTO settings VALUES ('big_charge', '1000')", [])
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert!(
            !alerts(&db.conn, today())
                .unwrap()
                .iter()
                .any(|(_, s)| s.contains("large charge"))
        );
    }

    #[test]
    fn recurring_charges() {
        assert_eq!(payee("NETFLIX.COM 866-579-7172 CA"), "netflix com ca");
        assert_eq!(payee("Netflix.com 8665797172 CA"), "netflix com ca");
        assert_eq!(payee("SQ *BLUE BOTTLE #0012"), "blue bottle");
        assert_eq!(payee("PAYPAL *SPOTIFY 4029357733"), "spotify");

        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let mut rows = vec![];
        let mut add = |acct: &str, date: &str, name: &str, amount: f64, category: &str| {
            let n = rows.len();
            rows.push(format!(
                "('r{n}', '{acct}', '{date}', '{name}', {amount}, {category})"
            ));
        };
        for (i, m) in ["06", "07", "08", "09", "10", "11"].iter().enumerate() {
            let price = if *m == "11" { 17.99 } else { 15.49 };
            let phone = if i % 2 == 0 {
                "866-579-7172"
            } else {
                "8665797172"
            };
            add(
                "card",
                &format!("2026-{m}-05"),
                &format!("NETFLIX.COM {phone} CA"),
                price,
                "NULL",
            );
            add(
                "card",
                &format!("2026-{m}-03"),
                "APPLE.COM/BILL 866-712-7753 CA",
                2.99,
                "NULL",
            );
            if *m != "11" {
                add(
                    "card",
                    &format!("2026-{m}-18"),
                    "APPLE.COM/BILL 866-712-7753 CA",
                    10.99,
                    "NULL",
                );
                add(
                    "chk",
                    &format!("2026-{m}-01"),
                    "TRANSFER TO SAVINGS",
                    500.0,
                    "'TRANSFER_OUT'",
                );
            }
        }
        for (d, v) in [
            ("07-20", 80.0),
            ("08-20", 120.0),
            ("09-19", 95.0),
            ("10-21", 60.0),
        ] {
            add(
                "chk",
                &format!("2026-{d}"),
                "CITY POWER EPAY 4471",
                v,
                "NULL",
            );
        }
        for (d, v) in [
            ("10-02", 45.0),
            ("10-09", 120.0),
            ("10-16", 80.0),
            ("10-23", 33.0),
            ("10-30", 150.0),
            ("11-06", 60.0),
        ] {
            add("chk", &format!("2026-{d}"), "KROGER #123", v, "NULL");
        }
        for d in ["10-01", "10-03", "10-20", "11-08"] {
            add("card", &format!("2026-{d}"), "SQ *BLUE BOTTLE", 5.0, "NULL");
        }
        for m in ["01", "02", "03", "04"] {
            add(
                "card",
                &format!("2026-{m}-10"),
                "GYM CLUB 0042",
                30.0,
                "NULL",
            );
        }
        add("card", "2025-03-01", "DOMAIN REG", 12.0, "NULL");
        add("card", "2026-03-02", "DOMAIN REG", 12.0, "NULL");
        let sql = format!(
            "INSERT INTO accounts (account_id, name, type) VALUES ('chk', 'Checking', 'depository'), ('card', 'Card', 'credit');
             INSERT INTO transactions (transaction_id, account_id, date, name, amount, category) VALUES {};",
            rows.join(",")
        );
        db.write(|c| c.execute_batch(&sql).map_err(|e| e.to_string()))
            .unwrap();

        let found = recurring(&db.conn, today()).unwrap();
        let show = |r: &Recurring| {
            format!(
                "{} {} {:.2} {} {:?} {}",
                r.name, r.every, r.amount, r.varies, r.was, r.active
            )
        };
        let shown: Vec<String> = found.iter().map(show).collect();
        assert_eq!(
            shown,
            vec![
                "CITY POWER EPAY 4471 Monthly 88.75 true None true",
                "NETFLIX.COM 8665797172 CA Monthly 17.99 false Some(15.49) true",
                "APPLE.COM/BILL 866-712-7753 CA Monthly 10.99 false None true",
                "APPLE.COM/BILL 866-712-7753 CA Monthly 2.99 false None true",
                "DOMAIN REG Yearly 12.00 false None true",
                "GYM CLUB 0042 Monthly 30.00 false None false",
            ]
        );
        assert_eq!(found[1].next.to_string(), "2026-12-05");
        assert_eq!(found[1].words, "netflix com ca");
        assert!(
            alerts(&db.conn, today())
                .unwrap()
                .iter()
                .any(|(_, s)| s
                    == "NETFLIX.COM 8665797172 CA went up from $15.49 to $17.99 (monthly)")
        );
    }

    #[test]
    fn search() {
        let t = TempDir::new();
        let db = db(&t);
        let ids = |f: Filter| {
            transactions(&db.conn, &Filter { limit: 50, ..f })
                .unwrap()
                .into_iter()
                .map(|t| t.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(Filter {
                text: Some("food drink".into()),
                ..Filter::default()
            }),
            vec!["Refund", "Groceries"]
        );
        assert_eq!(
            ids(Filter {
                account: Some("3333".into()),
                ..Filter::default()
            })
            .len(),
            2
        );
        assert_eq!(
            ids(Filter {
                since: Some("2026-11-06".into()),
                ..Filter::default()
            })
            .len(),
            3
        );
    }
}
