//! The pages for looking closer: transactions, spending, merchants and recurring charges.

use super::*;

/// The transactions the query Q of the Transactions page asks for, at most LIMIT.
pub(super) fn tx_filter(q: &[(String, String)], today: NaiveDate, limit: usize) -> Filter {
    let some = |v: &str| Some(v.to_string()).filter(|v| !v.is_empty());
    let days: i64 = param(q, "days").parse().unwrap_or(0).max(0);
    let amount = |k: &str| crate::csv::parse_amount(param(q, k)).map(f64::abs);
    Filter {
        text: some(param(q, "q")),
        account_id: some(param(q, "account")),
        category: some(param(q, "category")),
        since: some(param(q, "from"))
            .or_else(|| (days > 0).then(|| (today - Duration::days(days)).to_string())),
        until: some(param(q, "to")),
        out: match param(q, "dir") {
            "out" => Some(true),
            "in" => Some(false),
            _ => None,
        },
        at_least: amount("min"),
        at_most: amount("max"),
        limit,
        ..Filter::default()
    }
}

/// The transactions of a query as a CSV file: date, account, description, merchant,
/// category, amount (money out negative, as on the page).
pub fn transactions_csv(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
) -> rusqlite::Result<String> {
    let cell = |s: &str| {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    };
    let mut out = String::from("Date,Account,Description,Merchant,Category,Amount\n");
    for t in rp::transactions(c, &tx_filter(q, today, 1_000_000))? {
        out += &format!(
            "{},{},{},{},{},{:.2}\n",
            t.date,
            cell(&t.account.as_ref().map(|a| a.title()).unwrap_or_default()),
            cell(&t.name),
            cell(t.merchant.as_deref().unwrap_or("")),
            cell(
                &t.category
                    .as_deref()
                    .map(|k| rp::label(Some(k)))
                    .unwrap_or_default()
            ),
            -t.amount
        );
    }
    Ok(out)
}

pub fn transactions_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
) -> rusqlite::Result<String> {
    let (text, account, category, dir) = (
        param(q, "q"),
        param(q, "account"),
        param(q, "category"),
        param(q, "dir"),
    );
    let days: i64 = param(q, "days").parse().unwrap_or(0).max(0);
    let filter = tx_filter(q, today, 500);
    let rows = rp::transactions(c, &filter)?;
    let spent: f64 = rows
        .iter()
        .filter(|t| t.amount > 0.0 && rp::is_spending(t.category.as_deref(), t.detail.as_deref()))
        .map(|t| t.amount)
        .sum();
    let came: f64 = rows
        .iter()
        .filter(|t| t.amount < 0.0)
        .map(|t| -t.amount)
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
    let dirs: String = [("", "Both"), ("out", "Money out"), ("in", "Money in")]
        .iter()
        .map(|(v, n)| format!("<option value='{v}'{}>{n}</option>", sel(*v == dir)))
        .collect();
    let query: String = q
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let head = format!(
        "<h1>Transactions</h1><p class=lead>{} shown{}: {} spent, {} came in. <a class=onband href='/tx.csv?{}'>\
         Download as CSV</a></p>",
        rows.len(),
        if rows.len() == 500 {
            " (the latest 500)"
        } else {
            ""
        },
        esc(&money(Some(spent), false)),
        esc(&money(Some(came), false)),
        esc(&query)
    );
    // the shown transactions by month, oldest first: spending, or money in when only that shows
    let mut by_month: Vec<(String, f64)> = vec![];
    for t in rows.iter().rev() {
        let v = if filter.out == Some(false) {
            -t.amount
        } else if t.amount > 0.0 && rp::is_spending(t.category.as_deref(), t.detail.as_deref()) {
            t.amount
        } else {
            continue;
        };
        let m = t.date.get(..7).unwrap_or("").to_string();
        match by_month.last_mut() {
            Some((k, x)) if *k == m => *x += v,
            _ => by_month.push((m, v)),
        }
    }
    let chart = if by_month.len() >= 2 {
        let keys: Vec<String> = by_month.iter().map(|(k, _)| k.clone()).collect();
        let values: Vec<f64> = by_month.iter().map(|(_, v)| *v).collect();
        let name = if filter.out == Some(false) {
            "Money in by month"
        } else {
            "Spent by month"
        };
        format!(
            "<section class=panel><h2>{name}</h2>{}</section>",
            chart::columns(&month_labels(&keys), &values, name, 180)
        )
    } else {
        String::new()
    };
    let body = format!(
        "<form method=get action='/tx' class=panel data-autoapply><div class=row>\
         <label>Account<select name=account><option value=''>All accounts</option>{accounts}</select></label>\
         <label>Period<select name=days>{periods}</select></label>\
         <label>Category<select name=category><option value=''>All categories</option>{cats}</select></label>\
         <label>Money<select name=dir>{dirs}</select></label></div><div class=row>\
         <label>Words in the description<input name=q value='{}' placeholder='Optional'></label>\
         <label>Amount from<input name=min value='{}' inputmode=decimal placeholder='$'></label>\
         <label>Amount to<input name=max value='{}' inputmode=decimal placeholder='$'></label>\
         <button>Show</button></div></form>{chart}<section class=panel>{}</section>",
        esc(text),
        esc(param(q, "min")),
        esc(param(q, "max")),
        tx_table(c, &rows, today, true)
    );
    Ok(page("/tx", "girfan · transactions", &head, &body, ""))
}

