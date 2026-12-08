//! The dashboard as a web page on this computer, and the page that links banks with Plaid Link.
//!
//! The server listens on 127.0.0.1 only, on a random port, while `girfan web` or `girfan link`
//! runs. In a container, GIRFAN_LISTEN (such as 0.0.0.0:8080) sets the address and port; the
//! page still answers only to 127.0.0.1 and that port, where the container is published. It needs the one-time address printed in the terminal, which sets a cookie for the
//! rest of the visit. Requests for any other host name are refused (against DNS rebinding),
//! changes must come from the page itself, and the dashboard pages may load nothing from outside.

use crate::csv::{self, Layout};
use crate::import::{self, Outcome, Target};
use crate::plaid::Plaid;
use crate::report::{self as rp, Filter, Level};
use crate::store::{Ctx, Database, Env, Secrets};
use crate::util::{esc, hex, money, random, same};
use chrono::{Duration, Local, NaiveDate};
use rusqlite::Connection;
use serde_json::json;
use std::io::{Cursor, Read};
use std::path::Path;
use tiny_http::{Header, Method, Request, Response, Server};

const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";
const CSS: &str = "
:root{--bg:#fbfaf7;--fg:#1d1d1f;--mut:#6b6b70;--line:#e3e1db;--acc:#2f6f5e;--warn:#9a6700;--bad:#b42318;--good:#1a7f37;--bar:#7aa89a}
@media (prefers-color-scheme:dark){:root{--bg:#141517;--fg:#e8e6e1;--mut:#9a9890;--line:#2c2d30;--acc:#7cc4ae;--warn:#e3b341;--bad:#ff7b72;--good:#56d364;--bar:#4f7f72}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.45 system-ui,-apple-system,'Segoe UI',sans-serif}
main{max-width:1100px;margin:0 auto;padding:20px 16px 48px}
header{display:flex;flex-wrap:wrap;gap:8px 16px;align-items:baseline;justify-content:space-between}
h1{font-size:22px;margin:0}h2{font-size:13px;text-transform:uppercase;letter-spacing:.07em;color:var(--mut);margin:28px 0 6px}
.mut{color:var(--mut)}.bad{color:var(--bad)}.warn{color:var(--warn)}.good{color:var(--good)}
.wrap{overflow-x:auto}table{width:100%;border-collapse:collapse}
td,th{padding:6px 8px;border-bottom:1px solid var(--line);text-align:left;vertical-align:top}
th{font-weight:600;color:var(--mut);font-size:13px}.n{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,340px),1fr));gap:0 32px}
nav{display:flex;flex-wrap:wrap;gap:8px;align-items:center}a{color:var(--acc)}
button,input,select{font:inherit;color:inherit;background:transparent;border:1px solid var(--line);border-radius:6px;padding:4px 10px}
button{cursor:pointer;color:var(--acc)}form{margin:0}.alerts p{margin:4px 0}.totals{font-size:17px;margin:10px 0}
.flash{border-left:3px solid var(--acc);padding:6px 10px;margin:14px 0;white-space:pre-line}
.search{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:8px;margin:14px 0}
svg text{fill:var(--mut);font-size:11px}svg rect{fill:var(--bar)}
";

type Page = Response<Cursor<Vec<u8>>>;

fn reply(code: u16, ctype: &str, body: impl Into<Vec<u8>>, extra: &[(&str, &str)]) -> Page {
    let base = [
        ("Content-Type", ctype),
        ("Cache-Control", "no-store"),
        ("Referrer-Policy", "no-referrer"),
        ("X-Content-Type-Options", "nosniff"),
    ];
    base.iter().chain(extra).fold(
        Response::from_data(body.into()).with_status_code(code),
        |r, (k, v)| {
            r.with_header(Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("an ASCII header"))
        },
    )
}

fn json_reply(v: serde_json::Value) -> Page {
    reply(200, "application/json", v.to_string(), &[])
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let hexval = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match (hexval(b[i + 1]), hexval(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h * 16 + l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path, and the query parameters.
fn split_url(url: &str) -> (String, Vec<(String, String)>) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let params = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect();
    (path.to_string(), params)
}

fn param<'a>(q: &'a [(String, String)], key: &str) -> &'a str {
    q.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.trim())
        .unwrap_or("")
}

fn page(title: &str, body: &str, flash: &str) -> String {
    let flash = if flash.is_empty() {
        String::new()
    } else {
        format!("<p class=flash>{}</p>", esc(flash))
    };
    format!(
        "<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'>\
             <title>{}</title><style>{CSS}</style></head><body><main>{flash}{body}</main></body></html>",
        esc(title)
    )
}

const NAV: &str = "<nav><a href='/'>Dashboard</a><a href='/tx'>Transactions</a><a href='/import'>Import</a><a href='/walmart'>Walmart</a><a href='/link'>Link a bank</a>\
                   <form method=post action='/sync'><button>Sync now</button></form></nav>";

fn short(x: f64) -> String {
    if x.abs() >= 1000.0 {
        format!("${:.1}k", x / 1000.0)
    } else {
        format!("${x:.0}")
    }
}

