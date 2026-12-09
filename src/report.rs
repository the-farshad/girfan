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
    for k in coverage(c, today)? {
        if k.late
            && let Some(last) = k.last
        {
            out.push((
                Level::Yellow,
                format!(
                    "{}: its newest transaction is from {}; import a newer file",
                    k.name,
                    last.format("%b %-d")
                ),
            ));
        }
    }
    for r in regular {
        if let (Some(was), Some(changed)) = (r.was, r.changed)
            && r.active
            && r.amount > was
            && (today - changed).num_days() <= 45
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

/// For each of the last N months ("2026-11"): money that came in (income) and spending.
pub fn cash_flow(c: &Connection, today: NaiveDate, n: usize) -> R<Vec<(String, f64, f64)>> {
    let spent = months(c, today, n)?;
    let mut out = vec![];
    for (m, s) in spent {
        let i = income(c, &m)?;
        out.push((m, i, s));
    }
    Ok(out)
}

/// A name and a value for each month.
pub type Named = (String, Vec<f64>);

/// Spending in each of the last N months by category: the TOP categories that cost most over
/// those months, and "Other" for the rest. (month keys, [(category label, amount per month)]).
pub fn category_months(
    c: &Connection,
    today: NaiveDate,
    n: usize,
    top: usize,
) -> R<(Vec<String>, Vec<Named>)> {
    let keys = month_keys(today, n);
    let mut st = c.prepare(
        "SELECT substr(date, 1, 7), COALESCE(category, 'UNCATEGORIZED'), category, detail, SUM(amount) \
         FROM transactions WHERE date >= ?1 GROUP BY 1, 2, 3, 4",
    )?;
    let rows = st.query_map([format!("{}-01", keys[0])], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, f64>(4)?,
        ))
    })?;
    let mut by: std::collections::HashMap<String, Vec<f64>> = Default::default();
    for row in rows {
        let (m, key, category, detail, sum) = row?;
        if !is_spending(category.as_deref(), detail.as_deref()) {
            continue;
        }
        if let Some(i) = keys.iter().position(|k| *k == m) {
            by.entry(label(Some(&key))).or_insert_with(|| vec![0.0; n])[i] += sum;
        }
    }
    let mut all: Vec<Named> = by.into_iter().collect();
    all.sort_by(|a, b| b.1.iter().sum::<f64>().total_cmp(&a.1.iter().sum::<f64>()));
    let mut out: Vec<Named> = vec![];
    let mut other = vec![0.0; n];
    for (i, (name, values)) in all.into_iter().enumerate() {
        if i < top && values.iter().sum::<f64>() > 0.0 {
            out.push((name, values));
        } else {
            for (o, v) in other.iter_mut().zip(values) {
                *o += v;
            }
        }
    }
    if other.iter().any(|v| *v > 0.005) {
        out.push(("Other".into(), other));
    }
    Ok((keys, out))
}

