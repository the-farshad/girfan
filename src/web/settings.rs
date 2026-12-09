//! Settings: the look of the pages, the limits of the alerts on the overview, and whether each
//! account is a bank account or a credit card.

use super::*;

/// An account: id, name, last digits, kind, transactions.
type Row = (String, String, Option<String>, Option<String>, i64);

/// The form that deletes all data.
const ERASE: &str = "<section class=panel><h2>Delete all data</h2><p class=mut>Deletes every account, \
    transaction, imported file, Walmart order and item, and your category rules and choices. Your passphrase, \
    theme and alert limits stay. Accounts listed in your accounts file come back, empty. This cannot be undone.</p>\
    <form method=post action='/settings/erase'><div class=row><label>Type DELETE to confirm<input name=confirm \
    autocomplete=off required pattern='DELETE'></label><button class=danger>Delete all data</button></div></form>\
    </section>";

pub(super) fn settings_page(
    c: &Connection,
    host: &str,
    downloads: Option<&Path>,
    flash: &str,
) -> rusqlite::Result<String> {
    let big = rp::setting(c, "big_charge", rp::BIG_CHARGE);
    let due = rp::setting(c, "due_days", rp::DUE_DAYS);
    let alerts = format!(
        "<section class=panel><h2>Alerts</h2><form method=post action='/settings' data-autosave><div class=row>\
         <label class=short>A large charge is at least (dollars)<input name=big_charge inputmode=decimal required value='{}'></label>\
         <label class=short>Card payment reminder (days before it is due)<input name=due_days inputmode=numeric required value='{}'>\
         </label></div><p class=mut>The overview shows charges this large from the last 7 days, except bills and \
         subscriptions of their usual amount, and each card's payment from this many days before it is due.</p>\
         <button class=save>Save alerts</button></form></section>",
        esc(format!("{big:.2}").trim_end_matches(".00")),
        due
    );
    let mut st = c.prepare(
        "SELECT a.account_id, COALESCE(a.name, ''), a.mask, a.type, COUNT(t.transaction_id) \
         FROM accounts a LEFT JOIN transactions t ON t.account_id = a.account_id \
         GROUP BY a.account_id ORDER BY a.name COLLATE NOCASE",
    )?;
    let accounts: Vec<Row> = st
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let body = if accounts.is_empty() {
        "<p class=mut>No accounts yet: they come with your first statement files.</p>\
         <a class=button href='/import'>Import statements</a>"
            .to_string()
    } else {
        let rows: String = accounts
            .iter()
            .map(|(id, name, mask, kind, n)| {
                let card = rp::is_debt(kind.as_deref());
                let fixed = import::in_accounts_file(name);
                // an account of accounts.csv takes its kind from the file
                let choice = if fixed {
                    format!(
                        "{}<span class=sub>as accounts.csv says</span>",
                        if card { "Credit card" } else { "Bank account" }
                    )
                } else {
                    format!(
                        "<select name='k:{}' aria-label='Kind of {}'><option value=bank{}>Bank account</option>\
                         <option value=card{}>Credit card</option></select>",
                        esc(id),
                        esc(name),
                        if card { "" } else { " selected" },
                        if card { " selected" } else { "" }
                    )
                };
                format!(
                    "<tr><td><a href='/accounts/view?id={}'>{}</a><span class=sub>{}{} transaction{}</span></td>\
                     <td>{choice}</td></tr>",
                    encode(id),
                    esc(name),
                    mask.as_deref()
                        .map(|m| format!("··{}, ", esc(m)))
                        .unwrap_or_default(),
                    n,
                    if *n == 1 { "" } else { "s" },
                )
            })
            .collect();
        format!(
            "<form method=post action='/settings/accounts' data-autosave><div class=wrap><table><tr><th>Account</th><th>Kind</th></tr>\
             {rows}</table></div><p class=mut>A credit card's balance is money you owe, and payments to it are not \
             spending. To delete an account, open it on the <a href='/accounts'>Accounts</a> page.</p>{}</form>",
            if accounts.iter().all(|a| import::in_accounts_file(&a.1)) {
                ""
            } else {
                "<button class=save>Save accounts</button>"
            }
        )
    };
    let now = theme(c);
    let choices: String = THEMES
        .iter()
        .map(|(id, name, about, [menu, back, panel, accent])| {
            format!(
                "<label class=theme><input type=radio name=theme value={id}{}><span class='mock{}' style='--s:{menu};\
                 --b:{back};--p:{panel};--a:{accent}' aria-hidden=true><i></i><b></b></span>{name}<small>{about}</small>\
                 </label>",
                if *id == now { " checked" } else { "" },
                if *id == "auto" { " split" } else { "" }
            )
        })
        .collect();
    let looks = format!(
        "<section class=panel><h2>Theme</h2><form method=post action='/settings/theme' data-autosave><fieldset>\
         <legend>The colors of every page</legend><div class=themes>{choices}</div></fieldset>\
         <button class=save>Use this theme</button></form></section>"
    );
    let head = "<h1>Settings</h1><p class=lead>The look of the pages, the alerts on the overview, and your accounts.</p>";
    Ok(page(
        "/settings",
        "girfan · settings",
        head,
        &format!(
            "{looks}{alerts}<section class=panel><h2>Accounts</h2>{body}</section>{}{ERASE}",
            super::api::section(c, host, downloads)
        ),
        flash,
    ))
}

