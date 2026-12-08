//! The dashboard as a web page on this computer.
//!
//! The server listens on 127.0.0.1 only, on a random port, while `girfan web` runs. In a container, GIRFAN_LISTEN (such as 0.0.0.0:8080) sets the address and port; the
//! page still answers only to 127.0.0.1 and that port, where the container is published. It needs the one-time address printed in the terminal, which sets a cookie for the
//! rest of the visit. Requests for any other host name are refused (against DNS rebinding),
//! changes must come from the page itself, and the dashboard pages may load nothing from outside.

use crate::csv::{self, Layout};
use crate::import::{self, Outcome, Target};
use crate::report::{self as rp, Filter, Level};
use crate::store::{Ctx, Database, Pass, Secrets};
use crate::util::{esc, hex, money, random, same};
use chrono::{Datelike, Duration, Local, NaiveDate};
use rusqlite::Connection;
use std::cell::Cell;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use tiny_http::{Header, Method, Request, Response, Server};

const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";
const CSS: &str = "
:root{color-scheme:light dark;--bg:#eef1f5;--panel:#fff;--ink:#18222e;--mut:#5b6878;--line:#dde3ea;--denim:#1f3a5f;
--band-ink:#f2f5f9;--band-mut:#b9c7d8;--stitch:#e0a84a;--bar:#2d64b8;--bar-hi:#1f4f99;--in:#1f7a4d;--warn:#8a5a00;--bad:#b42318}
@media (prefers-color-scheme:dark){:root{--bg:#0f141b;--panel:#18202a;--ink:#e6eaf0;--mut:#93a0b0;--line:#2a3441;--denim:#172b45;
--band-ink:#eef2f7;--band-mut:#9fb3cc;--bar:#4a7fd9;--bar-hi:#6f9be3;--in:#5cc28f;--warn:#e3b341;--bad:#ff7b72}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--ink);font:15px/1.5 system-ui,-apple-system,'Segoe UI',Roboto,Ubuntu,sans-serif;
font-variant-numeric:tabular-nums}
.band{background:var(--denim);color:var(--band-ink)}
.band .inner,main{max-width:1120px;margin:0 auto;padding-left:20px;padding-right:20px}
.band .inner{padding-top:14px;padding-bottom:26px}
.top{display:flex;flex-wrap:wrap;align-items:center;gap:6px 20px}
.brand{display:inline-flex;align-items:center;gap:9px;font-weight:700;font-size:22px;letter-spacing:-.01em;
color:var(--band-ink);text-decoration:none;margin-right:auto}.brand svg{width:34px;height:34px;flex:none}
.top nav{display:flex;flex-wrap:wrap;gap:2px}
.top nav a{color:var(--band-mut);text-decoration:none;padding:6px 11px;border-radius:7px}
.top nav a:hover{color:var(--band-ink);background:rgba(255,255,255,.08)}
.top nav a[aria-current]{color:var(--band-ink);background:rgba(255,255,255,.15)}
.top nav form{display:inline}.navbtn{background:transparent;border:0;color:var(--band-mut);font-weight:400;padding:6px 11px;
min-height:0}.navbtn:hover{color:var(--band-ink);background:rgba(255,255,255,.08)}
.stitch{border:0;border-top:2px dashed var(--stitch);margin:14px 0 20px}
.band h1{font-size:27px;line-height:1.2;margin:0;font-weight:650}
.lead{color:var(--band-mut);margin:6px 0 0;max-width:70ch}
.figs{display:flex;flex-wrap:wrap;gap:14px 64px}
.fig span,.fig small{display:block;color:var(--band-mut)}
.fig b{display:block;font-size:36px;line-height:1.15;font-weight:650;margin:2px 0}
main{padding-top:24px;padding-bottom:60px}
h2{font-size:17px;font-weight:650;margin:0 0 12px}
section,.panel{margin:0 0 22px}
.panel{background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:18px 20px}
.two{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,430px),1fr));gap:22px;margin:0 0 22px;align-items:start}
.two>*{margin:0}.two.even{align-items:stretch}
.mut{color:var(--mut)}.in{color:var(--in)}.warn{color:var(--warn)}.bad{color:var(--bad)}
table{width:100%;border-collapse:collapse}
td,th{padding:9px 8px;border-bottom:1px solid var(--line);text-align:left;vertical-align:top}
tr:last-child td{border-bottom:0}
th{font-weight:600;color:var(--mut);font-size:13px;white-space:nowrap}
td:first-child,th:first-child{padding-left:0}td:last-child,th:last-child{padding-right:0}
.n{text-align:right;white-space:nowrap}.date{white-space:nowrap;color:var(--mut);width:1%}
.sub{display:block;color:var(--mut);font-size:13px}
.wrap{overflow-x:auto}
a{color:var(--bar)}code{font-size:14px;overflow-wrap:anywhere}
.alert,.flash{background:var(--panel);border:1px solid var(--line);border-left:4px solid var(--warn);border-radius:8px;
padding:11px 15px;margin:0 0 12px}
.alert.red{border-left-color:var(--bad)}.flash{border-left-color:var(--bar);white-space:pre-line}
.row{display:flex;flex-wrap:wrap;gap:14px;align-items:flex-end;margin:0 0 14px}
label{display:flex;flex-direction:column;gap:5px;font-size:13px;color:var(--mut);flex:1 1 170px}
select,input,button,.button{font:inherit;color:var(--ink);background:var(--panel);border:1px solid var(--line);border-radius:8px;
padding:8px 11px;min-height:42px}
input[type=file]{padding:7px}
button,.button{display:inline-flex;align-items:center;background:var(--denim);color:var(--band-ink);border-color:var(--denim);
font-weight:600;cursor:pointer;padding:8px 20px;text-decoration:none}
button.quiet{background:transparent;color:var(--ink);border-color:var(--line)}
.actions{display:flex;flex-wrap:wrap;gap:10px;margin-top:6px}
:focus-visible{outline:3px solid var(--stitch);outline-offset:2px}
fieldset{border:0;padding:0;margin:0 0 18px}legend{font-size:13px;color:var(--mut);margin-bottom:6px}
label.radio{flex-direction:row;align-items:center;gap:8px;font-size:15px;color:var(--ink);flex:0 0 auto;margin-right:22px}
label.radio input{min-height:0;width:18px;height:18px;accent-color:var(--bar)}
.newacct{display:none}form:has(option[value=new]:checked) .newacct{display:flex}
.hb{display:grid;grid-template-columns:minmax(80px,34%) 1fr auto;gap:12px;align-items:center;padding:6px 0}
.track{display:block;height:12px}.track i{display:block;height:12px;background:var(--bar);border-radius:0 4px 4px 0;min-width:3px}
.vbars{display:flex;align-items:stretch;gap:6px;height:200px;padding-top:22px;margin-bottom:30px;
border-bottom:1px solid var(--line)}
.col{flex:1;position:relative;display:flex;flex-direction:column;justify-content:flex-end;align-items:center;min-width:0}
.col i{display:block;flex:none;width:min(72%,40px);background:var(--bar);border-radius:4px 4px 0 0}.col:hover i{background:var(--bar-hi)}
.col .v{flex:none;font-size:12px;font-weight:600;white-space:nowrap;margin-bottom:3px}
.col .m{position:absolute;top:100%;margin-top:6px;font-size:12px;color:var(--mut)}
details{margin-top:10px;font-size:14px}summary{cursor:pointer;color:var(--mut)}
.preview td,.preview th{white-space:nowrap;font-size:14px}
.stack>*:last-child{margin-bottom:0}
tr.month th{padding:24px 0 8px;font-size:14px;color:var(--ink);border-bottom:2px solid var(--line)}
tr.month div{display:flex;flex-wrap:wrap;justify-content:space-between;gap:0 12px}
tr.month span{font-weight:400;color:var(--mut)}tr.month:first-child th{padding-top:2px}
.empty{text-align:center;padding:40px 20px}.empty p{color:var(--mut);max-width:52ch;margin:0 auto 18px}
@media (max-width:620px){.fig b{font-size:29px}.figs{gap:12px 36px}.band h1{font-size:23px}.panel{padding:14px}}
";

