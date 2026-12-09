//! The accounts: their coverage, each account on its own page, and deleting one.

use super::*;

/// The month key ("2026-11") of the newest transaction of an account.
pub(super) fn last_month(k: &rp::Coverage) -> String {
    k.last
        .map(|d| d.format("%Y-%m").to_string())
        .unwrap_or_default()
}

/// Twelve squares for the last 12 months of an account: filled for a month with transactions,
/// hollow and marked for a month without any between two that have some, and faint for the
/// months after its newest file.
pub(super) fn coverage_strip(k: &rp::Coverage) -> String {
    let last12: Vec<&(String, i64)> = k.months.iter().rev().take(12).rev().collect();
    let newest = last_month(k);
    let mut out = String::from("<span class=cov>");
    for _ in last12.len()..12 {
        out += "<i class=none></i>";
    }
    for (m, n) in last12 {
        let (class, what) = match (*n > 0, *m > newest) {
            (true, _) => (
                "on",
                format!("{n} transaction{}", if *n == 1 { "" } else { "s" }),
            ),
            (false, false) => ("gap", "no transactions".to_string()),
            (false, true) => ("later", "no file yet".to_string()),
        };
        out += &format!(
            "<i class={class} title='{}: {what}'></i>",
            esc(&month_name(m, "%B %Y"))
        );
    }
    out + "</span>"
}

pub fn accounts_page(c: &Connection, today: NaiveDate, flash: &str) -> rusqlite::Result<String> {
    let all = rp::coverage(c, today)?;
    let (with, without): (Vec<&rp::Coverage>, Vec<&rp::Coverage>) =
        all.iter().partition(|k| k.last.is_some());
    let head = format!(
        "<h1>Accounts</h1><p class=lead>{} account{}; {} with transactions. Each square is a month: filled when \
         its files have transactions, outlined when a month between them has none, faint when no file reaches it \
         yet.</p>",
        all.len(),
        if all.len() == 1 { "" } else { "s" },
        with.len()
    );
    let mut b = String::new();
    if !with.is_empty() {
        b += "<section class=panel><div class=wrap><table><tr><th>Account</th><th>Last 12 months</th><th>Newest</th>\
              <th></th></tr>";
        for k in &with {
            let last = k.last.map(|d| d.to_string()).unwrap_or_default();
            let next = match (k.late, k.due) {
                (true, _) => "<span class='sub warn'>a newer file is due</span>".to_string(),
                (false, Some(d)) => format!(
                    "<span class=sub>next file after {}</span>",
                    esc(&day(&d.to_string(), today))
                ),
                _ => String::new(),
            };
            let newest = last_month(k);
            let gaps = k
                .months
                .iter()
                .filter(|(m, n)| *n == 0 && *m < newest)
                .count();
            b += &format!(
                "<tr><td><a href='/accounts/view?id={}'>{}</a><span class=sub>{}, {} transaction{} in {} file{}{}</span></td>\
                 <td>{}</td><td class=date>{}{next}</td><td class=n><a class=del href='/accounts/delete?id={}'>Delete</a>\
                 </td></tr>",
                esc(&k.id),
                esc(&k.name),
                if k.card {
                    "Credit card"
                } else {
                    "Bank account"
                },
                k.transactions,
                if k.transactions == 1 { "" } else { "s" },
                k.files,
                if k.files == 1 { "" } else { "s" },
                if gaps > 0 {
                    format!(
                        ", {gaps} month{} without any",
                        if gaps == 1 { "" } else { "s" }
                    )
                } else {
                    String::new()
                },
                coverage_strip(k),
                esc(&day(&last, today)),
                esc(&k.id)
            );
        }
        b += "</table></div></section>";
    }
    if !without.is_empty() {
        b += "<section class=panel><h2>No files yet</h2><table>";
        for k in &without {
            b += &format!(
                "<tr><td>{}<span class=sub>{}</span></td><td class=n><a class=del href='/accounts/delete?id={}'>\
                 Delete</a></td></tr>",
                esc(&k.name),
                if k.card {
                    "Credit card"
                } else {
                    "Bank account"
                },
                esc(&k.id)
            );
        }
        b += "</table><p><a href='/import'>Import statements</a></p></section>";
    }
    if all.is_empty() {
        b += "<section class='panel empty'><h2>No accounts yet</h2><p>Accounts appear with the first statement \
              file of each, or from your accounts file.</p><a class=button href='/import'>Import statements</a></section>";
    }
    Ok(page("/accounts", "girfan · accounts", &head, &b, flash))
}