/// Deletes all data when FORM confirms it; says what was deleted, or why not.
pub(super) fn erase(db: &mut Database, form: &[(String, String)]) -> String {
    if param(form, "confirm") != "DELETE" {
        return "Nothing deleted: type DELETE to confirm.".into();
    }
    import::delete_all(db).unwrap_or_else(|e| e)
}

/// Saves the theme of FORM; says what was saved, or what is wrong.
pub(super) fn save_theme(db: &mut Database, form: &[(String, String)]) -> String {
    let Some((id, name, ..)) = THEMES.iter().find(|t| t.0 == param(form, "theme")) else {
        return "Not saved: choose one of the themes.".into();
    };
    let saved = db.write(|c| {
        c.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('theme', ?1)",
            [id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    });
    match saved {
        Ok(()) => format!("Saved: the {name} theme."),
        Err(e) => e,
    }
}

/// Saves the alert limits of FORM; says what was saved, or what is wrong.
pub(super) fn save_alerts(db: &mut Database, form: &[(String, String)]) -> String {
    let big = csv::parse_amount(param(form, "big_charge")).filter(|v| *v > 0.0 && *v < 1e9);
    let due = param(form, "due_days")
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|d| *d <= 60);
    let (Some(big), Some(due)) = (big, due) else {
        return "Not saved: a large charge is an amount above $0, and the reminder 0 to 60 days."
            .into();
    };
    let saved = db.write(|c| {
        for (key, value) in [
            ("big_charge", big.to_string()),
            ("due_days", due.to_string()),
        ] {
            c.execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                [key, value.as_str()],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    match saved {
        Ok(()) => format!(
            "Saved: charges of {} or more, and card payments {due} day{} before they are due.",
            money(Some(big), false),
            if due == 1 { "" } else { "s" }
        ),
        Err(e) => e,
    }
}

/// Saves the kind (bank account or credit card) of each account in FORM that changed.
pub(super) fn save_kinds(db: &mut Database, form: &[(String, String)]) -> String {
    let changed: Vec<(String, &str)> = form
        .iter()
        .filter_map(|(k, v)| {
            let id = k.strip_prefix("k:")?;
            let (kind, name): (Option<String>, String) = db
                .conn
                .query_row(
                    "SELECT type, COALESCE(name, '') FROM accounts WHERE account_id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok()?;
            let card = match v.as_str() {
                "card" => true,
                "bank" => false,
                _ => return None,
            };
            (card != rp::is_debt(kind.as_deref()) && !import::in_accounts_file(&name))
                .then(|| (id.to_string(), if card { "credit" } else { "depository" }))
        })
        .collect();
    if changed.is_empty() {
        return "Nothing changed.".into();
    }
    let saved = db.write(|c| {
        for (id, kind) in &changed {
            c.execute(
                "UPDATE accounts SET type = ?2 WHERE account_id = ?1",
                [id.as_str(), kind],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    match saved {
        Ok(()) => format!(
            "Saved the kind of {} account{}.",
            changed.len(),
            if changed.len() == 1 { "" } else { "s" }
        ),
        Err(e) => e,
    }
}