fn tx_table(rows: &[rp::Tx]) -> String {
    if rows.is_empty() {
        return "<p class=mut>No transactions.</p>".into();
    }
    let mut out = String::from(
        "<div class=wrap><table><tr><th>Date</th><th>Account</th><th>Description</th><th>Category</th><th class=n>Amount</th></tr>",
    );
    for t in rows {
        let amount = -t.amount;
        let cat = if t.category.is_some() {
            rp::label(t.category.as_deref())
        } else {
            String::new()
        };
        out += &format!(
            "<tr><td class=n>{}</td><td>{}</td><td>{}</td><td class=mut>{}</td><td class='n{}'>{}</td></tr>",
            esc(&t.date),
            esc(&t.account.as_ref().map(|a| a.title()).unwrap_or_default()),
            esc(&t.description()),
            esc(&cat),
            if amount > 0.0 { " good" } else { "" },
            esc(&money(Some(amount), true))
        );
    }
    out + "</table></div>"
}

pub fn dashboard(
    c: &Connection,
    env: Env,
    today: NaiveDate,
    flash: &str,
) -> rusqlite::Result<String> {
    let (last, banks) = rp::last_sync(c)?;
    let mut b = format!(
        "<header><h1>girfan{}</h1>{NAV}</header><p class=mut>{banks} linked bank{}{}</p>",
        if env == Env::Sandbox {
            " <span class=mut>· Sandbox</span>"
        } else {
            ""
        },
        if banks == 1 { "" } else { "s" },
        last.map(|l| format!(
            " · synced {}",
            esc(&l.replace('T', " ").chars().take(16).collect::<String>())
        ))
        .unwrap_or_default()
    );
    let alerts = rp::alerts(c, today)?;
    if !alerts.is_empty() {
        b += "<h2>Alerts</h2><div class=alerts>";
        for (level, text) in &alerts {
            b += &format!(
                "<p class={}>{}</p>",
                if *level == Level::Red { "bad" } else { "warn" },
                esc(text)
            );
        }
        b += "</div>";
    }

    let (accounts, assets, debts) = rp::balances(c)?;
    b += "<h2>Balances</h2>";
    if accounts.is_empty() {
        b += "<p class=mut>No accounts yet. <a href='/link'>Link a bank</a>, or <a href='/import'>import statements</a>.</p>";
    } else {
        b += "<div class=wrap><table><tr><th>Bank</th><th>Account</th><th>Type</th><th class=n>Balance</th><th class=n>Available or limit</th></tr>";
        for a in &accounts {
            let debt = rp::is_debt(a.kind.as_deref());
            let other = if debt {
                a.limit.map(|l| format!("{} limit", money(Some(l), false)))
            } else {
                a.available.map(|v| money(Some(v), false))
            };
            b += &format!(
                "<tr><td>{}</td><td>{}</td><td class=mut>{}</td><td class=n>{}{}</td><td class='n mut'>{}</td></tr>",
                esc(a.institution.as_deref().unwrap_or("")),
                esc(&a.short()),
                esc(a.subtype.as_deref().or(a.kind.as_deref()).unwrap_or("")),
                esc(&money(a.current, false)),
                if debt { " owed" } else { "" },
                esc(&other.unwrap_or_default())
            );
        }
        b += &format!(
            "</table></div><p class=totals>You own <b>{}</b> · you owe <b>{}</b> · net worth <b>{}</b></p>",
            esc(&money(Some(assets), false)),
            esc(&money(Some(debts), false)),
            esc(&money(Some(assets - debts), false))
        );
    }

    let cards = rp::cards(c, today)?;
    let due_days = rp::setting(c, "due_days", rp::DUE_DAYS);
    if !cards.is_empty() {
        b += "<h2>Cards</h2><div class=wrap><table><tr><th>Card</th><th class=n>Balance</th><th class=n>Used</th>\
              <th class=n>Statement</th><th class=n>Minimum</th><th>Due</th></tr>";
        for k in &cards {
            let due = k.days.map(|d| {
                format!(
                    "{} ({}){}",
                    k.due_date.as_deref().unwrap_or(""),
                    rp::when(d),
                    if k.paid { " · paid" } else { "" }
                )
            });
            let cls = if k.overdue {
                "bad"
            } else if k.due_soon(due_days) {
                "warn"
            } else {
                "mut"
            };
            b += &format!(
                "<tr><td>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class=n>{}</td><td class={cls}>{}</td></tr>",
                esc(&k.account.title()),
                esc(&money(k.account.current, false)),
                k.used
                    .map(|u| format!("{:.0}%", u * 100.0))
                    .unwrap_or_else(|| "-".into()),
                esc(&money(k.statement_balance, false)),
                esc(&money(k.minimum, false)),
                esc(&due.unwrap_or_default())
            );
        }
        b += "</table></div>";
    }

    let months = rp::months(c, today, 6)?;
    if months.iter().any(|(_, v)| *v != 0.0) {
        let top = months.iter().map(|(_, v)| *v).fold(1.0, f64::max);
        let (w, h, pad) = (560.0, 170.0, 26.0);
        let bw = w / months.len() as f64;
        let mut bars = String::new();
        for (i, (m, v)) in months.iter().enumerate() {
            let bh = (h - 2.0 * pad) * v.max(0.0) / top;
            let (x, y) = (i as f64 * bw + bw * 0.2, h - pad - bh);
            bars += &format!(
                "<rect x='{x:.1}' y='{y:.1}' width='{:.1}' height='{bh:.1}' rx='3'><title>{m}: {}</title></rect>\
                              <text x='{:.1}' y='{:.1}' text-anchor='middle'>{}</text><text x='{:.1}' y='{}' text-anchor='middle'>{m}</text>",
                bw * 0.6,
                esc(&money(Some(*v), false)),
                x + bw * 0.3,
                y - 5.0,
                esc(&short(*v)),
                x + bw * 0.3,
                h - 8.0
            );
        }
        let cats = rp::categories(c, &months.last().expect("six months").0)?;
        b += &format!(
            "<h2>Spending</h2><div class=grid><div><svg viewBox='0 0 {w} {h}' width='100%' role='img' aria-label='Spending per month'>{bars}</svg></div>\
                       <div><table><tr><th>This month by category</th><th class=n>Spent</th></tr>{}</table></div></div>",
            cats.iter()
                .take(10)
                .map(|(k, v)| format!(
                    "<tr><td>{}</td><td class=n>{}</td></tr>",
                    esc(k),
                    esc(&money(Some(*v), false))
                ))
                .collect::<String>()
        );
    }

    b += "<h2>Recent transactions</h2>";
    b += &tx_table(&rp::transactions(
        c,
        &Filter {
            limit: 12,
            ..Filter::default()
        },
    )?);
    b += "<p><a href='/tx'>All transactions</a></p>";
    Ok(page("girfan", &b, flash))
}

