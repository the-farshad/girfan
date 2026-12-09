//! The frame of every page (header, navigation, styles, logo) and the pieces several pages share.

use super::*;

pub(super) const CSS: &str = "
:root{color-scheme:light dark;--bg:light-dark(#f1f4f9,#0d1219);--panel:light-dark(#fff,#151c26);
--ink:light-dark(#142032,#e6ebf2);--mut:light-dark(#586678,#97a5b7);--line:light-dark(#e2e8f0,#263142);
--hover:light-dark(#f5f8fc,#1a2330);--accent:light-dark(#2563c4,#6aa6f2);--on-accent:light-dark(#fff,#07111f);
--side:light-dark(#1b2f4e,#090d13);--side-ink:light-dark(#f3f6fb,#e6ebf2);--side-mut:light-dark(#aebdd3,#8f9db0);
--stitch:#e0a84a;--in:light-dark(#17784c,#5cc28f);--warn:light-dark(#8a5a00,#e3b341);--bad:light-dark(#b42318,#ff7b72);
--bar:var(--c1)}
.t-denim{color-scheme:light}.t-night{color-scheme:dark}
.t-sage{color-scheme:light;--bg:#eef4f0;--ink:#14231b;--mut:#55675c;--line:#dce7e0;--hover:#f3f8f5;--accent:#1c7350;
--side:#1d4434;--side-ink:#f0f7f3;--side-mut:#a9c6b6}
.t-plum{color-scheme:dark;--bg:#120e1b;--panel:#1b1628;--ink:#eee8f7;--mut:#a99cbe;--line:#2e2641;--hover:#221c32;
--accent:#bb9af7;--on-accent:#1a0f2e;--side:#1e1433;--side-ink:#f2ecfb;--side-mut:#ab99c6;--in:#62c995;--warn:#e8b84a;
--bad:#ff8078}
.t-ocean{color-scheme:dark;--bg:#06151a;--panel:#0d2027;--ink:#e1f0f2;--mut:#8db0b6;--line:#1b3740;--hover:#112a32;
--accent:#41c7c1;--on-accent:#032024;--side:#04262d;--side-ink:#e3f4f6;--side-mut:#88b5bc;--in:#5fd09a;--warn:#e9bb4d;
--bad:#ff8a80}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--ink);font:15px/1.5 system-ui,-apple-system,'Segoe UI',Roboto,Ubuntu,sans-serif;
font-variant-numeric:tabular-nums}
.app{display:grid;grid-template-columns:228px minmax(0,1fr);min-height:100vh;
background:linear-gradient(90deg,var(--side) 228px,transparent 228px)}.app.bare{display:block;background:none}
.side{position:sticky;top:0;height:100vh;overflow-y:auto;display:flex;flex-direction:column;gap:6px;padding:20px 14px;
color:var(--side-ink);background:repeating-linear-gradient(135deg,rgba(255,255,255,.035) 0 2px,transparent 2px 7px),var(--side)}
.brand{display:inline-flex;align-items:center;gap:10px;font-weight:750;font-size:21px;letter-spacing:-.02em;
color:var(--side-ink);text-decoration:none;padding:2px 10px}.brand svg{width:34px;height:34px;flex:none}
.stitch{border:0;border-top:2px dashed var(--stitch);opacity:.7;margin:14px 10px 12px}
.side nav{display:flex;flex-direction:column;gap:2px;flex:1}
.side nav a,.navbtn{display:flex;align-items:center;gap:12px;padding:9px 12px;border-radius:11px;color:var(--side-mut);
text-decoration:none;font-weight:500;font-size:15px}
.side svg.i{width:19px;height:19px;flex:none;fill:none;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;
stroke-linejoin:round}
.side nav a:hover,.navbtn:hover{color:var(--side-ink);background:rgba(255,255,255,.07)}
.side nav a[aria-current]{color:var(--side-ink);background:rgba(255,255,255,.14);box-shadow:inset 3px 0 0 var(--stitch)}
.side form{margin-top:auto}.navbtn{width:100%;background:transparent;border:0;min-height:0;cursor:pointer;font:inherit}
.page{min-width:0;max-width:1180px;width:100%;margin:0 auto;padding:30px 36px 64px}
.head{margin:0 0 24px}
h1{font-size:30px;line-height:1.15;margin:0;font-weight:750;letter-spacing:-.025em}
.lead{color:var(--mut);margin:8px 0 0;max-width:78ch}
a.onband{color:var(--accent)}
.figs{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:14px;margin-top:20px}
.fig{background:var(--panel);border:1px solid var(--line);border-radius:18px;padding:15px 18px 14px}
.fig>span,.fig small{display:block;color:var(--mut)}.fig>span{font-size:13.5px}.fig small{font-size:12.5px}
.fig b{display:block;font-size:31px;line-height:1.15;font-weight:750;letter-spacing:-.025em;margin:4px 0 3px}
h2{font-size:17px;font-weight:700;letter-spacing:-.01em;margin:0 0 12px}
h3{font-size:15px;font-weight:700;margin:26px 0 2px}
section,.panel{margin:0 0 22px}
.panel{background:var(--panel);border:1px solid var(--line);border-radius:20px;padding:20px 22px}
.two{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,430px),1fr));gap:22px;margin:0 0 22px;align-items:start}
.two>*{margin:0}.two>div>.panel:last-child{margin:0}.two.even{align-items:stretch}
.mut{color:var(--mut)}.in{color:var(--in)}.warn{color:var(--warn)}.bad{color:var(--bad)}
table{width:100%;border-collapse:collapse}
td,th{padding:10px 8px;border-bottom:1px solid var(--line);text-align:left;vertical-align:top}
tr:last-child td{border-bottom:0}
th{font-weight:600;color:var(--mut);font-size:12.5px;white-space:nowrap}
td:first-child,th:first-child{padding-left:0}td:last-child,th:last-child{padding-right:0}
.n{text-align:right;white-space:nowrap}.date{white-space:nowrap;color:var(--mut);width:1%}
.sub{display:block;color:var(--mut);font-size:13px}
.wrap{overflow-x:auto}
a{color:var(--accent);text-underline-offset:2px}code{font-size:14px;overflow-wrap:anywhere}
td a,.hb2 a,.dl a{text-decoration:none}td a:hover,.hb2 a:hover,.dl a:hover{text-decoration:underline}
tr.go{position:relative}tr.go:hover td{background:var(--hover)}
a.open{color:var(--ink);font-weight:600}a.open::after{content:'';position:absolute;inset:0}
tr.go a:not(.open){position:relative;z-index:1}
.filters{display:flex;flex-wrap:wrap;gap:8px;margin:0 0 20px}
.chip{display:inline-flex;align-items:center;gap:6px;padding:6px 15px;border-radius:999px;border:1px solid var(--line);
background:var(--panel);color:var(--ink);text-decoration:none;font-size:14px}.chip:hover{border-color:var(--accent)}
.chip.on{background:var(--accent);border-color:var(--accent);color:var(--on-accent);font-weight:600}
.delta{display:inline-block;padding:0 8px;border-radius:999px;font-weight:650;font-size:12.5px;white-space:nowrap}
.delta.warn{background:color-mix(in srgb,var(--warn) 15%,transparent)}.delta.in{background:color-mix(in srgb,var(--in) 15%,transparent)}
.delta.mut{background:color-mix(in srgb,var(--mut) 15%,transparent)}
td.spk{width:110px;vertical-align:middle}
table.sum td{padding:8px 0}table.sum tr.total td{font-weight:750;font-size:17px;border-top:2px solid var(--ink);border-bottom:0}
.alert,.flash{background:var(--panel);border:1px solid var(--line);border-left:4px solid var(--warn);border-radius:12px;
padding:11px 15px;margin:0 0 12px}
.alert.red{border-left-color:var(--bad)}.flash{border-left-color:var(--accent);white-space:pre-line}
.row{display:flex;flex-wrap:wrap;gap:14px;align-items:flex-end;margin:0 0 14px}
label{display:flex;flex-direction:column;gap:5px;font-size:13px;color:var(--mut);flex:1 1 170px}
label.short{flex:0 1 300px}
select,input,button,.button{font:inherit;color:var(--ink);background:var(--panel);border:1px solid var(--line);border-radius:11px;
padding:8px 12px;min-height:42px}
input[type=file]{padding:7px}
button,.button{display:inline-flex;align-items:center;background:var(--accent);color:var(--on-accent);border-color:var(--accent);
font-weight:650;cursor:pointer;padding:8px 20px;text-decoration:none}
button.quiet,.button.quiet{background:transparent;color:var(--ink);border-color:var(--line)}
button.danger{background:var(--bad);border-color:var(--bad);color:#fff}
a.del{color:var(--mut);font-size:13px}a.del:hover{color:var(--bad)}
details.check{margin-top:4px;font-size:13px}details.check summary{color:var(--warn)}details.check ul{margin:4px 0 0;padding-left:18px}
.cov{display:inline-flex;gap:3px;vertical-align:middle}.cov i{width:12px;height:12px;border-radius:3px;display:block}
.cov .on{background:var(--bar)}.cov .gap{border:1.5px solid var(--warn)}.cov .none{background:var(--line)}
.cov .later{border:1.5px dashed var(--mut);opacity:.6}
.actions{display:flex;flex-wrap:wrap;gap:10px;margin-top:6px}
:focus-visible{outline:3px solid var(--stitch);outline-offset:2px}
fieldset{border:0;padding:0;margin:0 0 18px}legend{font-size:13px;color:var(--mut);margin-bottom:6px}
label.radio{flex-direction:row;align-items:center;gap:8px;font-size:15px;color:var(--ink);flex:0 0 auto;margin-right:22px}
label.radio input{min-height:0;width:18px;height:18px;accent-color:var(--accent)}
.newacct{display:none}form:has(option[value=new]:checked) .newacct{display:flex}form .held:not(:has(option[value=new]:checked)) .newacct{display:none}
.track{display:block;height:12px}.track i{display:block;height:12px;background:var(--bar);border-radius:0 4px 4px 0;min-width:3px}
details{margin-top:10px;font-size:14px}summary{cursor:pointer;color:var(--mut)}
.preview td,.preview th{white-space:nowrap;font-size:14px}
.stack>*:last-child{margin-bottom:0}
.savebar{position:sticky;bottom:0;background:var(--panel);padding:12px 0 2px;margin-top:6px;border-top:1px solid var(--line);
display:flex;gap:14px;align-items:center}
tr.month th{padding:24px 0 8px;font-size:14px;color:var(--ink);border-bottom:2px solid var(--line)}
tr.month div{display:flex;flex-wrap:wrap;justify-content:space-between;gap:0 12px}
tr.month span{font-weight:400;color:var(--mut)}tr.month:first-child th{padding-top:2px}
.empty{text-align:center;padding:40px 20px}.empty p{color:var(--mut);max-width:52ch;margin:0 auto 18px}
.themes{display:grid;grid-template-columns:repeat(auto-fill,minmax(140px,1fr));gap:12px;margin:0 0 16px}
label.theme{position:relative;display:block;border:2px solid var(--line);border-radius:16px;padding:9px 9px 10px;cursor:pointer;
color:var(--ink);font-size:15px;font-weight:600}
label.theme small{display:block;font-weight:400;color:var(--mut);font-size:12.5px}
label.theme:has(input:checked){border-color:var(--accent)}label.theme:has(input:focus-visible){outline:3px solid var(--stitch)}
label.theme input{position:absolute;opacity:0;width:1px;height:1px}
.mock{display:grid;grid-template-columns:30% 1fr;height:70px;border-radius:10px;overflow:hidden;margin:0 0 8px;
border:1px solid var(--line)}
.mock i{display:block;background:var(--s)}.mock b{display:block;background:linear-gradient(var(--a) 0 0) 10px 12px/36% 7px no-repeat,
linear-gradient(var(--p) 0 0) 10px 27px/calc(100% - 20px) 32px no-repeat,var(--b)}
.mock.split b{background:linear-gradient(var(--a) 0 0) 10px 12px/36% 7px no-repeat,
linear-gradient(var(--p) 0 0) 10px 27px/calc(100% - 20px) 32px no-repeat,linear-gradient(135deg,var(--b) 50%,#0d1219 50%)}
.bare .page{max-width:620px;padding-top:56px}.bare .brand{color:var(--ink);padding:0;margin:0 0 26px}
@media (max-width:900px){.app{display:block;background:none}
.side{position:sticky;top:0;z-index:5;height:auto;flex-direction:row;align-items:center;gap:4px;padding:8px 10px;overflow-x:auto}
.side .brand{font-size:0;gap:0;padding:0 6px 0 2px}.side .brand svg{width:30px;height:30px}.side .stitch{display:none}
.side nav{flex-direction:row;flex:none;gap:2px}.side form{margin:0}
.side nav a,.navbtn{padding:7px 10px;gap:7px;font-size:14px;white-space:nowrap}
.page{padding:20px 16px 48px}.fig b{font-size:26px}.figs{grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:10px}
h1{font-size:25px}.panel{padding:15px;border-radius:16px}}
@media (max-width:600px){.wrap table{font-size:13.5px}.wrap th,.wrap td{padding-left:5px;padding-right:5px}}
";

/// The themes: (id, name, what it looks like, and the colors of its preview: menu, page, panels,
/// accent).
pub(super) const THEMES: &[(&str, &str, &str, [&str; 4])] = &[
    (
        "auto",
        "Automatic",
        "Denim, or Night when your device is set to dark",
        ["#1b2f4e", "#f1f4f9", "#ffffff", "#2563c4"],
    ),
    (
        "denim",
        "Denim",
        "Light, with a deep blue menu",
        ["#1b2f4e", "#f1f4f9", "#ffffff", "#2563c4"],
    ),
    (
        "sage",
        "Sage",
        "Light, with a deep green menu",
        ["#1d4434", "#eef4f0", "#ffffff", "#1c7350"],
    ),
    (
        "night",
        "Night",
        "Dark, with blue",
        ["#090d13", "#0d1219", "#151c26", "#6aa6f2"],
    ),
    (
        "plum",
        "Plum",
        "Dark, with purple",
        ["#1e1433", "#120e1b", "#1b1628", "#bb9af7"],
    ),
    (
        "ocean",
        "Ocean",
        "Dark, with teal",
        ["#04262d", "#06151a", "#0d2027", "#41c7c1"],
    ),
];

/// The theme saved in Settings, or "auto".
pub(super) fn theme(c: &Connection) -> &'static str {
    let saved: Option<String> = c
        .query_row("SELECT value FROM settings WHERE key = 'theme'", [], |r| {
            r.get(0)
        })
        .ok();
    THEMES
        .iter()
        .find(|t| Some(t.0) == saved.as_deref())
        .map_or("auto", |t| t.0)
}

/// The icon of each page in the menu: lines on a 24-unit square.
fn icon(href: &str) -> &'static str {
    match href {
        "/" => {
            "<rect x='3' y='3' width='7.5' height='9' rx='2'/><rect x='13.5' y='3' width='7.5' height='5' rx='2'/>\
                <rect x='13.5' y='11' width='7.5' height='10' rx='2'/><rect x='3' y='15' width='7.5' height='6' rx='2'/>"
        }
        "/spending" => {
            "<path d='M12 3a9 9 0 1 0 9 9h-9z'/><path d='M15 2.6A9 9 0 0 1 21.4 9H15z'/>"
        }
        "/tx" => {
            "<path d='M9 6h12M9 12h12M9 18h12'/><circle cx='4.5' cy='6' r='1'/><circle cx='4.5' cy='12' r='1'/>\
                  <circle cx='4.5' cy='18' r='1'/>"
        }
        "/merchants" => {
            "<path d='M3.5 9 5.5 4h13l2 5M3.5 9a2.8 2.8 0 0 0 5.67 0 2.8 2.8 0 0 0 5.66 0 2.8 2.8 0 0 0 5.67 0'/>\
                         <path d='M5 12.5V20h14v-7.5M10 20v-4.5h4V20'/>"
        }
        "/recurring" => {
            "<path d='M17 2.5 20 5.5l-3 3'/><path d='M4 11.5v-1a5 5 0 0 1 5-5h11'/><path d='m7 21.5-3-3 3-3'/>\
                         <path d='M20 12.5v1a5 5 0 0 1-5 5H4'/>"
        }
        "/accounts" => {
            "<rect x='2.5' y='5' width='19' height='14' rx='2.5'/><path d='M2.5 10h19M6.5 15h4'/>"
        }
        "/walmart" => {
            "<circle cx='9.5' cy='20' r='1.4'/><circle cx='17.5' cy='20' r='1.4'/>\
                       <path d='M2.5 3.5h2.8l2.4 11.4a1.6 1.6 0 0 0 1.6 1.3h8.1a1.6 1.6 0 0 0 1.6-1.2L21 7.5H6.1'/>"
        }
        "/import" => {
            "<path d='M12 15V3.5M7.5 8 12 3.5 16.5 8'/><path d='M4 14.5V19a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4.5'/>"
        }
        "/settings" => {
            "<path d='M4 6.5h9M17 6.5h3M4 12h3M11 12h9M4 17.5h11M19 17.5h1'/><circle cx='15' cy='6.5' r='2'/>\
                        <circle cx='9' cy='12' r='2'/><circle cx='17' cy='17.5' r='2'/>"
        }
        _ => {
            "<rect x='4.5' y='10.5' width='15' height='10.5' rx='2.5'/><path d='M8 10.5V7a4 4 0 0 1 8 0v3.5'/>"
        }
    }
}

/// The mark: a coin in a denim pocket. Shown in the header, and as the tab's icon.
pub(super) const LOGO: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32' aria-hidden='true'>\
<circle cx='20' cy='8.4' r='6.6' fill='#e0a84a'/>\
<circle cx='20' cy='8.4' r='4' fill='none' stroke='#a8741f' stroke-width='1.3'/>\
<path d='M4.5 11.5h23v10.2L16 28.8 4.5 21.7z' fill='#2f5a94' stroke='#dfe7f1' stroke-width='1.3' stroke-linejoin='round'/>\
<path d='M7.8 14.6h16.4v5.7L16 25.2 7.8 20.3z' fill='none' stroke='#e0a84a' stroke-width='1.2' \
stroke-dasharray='2 1.5' stroke-linejoin='round'/></svg>";

pub(super) fn page(active: &str, title: &str, head: &str, body: &str, flash: &str) -> String {
    let svg = |href: &str| {
        format!(
            "<svg class=i viewBox='0 0 24 24' aria-hidden=true>{}</svg>",
            icon(href)
        )
    };
    let nav: String = [
        ("/", "Overview"),
        ("/spending", "Spending"),
        ("/tx", "Transactions"),
        ("/merchants", "Merchants"),
        ("/recurring", "Recurring"),
        ("/accounts", "Accounts"),
        ("/walmart", "Walmart"),
        ("/import", "Import"),
        ("/settings", "Settings"),
    ]
    .iter()
    .map(|(href, name)| {
        format!(
            "<a href='{href}'{}>{}<span>{name}</span></a>",
            if *href == active {
                " aria-current=page"
            } else {
                ""
            },
            svg(href)
        )
    })
    .collect();
    let brand = format!("<a class=brand href='/'>{LOGO}<span>girfan</span></a>");
    let side = if active.is_empty() {
        String::new()
    } else {
        format!(
            "<header class=side>{brand}<hr class=stitch><nav aria-label=Pages>{nav}</nav>{}</header>",
            if LOCKABLE.with(Cell::get) {
                format!(
                    "<form method=post action='/lock'><button class=navbtn>{}<span>Lock</span></button></form>",
                    svg("lock")
                )
            } else {
                String::new()
            }
        )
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
        "<!doctype html><html lang=en class='t-{}'><head><meta charset=utf-8>\
         <meta name=viewport content='width=device-width,initial-scale=1'><title>{}</title>\
         <link rel=icon href=\"data:image/svg+xml,{icon}\"><style>{CSS}{}</style></head><body>\
         <div class='app{}'>{side}<main class=page>{}<div class=head>{head}</div>{flash}{body}</main></div></body></html>",
        THEME.with(Cell::get),
        esc(title),
        chart::CSS,
        if active.is_empty() { " bare" } else { "" },
        if active.is_empty() {
            brand.as_str()
        } else {
            ""
        }
    )
}

/// "Dec 4", with the year when it is not this year.
pub(super) fn day(iso: &str, today: NaiveDate) -> String {
    match NaiveDate::parse_from_str(iso, "%Y-%m-%d") {
        Ok(d) if d.year() == today.year() => d.format("%b %-d").to_string(),
        Ok(d) => d.format("%b %-d, %Y").to_string(),
        Err(_) => iso.to_string(),
    }
}

/// "July 2026" (or another FORMAT) for a month key such as "2026-07".
pub(super) fn month_name(key: &str, format: &str) -> String {
    NaiveDate::parse_from_str(&format!("{key}-01"), "%Y-%m-%d")
        .map(|d| d.format(format).to_string())
        .unwrap_or_else(|_| key.to_string())
}

pub(super) fn capitalized(text: &str) -> String {
    let mut c = text.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// (id, "name ··1234") of every account, by name.
pub(super) fn account_list(c: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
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
/// With Walmart orders imported, a Walmart charge links to the order it paid for.
pub(super) fn tx_table(c: &Connection, rows: &[rp::Tx], today: NaiveDate, months: bool) -> String {
    if rows.is_empty() {
        return "<p class=mut>No transactions match.</p>".into();
    }
    let orders = c
        .query_row("SELECT EXISTS (SELECT 1 FROM orders)", [], |r| r.get(0))
        .unwrap_or(false);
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
        let order = if orders
            && t.amount > 0.0
            && rp::is_walmart(&format!("{} {}", t.name, t.description()))
        {
            format!(
                "; <a href='/walmart/order?paid={}&amp;amount={:.2}'>what it bought</a>",
                esc(&t.date),
                t.amount
            )
        } else {
            String::new()
        };
        out += &format!(
            "<tr><td class=date>{}</td><td>{}<span class=sub>{}{order}</span></td><td class='n{}'>{}</td></tr>",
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

/// (short, long) labels of month keys: ("Nov", "November 2026"); when the months span more
/// than one year, the first month and each January also say the year ("Jan ’26").
pub(super) fn month_labels(keys: &[String]) -> Vec<(String, String)> {
    let years = keys.first().map(|k| k.get(..4)) != keys.last().map(|k| k.get(..4));
    keys.iter()
        .enumerate()
        .map(|(i, k)| {
            let with_year = years && (i == 0 || k.ends_with("-01"));
            let short = if with_year {
                month_name(k, "%b ’%y")
            } else {
                month_name(k, "%b")
            };
            (short, month_name(k, "%B %Y"))
        })
        .collect()
}

/// The first of N months worth showing: the first with any figure, but at least the last 3.
pub(super) fn first_month(n: usize, any: impl Fn(usize) -> bool) -> usize {
    (0..n)
        .find(|i| any(*i))
        .unwrap_or(0)
        .min(n.saturating_sub(3))
}

/// Text for a URL's query: letters and digits as they are, a space as +, the rest as %XX.
pub(super) fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// "up $12.00 (8%)" or "down $5.00 (3%)" from BEFORE to NOW, with a class for its color.
pub(super) fn change(now: f64, before: f64) -> (String, &'static str) {
    let d = now - before;
    if d.abs() < 0.005 {
        return ("the same".into(), "mut");
    }
    let share = if before > 0.005 {
        format!(" ({:.0}%)", 100.0 * d.abs() / before)
    } else {
        String::new()
    };
    if d > 0.0 {
        (format!("up {}{share}", money(Some(d), false)), "warn")
    } else {
        (format!("down {}{share}", money(Some(-d), false)), "in")
    }
}