/// A period of the Spending page and the one before it, of the same length.
pub(super) struct Period {
    name: String,
    from: NaiveDate,
    to: NaiveDate,
    before: String,
    before_from: NaiveDate,
    before_to: NaiveDate,
}

pub(super) fn period(choice: &str, today: NaiveDate) -> Period {
    let month = |d: NaiveDate| d.with_day(1).expect("a first day");
    let back = |d: NaiveDate, n: u32| {
        d.checked_sub_months(chrono::Months::new(n))
            .expect("a month before")
    };
    let this = month(today);
    match choice {
        "last" => {
            let from = back(this, 1);
            Period {
                name: from.format("%B %Y").to_string(),
                from,
                to: this - Duration::days(1),
                before: back(from, 1).format("%B").to_string(),
                before_from: back(from, 1),
                before_to: from - Duration::days(1),
            }
        }
        "3" | "6" | "12" => {
            let n: u32 = choice.parse().unwrap_or(3);
            let from = back(this, n - 1);
            Period {
                name: format!("The last {n} months"),
                from,
                to: today,
                before: format!("The {n} months before"),
                before_from: back(from, n),
                before_to: from - Duration::days(1),
            }
        }
        "ytd" => {
            let from = NaiveDate::from_ymd_opt(today.year(), 1, 1).expect("January 1");
            let before_from = NaiveDate::from_ymd_opt(today.year() - 1, 1, 1).expect("January 1");
            Period {
                name: format!("{} so far", today.year()),
                from,
                to: today,
                before: format!("{} to the same day", today.year() - 1),
                before_from,
                before_to: back(today, 12),
            }
        }
        y if y.len() == 5 && y.starts_with('y') => {
            let year: i32 = y[1..].parse().unwrap_or(today.year());
            let from = NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or(this);
            Period {
                name: year.to_string(),
                from,
                to: NaiveDate::from_ymd_opt(year, 12, 31)
                    .unwrap_or(today)
                    .min(today),
                before: (year - 1).to_string(),
                before_from: NaiveDate::from_ymd_opt(year - 1, 1, 1).unwrap_or(from),
                before_to: from - Duration::days(1),
            }
        }
        _ => {
            let before_from = back(this, 1);
            Period {
                name: format!("{} so far", today.format("%B")),
                from: this,
                to: today,
                before: format!("{} to the same day", before_from.format("%B")),
                before_from,
                before_to: (before_from + Duration::days(today.day() as i64 - 1))
                    .min(this - Duration::days(1)),
            }
        }
    }
}