/// The mark: a coin in a denim pocket. Shown in the header, and as the tab's icon.
const LOGO: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32' aria-hidden='true'>\
<circle cx='20' cy='8.4' r='6.6' fill='#e0a84a'/>\
<circle cx='20' cy='8.4' r='4' fill='none' stroke='#a8741f' stroke-width='1.3'/>\
<path d='M4.5 11.5h23v10.2L16 28.8 4.5 21.7z' fill='#2f5a94' stroke='#dfe7f1' stroke-width='1.3' stroke-linejoin='round'/>\
<path d='M7.8 14.6h16.4v5.7L16 25.2 7.8 20.3z' fill='none' stroke='#e0a84a' stroke-width='1.2' \
stroke-dasharray='2 1.5' stroke-linejoin='round'/></svg>";

type Page = Response<Cursor<Vec<u8>>>;

thread_local! {
    /// The pages offer Lock: they are served by `girfan serve`.
    static LOCKABLE: Cell<bool> = const { Cell::new(false) };
}

fn reply(code: u16, ctype: &str, body: impl Into<Vec<u8>>, extra: &[(&str, &str)]) -> Page {
    let base = [
        ("Content-Type", ctype),
        ("Cache-Control", "no-store"),
        // not no-referrer: with it, browsers send "Origin: null" on the page's own forms, which
        // the check on changes then refuses
        ("Referrer-Policy", "same-origin"),
        ("X-Content-Type-Options", "nosniff"),
    ];
    base.iter().chain(extra).fold(
        Response::from_data(body.into()).with_status_code(code),
        |r, (k, v)| {
            r.with_header(Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("an ASCII header"))
        },
    )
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

fn page(active: &str, title: &str, head: &str, body: &str, flash: &str) -> String {
    let nav: String = [
        ("/", "Overview"),
        ("/tx", "Transactions"),
        ("/recurring", "Recurring"),
        ("/walmart", "Walmart"),
        ("/import", "Import"),
    ]
    .iter()
    .map(|(href, name)| {
        format!(
            "<a href='{href}'{}>{name}</a>",
            if *href == active {
                " aria-current=page"
            } else {
                ""
            }
        )
    })
    .collect();
    let nav = if active.is_empty() {
        String::new()
    } else if LOCKABLE.with(Cell::get) {
        format!(
            "<nav>{nav}<form method=post action='/lock'><button class=navbtn>Lock</button></form></nav>"
        )
    } else {
        format!("<nav>{nav}</nav>")
    };
    let flash = if flash.is_empty() {
        String::new()
    } else {
        format!("<div class=flash role=status>{}</div>", esc(flash))
    };
    let icon = LOGO
        .replace('#', "%23")
        .replace('<', "%3C")
        .replace('>', "%3E");
    format!(
        "<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'>\
         <title>{}</title><link rel=icon href=\"data:image/svg+xml,{icon}\"><style>{CSS}</style></head><body>\
         <header class=band><div class=inner><div class=top><a class=brand href='/'>{LOGO}<span>girfan</span></a>{nav}</div>\
         <hr class=stitch>{head}</div></header><main>{flash}{body}</main></body></html>",
        esc(title)
    )
}

fn short(x: f64) -> String {
    if x.abs() >= 1000.0 {
        format!("${:.1}k", x / 1000.0)
    } else {
        format!("${x:.0}")
    }
}

/// "Dec 4", with the year when it is not this year.
fn day(iso: &str, today: NaiveDate) -> String {
    match NaiveDate::parse_from_str(iso, "%Y-%m-%d") {
        Ok(d) if d.year() == today.year() => d.format("%b %-d").to_string(),
        Ok(d) => d.format("%b %-d, %Y").to_string(),
        Err(_) => iso.to_string(),
    }
}

/// "July 2026" (or another FORMAT) for a month key such as "2026-07".
fn month_name(key: &str, format: &str) -> String {
    NaiveDate::parse_from_str(&format!("{key}-01"), "%Y-%m-%d")
        .map(|d| d.format(format).to_string())
        .unwrap_or_else(|_| key.to_string())
}

fn capitalized(text: &str) -> String {
    let mut c = text.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// (id, "name ··1234") of every account, by name.
fn account_list(c: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut st =
        c.prepare("SELECT account_id, COALESCE(name, ''), mask FROM accounts ORDER BY name")?;
    let rows = st.query_map([], |r| {
        let mask: Option<String> = r.get(2)?;
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)? + &mask.map(|m| format!(" ··{m}")).unwrap_or_default(),
        ))
    })?;
    rows.collect()
}