pub fn transactions_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
) -> rusqlite::Result<String> {
    let (text, account) = (param(q, "q"), param(q, "account"));
    let days: i64 = param(q, "days").parse().unwrap_or(0).max(0);
    let rows = rp::transactions(
        c,
        &Filter {
            text: Some(text.to_string()),
            account: Some(account.to_string()),
            since: (days > 0).then(|| (today - Duration::days(days)).to_string()),
            min_amount: None,
            limit: 500,
        },
    )?;
    let spent: f64 = rows
        .iter()
        .filter(|t| t.amount > 0.0 && rp::is_spending(t.category.as_deref(), t.detail.as_deref()))
        .map(|t| t.amount)
        .sum();
    let body = format!(
        "<header><h1>Transactions</h1>{NAV}</header><form method=get action='/tx' class=search>\
         <input name=q placeholder='Search description or category' value='{}'><input name=account placeholder='Bank, account or last 4' value='{}'>\
         <input name=days type=number min=0 placeholder='Last N days' value='{}'><button>Search</button></form>\
         <p class=mut>{} shown{} · spending among them {}</p>{}",
        esc(text),
        esc(account),
        if days > 0 {
            days.to_string()
        } else {
            String::new()
        },
        rows.len(),
        if rows.len() == 500 {
            " (the latest 500)"
        } else {
            ""
        },
        esc(&money(Some(spent), false)),
        tx_table(&rows)
    );
    Ok(page("girfan · transactions", &body, ""))
}

/// The largest upload: the files of one import together.
const UPLOAD_LIMIT: usize = 30_000_000;

/// The parts of a multipart/form-data BODY: (field name, file name, content).
fn multipart(ctype: &str, body: &[u8]) -> Vec<(String, Option<String>, Vec<u8>)> {
    let Some(boundary) = ctype
        .split(';')
        .find_map(|p| p.trim().strip_prefix("boundary="))
    else {
        return vec![];
    };
    let delim = format!("\r\n--{}", boundary.trim_matches('"')).into_bytes();
    let find = |hay: &[u8], from: usize| {
        hay.get(from..)?
            .windows(delim.len())
            .position(|w| w == delim)
            .map(|i| i + from)
    };
    let body = [b"\r\n".as_slice(), body].concat(); // the first boundary then looks like the others
    let mut out = vec![];
    let Some(mut at) = find(&body, 0).map(|i| i + delim.len()) else {
        return out;
    };
    while let Some(next) = find(&body, at) {
        let part = &body[at..next];
        let part = part.strip_prefix(b"\r\n").unwrap_or(part);
        if let Some(end) = part.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&part[..end]);
            let attr = |key: &str| {
                let pat = format!(" {key}=\"");
                head.find(&pat).map(|i| {
                    let rest = &head[i + pat.len()..];
                    rest[..rest.find('"').unwrap_or(rest.len())].to_string()
                })
            };
            if let Some(name) = attr("name") {
                out.push((name, attr("filename"), part[end + 4..].to_vec()));
            }
        }
        at = next + delim.len();
    }
    out
}

/// The account fields of the import forms, with CHOSEN selected.
fn account_choice(c: &Connection, chosen: &Target) -> rusqlite::Result<String> {
    let mut st =
        c.prepare("SELECT account_id, COALESCE(name, ''), mask FROM accounts ORDER BY name")?;
    let accounts = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let sel = |on: bool| if on { " selected" } else { "" };
    let mut options = format!(
        "<option value=''{}>Account: as the file says, or as last time</option>",
        sel(matches!(chosen, Target::Auto))
    );
    for (id, name, mask) in &accounts {
        options += &format!(
            "<option value='{}'{}>{}{}</option>",
            esc(id),
            sel(matches!(chosen, Target::Account(a) if a == id)),
            esc(name),
            esc(&mask.as_ref().map(|m| format!(" ··{m}")).unwrap_or_default())
        );
    }
    let (name, card) = match chosen {
        Target::New { name, card } => (name.as_str(), *card),
        _ => ("", false),
    };
    Ok(format!(
        "<select name=account>{options}<option value=new{}>New account, named here:</option></select>\
         <input name=new_name placeholder='New account name' value='{}'>\
         <select name=new_type><option value=bank>Bank account</option><option value=card{}>Credit card</option></select>",
        sel(matches!(chosen, Target::New { .. })),
        esc(name),
        sel(card)
    ))
}

