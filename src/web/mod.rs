//! The dashboard as a web page on this computer.
//!
//! The server listens on 127.0.0.1 only, on a random port, while `girfan web` runs. In a container, GIRFAN_LISTEN (such as 0.0.0.0:8080) sets the address and port; the
//! page still answers only to 127.0.0.1 and that port, where the container is published. It needs the one-time address printed in the terminal, which sets a cookie for the
//! rest of the visit. Requests for any other host name are refused (against DNS rebinding),
//! changes must come from the page itself, and the dashboard pages may load nothing from outside.

use crate::category;
use crate::chart;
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

mod accounts;
mod api;
mod files;
mod html;
mod overview;
pub(crate) mod pages;
mod settings;
pub(crate) mod walmart;

use accounts::*;
use files::*;
use html::*;
use overview::*;
use pages::*;
use settings::*;
use walmart::*;

const CSP: &str = "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'unsafe-inline'; img-src data:; \
                   form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

/// The pages' only script (see app.js).
const APP_JS: &str = include_str!("app.js");

type Page = Response<Cursor<Vec<u8>>>;

thread_local! {
    /// The pages offer Lock: they are served by `girfan serve`.
    static LOCKABLE: Cell<bool> = const { Cell::new(false) };
    /// The theme of the pages, from Settings.
    static THEME: Cell<&'static str> = const { Cell::new("auto") };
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

/// How often the inbox is read while the page is open to requests.
const INBOX_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// The largest upload in one request. The Import page's script sends many files in parts of
/// at most UPLOAD_PART; without it, the files of one import go together.
const UPLOAD_LIMIT: usize = 300_000_000;
const UPLOAD_PART: usize = 20_000_000;

/// The parts of a multipart/form-data BODY: (field name, file name, content).
fn multipart<'b>(ctype: &str, body: &'b [u8]) -> Vec<(String, Option<String>, &'b [u8])> {
    let Some(boundary) = ctype
        .split(';')
        .find_map(|p| p.trim().strip_prefix("boundary="))
    else {
        return vec![];
    };
    let delim = format!("\r\n--{}", boundary.trim_matches('"')).into_bytes();
    let find = |from: usize| {
        body.get(from..)?
            .windows(delim.len())
            .position(|w| w == delim)
            .map(|i| i + from)
    };
    let mut out = vec![];
    // the first boundary starts the body, without the line break the others have
    let first = if body.starts_with(&delim[2..]) {
        Some(delim.len() - 2)
    } else {
        find(0).map(|i| i + delim.len())
    };
    let Some(mut at) = first else {
        return out;
    };
    while let Some(next) = find(at) {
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
                out.push((name, attr("filename"), &part[end + 4..]));
            }
        }
        at = next + delim.len();
    }
    out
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
    /// While the Import page's script sends files in parts: the last import before the first.
    batch_since: i64,
    /// The folder the browser extension's downloads are read from.
    downloads: Option<PathBuf>,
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
            batch_since: 0,
            downloads: api::downloads(),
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

    /// Imports the files of an upload; BATCH (part, parts) when the Import page's script sends
    /// them in parts, whose lines are then said together after the last.
    fn upload(&mut self, ctype: &str, body: &[u8], batch: Option<(usize, usize)>) {
        let parts = multipart(ctype, body);
        let field = |k: &str| {
            parts
                .iter()
                .find(|(n, f, _)| n == k && f.is_none())
                .map(|(_, _, d)| String::from_utf8_lossy(d).into_owned())
                .unwrap_or_default()
        };
        let (first, last) = batch.map_or((true, true), |(i, n)| (i <= 1, i >= n));
        let target = match target(&field("account"), &field("new_name"), &field("new_type")) {
            Ok(t) => t,
            Err(e) => {
                self.flash = e;
                return;
            }
        };
        let mut log = vec![];
        if first {
            self.batch_since = import::last_import(&self.db.conn);
        } else if !self.flash.is_empty() {
            log.push(std::mem::take(&mut self.flash));
        }
        for (name, file, data) in parts {
            if let Some(file) = file.filter(|f| name == "files" && !f.is_empty()) {
                self.add(file, data.to_vec(), target.clone(), &mut log);
            }
        }
        if last {
            log.extend(self.gaps(self.batch_since));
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
        let since = import::last_import(&self.db.conn);
        if param(&q, "action") == "skip" {
            log.push(format!("Skipped {}.", p.file));
        } else {
            let pdf = p.data.starts_with(b"%PDF");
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
                if pdf {
                    // the account of each account the statement holds, when it holds several
                    let mut held = vec![];
                    for i in (0..).take_while(|i| q.iter().any(|(k, _)| *k == format!("held_{i}")))
                    {
                        let field = |end: &str| param(&q, &format!("held_{i}{end}"));
                        held.push(target(field(""), field("_name"), field("_type"))?);
                    }
                    let checked = import::Checked {
                        flip: param(&q, "flip") == "1",
                        held,
                    };
                    import::pdf_statement(self.db, &p.file, &p.data, &t, Some(&checked))
                } else {
                    import::statement(self.db, &p.file, &p.data, &t, Some(layout))
                }
                .map(|o| (o, t))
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
        log.extend(self.gaps(since));
        self.flash = log.join("\n");
    }

    /// The gaps between the files imported after import SINCE and their accounts' other lines,
    /// once they are all in.
    fn gaps(&mut self, since: i64) -> Vec<String> {
        import::gaps(self.db, since)
            .into_iter()
            .map(|(a, w)| format!("{a}: {w}"))
            .collect()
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

    /// The category chosen for the Walmart item NAME on its page ("" for the one found), kept for
    /// every purchase of it.
    fn save_item_category(&mut self, name: &str, category: &str) -> String {
        let category = Some(category).filter(|k| !k.is_empty());
        if category.is_some_and(|k| !crate::walmart::CATEGORIES.contains(&k)) {
            return "No such category.".into();
        }
        let known = self
            .db
            .conn
            .query_row("SELECT 1 FROM order_items WHERE name = ?1", [name], |_| {
                Ok(())
            })
            .is_ok();
        if !known {
            return "No such item.".into();
        }
        match self
            .db
            .write(|c| crate::walmart::choose(c, name, category).map_err(|e| e.to_string()))
        {
            Ok(0) => format!(
                "Saved: it was in {} already.",
                category.unwrap_or("the category found")
            ),
            Ok(n) => format!(
                "Saved: {n} purchase{} of it {} in {}.",
                if n == 1 { "" } else { "s" },
                if n == 1 { "is" } else { "are" },
                category.map_or("the category found", |k| k)
            ),
            Err(e) => e,
        }
    }

    /// The categories chosen on the Merchants page: the rules that changed are saved and applied.
    fn save_categories(&mut self, form: &[(String, String)]) -> String {
        let rules = match category::rules(&self.db.conn) {
            Ok(r) => r,
            Err(e) => return e.to_string(),
        };
        let changed: Vec<(String, Option<String>)> = form
            .iter()
            .filter_map(|(k, v)| {
                let words = k.strip_prefix("c:")?;
                let want = Some(v.trim())
                    .filter(|v| category::ALL.contains(v))
                    .map(String::from);
                (rules.get(words) != want.as_ref()).then(|| (words.to_string(), want))
            })
            .collect();
        if changed.is_empty() {
            return "Nothing changed.".into();
        }
        match self
            .db
            .write(|c| category::set_rules(c, &changed).map_err(|e| e.to_string()))
        {
            Ok(n) => format!(
                "Saved {} payee{}: {n} transaction{} took a new category.",
                changed.len(),
                if changed.len() == 1 {
                    "'s category"
                } else {
                    "s' categories"
                },
                if n == 1 { "" } else { "s" }
            ),
            Err(e) => e,
        }
    }

    /// Between requests: files put in the inbox go in, and the next page says so.
    fn tick(&mut self) {
        if self.db.refresh().is_err() {
            return;
        }
        let read = import::refresh(self.ctx, self.db);
        if !read.is_empty() {
            let earlier = std::mem::take(&mut self.flash);
            self.flash = read.join("\n") + if earlier.is_empty() { "" } else { "\n" } + &earlier;
        }
    }

    /// The page to show after an import: the setup of waiting files, if any.
    fn next_page(&self) -> &'static str {
        if self.pending.is_empty() {
            "/import"
        } else {
            "/import/setup"
        }
    }

    fn after_import(&self) -> Page {
        reply(303, "text/plain", "", &[("Location", self.next_page())])
    }

    fn route(&mut self, req: &mut Request) -> Page {
        let (path, q) = split_url(req.url());
        if header(req, "Host") != Some(self.host.as_str()) {
            return reply(403, "text/plain", "forbidden", &[]);
        }
        // girfan's browser extension, which brings its pairing code instead of the cookie
        if path.starts_with("/api/") {
            return api::answer(self, req, &path);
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
                THEME.with(|t| t.set(theme(&self.db.conn)));
                if matches!(path.as_str(), "/" | "/import") {
                    let read = import::refresh(self.ctx, self.db);
                    if !read.is_empty() {
                        let earlier = std::mem::take(&mut self.flash);
                        self.flash =
                            read.join("\n") + if earlier.is_empty() { "" } else { "\n" } + &earlier;
                    }
                }
                if path == "/app.js" {
                    return reply(200, "text/javascript; charset=utf-8", APP_JS, &[]);
                }
                if let Some(what) = path
                    .strip_prefix("/walmart/")
                    .and_then(|p| p.strip_suffix(".csv"))
                    .filter(|w| ["orders", "items"].contains(w))
                {
                    return match walmart_csv(&self.db.conn, today, &q, what) {
                        Ok(csv) => reply(
                            200,
                            "text/csv; charset=utf-8",
                            csv,
                            &[(
                                "Content-Disposition",
                                &format!("attachment; filename=\"girfan-walmart-{what}.csv\""),
                            )],
                        ),
                        Err(e) => reply(500, "text/plain", e.to_string(), &[]),
                    };
                }
                if path == "/tx.csv" {
                    return match transactions_csv(&self.db.conn, today, &q) {
                        Ok(csv) => reply(
                            200,
                            "text/csv; charset=utf-8",
                            csv,
                            &[(
                                "Content-Disposition",
                                "attachment; filename=\"girfan-transactions.csv\"",
                            )],
                        ),
                        Err(e) => reply(500, "text/plain", e.to_string(), &[]),
                    };
                }
                let html = match path.as_str() {
                    "/" => dashboard(&self.db.conn, today, &std::mem::take(&mut self.flash)),
                    "/tx" => transactions_page(&self.db.conn, today, &q),
                    "/recurring" => recurring_page(&self.db.conn, today),
                    "/spending" => spending_page(&self.db.conn, today, &q),
                    "/merchants" => {
                        merchants_page(&self.db.conn, today, &q, &std::mem::take(&mut self.flash))
                    }
                    "/accounts" => {
                        accounts_page(&self.db.conn, today, &std::mem::take(&mut self.flash))
                    }
                    "/import/delete" => match param(&q, "id")
                        .parse()
                        .ok()
                        .and_then(|id| delete_file_page(&self.db.conn, id))
                    {
                        Some(h) => Ok(h),
                        None => return reply(303, "text/plain", "", &[("Location", "/import")]),
                    },
                    "/accounts/view" => match account_page(&self.db.conn, today, param(&q, "id")) {
                        Ok(Some(h)) => Ok(h),
                        Ok(None) => {
                            return reply(303, "text/plain", "", &[("Location", "/accounts")]);
                        }
                        Err(e) => Err(e),
                    },
                    "/accounts/delete" => match delete_account_page(&self.db.conn, param(&q, "id"))
                    {
                        Some(h) => Ok(h),
                        None => return reply(303, "text/plain", "", &[("Location", "/accounts")]),
                    },
                    "/walmart" => {
                        walmart_page(&self.db.conn, today, &q, &std::mem::take(&mut self.flash))
                    }
                    "/walmart/item" | "/walmart/order" => {
                        let found = if path == "/walmart/item" {
                            walmart_item_page(&self.db.conn, today, &q, &self.flash)
                        } else {
                            walmart_order_page(&self.db.conn, today, &q)
                        };
                        match found {
                            Ok(Some(h)) => {
                                if path == "/walmart/item" {
                                    self.flash.clear();
                                }
                                Ok(h)
                            }
                            Ok(None) => {
                                if !param(&q, "paid").is_empty() {
                                    self.flash = format!(
                                        "No Walmart order of ${} in the 10 days before {}: import a newer orders \
                                         file of Walmart's data export.",
                                        param(&q, "amount"),
                                        day(param(&q, "paid"), today)
                                    );
                                }
                                return reply(303, "text/plain", "", &[("Location", "/walmart")]);
                            }
                            Err(e) => Err(e),
                        }
                    }
                    "/settings" => settings_page(
                        &self.db.conn,
                        &self.host,
                        self.downloads.as_deref(),
                        &std::mem::take(&mut self.flash),
                    ),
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
                let limit = match path.as_str() {
                    "/import" => UPLOAD_LIMIT,
                    "/merchants" => 1_000_000,
                    _ => 10_000,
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
                        // "2/5": the second of five parts the Import page's script sends
                        let batch = header(req, "X-Girfan-Batch").and_then(|b| {
                            let (i, n) = b.split_once('/')?;
                            Some((i.trim().parse().ok()?, n.trim().parse().ok()?))
                        });
                        self.upload(&ctype, &body, batch);
                        match batch {
                            Some(_) => reply(200, "text/plain", self.next_page(), &[]),
                            None => self.after_import(),
                        }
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
                    "/merchants" => {
                        let (_, f) = split_url(&format!("?{}", String::from_utf8_lossy(&body)));
                        let back = format!("/merchants?{}", param(&f, "back"));
                        self.flash = self.save_categories(&f);
                        reply(303, "text/plain", "", &[("Location", &back)])
                    }
                    "/walmart/item" => {
                        let (_, f) = split_url(&format!("?{}", String::from_utf8_lossy(&body)));
                        let name = param(&f, "name");
                        self.flash = self.save_item_category(name, param(&f, "category"));
                        let back = format!("/walmart/item?name={}", encode(name));
                        reply(303, "text/plain", "", &[("Location", &back)])
                    }
                    "/settings/extension" => {
                        self.flash = api::new_code(self.db);
                        reply(303, "text/plain", "", &[("Location", "/settings")])
                    }
                    "/settings/erase" => {
                        let (_, f) = split_url(&format!("?{}", String::from_utf8_lossy(&body)));
                        self.flash = erase(self.db, &f);
                        if param(&f, "confirm") == "DELETE" {
                            self.pending.clear();
                        }
                        reply(303, "text/plain", "", &[("Location", "/settings")])
                    }
                    "/settings" | "/settings/accounts" | "/settings/theme" => {
                        let (_, f) = split_url(&format!("?{}", String::from_utf8_lossy(&body)));
                        self.flash = match path.as_str() {
                            "/settings" => save_alerts(self.db, &f),
                            "/settings/theme" => save_theme(self.db, &f),
                            _ => save_kinds(self.db, &f),
                        };
                        reply(303, "text/plain", "", &[("Location", "/settings")])
                    }
                    "/import/delete" | "/accounts/delete" => {
                        let (_, f) = split_url(&format!("?{}", String::from_utf8_lossy(&body)));
                        let id = param(&f, "id");
                        let (done, back) = if path == "/import/delete" {
                            (
                                id.parse()
                                    .map_err(|_| "No such file.".to_string())
                                    .and_then(|id| import::delete_import(self.db, id)),
                                "/import",
                            )
                        } else {
                            (import::delete_account(self.db, id), "/accounts")
                        };
                        self.flash = done.unwrap_or_else(|e| e);
                        reply(303, "text/plain", "", &[("Location", back)])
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
        if req.url().starts_with("/api/") {
            let _ = req.respond(reply(
                423,
                "text/plain",
                "girfan is locked: type your passphrase on its page first.",
                &[],
            ));
            continue;
        }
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
            match server.recv_timeout(INBOX_EVERY) {
                Ok(Some(req)) => app.handle(req),
                Ok(None) => app.tick(),
                Err(_) => return,
            }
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
    loop {
        match server.recv_timeout(INBOX_EVERY) {
            Ok(Some(req)) => app.handle(req),
            Ok(None) => app.tick(),
            Err(e) => return Err(e.to_string()),
        }
    }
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
    fn every_page_answers_with_data() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut secrets = Secrets::load(&ctx).unwrap();
        let mut db = Database::open(&ctx, &mut secrets).unwrap();
        fill(&mut db);
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let token = "test-token-0123456789".to_string();
        let paths = [
            "/",
            "/tx",
            "/tx.csv?q=rent",
            "/spending",
            "/merchants",
            "/recurring",
            "/accounts",
            "/accounts/view?id=card",
            "/walmart",
            "/walmart?category=Food&months=24",
            "/import",
            "/settings",
        ];
        let answers: Vec<String> = std::thread::scope(|s| {
            s.spawn(|| {
                let mut app = App::new(&ctx, &mut db, addr.clone(), token.clone());
                for _ in 0..paths.len() {
                    app.handle(server.recv().unwrap());
                }
            });
            paths
                .iter()
                .map(|p| {
                    send(
                        &addr,
                        &format!(
                            "GET {p} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nCookie: girfan={token}\r\n\r\n"
                        ),
                    )
                })
                .collect()
        });
        for (p, a) in paths.iter().zip(&answers) {
            assert!(a.starts_with("HTTP/1.1 200"), "{p}: {a}");
            assert!(!a.contains("<script>alert"), "{p} does not escape a name"); // names are escaped
        }
        assert!(answers[2].contains("text/csv") && answers[2].contains("Rent,,"));
        assert!(answers[2].ends_with("-1200.00\n") && !answers[2].contains("Groceries"));
        assert!(answers[3].contains("<span>Spent</span>"));
        assert!(answers[4].contains("<h1>Merchants</h1>") && answers[4].contains("&lt;script&gt;"));
        assert!(answers[7].contains("<h1>Rewards</h1><p class=lead>Credit card"));
        assert!(answers[8].contains("<h1>Walmart</h1>"));
    }

    #[test]
    fn an_item_category_chosen_on_its_page() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut secrets = Secrets::load(&ctx).unwrap();
        let mut db = Database::open(&ctx, &mut secrets).unwrap();
        db.write(|c| {
            c.execute_batch(
                "INSERT INTO order_items (item_key, order_id, date, name, quantity, price) VALUES
                   ('a', '1', '2026-05-01', 'Oat Drink, 64 fl oz', 1, 3.0),
                   ('b', '2', '2026-06-01', 'Oat Drink, 64 fl oz', 2, 6.0);",
            )
            .map_err(|e| e.to_string())?;
            crate::walmart::apply(c).map_err(|e| e.to_string())
        })
        .unwrap();
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let token = "test-token-0123456789".to_string();
        let head = format!(
            "HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nOrigin: http://{addr}\r\nCookie: girfan={token}\r\n"
        );
        let post = |form: &str| {
            format!(
                "POST /walmart/item {head}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
                form.len()
            )
        };
        let page = format!("GET /walmart/item?name=Oat+Drink%2C+64+fl+oz {head}\r\n");
        let requests = [
            post("name=Oat+Drink%2C+64+fl+oz&category=Household"),
            page.clone(),
            post("name=Oat+Drink%2C+64+fl+oz&category=Nonsense"),
            page.clone(),
            post("name=Something+else&category=Food"),
            post("name=Oat+Drink%2C+64+fl+oz&category="),
            page,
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
        assert!(answers[0].contains("Location: /walmart/item?name=Oat+Drink%2C+64+fl+oz\r\n"));
        assert!(
            answers[1].contains("Saved: 2 purchases of it are in Household.")
                && answers[1].contains("<option selected>Household</option>")
                && answers[1].contains("You chose Household for it."),
            "{}",
            answers[1]
        );
        assert!(
            answers[3].contains("No such category.") && answers[3].contains("You chose Household")
        );
        assert!(answers[6].contains("Saved: 2 purchases of it are in the category found."));
        assert!(answers[6].contains("girfan put it in Food by the words in its name."));
        let chosen: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM item_categories", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chosen, 0);
    }

    #[test]
    fn settings_save_alerts_and_kinds() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut secrets = Secrets::load(&ctx).unwrap();
        let mut db = Database::open(&ctx, &mut secrets).unwrap();
        fill(&mut db);
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let token = "test-token-0123456789".to_string();
        let head = format!(
            "HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nOrigin: http://{addr}\r\nCookie: girfan={token}\r\n"
        );
        let post = |path: &str, form: &str| {
            format!(
                "POST {path} {head}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
                form.len()
            )
        };
        let requests = [
            format!("GET /settings {head}\r\n"),
            post("/settings", "big_charge=%24750&due_days=3"),
            format!("GET /settings {head}\r\n"),
            post("/settings", "big_charge=-5&due_days=3"),
            format!("GET /settings {head}\r\n"),
            post(
                "/settings/accounts",
                "k%3Achk=card&k%3Acard=card&k%3Anone=bank",
            ),
            format!("GET /settings {head}\r\n"),
            post("/settings/theme", "theme=plum"),
            format!("GET /settings {head}\r\n"),
            post("/settings/theme", "theme=paisley"),
            format!("GET /settings {head}\r\n"),
            format!("GET /tx {head}\r\n"),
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
        assert!(answers[0].contains("name=big_charge inputmode=decimal required value='500'"));
        assert!(answers[0].contains("<option value=card selected>Credit card"));
        assert!(answers[1].contains("Location: /settings\r\n"));
        assert!(
            answers[2]
                .contains("Saved: charges of $750.00 or more, and card payments 3 days before")
                && answers[2].contains("value='750'")
        );
        assert!(answers[4].contains("Not saved") && answers[4].contains("value='750'"));
        assert!(
            answers[6].contains("Saved the kind of 1 account."),
            "{}",
            answers[6]
        );
        let kind: String = db
            .conn
            .query_row(
                "SELECT type FROM accounts WHERE account_id = 'chk'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kind, "credit");
        assert_eq!(rp::setting(&db.conn, "due_days", 0.0), 3.0);
        // every page wears the theme chosen
        assert!(answers[0].contains("class='t-auto'") && answers[0].contains("value=auto checked"));
        assert!(
            answers[8].contains("Saved: the Plum theme.")
                && answers[8].contains("class='t-plum'")
                && answers[8].contains("value=plum checked")
        );
        assert!(
            answers[10].contains("Not saved: choose one of the themes.")
                && answers[10].contains("class='t-plum'")
        );
        assert!(answers[11].contains("class='t-plum'"));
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
                for _ in 0..7 {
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
            out.push(send(&addr, &format!("GET /import/delete?id=1 {head}\r\n")));
            out.push(send(
                &addr,
                &format!(
                    "POST /import/delete {head}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 4\r\n\r\nid=1"
                ),
            ));
            out.push(send(&addr, &format!("GET /accounts {head}\r\n")));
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
        assert!(
            answers[3].contains("<td>card.csv<span class=sub>CSV, with the columns you matched, $24.50 out, $0.00 in")
                && answers[3].contains("<td class=n>2 new<span class=sub>of 2</span>")
                && answers[3].contains("href='/import/delete?id=1'"),
            "{}",
            answers[3]
        );
        assert!(
            answers[4].contains("Delete card.csv?")
                && answers[4].contains("takes out 2 transactions")
        );
        assert!(answers[5].contains("Location: /import\r\n"));
        assert!(answers[6].contains("Deleted card.csv: 2 transactions taken out."));
        let n: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn a_pdf_that_holds_several_accounts() {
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
        let pdf = String::from_utf8(crate::pdf::tests::sample_pdf(crate::pdf::tests::UNION_TEXT))
            .unwrap();
        let upload = format!(
            "--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"oct.pdf\"\r\nContent-Type: application/pdf\r\n\r\n\
             {pdf}\r\n--{b}\r\nContent-Disposition: form-data; name=\"account\"\r\n\r\n\r\n--{b}--\r\n"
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
                "id={id}&held_0=new&held_0_name=Savings&held_0_type=bank&held_1=new&held_1_name=Checking&held_1_type=bank&action=import"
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
        let check = &answers[1];
        assert!(
            check.contains("<h2>SHARE SAVINGS: 2 transactions, as for a bank account</h2>")
                && check.contains("<h2>BASIC CHECKING: 4 transactions, as for a bank account</h2>")
                && check.contains("<b>Adds up</b> <small>from $400.00 to $550.00</small>")
                && check.contains("<select name=held_1>")
                && check.contains("name=held_1_name")
                && check.contains("Choose its account"),
            "{check}"
        );
        assert!(
            answers[2].contains("Location: /import\r\n"),
            "{}",
            answers[2]
        );
        assert!(
            answers[3].contains("Savings: 2 new of 2 transactions in oct.pdf")
                && answers[3].contains("Checking: 4 new of 4 transactions in oct.pdf"),
            "{}",
            answers[3]
        );
    }

    #[test]
    fn files_sent_in_parts_and_the_script() {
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
        let part = |i: usize, n: usize, file: &str, line: &str| {
            let body = format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{file}\"\r\n\r\n\
                 Transaction Date,Clearing Date,Description,Merchant,Category,Type,Amount (USD),Purchased By\n{line}\n\
                 \r\n--{b}\r\nContent-Disposition: form-data; \
                 name=\"account\"\r\n\r\n\r\n--{b}--\r\n"
            );
            format!(
                "POST /import {head}X-Girfan-Batch: {i}/{n}\r\nContent-Type: multipart/form-data; boundary={b}\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let requests = [
            part(
                1,
                2,
                "one.csv",
                "11/02/2026,11/03/2026,COFFEE,Coffee,Restaurants,Purchase,4.50,Someone",
            ),
            part(
                2,
                2,
                "two.csv",
                "11/04/2026,11/05/2026,BOOKS,Books,Shopping,Purchase,20.00,Someone",
            ),
            format!("GET /import {head}\r\n"),
            format!("GET /app.js {head}\r\n"),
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
        assert!(
            answers[0].starts_with("HTTP/1.1 200") && answers[0].ends_with("\r\n\r\n/import"),
            "{}",
            answers[0]
        );
        assert!(answers[1].ends_with("/import"));
        // the lines of both parts are said together
        assert!(
            answers[2].contains("1 new of 1 transactions in one.csv")
                && answers[2].contains("1 new of 1 transactions in two.csv"),
            "{}",
            answers[2]
        );
        assert!(
            answers[2].contains("script-src 'self'")
                && answers[2].contains("<script src=/app.js defer>")
        );
        assert!(answers[3].contains("text/javascript") && answers[3].contains("data-autosave"));
    }

    #[test]
    fn the_extension_sends_downloads_with_its_code() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut secrets = Secrets::load(&ctx).unwrap();
        let mut db = Database::open(&ctx, &mut secrets).unwrap();
        let folder = t.0.join("downloads");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("card-export.csv"),
            "Transaction Date,Clearing Date,Description,Merchant,Category,Type,Amount (USD),Purchased By\n\
             12/01/2026,12/02/2026,EXAMPLE BOOKS,Example Books,Shopping,Purchase,12.34,Someone\n",
        )
        .unwrap();
        std::fs::write(t.0.join("outside.csv"), "Date,Amount\n").unwrap();
        db.write(|c| {
            c.execute(
                "INSERT INTO settings VALUES ('extension_code', 'right-code')",
                [],
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        let server = Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap().to_string();
        let ask = |method: &str, path: &str, code: &str, body: &str| {
            format!(
                "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nOrigin: chrome-extension://x\r\n\
                 Authorization: Bearer {code}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
        };
        let requests = [
            ask("POST", "/api/download", "wrong-code", "card-export.csv"),
            ask("POST", "/api/download", "right-code", "../outside.csv"),
            ask("POST", "/api/download", "right-code", "notes.txt"),
            ask("POST", "/api/download", "right-code", "missing.csv"),
            ask("POST", "/api/download", "right-code", "card-export.csv"),
            ask("GET", "/api/status", "right-code", ""),
        ];
        let answers: Vec<String> = std::thread::scope(|s| {
            s.spawn(|| {
                let mut app = App::new(&ctx, &mut db, addr.clone(), "token".into());
                app.downloads = Some(folder.clone());
                for _ in 0..requests.len() {
                    app.handle(server.recv().unwrap());
                }
            });
            requests.iter().map(|r| send(&addr, r)).collect()
        });
        let status = |i: usize| answers[i].split_whitespace().nth(1).unwrap().to_string();
        assert_eq!(
            (1..5).map(status).collect::<Vec<_>>(),
            ["400", "400", "404", "200"]
        );
        assert_eq!(status(0), "403");
        assert!(
            answers[4].ends_with("Apple Card: 1 new of 1 transactions in card-export.csv"),
            "{}",
            answers[4]
        );
        assert!(
            answers[5].contains(r#""name":"Apple Card""#)
                && answers[5].contains(r#""newest":"2026-12-01""#),
            "{}",
            answers[5]
        );
    }

    #[test]
    fn multipart_parts() {
        let body = b"--b\r\nContent-Disposition: form-data; name=\"files\"; filename=\"a.csv\"\r\n\r\nx,y\r\n\r\n--b\r\n\
                     Content-Disposition: form-data; name=\"account\"\r\n\r\nnew\r\n--b--\r\n";
        let parts = multipart("multipart/form-data; boundary=b", body);
        assert_eq!(
            parts,
            vec![
                ("files".into(), Some("a.csv".into()), b"x,y\r\n".as_slice()),
                ("account".into(), None, b"new".as_slice())
            ]
        );
        assert!(multipart("multipart/form-data", body).is_empty());
        // a body that a line break comes before reads the same
        let after = [b"\r\n".as_slice(), body].concat();
        assert_eq!(multipart("multipart/form-data; boundary=b", &after), parts);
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