/// Transactions as a table; with MONTHS, under a heading for each month with what it spent.
fn tx_table(rows: &[rp::Tx], today: NaiveDate, months: bool) -> String {
    if rows.is_empty() {
        return "<p class=mut>No transactions match.</p>".into();
    }
    let mut out = String::from("<div class=wrap><table>");
    let mut month = "";
    for t in rows {
        let key = t.date.get(..7).unwrap_or("");
        if months && key != month {
            month = key;
            let spent: f64 = rows
                .iter()
                .filter(|x| x.date.starts_with(month) && x.amount > 0.0)
                .filter(|x| rp::is_spending(x.category.as_deref(), x.detail.as_deref()))
                .map(|x| x.amount)
                .sum();
            out += &format!(
                "<tr class=month><th colspan=3><div>{}<span>{} spent</span></div></th></tr>",
                esc(&month_name(month, "%B %Y")),
                esc(&money(Some(spent), false))
            );
        }
        let amount = -t.amount;
        let mut about = vec![];
        if let Some(a) = &t.account {
            about.push(a.title());
        }
        if t.category.is_some() {
            about.push(rp::label(t.category.as_deref()));
        }
        out += &format!(
            "<tr><td class=date>{}</td><td>{}<span class=sub>{}</span></td><td class='n{}'>{}</td></tr>",
            esc(&if months {
                day(&t.date, t.date.parse().unwrap_or(today)) // the heading says the year
            } else {
                day(&t.date, today)
            }),
            esc(&t.description()),
            esc(&about.join(", ")),
            if amount > 0.0 { " in" } else { "" },
            esc(&money(Some(amount), true))
        );
    }
    out + "</table></div>"
}

/// Spending per month as bars, from the first month with any: values on the highest month and
/// on this month, a tooltip on each month, and the same figures as a table.
fn month_chart(months: &[(String, f64)]) -> String {
    let first = months
        .iter()
        .position(|(_, v)| *v != 0.0)
        .unwrap_or(0)
        .min(months.len().saturating_sub(3));
    let months = &months[first..];
    let top = months.iter().map(|(_, v)| *v).fold(0.0, f64::max);
    if top <= 0.0 {
        return "<p class=mut>No spending in these months yet.</p>".into();
    }
    let peak = months.iter().position(|(_, v)| *v == top).unwrap_or(0);
    let mut cols = String::new();
    for (i, (k, v)) in months.iter().enumerate() {
        let value = if i == peak || i == months.len() - 1 {
            format!("<span class=v>{}</span>", esc(&short(*v)))
        } else {
            String::new()
        };
        cols += &format!(
            "<div class=col title='{}: {}'>{value}<i style='height:{:.1}%'></i><span class=m>{}</span></div>",
            esc(&month_name(k, "%B %Y")),
            esc(&money(Some(*v), false)),
            100.0 * v.max(0.0) / top,
            esc(&month_name(k, "%b"))
        );
    }
    let rows: String = months
        .iter()
        .map(|(k, v)| {
            format!(
                "<tr><td>{}</td><td class=n>{}</td></tr>",
                esc(&month_name(k, "%B %Y")),
                esc(&money(Some(*v), false))
            )
        })
        .collect();
    format!(
        "<div class=vbars role=img aria-label='Spending per month'>{cols}</div>\
         <details><summary>Show as a table</summary><table>{rows}</table></details>"
    )
}

/// (label, amount) rows as horizontal bars, in the order given.
fn hbars(rows: &[(String, f64)]) -> String {
    let top = rows.iter().map(|(_, v)| *v).fold(0.0, f64::max);
    if top <= 0.0 {
        return "<p class=mut>Nothing spent yet.</p>".into();
    }
    rows.iter()
        .filter(|(_, v)| *v > 0.0)
        .map(|(k, v)| {
            format!(
                "<div class=hb><span>{}</span><span class=track><i style='width:{:.1}%'></i></span><span class=n>{}</span></div>",
                esc(k),
                100.0 * v / top,
                esc(&money(Some(*v), false))
            )
        })
        .collect()
}