/// One account: money in and out by month, its spending by category and merchant, its latest
/// transactions and its files.
pub(super) fn account_page(
    c: &Connection,
    today: NaiveDate,
    id: &str,
) -> rusqlite::Result<Option<String>> {
    let Some(k) = rp::coverage(c, today)?.into_iter().find(|k| k.id == id) else {
        return Ok(None);
    };
    let flow = rp::account_flow(c, id, today, 12)?;
    let first = first_month(flow.len(), |i| flow[i].1 != 0.0 || flow[i].2 != 0.0);
    let flow = &flow[first..];
    let keys: Vec<String> = flow.iter().map(|f| f.0.clone()).collect();
    let came: Vec<f64> = flow.iter().map(|f| f.1).collect();
    let went: Vec<f64> = flow.iter().map(|f| f.2).collect();
    let since = (today - Duration::days(365)).to_string();
    let rows = rp::transactions(
        c,
        &Filter {
            account_id: Some(id.to_string()),
            since: Some(since),
            limit: 100_000,
            ..Filter::default()
        },
    )?;
    let mut cats: Vec<(String, f64)> = vec![];
    let mut payees: Vec<(String, String, f64, i64)> = vec![];
    for t in rows
        .iter()
        .filter(|t| t.amount > 0.0 && rp::is_spending(t.category.as_deref(), t.detail.as_deref()))
    {
        let cat = rp::label(t.category.as_deref());
        match cats.iter_mut().find(|(n, _)| *n == cat) {
            Some((_, v)) => *v += t.amount,
            None => cats.push((cat, t.amount)),
        }
        let name = t.merchant.clone().unwrap_or_else(|| t.name.clone());
        let words = rp::payee(&name);
        match payees.iter_mut().find(|p| p.1 == words) {
            Some(p) => {
                p.2 += t.amount;
                p.3 += 1;
            }
            None => payees.push((name, words, t.amount, 1)),
        }
    }
    cats.sort_by(|a, b| b.1.total_cmp(&a.1));
    payees.sort_by(|a, b| b.2.total_cmp(&a.2));
    let cat_bars: Vec<chart::Bar> = cats
        .iter()
        .take(10)
        .map(|(n, v)| chart::Bar {
            href: Some(format!(
                "/tx?account={}&category={}&days=365",
                encode(id),
                n.to_uppercase().replace(' ', "_")
            )),
            label: n.clone(),
            value: *v,
            mark: None,
            note: None,
        })
        .collect();
    let payee_bars: Vec<chart::Bar> = payees
        .iter()
        .take(10)
        .map(|(n, w, v, count)| chart::Bar {
            label: n.clone(),
            value: *v,
            mark: None,
            href: Some(format!(
                "/tx?account={}&q={}&days=365",
                encode(id),
                w.replace(' ', "+")
            )),
            note: Some(format!(
                "{count} charge{}",
                if *count == 1 { "" } else { "s" }
            )),
        })
        .collect();
    let out_total: f64 = went.iter().sum();
    let in_total: f64 = came.iter().sum();
    let head = format!(
        "<h1>{}</h1><p class=lead>{}, {} transaction{} in {} file{}. {}</p><div class=figs style='margin-top:16px'>\
         <div class=fig><span>Money out</span><b>{}</b><small>in the months below</small></div>\
         <div class=fig><span>Money in</span><b>{}</b><small>in the months below</small></div></div>",
        esc(&k.name),
        if k.card {
            "Credit card"
        } else {
            "Bank account"
        },
        k.transactions,
        if k.transactions == 1 { "" } else { "s" },
        k.files,
        if k.files == 1 { "" } else { "s" },
        esc(&match k.last {
            Some(l) => format!("Its newest transaction is from {}.", l.format("%b %-d, %Y")),
            None => "No transactions yet.".into(),
        }),
        esc(&money(Some(out_total), false)),
        esc(&money(Some(in_total), false))
    );
    let recent: Vec<rp::Tx> = rows.into_iter().take(10).collect();
    let body = format!(
        "<section class=panel><h2>Money in and out</h2><p class=mut>Everything its files show{}.</p>{}</section>\
         <section class=panel><h2>Months with files</h2>{}</section>\
         <div class=two><section class=panel><h2>Spending by category</h2><p class=mut>The last 12 months.</p>{}</section>\
         <section class=panel><h2>Top merchants</h2><p class=mut>The last 12 months.</p>{}</section></div>\
         <section class=panel><h2>Latest transactions</h2>{}<p><a href='/tx?account={}'>All its transactions</a></p></section>\
         <section class=panel><h2>Its files</h2>{}</section>\
         <p><a class=del href='/accounts/delete?id={}'>Delete this account</a></p>",
        if k.card {
            ": purchases go out, payments and refunds come in"
        } else {
            ", transfers included"
        },
        chart::in_out(
            &month_labels(&keys),
            &came,
            &went,
            if k.card { "Paid down" } else { "Saved" },
            200
        ),
        coverage_strip(&k),
        chart::bars(&cat_bars, None),
        chart::bars(&payee_bars, None),
        tx_table(c, &recent, today, false),
        encode(id),
        history(&rp::imports(c, Some(id), 100)?),
        encode(id)
    );
    Ok(Some(page(
        "/accounts",
        &format!("girfan · {}", k.name),
        &head,
        &body,
        "",
    )))
}

/// The page that says what deleting account ID takes out, before it is deleted.
pub(super) fn delete_account_page(c: &Connection, id: &str) -> Option<String> {
    let k = rp::coverage(c, Local::now().date_naive())
        .ok()?
        .into_iter()
        .find(|k| k.id == id)?;
    let head = format!("<h1>Delete {}?</h1>", esc(&k.name));
    let listed = if import::in_accounts_file(&k.name) {
        "<p class=mut>It is also in your accounts file, so it comes back, empty, the next time girfan reads that \
         file. Take it out of that file too.</p>"
    } else {
        ""
    };
    let body = format!(
        "<form method=post action='/accounts/delete' class=panel><input type=hidden name=id value='{}'>\
         <p>Deleting it takes out its {} transaction{} and the {} file{} imported into it.</p>{listed}\
         <div class=actions><button class=danger>Delete the account</button>\
         <a class='button quiet' href='/accounts'>Keep it</a></div></form>",
        esc(id),
        k.transactions,
        if k.transactions == 1 { "" } else { "s" },
        k.files,
        if k.files == 1 { "" } else { "s" }
    );
    Some(page(
        "/accounts",
        "girfan · delete an account",
        &head,
        &body,
        "",
    ))
}