/// Who got the most from FROM to TO: (name as last seen, payee words, spent, charges), most
/// first.
pub fn top_payees(
    c: &Connection,
    from: &str,
    to: &str,
    limit: usize,
) -> R<Vec<(String, String, f64, i64)>> {
    let mut st = c.prepare(
        "SELECT COALESCE(NULLIF(merchant, ''), name), amount, category, detail FROM transactions \
         WHERE date >= ?1 AND date <= ?2 ORDER BY date, rowid",
    )?;
    let rows = st.query_map([from, to], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?,
            r.get::<_, f64>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    let mut by: std::collections::HashMap<String, (String, f64, i64)> = Default::default();
    for row in rows {
        let (name, amount, category, detail) = row?;
        let Some(name) = name else { continue };
        if !is_spending(category.as_deref(), detail.as_deref()) {
            continue;
        }
        let words = payee(&name);
        if words.is_empty() {
            continue;
        }
        let e = by.entry(words).or_insert((name.clone(), 0.0, 0));
        e.0 = name;
        e.1 += amount;
        if amount > 0.0 {
            e.2 += 1;
        }
    }
    let mut out: Vec<(String, String, f64, i64)> = by
        .into_iter()
        .map(|(w, (n, v, k))| (n, w, v, k))
        .filter(|r| r.2 > 0.005)
        .collect();
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out.truncate(limit);
    Ok(out)
}

/// A payee: who received money from your accounts.
pub struct Payee {
    /// As the latest transaction names it.
    pub name: String,
    pub words: String,
    pub spent: f64,
    pub charges: i64,
    pub last: String,
    /// What went to it in each of the months of `months()` of the same call.
    pub monthly: Vec<f64>,
    /// The category most of its transactions have.
    pub category: Option<String>,
}

/// Every payee money went to since the first of the last N months, most first, with what went
/// to it each month.
pub fn payees(c: &Connection, today: NaiveDate, n: usize) -> R<(Vec<String>, Vec<Payee>)> {
    let keys = month_keys(today, n);
    let mut st = c.prepare(
        "SELECT COALESCE(NULLIF(merchant, ''), name), amount, category, date FROM transactions \
         WHERE date >= ?1 AND amount > 0 ORDER BY date, rowid",
    )?;
    let rows = st.query_map([format!("{}-01", keys[0])], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?,
            r.get::<_, f64>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut by: std::collections::HashMap<
        String,
        (Payee, std::collections::HashMap<Option<String>, i64>),
    > = Default::default();
    for row in rows {
        let (name, amount, category, date) = row?;
        let Some(name) = name else { continue };
        let words = payee(&name);
        if words.is_empty() {
            continue;
        }
        let e = by.entry(words.clone()).or_insert_with(|| {
            (
                Payee {
                    name: name.clone(),
                    words,
                    spent: 0.0,
                    charges: 0,
                    last: String::new(),
                    monthly: vec![0.0; n],
                    category: None,
                },
                Default::default(),
            )
        });
        e.0.name = name;
        e.0.spent += amount;
        e.0.charges += 1;
        e.0.last = date.clone();
        if let Some(i) = keys.iter().position(|k| date.starts_with(k.as_str())) {
            e.0.monthly[i] += amount;
        }
        *e.1.entry(category).or_insert(0) += 1;
    }
    let mut out: Vec<Payee> = by
        .into_values()
        .map(|(mut p, cats)| {
            p.category = cats
                .into_iter()
                .max_by_key(|(_, n)| *n)
                .and_then(|(k, _)| k);
            p
        })
        .collect();
    out.sort_by(|a, b| b.spent.total_cmp(&a.spent));
    Ok((keys, out))
}

/// For each of the last N months: all money into and out of account ID (payments and transfers
/// included, as its statements show them).
pub fn account_flow(
    c: &Connection,
    id: &str,
    today: NaiveDate,
    n: usize,
) -> R<Vec<(String, f64, f64)>> {
    let keys = month_keys(today, n);
    let mut st = c.prepare(
        "SELECT substr(date, 1, 7), -SUM(CASE WHEN amount < 0 THEN amount ELSE 0 END), \
         SUM(CASE WHEN amount > 0 THEN amount ELSE 0 END) FROM transactions WHERE account_id = ?1 AND date >= ?2 \
         GROUP BY 1",
    )?;
    let found: std::collections::HashMap<String, (f64, f64)> = st
        .query_map(rusqlite::params![id, format!("{}-01", keys[0])], |r| {
            Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))
        })?
        .collect::<R<_>>()?;
    Ok(keys
        .into_iter()
        .map(|k| {
            let (i, o) = found.get(&k).copied().unwrap_or((0.0, 0.0));
            (k, i, o)
        })
        .collect())
}

/// Spending on each day since SINCE.
pub fn daily(c: &Connection, since: &str) -> R<std::collections::HashMap<NaiveDate, f64>> {
    let mut st = c.prepare(
        "SELECT date, category, detail, SUM(amount) FROM transactions WHERE date >= ?1 GROUP BY 1, 2, 3",
    )?;
    let rows = st.query_map([since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, f64>(3)?,
        ))
    })?;
    let mut out: std::collections::HashMap<NaiveDate, f64> = Default::default();
    for row in rows {
        let (d, category, detail, v) = row?;
        if let (true, Ok(d)) = (
            is_spending(category.as_deref(), detail.as_deref()),
            NaiveDate::parse_from_str(&d, "%Y-%m-%d"),
        ) {
            *out.entry(d).or_insert(0.0) += v;
        }
    }
    for v in out.values_mut() {
        *v = v.max(0.0);
    }
    Ok(out)
}

/// Spending so far, day by day: this month up to TODAY, and all of last month.
pub fn pace(c: &Connection, today: NaiveDate) -> R<(Vec<f64>, Vec<f64>)> {
    let first = today.with_day(1).expect("a first day");
    let before = first
        .checked_sub_months(chrono::Months::new(1))
        .expect("a month before");
    let days = daily(c, &before.to_string())?;
    let run = |from: NaiveDate, to: NaiveDate| {
        let mut total = 0.0;
        let mut out = vec![];
        let mut d = from;
        while d <= to {
            total += days.get(&d).copied().unwrap_or(0.0);
            out.push(total);
            d += Duration::days(1);
        }
        out
    };
    Ok((run(first, today), run(before, first - Duration::days(1))))
}