pub fn dashboard(c: &Connection, today: NaiveDate, flash: &str) -> rusqlite::Result<String> {
    let (accounts, assets, debts) = rp::balances(c)?;
    let months = rp::months(c, today, 12)?;
    let (this, before) = (&months[months.len() - 1], &months[months.len() - 2]);
    let regular: Vec<rp::Recurring> = rp::recurring(c, today)?
        .into_iter()
        .filter(|r| r.active)
        .collect();
    let mut head = String::from("<div class=figs>");
    // statement files often carry no balance: no net worth then, rather than a wrong one
    if accounts.iter().any(|a| a.current.is_some()) {
        head += &format!(
            "<div class=fig><span>Net worth</span><b>{}</b><small>{} owned, {} owed</small></div>",
            esc(&money(Some(assets - debts), false)),
            esc(&money(Some(assets), false)),
            esc(&money(Some(debts), false))
        );
    }
    head += &format!(
        "<div class=fig><span>Spent in {}</span><b>{}</b><small>{}: {}</small></div>",
        month_name(&this.0, "%B"),
        esc(&money(Some(this.1), false)),
        month_name(&before.0, "%B"),
        esc(&money(Some(before.1), false))
    );
    let (came, came_before) = (rp::income(c, &this.0)?, rp::income(c, &before.0)?);
    if came > 0.0 || came_before > 0.0 {
        head += &format!(
            "<div class=fig><span>Income in {}</span><b>{}</b><small>{}: {}</small></div>",
            month_name(&this.0, "%B"),
            esc(&money(Some(came), false)),
            month_name(&before.0, "%B"),
            esc(&money(Some(came_before), false))
        );
    }
    if !regular.is_empty() {
        head += &format!(
            "<div class=fig><span>Recurring each month</span><b>{}</b><small>{} bills and subscriptions</small></div>",
            esc(&money(
                Some(regular.iter().map(|r| r.yearly).sum::<f64>() / 12.0),
                false
            )),
            regular.len()
        );
    }
    head += "</div>";

    let mut b = String::new();
    let recent = rp::transactions(
        c,
        &Filter {
            limit: 8,
            ..Filter::default()
        },
    )?;
    // accounts with neither a balance nor a transaction are named in one line, not listed
    let latest: std::collections::HashMap<String, String> = c
        .prepare("SELECT account_id, MAX(date) FROM transactions WHERE account_id IS NOT NULL GROUP BY 1")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let through = |a: &rp::Account| a.id.as_ref().and_then(|i| latest.get(i));
    let (shown, waiting): (Vec<&rp::Account>, Vec<&rp::Account>) = accounts
        .iter()
        .partition(|a| a.current.is_some() || through(a).is_some());
    let waiting = if waiting.is_empty() {
        String::new()
    } else {
        format!(
            "<p class=mut>No statements yet for {}. <a href='/import'>Import statements</a></p>",
            esc(&waiting
                .iter()
                .map(|a| a.title())
                .collect::<Vec<_>>()
                .join(", "))
        )
    };
    if recent.is_empty() {
        b += &format!(
            "<section class='panel empty'><h2>Add your first statements</h2><p>Import the files your bank, card \
             or Walmart lets you download: CSV, OFX, QFX or QBO.</p><a class=button href='/import'>Import statements</a>\
             {waiting}</section>"
        );
        return Ok(page("/", "girfan", &head, &b, flash));
    }
    for (level, text) in rp::alerts(c, today)? {
        b += &format!(
            "<div class='alert{}'>{}</div>",
            if level == Level::Red { " red" } else { "" },
            esc(&capitalized(&text))
        );
    }
    let cats: Vec<(String, f64)> = rp::categories(c, &this.0)?.into_iter().take(8).collect();
    b += &format!(
        "<div class='two even'><section class=panel><h2>Spending per month</h2>{}</section>\
         <section class=panel><h2>{} by category</h2>{}</section></div>",
        month_chart(&months),
        month_name(&this.0, "%B"),
        hbars(&cats)
    );

    let mut list = String::new();
    for a in &shown {
        let debt = rp::is_debt(a.kind.as_deref());
        let kind = match a.kind.as_deref() {
            Some("credit") => "Credit card".to_string(),
            Some("depository") => "Bank account".to_string(),
            k => capitalized(a.subtype.as_deref().or(k).unwrap_or("")),
        };
        let kind = match through(a) {
            Some(d) => format!("{kind}, statements through {}", day(d, today)),
            None => kind,
        };
        let (balance, note) = match a.current {
            Some(v) => (money(Some(v), false), if debt { "owed" } else { "" }),
            None => (String::new(), ""),
        };
        list += &format!(
            "<tr><td>{}<span class=sub>{}</span></td><td class=n>{}<span class=sub>{}</span></td></tr>",
            esc(&a.title()),
            esc(&kind),
            esc(&balance),
            note
        );
    }
    // the bills and subscriptions due in the next 30 days
    let mut soon: Vec<&rp::Recurring> = regular
        .iter()
        .filter(|r| r.next >= today && r.next <= today + Duration::days(30))
        .collect();
    soon.sort_by_key(|r| r.next);
    let coming = if soon.is_empty() {
        String::new()
    } else {
        let rows: String = soon
            .iter()
            .map(|r| {
                format!(
                    "<tr><td class=date>{}</td><td>{}<span class=sub>{}</span></td><td class=n>{}</td></tr>",
                    esc(&day(&r.next.to_string(), today)),
                    esc(&r.name),
                    esc(&rp::when((r.next - today).num_days())),
                    esc(&money(Some(r.amount), false))
                )
            })
            .collect();
        format!(
            "<section class=panel><h2>Coming up</h2><table>{rows}</table>\
             <p><a href='/recurring'>All recurring charges</a></p></section>"
        )
    };
    b += &format!(
        "<div class=two><section class=panel><h2>Recent transactions</h2>{}<p><a href='/tx'>All transactions</a></p>\
         </section><div class=stack>{coming}<section class=panel><h2>Accounts</h2><table>{list}</table>{waiting}\
         </section></div></div>",
        tx_table(&recent, today, false)
    );

    // the cards whose statement balance, minimum or due date is known
    let due_days = rp::setting(c, "due_days", rp::DUE_DAYS);
    let cards: Vec<rp::Card> = rp::cards(c, today)?
        .into_iter()
        .filter(|k| k.due_date.is_some() || k.minimum.is_some())
        .collect();
    if !cards.is_empty() {
        b += "<section class=panel><h2>Card payments</h2><div class=wrap><table><tr><th>Card</th>\
              <th class=n>Statement</th><th class=n>Minimum</th><th>Due</th></tr>";
        for k in &cards {
            let cls = if k.overdue {
                "bad"
            } else if k.due_soon(due_days) {
                "warn"
            } else {
                "mut"
            };
            let due = k
                .days
                .map(|d| {
                    format!(
                        "{} ({}){}",
                        k.due_date
                            .as_deref()
                            .map(|d| day(d, today))
                            .unwrap_or_default(),
                        rp::when(d),
                        if k.paid { ", paid" } else { "" }
                    )
                })
                .unwrap_or_default();
            b += &format!(
                "<tr><td>{}</td><td class=n>{}</td><td class=n>{}</td><td class={cls}>{}</td></tr>",
                esc(&k.account.title()),
                esc(&money(k.statement_balance, false)),
                esc(&money(k.minimum, false)),
                esc(&due)
            );
        }
        b += "</table></div></section>";
    }
    Ok(page("/", "girfan", &head, &b, flash))
}

