//! Importing statement files: the upload page, matching new columns, the history of imports and deleting a file.

use super::*;

/// The account fields of the import forms, with CHOSEN selected; the name and kind of a new
/// account show only when "A new account" is chosen.
pub(super) fn account_choice(c: &Connection, chosen: &Target) -> rusqlite::Result<String> {
    choice(
        c,
        chosen,
        ["account", "new_name", "new_type"],
        "Account",
        "Found from each file",
    )
}

/// The account fields named NAMES (the account, a new one's name and its kind), labeled
/// LABEL, with CHOSEN selected and AUTO the choice of none.
fn choice(
    c: &Connection,
    chosen: &Target,
    names: [&str; 3],
    label: &str,
    auto: &str,
) -> rusqlite::Result<String> {
    let sel = |on: bool| if on { " selected" } else { "" };
    let mut options = format!(
        "<option value=''{}>{}</option>",
        sel(matches!(chosen, Target::Auto)),
        esc(auto)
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
    let [account, new_name, new_type] = names;
    Ok(format!(
        "<label>{}<select name={account}>{options}<option value=new{}>A new account</option></select></label>\
         <label class=newacct>Name of the new account<input name={new_name} value='{}' placeholder='For example: Checking'></label>\
         <label class=newacct>Kind<select name={new_type}><option value=bank>Bank account</option>\
         <option value=card{}>Credit card</option></select></label>",
        esc(label),
        sel(matches!(chosen, Target::New { .. })),
        esc(name),
        sel(card)
    ))
}

/// The account the import forms chose; a name typed for a new account is enough.
pub(super) fn target(account: &str, new_name: &str, new_type: &str) -> Result<Target, String> {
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
    let head = "<h1>Import statements</h1><p class=lead>CSV, spreadsheet (xlsx), OFX, QFX, QBO and PDF statements from \
                your bank or card, and Walmart's orders. Files are read in memory; only the encrypted data is kept.</p>";
    let mut b = String::new();
    if waiting > 0 {
        b += &format!(
            "<div class=alert><a href='/import/setup'>Match the columns of {waiting} waiting file{}</a></div>",
            if waiting == 1 { "" } else { "s" }
        );
    }
    b += &format!(
        "<section class=panel><form method=post action='/import' enctype='multipart/form-data' data-upload={UPLOAD_PART}><div class=row>\
         <label>Files<input type=file name=files multiple required accept='.csv,.xlsx,.xls,.ods,.ofx,.qfx,.qbo,.pdf'></label>{}</div>\
         <p class=mut>girfan finds each file's account: an account whose name is in the file's name or title, \
         the account the same columns went to last time, or the card of an export it knows. OFX, QFX and QBO files \
         name their account, a PDF statement goes to the account with its last digits, and Walmart's files need \
         none. When it cannot tell, it asks.</p>\
         <div class=actions><button>Import files</button></div><div class=progress><progress value=0></progress>\
         <span class=progress-note></span></div></form></section>\
         <section><h2>Inbox folder</h2><p class=mut>Files put in <code>{}</code> are read when girfan starts and \
         every minute while it is unlocked, then deleted. A CSV file whose account girfan cannot tell goes in a folder named after its account.</p></section>",
        account_choice(c, &Target::Auto)?,
        esc(&inbox.display().to_string())
    );
    // the accounts whose newer files can be downloaded
    let due: Vec<rp::Coverage> = rp::coverage(c, Local::now().date_naive())?
        .into_iter()
        .filter(|k| k.late || k.last.is_none())
        .collect();
    if !due.is_empty() {
        b += "<section class=panel><h2>Files to download</h2><table>";
        for k in &due {
            let what = match k.last {
                Some(l) => format!(
                    "Its newest transaction is from {}: download the transactions since then.",
                    l.format("%b %-d, %Y")
                ),
                None => "No files yet.".to_string(),
            };
            b += &format!(
                "<tr><td>{}<span class=sub>{}</span></td></tr>",
                esc(&k.name),
                esc(&what)
            );
        }
        b += "</table></section>";
    }
    b += &format!(
        "<section class=panel><h2>Imported files</h2>{}</section>",
        history(&rp::imports(c, None, 300)?)
    );
    b += &known_files();
    Ok(page("/import", "girfan · import", head, &b, flash))
}

/// The files girfan reads without asking, and what each looks like.
pub(super) fn known_files() -> String {
    let mut rows = String::new();
    for (card, columns) in csv::known_formats() {
        rows += &format!(
            "<tr><td>{} export (CSV)<span class=sub>Known by its columns; goes to the account named after \
             the card.</span></td><td><code>{}</code></td></tr>",
            esc(card),
            esc(&columns)
        );
    }
    format!(
        "<section class=panel><details><summary>Files girfan knows, and what they look like</summary><div class=wrap>\
         <table><tr><th>File</th><th>Columns</th></tr>{rows}\
         <tr><td>Walmart orders (CSV)<span class=sub>From Walmart's data export.</span></td><td>Order Number, \
         Order Date, Order Total, and others; names, addresses, tracking numbers and barcodes are not read</td></tr>\
         <tr><td>Walmart items (CSV)<span class=sub>From Walmart's data export.</span></td><td>Order Number, Order \
         Date, Product Name, Quantity, Price, Category, and others</td></tr>\
         <tr><td>A Walmart order (xlsx)<span class=sub>The file Walmart lets you download for each order.</span></td>\
         <td>Product Name, Quantity, Price, Delivery Status, and others; under the items, the order's details (Order \
         Number, Order Date, Order Total …); the name it gives is not read</td></tr>\
         <tr><td>OFX, QFX or QBO<span class=sub>Names its account; each transaction has the bank's id.</span></td>\
         <td>Any bank's download in these formats</td></tr>\
         <tr><td>Any other CSV or spreadsheet<span class=sub>The first file asks which column is which; later files with the \
         same columns are read directly.</span></td><td>A date, a description, and an amount (or debit and \
         credit) column</td></tr>\
         <tr><td>PDF statements<span class=sub>Not read yet.</span></td><td></td></tr></table></div></details></section>"
    )
}

/// A list of imported files: each with its account, lines, period and check, and Delete.
pub(super) fn history(rows: &[rp::Import]) -> String {
    if rows.is_empty() {
        return "<p class=mut>Nothing imported yet.</p>".into();
    }
    let mut b = String::from(
        "<div class=wrap><table class=files><tr><th>File</th><th>Account</th><th class=n>Lines</th><th>Period</th>\
         <th></th></tr>",
    );
    for i in rows {
        let when = NaiveDate::parse_from_str(i.imported.get(..10).unwrap_or(""), "%Y-%m-%d")
            .map(|d| d.format("%b %-d, %Y").to_string())
            .unwrap_or_default();
        let period = match (&i.first, &i.last) {
            (Some(f), Some(l)) if f == l => import::nice(f),
            (Some(f), Some(l)) => format!("{} to {}", import::nice(f), import::nice(l)),
            _ => String::new(),
        };
        let (format, how, more) = match &i.check {
            Some(k) => {
                let mut notes: Vec<String> = k.warnings.clone();
                notes.extend(k.skipped.iter().map(|s| format!("Not read, {s}")));
                if k.skipped_count > k.skipped.len() {
                    notes.push(format!(
                        "And {} more lines not read.",
                        k.skipped_count - k.skipped.len()
                    ));
                }
                let money = format!(
                    "{} out, {} in",
                    money(Some(k.money_out), false),
                    money(Some(k.money_in), false)
                );
                let more = if notes.is_empty() {
                    String::new()
                } else {
                    format!(
                        "<details class=check><summary>{} to look at</summary><ul>{}</ul></details>",
                        notes.len(),
                        notes
                            .iter()
                            .map(|n| format!("<li>{}</li>", esc(n)))
                            .collect::<String>()
                    )
                };
                (
                    format!("{}, {money}", k.format),
                    capitalized(&k.account),
                    more,
                )
            }
            None => (i.format.clone(), String::new(), String::new()),
        };
        b += &format!(
            "<tr><td>{}<span class=sub>{}</span><span class=sub>Imported {}</span>{more}</td>\
             <td>{}<span class=sub>{}</span></td><td class=n>{} new<span class=sub>of {}</span></td>\
             <td class=mut>{}</td><td class=n><a class=del href='/import/delete?id={}'>Delete</a></td></tr>",
            esc(&i.file),
            esc(&format),
            esc(&when),
            esc(&i.account),
            esc(&how),
            i.added,
            i.rows,
            esc(&period),
            i.id
        );
    }
    b + "</table></div>"
}

/// The page that says what deleting import ID takes out, before it is deleted.
pub(super) fn delete_file_page(c: &Connection, id: i64) -> Option<String> {
    let r = import::removal(c, id)?;
    let mut what = vec![];
    for (n, one) in [
        (r.transactions, "transaction"),
        (r.orders, "Walmart order"),
        (r.items, "Walmart item"),
    ] {
        if n > 0 {
            what.push(format!("{n} {one}{}", if n == 1 { "" } else { "s" }));
        }
    }
    let period = match (&r.first, &r.last) {
        (Some(f), Some(l)) => format!(", {} to {}", import::nice(f), import::nice(l)),
        _ => String::new(),
    };
    let head = format!(
        "<h1>Delete {}?</h1><p class=lead>{}{}</p>",
        esc(&r.file),
        esc(&r.account),
        esc(&period)
    );
    let note = if r.by_period {
        "<p class=mut>This file was imported before girfan kept the list of each file's lines, so deleting it takes \
         out the lines of its account and period that no other file holds.</p>"
    } else {
        "<p class=mut>Lines that another imported file also holds stay.</p>"
    };
    let body = format!(
        "<form method=post action='/import/delete' class=panel><input type=hidden name=id value={id}>\
         <p>Deleting it takes out {}.</p>{note}<div class=actions><button class=danger>Delete the file</button>\
         <a class='button quiet' href='/import'>Keep it</a></div></form>",
        if what.is_empty() {
            "nothing but the line in the history".to_string()
        } else {
            what.join(", ")
        }
    );
    Some(page("/import", "girfan · delete a file", &head, &body, ""))
}

/// A CSV file kept in memory (never on disk) until its columns are chosen.
pub(super) struct Pending {
    pub(super) id: String,
    pub(super) file: String,
    pub(super) data: Vec<u8>,
    pub(super) target: Target,
}

/// What girfan read in a PDF statement, for checking before it goes in.
fn pdf_page(c: &Connection, p: &Pending, flash: &str) -> rusqlite::Result<String> {
    let top = format!(
        "<h1>Check what girfan read in {}</h1><p class=lead>Compare the lines below with the statement, choose its \
         account, then import. Later statements of the account are read by themselves when their lines add up to \
         their opening and closing balances.</p>",
        esc(&p.file)
    );
    let form = |inner: &str| {
        format!(
            "<form method=post action='/import/setup' class=panel><input type=hidden name=id value='{}'>{inner}\
             <div class=actions><button name=action value=import>Import</button>\
             <button name=action value=skip class=quiet>Skip this file</button></div></form>",
            esc(&p.id)
        )
    };
    let text = match crate::pdf::text(&p.data) {
        Ok(t) => t,
        Err(e) => {
            let body = form(&format!(
                "<h2>girfan cannot read this file</h2><p>{}</p>",
                esc(&e)
            ));
            return Ok(page("/import", "girfan · import", &top, &body, flash));
        }
    };
    let st = crate::pdf::read(&text, Local::now().date_naive());
    let is_card = |id: &str| {
        rp::is_debt(
            c.query_row(
                "SELECT type FROM accounts WHERE account_id = ?1",
                [id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .as_deref(),
        )
    };
    let period = match (st.from, st.to) {
        (Some(f), Some(t)) => format!("{} to {}", f.format("%b %-d, %Y"), t.format("%b %-d, %Y")),
        (None, Some(t)) => format!("to {}", t.format("%b %-d, %Y")),
        _ => "not found".into(),
    };
    let digits = st
        .digits
        .as_deref()
        .map(|d| format!("ending in {d}"))
        .unwrap_or_else(|| "digits not found".into());
    let skipped = if st.skipped.is_empty() {
        String::new()
    } else {
        format!(
            "<details class=check><summary>{} line{} with a date and an amount not read</summary><ul>{}</ul></details>",
            st.skipped.len(),
            if st.skipped.len() == 1 { "" } else { "s" },
            st.skipped
                .iter()
                .map(|l| format!("<li>{}</li>", esc(l)))
                .collect::<String>()
        )
    };
    let flip = "<label class=radio><input type=checkbox name=flip value=1>Money in and out are the other way round</label>";

    // a statement that holds several accounts: each with its lines and its own account
    if !st.held.is_empty() {
        let mut parts = String::new();
        let mut choices = String::new();
        for (i, h) in st.held.iter().enumerate() {
            let earlier = st.digits.as_ref().and_then(|d| {
                c.query_row(
                    "SELECT a.account_id FROM settings s JOIN accounts a ON a.account_id = s.value WHERE s.key = ?1",
                    [format!("pdf_held:{d}:{}", h.id)],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            });
            let card = earlier.as_deref().is_some_and(is_card);
            let rows = crate::pdf::rows(&st, Some(i), card, false);
            parts += &format!(
                "<section class=panel><h2>{}: {} transaction{}, as for a {}</h2><p>{}</p>{}</section>",
                esc(&h.name),
                rows.len(),
                if rows.len() == 1 { "" } else { "s" },
                if card { "credit card" } else { "bank account" },
                pdf_sum(&st, Some(i), &rows, card),
                pdf_lines(&rows)
            );
            let names = [
                format!("held_{i}"),
                format!("held_{i}_name"),
                format!("held_{i}_type"),
            ];
            choices += &format!(
                "<div class='row held'>{}</div>",
                choice(
                    c,
                    &earlier.map(Target::Account).unwrap_or(Target::Auto),
                    [&names[0], &names[1], &names[2]],
                    &h.name,
                    "Choose its account"
                )?
            );
        }
        let figs = format!(
            "<div class=figs style='margin-top:16px'><div class=fig><span>Period</span><b>{}</b><small>member or account {}</small></div>\
             <div class=fig><span>Accounts</span><b>{}</b><small>in this one statement, each with its own balances</small></div></div>",
            esc(&period),
            esc(&digits),
            st.held.len()
        );
        let body = format!(
            "{parts}{skipped}{}",
            form(&format!(
                "<h2>Accounts</h2><p>Each account of the statement goes to its own account here.</p>{choices}{flip}"
            ))
        );
        let top = format!(
            "<h1>Check what girfan read in {}</h1><p class=lead>This statement holds {} accounts. Compare the lines \
             of each with the statement, choose an account for each, then import. Later statements go to the same \
             accounts by themselves when the lines of each add up to its balances.</p>",
            esc(&p.file),
            st.held.len()
        );
        return Ok(page(
            "/import",
            "girfan · import",
            &(top + &figs),
            &body,
            flash,
        ));
    }

    // money in and out as for the chosen account, or as the statement reads
    let card = match &p.target {
        Target::New { card, .. } => *card,
        Target::Account(id) => is_card(id),
        _ => st.card,
    };
    let rows = crate::pdf::rows(&st, None, card, false);
    let (out, came): (f64, f64) = rows.iter().fold((0.0, 0.0), |(o, i), r| {
        if r.amount > 0.0 {
            (o + r.amount, i)
        } else {
            (o, i - r.amount)
        }
    });
    let figs = format!(
        "<div class=figs style='margin-top:16px'><div class=fig><span>Period</span><b>{}</b><small>account {}</small></div>\
         <div class=fig><span>Money out</span><b>{}</b><small>money in {}</small></div>\
         <div class=fig><span>Balances</span>{}</div></div>",
        esc(&period),
        esc(&digits),
        esc(&money(Some(out), false)),
        esc(&money(Some(came), false)),
        pdf_sum(&st, None, &rows, card)
    );
    let others = if st.others.is_empty() {
        String::new()
    } else {
        format!(
            "<p class=warn>The statement also names the account{} ending in {}: girfan reads all its lines into \
             the one account chosen below.</p>",
            if st.others.len() == 1 { "" } else { "s" },
            esc(&st.others.join(", "))
        )
    };
    let body = format!(
        "<section class=panel><h2>{} transaction{}, as for a {}</h2>{}{others}{skipped}</section>{}",
        rows.len(),
        if rows.len() == 1 { "" } else { "s" },
        if card { "credit card" } else { "bank account" },
        pdf_lines(&rows),
        form(&format!(
            "<h2>Account</h2><div class=row>{}</div>{flip}",
            account_choice(c, &p.target)?
        ))
    );
    Ok(page(
        "/import",
        "girfan · import",
        &(top + &figs),
        &body,
        flash,
    ))
}

/// Whether ROWS, the lines of PART of statement ST (None: all of it), add up to its balances.
fn pdf_sum(
    st: &crate::pdf::Statement,
    part: Option<usize>,
    rows: &[csv::Row],
    card: bool,
) -> String {
    let (opening, closing) = st.balances(part);
    match crate::pdf::balanced(st, part, rows, card) {
        Some((true, _)) => format!(
            "<b>Adds up</b> <small>from {} to {}</small>",
            esc(&money(opening, false)),
            esc(&money(closing, false))
        ),
        Some((false, miss)) => format!(
            "<b class=warn>{} apart</b> <small>from the change between {} and {}</small>",
            esc(&money(Some(miss.abs()), false)),
            esc(&money(opening, false)),
            esc(&money(closing, false))
        ),
        None => "<b>Not shown</b> <small>no opening and closing balances found</small>".into(),
    }
}

/// ROWS, the lines of a PDF statement as read, as a table.
fn pdf_lines(rows: &[csv::Row]) -> String {
    let lines: String = rows
        .iter()
        .map(|r| {
            let (o, i) = if r.amount > 0.0 {
                (money(Some(r.amount), false), String::new())
            } else {
                (String::new(), money(Some(-r.amount), false))
            };
            format!(
                "<tr><td class=date>{}</td><td>{}</td><td class=n>{}</td><td class='n in'>{}</td></tr>",
                esc(&import::nice(&r.date)),
                esc(&r.description),
                esc(&o),
                esc(&i)
            )
        })
        .collect();
    format!(
        "<div class=wrap><table><tr><th>Date</th><th>Description</th><th class=n>Money out</th>\
         <th class=n>Money in</th></tr>{lines}</table></div>"
    )
}

pub(super) fn setup_page(c: &Connection, p: &Pending, flash: &str) -> rusqlite::Result<String> {
    if p.data.starts_with(b"%PDF") {
        return pdf_page(c, p, flash);
    }
    let rows = csv::table(&p.data);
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