/// Spending from FROM to TO (dates, both included) by category as stored (UNCATEGORIZED for
/// none), largest first; and the income of those days.
pub fn between(c: &Connection, from: &str, to: &str) -> R<(Vec<(String, f64)>, f64)> {
    let mut st = c.prepare(
        "SELECT COALESCE(category, 'UNCATEGORIZED'), category, detail, SUM(amount) FROM transactions \
         WHERE date >= ?1 AND date <= ?2 GROUP BY 1, 2, 3",
    )?;
    let rows = st.query_map([from, to], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, f64>(3)?,
        ))
    })?;
    let mut out: Vec<(String, f64)> = vec![];
    let mut income = 0.0;
    for row in rows {
        let (key, category, detail, sum) = row?;
        if category.as_deref() == Some("INCOME") {
            income -= sum;
        }
        if is_spending(category.as_deref(), detail.as_deref()) {
            match out.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => *v += sum,
                None => out.push((key, sum)),
            }
        }
    }
    out.retain(|(_, v)| v.abs() >= 0.005);
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok((out, income))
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
    /// The last date, when not today.
    pub until: Option<String>,
    pub account: Option<String>,
    pub account_id: Option<String>,
    /// As stored, such as FOOD_AND_DRINK, or UNCATEGORIZED.
    pub category: Option<String>,
    pub min_amount: Option<f64>,
    /// Only money going out (true) or coming in (false).
    pub out: Option<bool>,
    /// The size of the amount, whichever way it goes: at least, at most.
    pub at_least: Option<f64>,
    pub at_most: Option<f64>,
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
    if let Some(until) = &f.until {
        sql += " AND t.date <= ?";
        args.push(Box::new(until.clone()));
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
    match f.out {
        Some(true) => sql += " AND t.amount > 0",
        Some(false) => sql += " AND t.amount < 0",
        None => {}
    }
    if let Some(v) = f.at_least {
        sql += " AND abs(t.amount) >= ?";
        args.push(Box::new(v));
    }
    if let Some(v) = f.at_most {
        sql += " AND abs(t.amount) <= ?";
        args.push(Box::new(v));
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
    pub id: i64,
    pub imported: String,
    pub file: String,
    pub account: String,
    pub format: String,
    pub rows: i64,
    pub added: i64,
    pub first: Option<String>,
    pub last: Option<String>,
    /// What girfan found in the file; files imported before girfan checked them have none.
    pub check: Option<crate::import::Check>,
}

/// The latest LIMIT imports of statement files, newest first; only ACCOUNT's when given.
pub fn imports(c: &Connection, account: Option<&str>, limit: usize) -> R<Vec<Import>> {
    let mut st = c.prepare(
        "SELECT i.id, i.imported, i.file, COALESCE(a.name, ''), i.format, i.rows, i.added, i.first_date, i.last_date, \
         i.notes FROM imports i LEFT JOIN accounts a USING (account_id) WHERE ?1 IS NULL OR i.account_id = ?1 \
         ORDER BY i.id DESC LIMIT ?2",
    )?;
    let rows = st.query_map(rusqlite::params![account, limit as i64], |r| {
        Ok(Import {
            id: r.get(0)?,
            imported: r.get(1)?,
            file: r.get(2)?,
            account: r.get(3)?,
            format: r.get(4)?,
            rows: r.get(5)?,
            added: r.get(6)?,
            first: r.get(7)?,
            last: r.get(8)?,
            check: r
                .get::<_, Option<String>>(9)?
                .and_then(|n| serde_json::from_str(&n).ok()),
        })
    })?;
    rows.collect()
}

/// How far an account's files go.
pub struct Coverage {
    pub id: String,
    pub name: String,
    pub card: bool,
    pub transactions: i64,
    pub files: i64,
    pub last: Option<NaiveDate>,
    /// The months from the first month with transactions to this month: ("2026-11", how many).
    pub months: Vec<(String, i64)>,
    /// When a newer file can be downloaded: a month after the newest transaction.
    pub due: Option<NaiveDate>,
    /// More than five weeks since the newest transaction.
    pub late: bool,
}

/// id, name, card, transactions, files, first date, last date.
type AccountRow = (
    String,
    String,
    Option<bool>,
    i64,
    i64,
    Option<String>,
    Option<String>,
);

/// The coverage of every account, by name.
pub fn coverage(c: &Connection, today: NaiveDate) -> R<Vec<Coverage>> {
    let mut st = c.prepare(
        "SELECT a.account_id, COALESCE(a.name, ''), a.type = 'credit', \
         (SELECT COUNT(*) FROM transactions t WHERE t.account_id = a.account_id), \
         (SELECT COUNT(*) FROM imports i WHERE i.account_id = a.account_id), \
         (SELECT MIN(date) FROM transactions t WHERE t.account_id = a.account_id), \
         (SELECT MAX(date) FROM transactions t WHERE t.account_id = a.account_id) \
         FROM accounts a ORDER BY a.name COLLATE NOCASE",
    )?;
    let rows: Vec<AccountRow> = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<R<_>>()?;
    let mut by_month = c.prepare(
        "SELECT substr(date, 1, 7), COUNT(*) FROM transactions WHERE account_id = ?1 GROUP BY 1",
    )?;
    let day = |d: &Option<String>| {
        d.as_deref()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    };
    let mut out = vec![];
    for (id, name, card, transactions, files, first, last) in rows {
        let (first, last) = (day(&first), day(&last));
        let counts: std::collections::HashMap<String, i64> = by_month
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<R<_>>()?;
        let months = match first {
            Some(f) => {
                let n =
                    (today.year() - f.year()) * 12 + today.month() as i32 - f.month() as i32 + 1;
                month_keys(today, n.max(1) as usize)
                    .into_iter()
                    .map(|k| {
                        let v = counts.get(&k).copied().unwrap_or(0);
                        (k, v)
                    })
                    .collect()
            }
            None => vec![],
        };
        let due = last.and_then(|l| l.checked_add_months(chrono::Months::new(1)));
        out.push(Coverage {
            late: last.is_some_and(|l| (today - l).num_days() > 35),
            id,
            name,
            card: card.unwrap_or(false),
            transactions,
            files,
            last,
            months,
            due,
        });
    }
    Ok(out)
}

/// Walmart items that were not canceled or returned.
const KEPT: &str = "COALESCE(status, '') NOT LIKE '%cancel%' AND COALESCE(status, '') NOT LIKE '%return%' \
                    AND COALESCE(status, '') NOT LIKE '%refund%'";

/// An order's store, or "Online" for an order without one.
const STORE: &str = "COALESCE(NULLIF(store, ''), 'Online')";
/// An item's category, or "Other" for an item without one.
const CATEGORY: &str = "COALESCE(NULLIF(category, ''), 'Other')";

/// Which Walmart purchases a figure counts: all of them, or those of one category, one item or
/// one store.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Shop {
    pub category: Option<String>,
    pub item: Option<String>,
    pub store: Option<String>,
}