pub fn spending_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
) -> rusqlite::Result<String> {
    let choice = param(q, "period");
    let p = period(choice, today);
    let (from, to) = (p.from.to_string(), p.to.to_string());
    let (now, came) = rp::between(c, &from, &to)?;
    let (before, came_before) =
        rp::between(c, &p.before_from.to_string(), &p.before_to.to_string())?;
    let total: f64 = now.iter().map(|(_, v)| *v).sum();
    let total_before: f64 = before.iter().map(|(_, v)| *v).sum();
    let years: Vec<String> = c
        .prepare("SELECT DISTINCT substr(date, 1, 4) FROM transactions ORDER BY 1 DESC")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let sel = |on: bool| if on { " selected" } else { "" };
    let mut options: Vec<(String, String)> = [
        ("month", "This month"),
        ("last", "Last month"),
        ("3", "The last 3 months"),
        ("6", "The last 6 months"),
        ("12", "The last 12 months"),
        ("ytd", "This year so far"),
    ]
    .iter()
    .map(|(k, n)| (k.to_string(), n.to_string()))
    .collect();
    options.extend(
        years
            .iter()
            .map(|y| (format!("y{y}"), format!("The year {y}"))),
    );
    let options: String = options
        .iter()
        .map(|(k, n)| {
            format!(
                "<option value='{k}'{}>{}</option>",
                sel(k == choice || (choice.is_empty() && k == "month")),
                esc(n)
            )
        })
        .collect();
    let (d, _) = change(total, total_before);
    let head = format!(
        "<h1>{}</h1><p class=lead>{} to {}</p><div class=figs style='margin-top:16px'>\
         <div class=fig><span>Spent</span><b>{}</b><small>{} from {}: {}</small></div>\
         <div class=fig><span>Income</span><b>{}</b><small>{}: {}</small></div>\
         <div class=fig><span>Left over</span><b>{}</b><small>{}: {}</small></div></div>",
        esc(&p.name),
        esc(&p.from.format("%b %-d, %Y").to_string()),
        esc(&p.to.format("%b %-d, %Y").to_string()),
        esc(&money(Some(total), false)),
        esc(&d),
        esc(&p.before),
        esc(&money(Some(total_before), false)),
        esc(&money(Some(came), false)),
        esc(&p.before),
        esc(&money(Some(came_before), false)),
        esc(&money(Some(came - total), false)),
        esc(&p.before),
        esc(&money(Some(came_before - total_before), false))
    );
    // each category against the period before, with its last 12 months
    let (_, trend) = rp::category_months(c, today, 12, 1000)?;
    let mut keys: Vec<&String> = now.iter().map(|(k, _)| k).collect();
    for (k, _) in &before {
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let top = now.iter().map(|(_, v)| *v).fold(0.0, f64::max);
    let mut rows = String::new();
    for k in keys {
        let v = now.iter().find(|(x, _)| x == k).map_or(0.0, |(_, v)| *v);
        let b = before.iter().find(|(x, _)| x == k).map_or(0.0, |(_, v)| *v);
        let (d, class) = change(v, b);
        let name = rp::label(Some(k));
        let spark = trend
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| chart::spark(v))
            .unwrap_or_default();
        rows += &format!(
            "<tr><td><a href='/tx?category={}&from={from}&to={to}'>{}</a><span class=track style='display:block;\
             margin-top:6px'><i style='display:block;height:6px;border-radius:0 3px 3px 0;background:var(--bar);\
             width:{:.1}%'></i></span></td><td class=n>{}<span class='sub {class}'>{}</span></td><td class=n>{}</td>\
             <td>{spark}</td></tr>",
            esc(k),
            esc(&name),
            if top > 0.0 {
                100.0 * v.max(0.0) / top
            } else {
                0.0
            },
            esc(&money(Some(v), false)),
            esc(&d),
            esc(&money(Some(b), false))
        );
    }
    let payees: Vec<chart::Bar> = rp::top_payees(c, &from, &to, 10)?
        .into_iter()
        .map(|(name, words, v, n)| chart::Bar {
            label: name,
            value: v,
            mark: None,
            href: Some(format!(
                "/tx?q={}&from={from}&to={to}",
                words.replace(' ', "+")
            )),
            note: Some(format!("{n} charge{}", if n == 1 { "" } else { "s" })),
        })
        .collect();
    let mut largest: Vec<rp::Tx> = rp::transactions(
        c,
        &Filter {
            since: Some(from.clone()),
            until: Some(to.clone()),
            out: Some(true),
            limit: 100_000,
            ..Filter::default()
        },
    )?
    .into_iter()
    .filter(|t| rp::is_spending(t.category.as_deref(), t.detail.as_deref()))
    .collect();
    largest.sort_by(|a, b| b.amount.total_cmp(&a.amount));
    largest.truncate(10);
    let body = format!(
        "<form method=get action='/spending' class=panel data-autoapply><div class=row><label>Period<select name=period>{options}\
         </select></label><button>Show</button></div></form>\
         <section class=panel><h2>By category</h2><div class=wrap><table><tr><th>Category</th><th class=n>Spent</th>\
         <th class=n>{}</th><th>The last 12 months</th></tr>{rows}</table></div></section>\
         <div class=two><section class=panel><h2>Top merchants</h2>{}</section>\
         <section class=panel><h2>Largest charges</h2>{}</section></div>",
        esc(&p.before),
        chart::bars(&payees, None),
        tx_table(c, &largest, today, false)
    );
    Ok(page("/spending", "girfan · spending", &head, &body, ""))
}