/// The account the import forms chose; a name typed for a new account is enough.
fn target(account: &str, new_name: &str, new_type: &str) -> Result<Target, String> {
    let new = Target::New {
        name: new_name.trim().to_string(),
        card: new_type == "card",
    };
    match account {
        "" if new_name.trim().is_empty() => Ok(Target::Auto),
        "" => Ok(new),
        "new" if new_name.trim().is_empty() => Err("Give the new account a name.".into()),
        "new" => Ok(new),
        id => Ok(Target::Account(id.to_string())),
    }
}

pub fn import_page(
    c: &Connection,
    inbox: &Path,
    waiting: usize,
    flash: &str,
) -> rusqlite::Result<String> {
    let mut b = format!(
        "<header><h1>Import statements</h1>{NAV}</header>\
         <form method=post action='/import' enctype='multipart/form-data' class=search>\
         <input type=file name=files multiple required accept='.csv,.ofx,.qfx,.qbo'>{}<button>Import</button></form>\
         <p class=mut>OFX, QFX and QBO files name their account, and Walmart's order and item CSV files are \
         known by their columns. Other CSV files go to the account chosen here, and the first file with new \
         columns asks which column is which. Files can also go in {}, CSV files in a folder \
         named after their account: girfan reads them when it starts, then deletes them.</p>",
        account_choice(c, &Target::Auto)?,
        esc(&inbox.display().to_string())
    );
    if waiting > 0 {
        b += &format!(
            "<p><a href='/import/setup'>Choose the columns of {waiting} waiting file{}</a></p>",
            if waiting == 1 { "" } else { "s" }
        );
    }
    b += "<h2>Import history</h2>";
    let rows = rp::imports(c, 200)?;
    if rows.is_empty() {
        b += "<p class=mut>Nothing imported yet.</p>";
    } else {
        b += "<div class=wrap><table><tr><th>Imported</th><th>File</th><th>Account</th><th>Type</th>\
              <th class=n>Transactions</th><th class=n>New</th><th>Period</th></tr>";
        for i in &rows {
            b += &format!(
                "<tr><td class=n>{}</td><td>{}</td><td>{}</td><td class=mut>{}</td><td class=n>{}</td>\
                 <td class=n>{}</td><td class='n mut'>{} to {}</td></tr>",
                esc(&i
                    .imported
                    .replace('T', " ")
                    .chars()
                    .take(16)
                    .collect::<String>()),
                esc(&i.file),
                esc(&i.account),
                esc(&i.format),
                i.rows,
                i.added,
                esc(i.first.as_deref().unwrap_or("")),
                esc(i.last.as_deref().unwrap_or(""))
            );
        }
        b += "</table></div>";
    }
    Ok(page("girfan · import", &b, flash))
}

pub fn walmart_page(c: &Connection, today: NaiveDate) -> rusqlite::Result<String> {
    let since = (today - Duration::days(365)).to_string();
    let (orders, total, savings, fees, tips) = rp::walmart_totals(c, &since)?;
    let mut b = format!("<header><h1>Walmart</h1>{NAV}</header>");
    let recent = rp::walmart_orders(c, 30)?;
    if recent.is_empty() {
        b += "<p class=mut>No Walmart orders yet. Import the order and item CSV files of Walmart's data export \
              on the <a href='/import'>Import page</a>.</p>";
        return Ok(page("girfan · walmart", &b, ""));
    }
    b += &format!(
        "<p class=totals>Last 12 months: <b>{orders}</b> order{} · <b>{}</b> · saved {} · fees {} · tips {}</p>\
         <p class=mut>Your card statements already hold these orders; this page shows what they bought and \
         adds nothing to your spending. Canceled and returned items are left out.</p>",
        if orders == 1 { "" } else { "s" },
        esc(&money(Some(total), false)),
        esc(&money(Some(savings), false)),
        esc(&money(Some(fees), false)),
        esc(&money(Some(tips), false))
    );
    let table = |title: &str, rows: &[(String, f64, f64)]| {
        let mut t = format!(
            "<div><table><tr><th>{title}</th><th class=n>Quantity</th><th class=n>Spent</th></tr>"
        );
        for (k, q, v) in rows {
            t += &format!(
                "<tr><td>{}</td><td class=n>{}</td><td class=n>{}</td></tr>",
                esc(k),
                q,
                esc(&money(Some(*v), false))
            );
        }
        t + "</table></div>"
    };
    b += &format!(
        "<h2>Items, last 12 months</h2><div class=grid>{}{}</div>",
        table("Category", &rp::walmart_by(c, "category", &since, 20)?),
        table("Top items", &rp::walmart_by(c, "name", &since, 20)?)
    );
    b += "<h2>Recent orders</h2><div class=wrap><table><tr><th>Date</th><th>Order</th><th>Type</th>\
          <th class=n>Items</th><th class=n>Total</th><th>Paid with</th><th>Status</th></tr>";
    for o in &recent {
        b += &format!(
            "<tr><td class=n>{}</td><td class=mut>{}</td><td>{}</td><td class=n>{}</td><td class=n>{}</td>\
             <td class=mut>{}</td><td class=mut>{}</td></tr>",
            esc(&o.date),
            esc(&o.id),
            esc(o.kind.as_deref().unwrap_or("")),
            o.items,
            esc(&money(o.total, false)),
            esc(o.payment.as_deref().unwrap_or("")),
            esc(o.status.as_deref().unwrap_or(""))
        );
    }
    b += "</table></div>";
    Ok(page("girfan · walmart", &b, ""))
}