impl Shop {
    /// Whether it counts only some items of an order, so that its sums are of item prices
    /// rather than of order totals (which add tax and fees).
    pub fn some_items(&self) -> bool {
        self.category.is_some() || self.item.is_some()
    }

    /// Conditions on order_items that keep its items bought from FROM to before TO (dates, or
    /// "" for no limit), and the values of their `?`s.
    fn items(&self, from: &str, to: &str) -> (String, Vec<String>) {
        let mut sql = KEPT.to_string();
        let mut values = vec![];
        let mut and = |cond: &str, value: &str| {
            sql += &format!(" AND {cond}");
            values.push(value.to_string());
        };
        if !from.is_empty() {
            and("date >= ?", from);
        }
        if !to.is_empty() {
            and("date < ?", to);
        }
        if let Some(v) = &self.category {
            and(&format!("{CATEGORY} = ?"), v);
        }
        if let Some(v) = &self.item {
            and("name = ?", v);
        }
        if let Some(v) = &self.store {
            and(
                &format!("order_id IN (SELECT order_id FROM orders WHERE {STORE} = ?)"),
                v,
            );
        }
        (sql, values)
    }

    /// Conditions on orders that keep its orders from FROM to before TO: those of its store, or
    /// with some items, those that hold any of them.
    fn orders(&self, from: &str, to: &str) -> (String, Vec<String>) {
        if self.some_items() {
            let (sql, values) = self.items(from, to);
            return (
                format!("order_id IN (SELECT order_id FROM order_items WHERE {sql})"),
                values,
            );
        }
        let mut sql = String::from("1");
        let mut values = vec![];
        for (cond, value) in [
            ("date >= ?", from),
            ("date < ?", to),
            (&format!("{STORE} = ?"), self.store.as_deref().unwrap_or("")),
        ] {
            if !value.is_empty() {
                sql += &format!(" AND {cond}");
                values.push(value.to_string());
            }
        }
        (sql, values)
    }
}

/// What Walmart purchases add up to.
#[derive(Default, Debug, PartialEq)]
pub struct Spent {
    pub orders: i64,
    /// Order totals, or with some items, their prices.
    pub spent: f64,
    /// How many things were bought.
    pub bought: f64,
    pub savings: f64,
    pub fees: f64,
    pub tips: f64,
}

/// What SHOP's purchases from FROM to before TO (dates, or "" for no limit) add up to.
pub fn walmart_spent(c: &Connection, shop: &Shop, from: &str, to: &str) -> R<Spent> {
    let (cond, values) = shop.items(from, to);
    let items: Spent = c.query_row(
        &format!(
            "SELECT COUNT(DISTINCT order_id), COALESCE(SUM(price), 0), COALESCE(SUM(quantity), 0), \
             COALESCE(SUM(savings), 0) FROM order_items WHERE {cond}"
        ),
        rusqlite::params_from_iter(&values),
        |r| {
            Ok(Spent {
                orders: r.get(0)?,
                spent: r.get(1)?,
                bought: r.get(2)?,
                savings: r.get(3)?,
                ..Default::default()
            })
        },
    )?;
    if shop.some_items() {
        return Ok(items);
    }
    let (cond, values) = shop.orders(from, to);
    c.query_row(
        &format!(
            "SELECT COUNT(*), COALESCE(SUM(total), 0), COALESCE(SUM(savings), 0), COALESCE(SUM(fees), 0), \
             COALESCE(SUM(tip), 0) FROM orders WHERE {cond}"
        ),
        rusqlite::params_from_iter(&values),
        |r| {
            Ok(Spent {
                orders: r.get(0)?,
                spent: r.get(1)?,
                bought: items.bought,
                savings: r.get(2)?,
                fees: r.get(3)?,
                tips: r.get(4)?,
            })
        },
    )
}