pub fn merchants_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
    flash: &str,
) -> rusqlite::Result<String> {
    let months: usize = match param(q, "months") {
        "3" => 3,
        "24" => 24,
        _ => 12,
    };
    let text = param(q, "q").to_lowercase();
    let (_, all) = rp::payees(c, today, months)?;
    let total: f64 = all.iter().map(|p| p.spent).sum();
    let shown: Vec<&rp::Payee> = all
        .iter()
        .filter(|p| text.is_empty() || p.name.to_lowercase().contains(&text))
        .take(300)
        .collect();
    let rules = category::rules(c)?;
    let sel = |on: bool| if on { " selected" } else { "" };
    let periods: String = [
        (3, "Last 3 months"),
        (12, "Last 12 months"),
        (24, "Last 24 months"),
    ]
    .iter()
    .map(|(m, n)| format!("<option value={m}{}>{n}</option>", sel(*m == months)))
    .collect();
    let head = format!(
        "<h1>Merchants</h1><p class=lead>{} payee{} took {} in the last {months} months. Choose a payee's category, \
         and every transaction of it takes that category, earlier and later.</p>",
        all.len(),
        if all.len() == 1 { "" } else { "s" },
        esc(&money(Some(total), false))
    );
    let mut rows = String::new();
    for p in &shown {
        let rule = rules.get(&p.words);
        let mut options = format!(
            "<option value=''{}>{}</option>",
            sel(rule.is_none()),
            esc(&match (rule, &p.category) {
                (None, Some(k)) => format!("As found: {}", rp::label(Some(k))),
                (None, None) => "As found: none".to_string(),
                (Some(_), _) => "As found in the files".to_string(),
            })
        );
        for (k, l) in category::choices() {
            options += &format!(
                "<option value='{k}'{}>{}</option>",
                sel(rule.is_some_and(|r| r == k)),
                esc(&l)
            );
        }
        rows += &format!(
            "<tr><td><a href='/tx?q={}'>{}</a><span class=sub>{} charge{}, the last on {}{}</span></td><td class=spk>{}</td>\
             <td class=n>{}<span class=sub>{} each</span></td><td><select name='c:{}' aria-label='Category of {}'>\
             {options}</select>{}</td></tr>",
            esc(&p.words.replace(' ', "+")),
            esc(&p.name),
            p.charges,
            if p.charges == 1 { "" } else { "s" },
            esc(&day(&p.last, today)),
            if rp::is_walmart(&p.name) {
                "; <a href='/walmart'>what you bought</a>"
            } else {
                ""
            },
            chart::spark(&p.monthly),
            esc(&money(Some(p.spent), false)),
            esc(&money(Some(p.spent / p.charges.max(1) as f64), false)),
            esc(&p.words),
            esc(&p.name),
            if rule.is_some() {
                "<span class=sub>Your choice</span>"
            } else {
                ""
            }
        );
    }
    let body = format!(
        "<form method=get action='/merchants' class=panel data-autoapply><div class=row><label>Period<select name=months>{periods}\
         </select></label><label>Name<input name=q value='{}' placeholder='Optional'></label><button>Show</button></div>\
         </form><form method=post action='/merchants' class=panel data-autosave><input type=hidden name=back value='{}'>\
         <div class=wrap><table><tr><th>Payee</th><th class=spk>By month</th><th class=n>Spent</th><th>Category</th></tr>{rows}\
         </table></div><div class=savebar><button class=save>Save categories</button><span class=mut>{} shown{}</span></div></form>",
        esc(param(q, "q")),
        esc(&format!(
            "months={months}&q={}",
            param(q, "q").replace(' ', "+")
        )),
        shown.len(),
        if all.len() > shown.len() && text.is_empty() {
            format!(", the {} that took most", shown.len())
        } else {
            String::new()
        }
    );
    Ok(page(
        "/merchants",
        "girfan · merchants",
        &head,
        &body,
        flash,
    ))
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
        // what they cost each month by category, and what comes in the next 30 days
        let mut cats: Vec<(String, f64)> = vec![];
        for r in &active {
            let k = r.category.clone().unwrap_or_else(|| "Uncategorized".into());
            match cats.iter_mut().find(|(n, _)| *n == k) {
                Some((_, v)) => *v += r.yearly / 12.0,
                None => cats.push((k, r.yearly / 12.0)),
            }
        }
        cats.sort_by(|a, b| b.1.total_cmp(&a.1));
        let bars: Vec<chart::Bar> = cats
            .into_iter()
            .map(|(n, v)| chart::Bar {
                label: n,
                value: v,
                mark: None,
                href: None,
                note: Some(format!("{} a year", money(Some(v * 12.0), false))),
            })
            .collect();
        let mut soon: Vec<&&rp::Recurring> = active
            .iter()
            .filter(|r| r.next >= today && r.next <= today + Duration::days(30))
            .collect();
        soon.sort_by_key(|r| r.next);
        let due: f64 = soon.iter().map(|r| r.amount).sum();
        let list: String = soon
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
        let mut changed: Vec<&&rp::Recurring> = active.iter().filter(|r| r.was.is_some()).collect();
        changed.sort_by_key(|r| std::cmp::Reverse(r.changed));
        let prices = if changed.is_empty() {
            "<p class=mut>No charge changed its price in the last year. Bills that vary, such as power, \
             are not counted."
                .to_string()
        } else {
            let rows: String = changed
                .iter()
                .map(|r| {
                    let was = r.was.unwrap_or(r.amount);
                    let year = (r.amount - was) * r.yearly / r.amount.max(0.01);
                    format!(
                        "<tr><td>{}<span class=sub>since {}</span></td><td class=n>{}<span class=sub>was {}</span></td>\
                         <td class=n><span class={}>{}</span><span class=sub>a year</span></td></tr>",
                        link(r),
                        esc(&r.changed.map(|d| day(&d.to_string(), today)).unwrap_or_default()),
                        esc(&money(Some(r.amount), false)),
                        esc(&money(Some(was), false)),
                        if year > 0.0 { "warn" } else { "in" },
                        esc(&money(Some(year), true))
                    )
                })
                .collect();
            format!(
                "<table><tr><th>Charge</th><th class=n>Now</th><th class=n>Change</th></tr>{rows}</table>"
            )
        };
        b += &format!(
            "<div class=two><div><section class=panel><h2>Each month, by category</h2>{}</section>\
             <section class=panel><h2>Price changes</h2>{prices}</section></div>\
             <section class=panel><h2>The next 30 days</h2><p class=mut>{} charge{} due, {} in all.</p>{}<table>{list}\
             </table></section></div>",
            chart::bars(&bars, None),
            soon.len(),
            if soon.len() == 1 { "" } else { "s" },
            esc(&money(Some(due), false)),
            chart::timeline(
                today,
                today + Duration::days(30),
                &soon
                    .iter()
                    .map(|r| (r.next, r.name.clone(), r.amount))
                    .collect::<Vec<_>>()
            )
        );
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