/// A CSV file kept in memory (never on disk) until its columns are chosen.
struct Pending {
    id: String,
    file: String,
    data: Vec<u8>,
    target: Target,
}

fn setup_page(c: &Connection, p: &Pending, flash: &str) -> rusqlite::Result<String> {
    let rows = csv::rows(&String::from_utf8_lossy(&p.data));
    let h = csv::header(&rows).unwrap_or(0);
    let head = rows.get(h).cloned().unwrap_or_default();
    let below = rows.get(h + 1..).unwrap_or_default();
    let l = import::layout(c, &head).unwrap_or_else(|| {
        let mut l = Layout::guess(&head);
        if let Some(a) = l.amount {
            l.out_positive = csv::out_positive(below, a);
        }
        l
    });
    let select = |name: &str, label: &str, chosen: Option<usize>| {
        let mut s = format!("<label>{label}<br><select name={name}><option value=''>none</option>");
        for (i, h) in head.iter().enumerate() {
            s += &format!(
                "<option value={i}{}>{}</option>",
                if chosen == Some(i) { " selected" } else { "" },
                esc(h)
            );
        }
        s + "</select></label>"
    };
    let preview: String = std::iter::once(&head)
        .chain(below.iter().take(5))
        .enumerate()
        .map(|(n, r)| {
            let tag = if n == 0 { "th" } else { "td" };
            format!(
                "<tr>{}</tr>",
                r.iter()
                    .map(|c| format!("<{tag}>{}</{tag}>", esc(c)))
                    .collect::<String>()
            )
        })
        .collect();
    let body = format!(
        "<header><h1>Columns of {}</h1>{NAV}</header>\
         <p class=mut>girfan has not read a file with these columns before. Check its guesses against the first \
         lines below; the choice is kept for later files with the same columns.</p>\
         <div class=wrap><table>{preview}</table></div>\
         <form method=post action='/import/setup'><input type=hidden name=id value='{}'>\
         <div class=search>{}{}{}{}{}{}{}</div>\
         <p class=mut>The amount is one column, or a debit column (money out) and a credit column (money in).</p>\
         <div class=search>{}<label>In the amount column, money spent is<br><select name=sign>\
         <option value=positive>positive</option><option value=negative{}>negative</option></select></label>{}{}</div>\
         <div class=search>{}</div>\
         <p><button name=action value=import>Import</button> <button name=action value=skip>Skip this file</button></p></form>",
        esc(&p.file),
        esc(&p.id),
        select("date", "Date", l.date),
        select("description", "Description", l.description),
        select("merchant", "Merchant", l.merchant),
        select("category", "Category", l.category),
        select("balance", "Balance", l.balance),
        select("kind", "Type", l.kind),
        select("id", "Transaction id", l.id),
        select("amount", "Amount", l.amount),
        if l.out_positive { "" } else { " selected" },
        select("debit", "Debit", l.debit),
        select("credit", "Credit", l.credit),
        account_choice(c, &p.target)?
    );
    Ok(page("girfan · import", &body, flash))
}

/// Plaid Link; this page alone loads Plaid's script, which Plaid requires to come from its site.
pub fn link_page(update: bool) -> String {
    let script = "
const msg = document.getElementById('msg');
const post = (url, body) => fetch(url, {method: 'POST', headers: {'Content-Type': 'application/json'},
  body: JSON.stringify(body || {})}).then(r => r.json());
(async () => {
  const t = await post('/api/link-token');
  if (t.error) { msg.textContent = t.error; return; }
  Plaid.create({
    token: t.link_token,
    onSuccess: async (public_token, metadata) => {
      msg.textContent = 'Linked ' + ((metadata.institution || {}).name || 'the bank') + '. Reading its accounts and transactions…';
      const r = await post(UPDATE ? '/api/updated' : '/api/exchange', {public_token});
      msg.textContent = r.error || r.message;
    },
    onExit: (err) => { msg.textContent = err ? 'Plaid: ' + (err.display_message || err.error_message || err.error_code)
                                             : 'Closed without linking. Reload the page to try again.'; },
  }).open();
})();";
    let body = format!(
        "<header><h1>{}</h1>{NAV}</header><p id=msg class=mut>Opening Plaid…</p>\
                        <p class=mut>Plaid's window opens on this page. Banks with their own login page open it in a pop-up.</p>\
                        <script src='https://cdn.plaid.com/link/v2/stable/link-initialize.js'></script><script>const UPDATE = {update};{script}</script>",
        if update {
            "Log in to a bank again"
        } else {
            "Link a bank"
        }
    );
    page("girfan · link a bank", &body, "")
}

pub struct App<'a> {
    pub ctx: &'a Ctx,
    pub secrets: &'a mut Secrets,
    pub db: &'a mut Database,
    pub update_item: Option<String>,
    pub token: String,
    pub host: String,
    flash: String,
    pending: Vec<Pending>,
}

fn header<'r>(req: &'r Request, name: &'static str) -> Option<&'r str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

impl<'a> App<'a> {
    pub fn new(
        ctx: &'a Ctx,
        secrets: &'a mut Secrets,
        db: &'a mut Database,
        update_item: Option<String>,
        host: String,
        token: String,
    ) -> Self {
        App {
            ctx,
            secrets,
            db,
            update_item,
            token,
            host,
            flash: String::new(),
            pending: vec![],
        }
    }

    pub fn handle(&mut self, mut req: Request) {
        let resp = self.route(&mut req);
        let _ = req.respond(resp);
    }