/// What SHOP spent in each of the last N months (as walmart_spent counts it), and how many
/// things it bought: (month key, spent, bought).
pub fn walmart_months(
    c: &Connection,
    today: NaiveDate,
    n: usize,
    shop: &Shop,
) -> R<Vec<(String, f64, f64)>> {
    let keys = month_keys(today, n);
    let from = format!("{}-01", keys[0]);
    let by_month =
        |sql: &str, values: &[String]| -> R<std::collections::HashMap<String, (f64, f64)>> {
            c.prepare(sql)?
                .query_map(rusqlite::params_from_iter(values), |r| {
                    Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))
                })?
                .collect()
        };
    let (cond, values) = shop.items(&from, "");
    let items = by_month(
        &format!(
            "SELECT substr(date, 1, 7), SUM(price), SUM(quantity) FROM order_items WHERE {cond} GROUP BY 1"
        ),
        &values,
    )?;
    let orders = if shop.some_items() {
        items.clone()
    } else {
        let (cond, values) = shop.orders(&from, "");
        by_month(
            &format!(
                "SELECT substr(date, 1, 7), SUM(total), 0 FROM orders WHERE {cond} GROUP BY 1"
            ),
            &values,
        )?
    };
    Ok(keys
        .into_iter()
        .map(|k| {
            let spent = orders.get(&k).map_or(0.0, |v| v.0);
            let bought = items.get(&k).map_or(0.0, |v| v.1);
            (k, spent, bought)
        })
        .collect())
}

/// SHOP's items bought since SINCE grouped by BY ("category" or "name"): (group, quantity,
/// spent), most spent first.
pub fn walmart_by(
    c: &Connection,
    by: &str,
    shop: &Shop,
    since: &str,
    limit: usize,
) -> R<Vec<(String, f64, f64)>> {
    let group = if by == "name" { "name" } else { "category" };
    let (cond, values) = shop.items(since, "");
    let mut st = c.prepare(&format!(
        "SELECT COALESCE(NULLIF({group}, ''), 'Other'), SUM(quantity), SUM(price) FROM order_items \
         WHERE {cond} GROUP BY 1 ORDER BY 3 DESC LIMIT {limit}"
    ))?;
    let rows = st.query_map(rusqlite::params_from_iter(&values), |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
    })?;
    rows.collect()
}

/// What SHOP's items cost in each of the last N months, grouped by BY ("category" or "name"):
/// the TOP groups, and "Other" for the rest.
pub fn walmart_by_month(
    c: &Connection,
    today: NaiveDate,
    n: usize,
    top: usize,
    by: &str,
    shop: &Shop,
) -> R<(Vec<String>, Vec<Named>)> {
    let keys = month_keys(today, n);
    let group = if by == "name" { "name" } else { "category" };
    let (cond, values) = shop.items(&format!("{}-01", keys[0]), "");
    let mut st = c.prepare(&format!(
        "SELECT substr(date, 1, 7), COALESCE(NULLIF({group}, ''), 'Other'), SUM(price) FROM order_items \
         WHERE {cond} GROUP BY 1, 2"
    ))?;
    let rows = st.query_map(rusqlite::params_from_iter(&values), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, f64>(2)?,
        ))
    })?;
    let mut by: std::collections::HashMap<String, Vec<f64>> = Default::default();
    for row in rows {
        let (m, name, v) = row?;
        if let Some(i) = keys.iter().position(|k| *k == m) {
            by.entry(name).or_insert_with(|| vec![0.0; n])[i] += v;
        }
    }
    let mut all: Vec<Named> = by.into_iter().collect();
    all.sort_by(|a, b| b.1.iter().sum::<f64>().total_cmp(&a.1.iter().sum::<f64>()));
    let mut out: Vec<Named> = vec![];
    let mut other = vec![0.0; n];
    for (i, (name, values)) in all.into_iter().enumerate() {
        if i < top && name != "Other" {
            out.push((name, values));
        } else {
            for (o, v) in other.iter_mut().zip(values) {
                *o += v;
            }
        }
    }
    if other.iter().any(|v| *v > 0.005) {
        out.push(("Other".into(), other));
    }
    Ok((keys, out))
}

/// An item bought more than once whose price changed.
pub struct PriceChange {
    pub name: String,
    pub first: f64,
    pub first_date: String,
    pub last: f64,
    pub last_date: String,
    pub times: i64,
    /// Its price for one each time it was bought.
    pub history: Vec<f64>,
}

/// SHOP's items bought on two days or more since SINCE whose price for one changed, the
/// largest change (in percent) first.
pub fn walmart_prices(c: &Connection, shop: &Shop, since: &str) -> R<Vec<PriceChange>> {
    let (cond, values) = shop.items(since, "");
    let mut st = c.prepare(&format!(
        "SELECT name, date, price / MAX(quantity, 1) FROM order_items WHERE {cond} \
         AND name IS NOT NULL AND price > 0 ORDER BY name, date"
    ))?;
    let rows = st.query_map(rusqlite::params_from_iter(&values), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, f64>(2)?,
        ))
    })?;
    let mut out: Vec<PriceChange> = vec![];
    for row in rows {
        let (name, date, each) = row?;
        match out.last_mut() {
            Some(p) if p.name == name => {
                if date != p.last_date {
                    p.times += 1;
                }
                p.last = each;
                p.last_date = date;
                p.history.push(each);
            }
            _ => out.push(PriceChange {
                name,
                first: each,
                first_date: date.clone(),
                last: each,
                last_date: date,
                times: 1,
                history: vec![each],
            }),
        }
    }
    out.retain(|p| p.times > 1 && (p.last - p.first).abs() >= 0.01);
    out.sort_by(|a, b| {
        ((b.last - b.first) / b.first)
            .abs()
            .total_cmp(&((a.last - a.first) / a.first).abs())
    });
    Ok(out)
}