pub fn transactions_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
) -> rusqlite::Result<String> {
    let (text, account, category) = (param(q, "q"), param(q, "account"), param(q, "category"));
    let days: i64 = param(q, "days").parse().unwrap_or(0).max(0);
    let some = |v: &str| Some(v.to_string()).filter(|v| !v.is_empty());
    let rows = rp::transactions(
        c,
        &Filter {
            text: some(text),
            account_id: some(account),
            category: some(category),
            since: (days > 0).then(|| (today - Duration::days(days)).to_string()),
            limit: 500,
            ..Filter::default()
        },
    )?;
    let spent: f64 = rows
        .iter()
        .filter(|t| t.amount > 0.0 && rp::is_spending(t.category.as_deref(), t.detail.as_deref()))
        .map(|t| t.amount)
        .sum();
    let sel = |on: bool| if on { " selected" } else { "" };
    let accounts: String = account_list(c)?
        .iter()
        .map(|(id, name)| {
            format!(
                "<option value='{}'{}>{}</option>",
                esc(id),
                sel(id == account),
                esc(name)
            )
        })
        .collect();
    let periods: String = [
        (30, "Last 30 days"),
        (90, "Last 90 days"),
        (365, "Last 12 months"),
        (0, "All time"),
    ]
    .iter()
    .map(|(d, n)| format!("<option value={d}{}>{n}</option>", sel(*d == days)))
    .collect();
    let cats: String = rp::category_keys(c)?
        .iter()
        .map(|k| {
            format!(
                "<option value='{}'{}>{}</option>",
                esc(k),
                sel(k == category),
                esc(&rp::label(Some(k)))
            )
        })
        .collect();
    let head = format!(
        "<h1>Transactions</h1><p class=lead>{} shown{}, {} spent among them</p>",
        rows.len(),
        if rows.len() == 500 {
            " (the latest 500)"
        } else {
            ""
        },
        esc(&money(Some(spent), false))
    );
    let body = format!(
        "<form method=get action='/tx' class=panel><div class=row>\
         <label>Account<select name=account><option value=''>All accounts</option>{accounts}</select></label>\
         <label>Period<select name=days>{periods}</select></label>\
         <label>Category<select name=category><option value=''>All categories</option>{cats}</select></label>\
         <label>Words in the description<input name=q value='{}' placeholder='Optional'></label>\
         <button>Show</button></div></form><section class=panel>{}</section>",
        esc(text),
        tx_table(&rows, today, true)
    );
    Ok(page("/tx", "girfan · transactions", &head, &body, ""))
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

/// The account fields of the import forms, with CHOSEN selected; the name and kind of a new
/// account show only when "A new account" is chosen.
fn account_choice(c: &Connection, chosen: &Target) -> rusqlite::Result<String> {
    let sel = |on: bool| if on { " selected" } else { "" };
    let mut options = format!(
        "<option value=''{}>Found from each file</option>",
        sel(matches!(chosen, Target::Auto))
    );
    for (id, name) in account_list(c)? {
        options += &format!(
            "<option value='{}'{}>{}</option>",
            esc(&id),
            sel(matches!(chosen, Target::Account(a) if *a == id)),
            esc(&name)
        );
    }
    let (name, card) = match chosen {
        Target::New { name, card } => (name.as_str(), *card),
        _ => ("", false),
    };
    Ok(format!(
        "<label>Account<select name=account>{options}<option value=new{}>A new account</option></select></label>\
         <label class=newacct>Name of the new account<input name=new_name value='{}' placeholder='For example: Checking'></label>\
         <label class=newacct>Kind<select name=new_type><option value=bank>Bank account</option>\
         <option value=card{}>Credit card</option></select></label>",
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
    let head = "<h1>Import statements</h1><p class=lead>CSV, OFX, QFX and QBO files from your bank or card, and \
                Walmart's order export. Files are read in memory; only the encrypted data is kept.</p>";
    let mut b = String::new();
    if waiting > 0 {
        b += &format!(
            "<div class=alert><a href='/import/setup'>Match the columns of {waiting} waiting file{}</a></div>",
            if waiting == 1 { "" } else { "s" }
        );
    }
    b += &format!(
        "<section class=panel><form method=post action='/import' enctype='multipart/form-data'><div class=row>\
         <label>Files<input type=file name=files multiple required accept='.csv,.ofx,.qfx,.qbo'></label>{}</div>\
         <p class=mut>girfan finds each file's account: an account whose name is in the file's name or title, \
         the account the same columns went to last time, or the card of an export it knows. OFX, QFX and QBO files \
         name their account, and Walmart's files need none. When it cannot tell, it asks.</p>\
         <div class=actions><button>Import files</button></div></form></section>\
         <section><h2>Inbox folder</h2><p class=mut>Files put in <code>{}</code> are read each time girfan starts, \
         then deleted. A CSV file whose account girfan cannot tell goes in a folder named after its account.</p></section>",
        account_choice(c, &Target::Auto)?,
        esc(&inbox.display().to_string())
    );
    let rows = rp::imports(c, 200)?;
    b += "<section class=panel><h2>Imported files</h2>";
    if rows.is_empty() {
        b += "<p class=mut>Nothing imported yet.</p>";
    } else {
        b += "<div class=wrap><table><tr><th>Imported</th><th>File</th><th>Account</th><th class=n>New</th><th>Period</th></tr>";
        for i in &rows {
            let when = NaiveDate::parse_from_str(i.imported.get(..10).unwrap_or(""), "%Y-%m-%d")
                .map(|d| d.format("%b %-d, %Y").to_string())
                .unwrap_or_default();
            let period = match (&i.first, &i.last) {
                (Some(f), Some(l)) => format!("{f} to {l}"),
                _ => String::new(),
            };
            b += &format!(
                "<tr><td class=date>{}</td><td>{}<span class=sub>{}</span></td><td>{}</td><td class=n>{} of {}</td>\
                 <td class=mut>{}</td></tr>",
                esc(&when),
                esc(&i.file),
                esc(&i.format),
                esc(&i.account),
                i.added,
                i.rows,
                esc(&period)
            );
        }
        b += "</table></div>";
    }
    b += "</section>";
    Ok(page("/import", "girfan · import", head, &b, flash))
}

pub fn recurring_page(c: &Connection, today: NaiveDate) -> rusqlite::Result<String> {
    let all = rp::recurring(c, today)?;
    let (active, stopped): (Vec<&rp::Recurring>, Vec<&rp::Recurring>) =
        all.iter().partition(|r| r.active);
    let yearly: f64 = active.iter().map(|r| r.yearly).sum();
    let head = if active.is_empty() {
        "<h1>Recurring charges</h1><p class=lead>Subscriptions, bills and memberships: the charges that come \
         back on a schedule.</p>"
            .to_string()
    } else {
        format!(
            "<div class=figs><div class=fig><span>Recurring each month</span><b>{}</b><small>{} a year</small></div>\
             <div class=fig><span>Bills and subscriptions</span><b>{}</b><small>still charged</small></div></div>",
            esc(&money(Some(yearly / 12.0), false)),
            esc(&money(Some(yearly), false)),
            active.len()
        )
    };
    if all.is_empty() {
        let body = "<section class='panel empty'><h2>No recurring charges found yet</h2><p>A charge shows here once \
                    your statements hold it three times on a schedule (a yearly one twice), such as a subscription \
                    or a monthly bill.</p><a class=button href='/import'>Import statements</a></section>";
        return Ok(page("/recurring", "girfan · recurring", &head, body, ""));
    }
    let link = |r: &rp::Recurring| {
        format!(
            "<a href='/tx?q={}'>{}</a>",
            esc(&r.words.replace(' ', "+")),
            esc(&r.name)
        )
    };
    let about = |r: &rp::Recurring| {
        [
            Some(r.every.to_string()),
            r.account.clone(),
            r.category.clone(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
    };
    let mut b = String::new();
    if !active.is_empty() {
        b += "<section class=panel><h2>Still charged</h2><div class=wrap><table><tr><th>Charge</th><th>Next</th>\
              <th class=n>Amount</th></tr>";
        for r in &active {
            let next = if r.next >= today {
                rp::when((r.next - today).num_days())
            } else {
                "not in your statements yet".into()
            };
            let change = match r.was {
                Some(w) if r.amount > w => {
                    format!(
                        "<span class='sub warn'>up from {}</span>",
                        esc(&money(Some(w), false))
                    )
                }
                Some(w) => format!(
                    "<span class=sub>down from {}</span>",
                    esc(&money(Some(w), false))
                ),
                None if r.varies => "<span class=sub>average; it varies</span>".into(),
                None => String::new(),
            };
            b += &format!(
                "<tr><td>{}<span class=sub>{}</span></td><td class=date>{}<span class=sub>{}</span></td>\
                 <td class=n>{}{change}<span class=sub>{} a year</span></td></tr>",
                link(r),
                esc(&about(r)),
                esc(&day(&r.next.to_string(), today)),
                esc(&next),
                esc(&money(Some(r.amount), false)),
                esc(&money(Some(r.yearly), false))
            );
        }
        b += "</table></div></section>";
    }
    if !stopped.is_empty() {
        b += "<section class=panel><h2>No longer charged</h2><p class=mut>Missing from the newer statements of \
              the same account.</p><div class=wrap><table><tr><th>Charge</th><th>Last charged</th>\
              <th class=n>Amount</th></tr>";
        for r in &stopped {
            b += &format!(
                "<tr><td>{}<span class=sub>{}</span></td><td class=date>{}</td><td class=n>{}</td></tr>",
                link(r),
                esc(&about(r)),
                esc(&day(&r.last.to_string(), today)),
                esc(&money(Some(r.amount), false))
            );
        }
        b += "</table></div></section>";
    }
    b += "<p class=mut>girfan finds these by payee, by how regularly they come, and, for weekly ones, by an \
          amount that hardly changes.</p>";
    Ok(page("/recurring", "girfan · recurring", &head, &b, ""))
}

pub fn walmart_page(c: &Connection, today: NaiveDate) -> rusqlite::Result<String> {
    let since = (today - Duration::days(365)).to_string();
    let (orders, total, savings, fees, tips) = rp::walmart_totals(c, &since)?;
    let recent = rp::walmart_orders(c, 30)?;
    if recent.is_empty() {
        let body = "<section class='panel empty'><h2>No Walmart orders yet</h2><p>Import the order and item CSV files \
                    of Walmart's data export, and this page shows what you bought.</p>\
                    <a class=button href='/import'>Import files</a></section>";
        return Ok(page(
            "/walmart",
            "girfan · walmart",
            "<h1>Walmart</h1>",
            body,
            "",
        ));
    }
    let head = format!(
        "<div class=figs><div class=fig><span>Walmart, last 12 months</span><b>{}</b><small>{orders} order{}</small></div>\
         <div class=fig><span>Saved</span><b>{}</b><small>Fees {}, tips {}</small></div></div>",
        esc(&money(Some(total), false)),
        if orders == 1 { "" } else { "s" },
        esc(&money(Some(savings), false)),
        esc(&money(Some(fees), false)),
        esc(&money(Some(tips), false))
    );
    let cats: Vec<(String, f64)> = rp::walmart_by(c, "category", &since, 12)?
        .into_iter()
        .map(|(k, _, v)| (k, v))
        .collect();
    let mut items =
        String::from("<table><tr><th>Item</th><th class=n>Bought</th><th class=n>Spent</th></tr>");
    for (k, q, v) in rp::walmart_by(c, "name", &since, 15)? {
        items += &format!(
            "<tr><td>{}</td><td class=n>{q}</td><td class=n>{}</td></tr>",
            esc(&k),
            esc(&money(Some(v), false))
        );
    }
    let mut b = format!(
        "<p class=mut>Your card statements already hold these orders. This page shows what they bought and adds \
         nothing to your spending; canceled and returned items are left out.</p>\
         <div class=two><section class=panel><h2>By category</h2>{}</section>\
         <section class=panel><h2>Top items</h2>{items}</table></section></div>\
         <section class=panel><h2>Recent orders</h2><div class=wrap><table><tr><th>Date</th><th>Order</th>\
         <th class=n>Items</th><th class=n>Total</th><th>Paid with</th><th>Status</th></tr>",
        hbars(&cats)
    );
    for o in &recent {
        b += &format!(
            "<tr><td class=date>{}</td><td>{}<span class=sub>{}</span></td><td class=n>{}</td><td class=n>{}</td>\
             <td class=mut>{}</td><td class=mut>{}</td></tr>",
            esc(&day(&o.date, today)),
            esc(o.kind.as_deref().unwrap_or("Order")),
            esc(&o.id),
            o.items,
            esc(&money(o.total, false)),
            esc(o.payment.as_deref().unwrap_or("")),
            esc(o.status.as_deref().unwrap_or(""))
        );
    }
    b += "</table></div></section>";
    Ok(page("/walmart", "girfan · walmart", &head, &b, ""))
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
        let mut s =
            format!("<label>{label}<select name={name}><option value=''>Not in this file</option>");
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
    let check = |on: bool| if on { " checked" } else { "" };
    let top = format!(
        "<h1>Match the columns of {}</h1><p class=lead>girfan has not read a file with these columns before. Its \
         guesses are filled in: check them against the first lines, then import. Later files with the same columns \
         are read without asking.</p>",
        esc(&p.file)
    );
    let body = format!(
        "<section class=panel><h2>First lines of the file</h2><div class=wrap><table class=preview>{preview}</table></div></section>\
         <form method=post action='/import/setup' class=panel><input type=hidden name=id value='{}'>\
         <h2>Which column holds what</h2><div class=row>{}{}{}{}{}</div>\
         <p class=mut>Some banks put money out and money in in two columns: then choose Debit and Credit instead of Amount.</p>\
         <div class=row>{}{}{}{}{}</div>\
         <fieldset><legend>In the Amount column, purchases are</legend>\
         <label class=radio><input type=radio name=sign value=positive{}>positive, like 12.50</label>\
         <label class=radio><input type=radio name=sign value=negative{}>negative, like -12.50</label></fieldset>\
         <h2>Account</h2><div class=row>{}</div>\
         <div class=actions><button name=action value=import>Import</button>\
         <button name=action value=skip class=quiet>Skip this file</button></div></form>",
        esc(&p.id),
        select("date", "Date", l.date),
        select("description", "Description", l.description),
        select("amount", "Amount", l.amount),
        select("merchant", "Merchant", l.merchant),
        select("category", "Category", l.category),
        select("debit", "Debit (money out)", l.debit),
        select("credit", "Credit (money in)", l.credit),
        select("balance", "Balance", l.balance),
        select("kind", "Type", l.kind),
        select("id", "Transaction id", l.id),
        check(l.out_positive),
        check(!l.out_positive),
        account_choice(c, &p.target)?
    );
    Ok(page("/import", "girfan · import", &top, &body, flash))
}

/// The passphrase page of `girfan serve`; CHOOSE when there is no data yet, so a new
/// passphrase is chosen.
fn unlock_page(choose: bool, error: &str) -> String {
    let (head, again, button) = if choose {
        (
            "<h1>Choose a passphrase</h1><p class=lead>It encrypts everything girfan keeps on this computer. Use at \
             least 12 characters, and keep it safe: without it the data cannot be opened.</p>",
            "<label>The same again<input type=password name=again required autocomplete=new-password></label>",
            "Create and open",
        )
    } else {
        (
            "<h1>Unlock girfan</h1><p class=lead>Your data is encrypted on this computer. Type your passphrase to \
             open it.</p>",
            "",
            "Unlock",
        )
    };
    let body = format!(
        "<form method=post action='/unlock' class=panel><div class=row><label>Passphrase<input type=password \
         name=pass required autofocus autocomplete={}></label>{again}</div><div class=actions><button>{button}</button>\
         </div></form>",
        if choose {
            "new-password"
        } else {
            "current-password"
        }
    );
    page("", "girfan", head, &body, error)
}

/// The passphrase form of `girfan serve`: the context and secrets it unlocked, or the page to
/// show instead. A wrong passphrase costs a second, against guessing.
fn unlock(req: &mut Request, dir: &Path, host: &str) -> Result<(Ctx, Secrets), Page> {
    let ctx = |pass| Ctx {
        dir: dir.to_path_buf(),
        pass,
    };
    let choose = !Secrets::exists(&ctx(Pass::Ask));
    let show = |error: &str| {
        reply(
            200,
            "text/html; charset=utf-8",
            unlock_page(choose, error),
            &[("Content-Security-Policy", CSP)],
        )
    };
    if header(req, "Host") != Some(host) {
        return Err(reply(403, "text/plain", "forbidden", &[]));
    }
    if *req.method() != Method::Post || split_url(req.url()).0 != "/unlock" {
        return Err(show(""));
    }
    if header(req, "Origin") != Some(format!("http://{host}").as_str()) {
        return Err(reply(403, "text/plain", "forbidden", &[]));
    }
    let mut body = vec![];
    let _ = req.as_reader().take(10_000).read_to_end(&mut body);
    let (_, q) = split_url(&format!("?{}", String::from_utf8_lossy(&body)));
    let field = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let pass = field("pass").unwrap_or_default();
    if choose && field("again").as_deref() != Some(pass.as_str()) {
        return Err(show("The two passphrases differ."));
    }
    let ctx = ctx(Pass::Given(pass));
    match Secrets::load(&ctx) {
        Ok(secrets) => Ok((ctx, secrets)),
        Err(_) => {
            std::thread::sleep(std::time::Duration::from_secs(1));
            Err(show("That passphrase does not unlock girfan's data."))
        }
    }
}

pub struct App<'a> {
    pub ctx: &'a Ctx,
    pub db: &'a mut Database,
    pub token: String,
    pub host: String,
    flash: String,
    pending: Vec<Pending>,
    /// Lock was pressed: `girfan serve` forgets the data until the passphrase is typed again.
    locked: bool,
}

fn header<'r>(req: &'r Request, name: &'static str) -> Option<&'r str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

impl<'a> App<'a> {
    pub fn new(ctx: &'a Ctx, db: &'a mut Database, host: String, token: String) -> Self {
        App {
            ctx,
            db,
            token,
            host,
            flash: String::new(),
            pending: vec![],
            locked: false,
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

    /// Lets this browser in: a cookie for the rest of the visit, and on to the overview.
    fn enter(&self) -> Page {
        let cookie = format!("girfan={}; Path=/; HttpOnly; SameSite=Strict", self.token);
        reply(
            303,
            "text/plain",
            "",
            &[("Location", "/"), ("Set-Cookie", &cookie)],
        )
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
        // with `girfan serve`, a browser without the cookie is asked for the passphrase
        if LOCKABLE.with(Cell::get) && !self.cookie_ok(req) {
            return match unlock(req, &self.ctx.dir, &self.host) {
                Ok(_) => self.enter(),
                Err(page) => page,
            };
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
                if matches!(path.as_str(), "/" | "/import") {
                    let read = import::refresh(self.ctx, self.db);
                    if !read.is_empty() {
                        let earlier = std::mem::take(&mut self.flash);
                        self.flash =
                            read.join("\n") + if earlier.is_empty() { "" } else { "\n" } + &earlier;
                    }
                }
                let html = match path.as_str() {
                    "/" => dashboard(&self.db.conn, today, &std::mem::take(&mut self.flash)),
                    "/tx" => transactions_page(&self.db.conn, today, &q),
                    "/recurring" => recurring_page(&self.db.conn, today),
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
                    "/import" => {
                        self.upload(&ctype, &body);
                        self.after_import()
                    }
                    "/lock" => {
                        self.locked = true;
                        reply(303, "text/plain", "", &[("Location", "/")])
                    }
                    "/unlock" => reply(303, "text/plain", "", &[("Location", "/")]),
                    "/import/setup" => {
                        self.setup(&body);
                        self.after_import()
                    }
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

/// The server on GIRFAN_LISTEN, or 127.0.0.1 on a free port; and the host name it answers to.
fn listen() -> Result<(Server, String), String> {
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
    Ok((server, format!("127.0.0.1:{port}")))
}

/// `girfan serve`: the web page, running all the time and locked until the passphrase is typed
/// on it.
pub fn serve_locked(dir: PathBuf) -> Result<(), String> {
    let (server, host) = listen()?;
    eprintln!(
        "girfan: open http://{host}/ and type your passphrase (only this computer can reach it)"
    );
    run_locked(&server, &dir, &host);
    Ok(())
}

fn run_locked(server: &Server, dir: &Path, host: &str) {
    LOCKABLE.with(|l| l.set(true));
    loop {
        let Ok(mut req) = server.recv() else { return };
        let (ctx, mut secrets) = match unlock(&mut req, dir, host) {
            Ok(unlocked) => unlocked,
            Err(page) => {
                let _ = req.respond(page);
                continue;
            }
        };
        let mut db = match Database::open(&ctx, &mut secrets) {
            Ok(db) => db,
            Err(e) => {
                let page = unlock_page(!Secrets::exists(&ctx), &e);
                let _ = req.respond(reply(
                    200,
                    "text/html; charset=utf-8",
                    page,
                    &[("Content-Security-Policy", CSP)],
                ));
                continue;
            }
        };
        // neither the passphrase nor the secrets are kept: the open database holds its key
        drop(ctx);
        drop(secrets);
        let ctx = Ctx {
            dir: dir.to_path_buf(),
            pass: Pass::Ask,
        };
        let mut app = App::new(&ctx, &mut db, host.to_string(), hex(&random::<24>()));
        let _ = req.respond(app.enter());
        while !app.locked {
            let Ok(req) = server.recv() else { return };
            app.handle(req);
        }
    }
}

pub fn serve(ctx: &Ctx, db: &mut Database, open: bool) -> Result<(), String> {
    let (server, host) = listen()?;
    let mut app = App::new(ctx, db, host, hex(&random::<24>()));
    let url = format!("http://{}/?t={}", app.host, app.token);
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
        let ctx = t.ctx("correct horse battery staple");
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
                "POST /import HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n{cookie}{extra}\r\n"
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
            get("/recurring", &cookie),
        ];
        let answers: Vec<String> = std::thread::scope(|s| {
            s.spawn(|| {
                let mut app = App::new(&ctx, &mut db, addr.clone(), token.clone());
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
        assert!(answers[2].contains("Referrer-Policy: same-origin"));
        assert_eq!(status(2), "200");
        assert!(answers[2].contains("default-src 'none'") && answers[2].contains("Net worth"));
        assert!(!answers[2].contains("<script>alert") && answers[2].contains("&lt;script&gt;")); // names are escaped
        assert_eq!(
            (status(3), status(4), status(5)),
            ("403".into(), "403".into(), "403".into())
        );
        assert_eq!(status(6), "200");
        assert!(answers[6].contains("Rent") && !answers[6].contains("Groceries"));
        assert!(answers[7].contains("No recurring charges found yet"));
    }

    #[test]
    fn upload_set_up_columns_and_history() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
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
                let mut app = App::new(&ctx, &mut db, addr.clone(), token.clone());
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
            answers[1].contains("Match the columns of card.csv")
                && answers[1].contains("<option value=3 selected>Amount")
        );
        assert!(answers[1].contains("&lt;b&gt;BOOKS") && !answers[1].contains("<b>BOOKS")); // the preview is escaped
        assert!(
            answers[2].contains("Location: /import\r\n"),
            "{}",
            answers[2]
        );
        assert!(answers[3].contains("Test Card: 2 new of 2 transactions in card.csv"));
        assert!(answers[3].contains(
            "<td>card.csv<span class=sub>CSV</span></td><td>Test Card</td><td class=n>2 of 2</td>"
        ));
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
    fn passphrase_page_unlocks_and_locks() {
        let t = TempDir::new();
        let dir = t.0.join("girfan");
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        {
            let (dir, addr) = (dir.clone(), addr.clone());
            std::thread::spawn(move || run_locked(&server, &dir, &addr));
        }
        let head = |cookie: &str| {
            format!("Host: {addr}\r\nConnection: close\r\nOrigin: http://{addr}\r\n{cookie}")
        };
        let get = |path: &str, cookie: &str| {
            send(
                &addr,
                &format!("GET {path} HTTP/1.1\r\n{}\r\n", head(cookie)),
            )
        };
        let post = |path: &str, cookie: &str, form: &str| {
            send(
                &addr,
                &format!(
                    "POST {path} HTTP/1.1\r\n{}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
                    head(cookie),
                    form.len()
                ),
            )
        };
        let cookie_of = |answer: &str| {
            answer
                .lines()
                .find_map(|l| l.strip_prefix("Set-Cookie: "))
                .and_then(|c| c.split(';').next())
                .map(|c| format!("Cookie: {c}\r\n"))
                .unwrap()
        };
        let pw = "pass=correct+horse+battery+staple";

        // the first visit chooses the passphrase, typed twice
        assert!(get("/tx", "").contains("Choose a passphrase"));
        assert!(post("/unlock", "", "pass=short&again=short").contains("at least 12 characters"));
        assert!(post("/unlock", "", &format!("{pw}&again=other")).contains("differ"));
        let first = post(
            "/unlock",
            "",
            &format!("{pw}&again=correct+horse+battery+staple"),
        );
        let cookie = cookie_of(&first);
        let overview = get("/", &cookie);
        assert!(
            overview.contains("Add your first statements") && overview.contains("action='/lock'")
        );
        assert!(dir.join("secrets.enc").exists()); // the data file comes with the first import

        // another browser needs the passphrase too; a wrong one is refused
        assert!(get("/", "").contains("Unlock girfan"));
        assert!(post("/unlock", "", "pass=not+the+passphrase").contains("does not unlock"));
        assert_eq!(cookie_of(&post("/unlock", "", pw)), cookie);

        // Lock: every browser is asked again, and the passphrase opens the data again
        assert!(post("/lock", &cookie, "").contains("303 See Other"));
        assert!(get("/", &cookie).contains("Unlock girfan"));
        let again = cookie_of(&post("/unlock", "", pw));
        assert!(get("/", &again).contains("Add your first statements"));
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