    fn cookie_ok(&self, req: &Request) -> bool {
        header(req, "Cookie").is_some_and(|c| {
            c.split(';')
                .filter_map(|p| p.trim().strip_prefix("girfan="))
                .any(|v| same(v, &self.token))
        })
    }

    fn sync(&mut self) -> Result<String, String> {
        let plaid = Plaid::new(self.ctx.env, self.secrets)?;
        let mut log = vec![];
        plaid.sync(self.db, self.secrets, &mut |m| log.push(m))?;
        Ok(log.join("\n"))
    }

    /// Imports FILE, or keeps it for the setup page when it is a CSV file with new columns.
    fn add(&mut self, file: String, data: Vec<u8>, target: Target, log: &mut Vec<String>) {
        match import::statement(self.db, &file, &data, &target, None) {
            Ok(Outcome::Done(m)) => log.push(m),
            Ok(Outcome::Setup) => self.pending.push(Pending {
                id: hex(&random::<8>()),
                file,
                data,
                target,
            }),
            Err(e) => log.push(e),
        }
    }

    fn upload(&mut self, ctype: &str, body: &[u8]) {
        let parts = multipart(ctype, body);
        let field = |k: &str| {
            parts
                .iter()
                .find(|(n, f, _)| n == k && f.is_none())
                .map(|(_, _, d)| String::from_utf8_lossy(d).into_owned())
                .unwrap_or_default()
        };
        let target = match target(&field("account"), &field("new_name"), &field("new_type")) {
            Ok(t) => t,
            Err(e) => {
                self.flash = e;
                return;
            }
        };
        let mut log = vec![];
        for (name, file, data) in parts {
            if let Some(file) = file.filter(|f| name == "files" && !f.is_empty()) {
                self.add(file, data, target.clone(), &mut log);
            }
        }
        self.flash = log.join("\n");
    }

    fn setup(&mut self, body: &[u8]) {
        let (_, q) = split_url(&format!("?{}", String::from_utf8_lossy(body)));
        let Some(i) = self.pending.iter().position(|p| p.id == param(&q, "id")) else {
            return;
        };
        let p = self.pending.remove(i);
        let mut log = vec![];
        if param(&q, "action") == "skip" {
            log.push(format!("Skipped {}.", p.file));
        } else {
            let col = |k: &str| param(&q, k).parse::<usize>().ok();
            let layout = Layout {
                date: col("date"),
                description: col("description"),
                merchant: col("merchant"),
                category: col("category"),
                amount: col("amount"),
                debit: col("debit"),
                credit: col("credit"),
                balance: col("balance"),
                kind: col("kind"),
                id: col("id"),
                out_positive: param(&q, "sign") != "negative",
                account: None,
            };
            let result = target(
                param(&q, "account"),
                param(&q, "new_name"),
                param(&q, "new_type"),
            )
            .and_then(|t| {
                import::statement(self.db, &p.file, &p.data, &t, Some(layout)).map(|o| (o, t))
            });
            match result {
                Ok((Outcome::Done(m), _)) => log.push(m),
                Ok((Outcome::Setup, t)) => {
                    log.push(format!("{}: choose its account.", p.file));
                    self.pending.insert(0, Pending { target: t, ..p });
                }
                Err(e) => {
                    log.push(e);
                    self.pending.insert(0, p);
                }
            }
        }
        // waiting files with the same columns can be read now
        for w in std::mem::take(&mut self.pending) {
            self.add(w.file, w.data, w.target, &mut log);
        }
        self.flash = log.join("\n");
    }

    fn after_import(&self) -> Page {
        let next = if self.pending.is_empty() {
            "/import"
        } else {
            "/import/setup"
        };
        reply(303, "text/plain", "", &[("Location", next)])
    }