/// For SHOP's items bought in two months or more of the last N: how much more (above 0) or
/// less they cost in each month than the first time in those months, as a share of that first
/// price (0.05 is 5% more), weighted by what was paid; None for a month without any. And the
/// same over all those months.
pub fn walmart_index(
    c: &Connection,
    today: NaiveDate,
    n: usize,
    shop: &Shop,
) -> R<(Vec<Option<f64>>, Option<f64>)> {
    let keys = month_keys(today, n);
    let (cond, values) = shop.items(&format!("{}-01", keys[0]), "");
    let mut st = c.prepare(&format!(
        "SELECT name, substr(date, 1, 7), MAX(quantity, 1), price FROM order_items WHERE {cond} \
         AND name IS NOT NULL AND price > 0 ORDER BY name, date"
    ))?;
    let rows = st.query_map(rusqlite::params_from_iter(&values), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, f64>(2)?,
            r.get::<_, f64>(3)?,
        ))
    })?;
    // what was paid, and what it would have cost at the first price, in each month
    let (mut paid, mut was) = (vec![0.0; n], vec![0.0; n]);
    let mut first: std::collections::HashMap<String, (usize, f64)> =
        std::collections::HashMap::new();
    for row in rows {
        let (name, month, quantity, price) = row?;
        let Some(i) = keys.iter().position(|k| *k == month) else {
            continue;
        };
        match first.get(&name) {
            None => {
                first.insert(name, (i, price / quantity));
            }
            Some(&(m, each)) if m != i => {
                paid[i] += price;
                was[i] += each * quantity;
            }
            Some(_) => {}
        }
    }
    let share = |p: f64, w: f64| (w > 0.005).then(|| p / w - 1.0);
    let months = paid.iter().zip(&was).map(|(p, w)| share(*p, *w)).collect();
    Ok((months, share(paid.iter().sum(), was.iter().sum())))
}

/// One purchase of an item.
pub struct Purchase {
    pub date: String,
    pub order: String,
    pub quantity: f64,
    pub price: f64,
    /// The price for one.
    pub each: f64,
    pub category: Option<String>,
}

/// What stands out among the Walmart orders since a date.
#[derive(Debug, Default, PartialEq)]
pub struct Facts {
    pub orders: i64,
    /// What an order cost, on average, and how many things it held.
    pub average: f64,
    pub items_each: f64,
    /// The biggest order: its id, date and total.
    pub biggest: Option<(String, String, f64)>,
    /// The day of the week with the most orders (0 is Sunday), and how many.
    pub busiest: Option<(u32, i64)>,
    /// The item bought in the most orders, and in how many.
    pub most: Option<(String, i64)>,
}

/// What stands out among the Walmart orders since SINCE.
pub fn walmart_facts(c: &Connection, since: &str) -> R<Facts> {
    let (orders, average): (i64, f64) = c.query_row(
        "SELECT COUNT(*), COALESCE(AVG(total), 0) FROM orders WHERE date >= ?1 AND COALESCE(total, 0) > 0",
        [since],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let items_each: f64 = c.query_row(
        &format!(
            "SELECT COALESCE(AVG(n), 0) FROM (SELECT COUNT(*) AS n FROM order_items WHERE date >= ?1 AND {KEPT} \
             GROUP BY order_id)"
        ),
        [since],
        |r| r.get(0),
    )?;
    let biggest = c
        .query_row(
            "SELECT order_id, date, total FROM orders WHERE date >= ?1 AND total IS NOT NULL ORDER BY total DESC LIMIT 1",
            [since],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let busiest = c
        .query_row(
            "SELECT CAST(strftime('%w', date) AS INTEGER), COUNT(*) FROM orders WHERE date >= ?1 \
             GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 1",
            [since],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let most = c
        .query_row(
            &format!(
                "SELECT name, COUNT(DISTINCT order_id) FROM order_items WHERE date >= ?1 AND {KEPT} \
                 AND name IS NOT NULL GROUP BY name ORDER BY 2 DESC, name LIMIT 1"
            ),
            [since],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    Ok(Facts {
        orders,
        average,
        items_each,
        biggest,
        busiest,
        most,
    })
}

/// Walmart items not had as ordered, besides those not KEPT (canceled, returned, refunded):
/// unavailable or substituted ones.
const MISSED_TOO: &str = "status LIKE '%unavailable%' OR status LIKE '%substitut%' OR status LIKE '%out of stock%' \
                          OR status LIKE '%not fulfilled%'";

/// An item not had as ordered.
pub struct Missed {
    pub date: String,
    pub order: String,
    pub name: String,
    pub status: String,
    pub price: f64,
}

/// The Walmart items since SINCE not had as ordered: (status, items, what they cost) for each
/// status, most first, and the latest LIMIT of them.
#[allow(clippy::type_complexity)]
pub fn walmart_missed(
    c: &Connection,
    since: &str,
    limit: usize,
) -> R<(Vec<(String, i64, f64)>, Vec<Missed>)> {
    let by: Vec<(String, i64, f64)> = c
        .prepare(&format!(
            "SELECT COALESCE(NULLIF(status, ''), 'Unknown'), COUNT(*), COALESCE(SUM(price), 0) FROM order_items \
             WHERE date >= ?1 AND (NOT ({KEPT}) OR {MISSED_TOO}) GROUP BY 1 ORDER BY 2 DESC, 1"
        ))?
        .query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<R<_>>()?;
    let latest = c
        .prepare(&format!(
            "SELECT date, order_id, COALESCE(name, ''), COALESCE(status, ''), COALESCE(price, 0) FROM order_items \
             WHERE date >= ?1 AND (NOT ({KEPT}) OR {MISSED_TOO}) ORDER BY date DESC, order_id DESC LIMIT {limit}"
        ))?
        .query_map([since], |r| {
            Ok(Missed {
                date: r.get(0)?,
                order: r.get(1)?,
                name: r.get(2)?,
                status: r.get(3)?,
                price: r.get(4)?,
            })
        })?
        .collect::<R<_>>()?;
    Ok((by, latest))
}

/// Each time the item NAME was bought (and not canceled or returned), the first first.
pub fn walmart_purchases(c: &Connection, name: &str) -> R<Vec<Purchase>> {
    let mut st = c.prepare(&format!(
        "SELECT date, order_id, quantity, price, price / MAX(quantity, 1), NULLIF(category, '') \
         FROM order_items WHERE name = ?1 AND {KEPT} ORDER BY date, order_id"
    ))?;
    let rows = st.query_map([name], |r| {
        Ok(Purchase {
            date: r.get(0)?,
            order: r.get(1)?,
            quantity: r.get(2)?,
            price: r.get(3)?,
            each: r.get(4)?,
            category: r.get(5)?,
        })
    })?;
    rows.collect()
}

/// Where Walmart orders since SINCE came from: (store, orders, their totals), most spent first.
pub fn walmart_stores(c: &Connection, since: &str) -> R<Vec<(String, i64, f64)>> {
    let mut st = c.prepare(&format!(
        "SELECT {STORE}, COUNT(*), COALESCE(SUM(total), 0) FROM orders WHERE date >= ?1 GROUP BY 1 \
         ORDER BY 3 DESC"
    ))?;
    let rows = st.query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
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
    pub store: String,
    /// What each card paid, when it was paid in parts.
    pub split: Option<String>,
}

/// The columns of an Order, from orders as o.
const ORDER: &str = "o.date, o.order_id, o.type, (SELECT COUNT(*) FROM order_items i WHERE i.order_id = o.order_id), \
                     o.total, o.payment, o.status, COALESCE(NULLIF(o.store, ''), 'Online'), o.split";

fn order(r: &Row) -> R<Order> {
    Ok(Order {
        date: r.get(0)?,
        id: r.get(1)?,
        kind: r.get(2)?,
        items: r.get(3)?,
        total: r.get(4)?,
        payment: r.get(5)?,
        status: r.get(6)?,
        store: r.get(7)?,
        split: r.get(8)?,
    })
}

/// SHOP's latest LIMIT Walmart orders.
pub fn walmart_orders(c: &Connection, shop: &Shop, limit: usize) -> R<Vec<Order>> {
    let (cond, values) = shop.orders("", "");
    let mut st = c.prepare(&format!(
        "SELECT {ORDER} FROM orders o WHERE {cond} ORDER BY o.date DESC, o.order_id DESC LIMIT {limit}"
    ))?;
    let rows = st.query_map(rusqlite::params_from_iter(&values), order)?;
    rows.collect()
}

/// An item of an order.
pub struct Item {
    pub name: String,
    pub category: String,
    pub quantity: f64,
    pub price: f64,
    pub savings: f64,
    pub status: Option<String>,
}

/// A Walmart order with its items and what its total is made of.
pub struct OrderDetail {
    pub order: Order,
    pub subtotal: f64,
    pub savings: f64,
    pub fees: f64,
    pub tax: f64,
    pub tip: f64,
    pub refund: f64,
    pub lines: Vec<Item>,
}

/// The Walmart order ID, if there is one.
pub fn walmart_order(c: &Connection, id: &str) -> R<Option<OrderDetail>> {
    let found = c.query_row(
        &format!(
            "SELECT {ORDER}, COALESCE(o.subtotal, 0), COALESCE(o.savings, 0), COALESCE(o.fees, 0), \
             COALESCE(o.tax, 0), COALESCE(o.tip, 0), COALESCE(o.refund, 0) FROM orders o WHERE o.order_id = ?1"
        ),
        [id],
        |r| {
            Ok(OrderDetail {
                order: order(r)?,
                subtotal: r.get(9)?,
                savings: r.get(10)?,
                fees: r.get(11)?,
                tax: r.get(12)?,
                tip: r.get(13)?,
                refund: r.get(14)?,
                lines: vec![],
            })
        },
    );
    let mut detail = match found {
        Ok(d) => d,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut st = c.prepare(&format!(
        "SELECT COALESCE(name, ''), {CATEGORY}, COALESCE(quantity, 1), COALESCE(price, 0), COALESCE(savings, 0), \
         status FROM order_items WHERE order_id = ?1 ORDER BY price DESC"
    ))?;
    detail.lines = st
        .query_map([id], |r| {
            Ok(Item {
                name: r.get(0)?,
                category: r.get(1)?,
                quantity: r.get(2)?,
                price: r.get(3)?,
                savings: r.get(4)?,
                status: r.get(5)?,
            })
        })?
        .collect::<R<_>>()?;
    Ok(Some(detail))
}

/// The Walmart order a charge of AMOUNT on DATE paid for: one of that total from 10 days before
/// the charge to 3 days after it, the closest in date (as `walmart_paid` the other way). The
/// AMOUNT may be the part a card paid of an order paid in parts.
pub fn walmart_order_paid(c: &Connection, date: &str, amount: f64) -> R<Option<String>> {
    let mut st = c.prepare(
        "SELECT order_id, total, split FROM orders \
         WHERE date BETWEEN date(?1, '-10 days') AND date(?1, '+3 days') \
         ORDER BY ABS(julianday(date) - julianday(?1))",
    )?;
    let near: Vec<(String, Option<f64>, Option<String>)> = st
        .query_map([date], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<R<_>>()?;
    let paid = |total: f64, split: Option<&str>| {
        order_parts(total, split)
            .iter()
            .any(|p| (p - amount).abs() < 0.005)
    };
    // the order of that total first, then one with a part of that amount
    Ok(near
        .iter()
        .find(|(_, t, _)| t.is_some_and(|t| (t - amount).abs() < 0.005))
        .or_else(|| {
            near.iter()
                .find(|(_, t, s)| paid(t.unwrap_or(0.0), s.as_deref()))
        })
        .map(|(id, _, _)| id.clone()))
}

/// The amounts an order of TOTAL was paid in: those of its payment SPLIT ("Visa ending in
/// 1234: $20.00 || Gift card ending in 5678: $5.00") when it was paid in parts, else its total.
pub fn order_parts(total: f64, split: Option<&str>) -> Vec<f64> {
    // the parts are apart by "||" in older exports, by ";" in newer ones
    let parts: Vec<f64> = split
        .unwrap_or("")
        .split(';')
        .flat_map(|p| p.split("||"))
        .filter_map(|p| crate::csv::parse_amount(p.rsplit_once(':')?.1.trim()))
        .collect();
    if parts.len() >= 2 { parts } else { vec![total] }
}

/// The charges that paid an order of DATE and TOTAL, paid in parts as its SPLIT says, if any:
/// one for each part paid by a card whose statements girfan has.
pub fn walmart_charges(
    c: &Connection,
    date: &str,
    total: f64,
    split: Option<&str>,
) -> R<Vec<Paid>> {
    let mut out = vec![];
    for part in order_parts(total, split) {
        if let Some(p) = walmart_paid(c, date, part)? {
            out.push(p);
        }
    }
    Ok(out)
}

/// How payees of Walmart look on statements.
const WALMART_NAMES: &[&str] = &[
    "WALMART",
    "WAL-MART",
    "WAL MART",
    "WM SUPERCENTER",
    "WM.COM",
];

/// Whether a payee NAME is Walmart.
pub fn is_walmart(name: &str) -> bool {
    let up = name.to_uppercase();
    WALMART_NAMES.iter().any(|w| up.contains(w))
}

/// The charge that paid for an order: (date, account, amount).
pub struct Paid {
    pub date: String,
    pub account: String,
    pub amount: f64,
}

/// The transaction of a Walmart payee for the TOTAL of an order of DATE, from 3 days before
/// it to 10 days after (a delivery is charged when it comes), the closest in date.
pub fn walmart_paid(c: &Connection, date: &str, total: f64) -> R<Option<Paid>> {
    let named = WALMART_NAMES
        .iter()
        .map(|w| format!("UPPER(t.name || ' ' || COALESCE(t.merchant, '')) LIKE '%{w}%'"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let found = c.query_row(
        &format!(
            "SELECT t.date, COALESCE(a.name, 'An account') || COALESCE(' ··' || a.mask, ''), t.amount \
             FROM transactions t LEFT JOIN accounts a ON a.account_id = t.account_id \
             WHERE ABS(t.amount - ?2) < 0.005 AND t.date BETWEEN date(?1, '-3 days') AND date(?1, '+10 days') \
             AND ({named}) ORDER BY ABS(julianday(t.date) - julianday(?1)) LIMIT 1"
        ),
        rusqlite::params![date, total],
        |r| {
            Ok(Paid {
                date: r.get(0)?,
                account: r.get(1)?,
                amount: r.get(2)?,
            })
        },
    );
    match found {
        Ok(p) => Ok(Some(p)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e),
    }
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
    /// The amount before the price changed, when it changed within the last year's charges.
    pub was: Option<f64>,
    /// The first charge at the new price.
    pub changed: Option<NaiveDate>,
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
    let start = n.saturating_sub(cad.per_year as usize);
    let recent = &amounts[start..];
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
    // the last change of price among the last year's charges
    let step = (!varies)
        .then(|| {
            (start + 1..n)
                .rev()
                .find(|&i| (amounts[i] - amounts[i - 1]).abs() >= 0.01)
        })
        .flatten();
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
        was: step.map(|i| amounts[i - 1]),
        changed: step.map(|i| days[i].0),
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
        assert_eq!(found[1].changed.unwrap().to_string(), "2026-11-05");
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