    fn route(&mut self, req: &mut Request) -> Page {
        let (path, q) = split_url(req.url());
        if header(req, "Host") != Some(self.host.as_str()) {
            return reply(403, "text/plain", "forbidden", &[]);
        }
        let today = Local::now().date_naive();
        match req.method() {
            Method::Get => {
                if same(param(&q, "t"), &self.token) {
                    // the address from the terminal: remember the visit, and drop the code from the address bar
                    let cookie =
                        format!("girfan={}; Path=/; HttpOnly; SameSite=Strict", self.token);
                    return reply(
                        303,
                        "text/plain",
                        "",
                        &[("Location", &path), ("Set-Cookie", &cookie)],
                    );
                }
                if !self.cookie_ok(req) {
                    return reply(
                        403,
                        "text/plain",
                        "Open the address girfan printed in the terminal.",
                        &[],
                    );
                }
                if let Err(e) = self.db.refresh() {
                    return reply(500, "text/plain", e, &[]);
                }
                let html = match path.as_str() {
                    "/" => dashboard(
                        &self.db.conn,
                        self.ctx.env,
                        today,
                        &std::mem::take(&mut self.flash),
                    ),
                    "/tx" => transactions_page(&self.db.conn, today, &q),
                    "/walmart" => walmart_page(&self.db.conn, today),
                    "/import" => import_page(
                        &self.db.conn,
                        &self.ctx.dir.join("inbox"),
                        self.pending.len(),
                        &std::mem::take(&mut self.flash),
                    ),
                    "/import/setup" => match self.pending.first() {
                        Some(p) => setup_page(&self.db.conn, p, &std::mem::take(&mut self.flash)),
                        None => return reply(303, "text/plain", "", &[("Location", "/import")]),
                    },
                    "/link" => {
                        return reply(
                            200,
                            "text/html; charset=utf-8",
                            link_page(self.update_item.is_some()),
                            &[("Content-Security-Policy", "frame-ancestors 'none'")],
                        );
                    }
                    _ => return reply(404, "text/plain", "not found", &[]),
                };
                match html {
                    Ok(h) => reply(
                        200,
                        "text/html; charset=utf-8",
                        h,
                        &[("Content-Security-Policy", CSP)],
                    ),
                    Err(e) => reply(500, "text/plain", e.to_string(), &[]),
                }
            }
            Method::Post => {
                let origin = format!("http://{}", self.host);
                if !self.cookie_ok(req) || header(req, "Origin") != Some(origin.as_str()) {
                    return reply(403, "text/plain", "forbidden", &[]);
                }
                let json = header(req, "Content-Type")
                    .is_some_and(|t| t.split(';').next() == Some("application/json"));
                let ctype = header(req, "Content-Type").unwrap_or("").to_string();
                let limit = if path == "/import" {
                    UPLOAD_LIMIT
                } else {
                    10_000
                };
                if req.body_length().is_some_and(|n| n > limit) {
                    return reply(
                        413,
                        "text/plain",
                        "Too large: import fewer files at a time.",
                        &[],
                    );
                }
                let mut body = vec![];
                let _ = req.as_reader().take(limit as u64).read_to_end(&mut body);
                match path.as_str() {
                    "/sync" => {
                        self.flash = self.sync().unwrap_or_else(|e| e);
                        reply(303, "text/plain", "", &[("Location", "/")])
                    }
                    "/import" => {
                        self.upload(&ctype, &body);
                        self.after_import()
                    }
                    "/import/setup" => {
                        self.setup(&body);
                        self.after_import()
                    }
                    _ if !json => reply(415, "text/plain", "JSON only", &[]),
                    "/api/link-token" => {
                        let token = self
                            .update_item
                            .as_ref()
                            .and_then(|i| self.secrets.data.tokens.get(i))
                            .cloned();
                        match Plaid::new(self.ctx.env, self.secrets)
                            .and_then(|p| p.link_token(token.as_deref()).map_err(|e| e.to_string()))
                        {
                            Ok(t) => json_reply(json!({"link_token": t})),
                            Err(e) => json_reply(json!({"error": format!("Plaid: {e}")})),
                        }
                    }
                    "/api/exchange" => {
                        let public = serde_json::from_slice::<serde_json::Value>(&body)
                            .ok()
                            .and_then(|v| v["public_token"].as_str().map(String::from));
                        let Some(public) = public else {
                            return json_reply(json!({"error": "no public_token"}));
                        };
                        let linked = Plaid::new(self.ctx.env, self.secrets)
                            .and_then(|p| p.add_item(self.ctx, self.db, self.secrets, &public));
                        match linked {
                            Ok(name) => {
                                let log = self.sync().unwrap_or_else(|e| e);
                                json_reply(
                                    json!({"message": format!("Linked {name}.\n{log}\nYou can link another bank, or go to the dashboard.")}),
                                )
                            }
                            Err(e) => json_reply(json!({"error": e})),
                        }
                    }
                    "/api/updated" => match self.sync() {
                        Ok(log) => {
                            json_reply(json!({"message": format!("Logged in again.\n{log}")}))
                        }
                        Err(e) => json_reply(json!({"error": e})),
                    },
                    _ => reply(404, "text/plain", "not found", &[]),
                }
            }
            _ => reply(405, "text/plain", "method not allowed", &[]),
        }
    }
}

fn open_browser(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

pub fn serve(
    ctx: &Ctx,
    secrets: &mut Secrets,
    db: &mut Database,
    path: &str,
    update_item: Option<String>,
    open: bool,
) -> Result<(), String> {
    let listen = std::env::var("GIRFAN_LISTEN").unwrap_or_default();
    let listen = if listen.is_empty() {
        "127.0.0.1:0"
    } else {
        &listen
    };
    let server = Server::http(listen).map_err(|e| format!("{listen}: {e}"))?;
    let port = server
        .server_addr()
        .to_ip()
        .ok_or("the web server has no address")?
        .port();
    let mut app = App::new(
        ctx,
        secrets,
        db,
        update_item,
        format!("127.0.0.1:{port}"),
        hex(&random::<24>()),
    );
    let url = format!("http://{}{path}?t={}", app.host, app.token);
    eprintln!("girfan: open {url}\n(only this computer can reach it; press Ctrl-C here to stop)");
    if open {
        open_browser(&url);
    }
    for req in server.incoming_requests() {
        app.handle(req);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tests::fill;
    use crate::store::tests::TempDir;
    use std::io::Write;
    use std::net::TcpStream;

    fn send(addr: &str, raw: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn access_checks_escaping_and_search() {
        let t = TempDir::new();
        let ctx = t.ctx(Env::Sandbox, "");
        let mut secrets = Secrets::load(&ctx).unwrap();
        let mut db = Database::open(&ctx, &mut secrets).unwrap();
        fill(&mut db);
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let token = "test-token-0123456789".to_string();
        let get = |path: &str, extra: &str| {
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{extra}\r\n")
        };
        let cookie = format!("Cookie: girfan={token}\r\n");
        let post = |extra: &str| {
            format!(
                "POST /sync HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n{cookie}{extra}\r\n"
            )
        };
        let requests = [
            get("/", ""),
            get(&format!("/?t={token}"), ""),
            get("/", &cookie),
            format!("GET / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n{cookie}\r\n"),
            post(""),
            post("Origin: http://evil.example\r\n"),
            get("/tx?q=rent", &cookie),
        ];
        let answers: Vec<String> = std::thread::scope(|s| {
            s.spawn(|| {
                let mut app = App::new(
                    &ctx,
                    &mut secrets,
                    &mut db,
                    None,
                    addr.clone(),
                    token.clone(),
                );
                for _ in 0..requests.len() {
                    app.handle(server.recv().unwrap());
                }
            });
            requests.iter().map(|r| send(&addr, r)).collect()
        });
        let status = |i: usize| answers[i].split_whitespace().nth(1).unwrap().to_string();
        assert_eq!(status(0), "403");
        assert_eq!(status(1), "303");
        assert!(answers[1].contains("HttpOnly; SameSite=Strict"));
        assert_eq!(status(2), "200");
        assert!(answers[2].contains("default-src 'none'") && answers[2].contains("net worth"));
        assert!(!answers[2].contains("<script>alert") && answers[2].contains("&lt;script&gt;")); // names are escaped
        assert_eq!(
            (status(3), status(4), status(5)),
            ("403".into(), "403".into(), "403".into())
        );
        assert_eq!(status(6), "200");
        assert!(answers[6].contains("Rent") && !answers[6].contains("Groceries"));
    }

    #[test]
    fn upload_set_up_columns_and_history() {
        let t = TempDir::new();
        let ctx = t.ctx(Env::Production, "correct horse battery staple");
        let mut secrets = Secrets::load(&ctx).unwrap();
        let mut db = Database::open(&ctx, &mut secrets).unwrap();
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let token = "test-token-0123456789".to_string();
        let head = format!(
            "HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nOrigin: http://{addr}\r\nCookie: girfan={token}\r\n"
        );
        let b = "XyZ";
        let field = |name: &str, value: &str| {
            format!("--{b}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
        };
        let upload = format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"card.csv\"\r\nContent-Type: text/csv\r\n\r\n\
             Trans. Date,Post Date,Description,Amount\n11/02/2026,11/03/2026,COFFEE,4.50\n11/03/2026,11/04/2026,<b>BOOKS</b>,20.00\n\r\n{}{}{}--{b}--\r\n",
            field("account", "new"),
            field("new_name", "Test Card"),
            field("new_type", "card")
        );
        let answers: Vec<String> = std::thread::scope(|s| {
            s.spawn(|| {
                let mut app = App::new(
                    &ctx,
                    &mut secrets,
                    &mut db,
                    None,
                    addr.clone(),
                    token.clone(),
                );
                for _ in 0..4 {
                    app.handle(server.recv().unwrap());
                }
            });
            let mut out = vec![send(
                &addr,
                &format!(
                    "POST /import {head}Content-Type: multipart/form-data; boundary={b}\r\nContent-Length: {}\r\n\r\n{upload}",
                    upload.len()
                ),
            )];
            out.push(send(&addr, &format!("GET /import/setup {head}\r\n")));
            let id = out[1]
                .split("name=id value='")
                .nth(1)
                .and_then(|r| r.split('\'').next())
                .unwrap()
                .to_string();
            let form = format!(
                "id={id}&date=0&description=2&amount=3&sign=positive&account=new&new_name=Test+Card&new_type=card&action=import"
            );
            out.push(send(
                &addr,
                &format!(
                    "POST /import/setup {head}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
                    form.len()
                ),
            ));
            out.push(send(&addr, &format!("GET /import {head}\r\n")));
            out
        });
        assert!(
            answers[0].contains("Location: /import/setup"),
            "{}",
            answers[0]
        );
        assert!(
            answers[1].contains("Columns of card.csv")
                && answers[1].contains("<option value=3 selected>Amount")
        );
        assert!(answers[1].contains("&lt;b&gt;BOOKS") && !answers[1].contains("<b>BOOKS")); // the preview is escaped
        assert!(
            answers[2].contains("Location: /import\r\n"),
            "{}",
            answers[2]
        );
        assert!(answers[3].contains("Test Card: 2 new of 2 transactions in card.csv"));
        assert!(answers[3].contains("<td>card.csv</td><td>Test Card</td><td class=mut>CSV</td>"));
        let spent: f64 = db
            .conn
            .query_row("SELECT SUM(amount) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(spent, 24.5);
    }

    #[test]
    fn multipart_parts() {
        let body = b"--b\r\nContent-Disposition: form-data; name=\"files\"; filename=\"a.csv\"\r\n\r\nx,y\r\n\r\n--b\r\n\
                     Content-Disposition: form-data; name=\"account\"\r\n\r\nnew\r\n--b--\r\n";
        let parts = multipart("multipart/form-data; boundary=b", body);
        assert_eq!(
            parts,
            vec![
                ("files".into(), Some("a.csv".into()), b"x,y\r\n".to_vec()),
                ("account".into(), None, b"new".to_vec())
            ]
        );
        assert!(multipart("multipart/form-data", body).is_empty());
    }

    #[test]
    fn query_strings() {
        let (path, q) = split_url("/tx?q=coffee+shop&account=%C2%B7%C2%B71234&days=7");
        assert_eq!(path, "/tx");
        assert_eq!(
            (param(&q, "q"), param(&q, "account"), param(&q, "days")),
            ("coffee shop", "··1234", "7")
        );
    }
}
