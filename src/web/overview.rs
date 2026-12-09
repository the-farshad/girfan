//! The overview: figures, alerts and charts of the last months.

use super::*;

/// The charts of the overview: money in and out, this month's pace, categories over time,
/// this month's categories against the months before, top merchants, and each day.
pub(super) fn overview_charts(c: &Connection, today: NaiveDate) -> rusqlite::Result<String> {
    let mut b = String::new();
    let this_key = today.format("%Y-%m").to_string();
    let this_name = month_name(&this_key, "%B");

    // money in and out, from the first month with either
    let flow = rp::cash_flow(c, today, 12)?;
    let first = first_month(flow.len(), |i| flow[i].1 != 0.0 || flow[i].2 != 0.0);
    let flow = &flow[first..];
    let keys: Vec<String> = flow.iter().map(|f| f.0.clone()).collect();
    let came: Vec<f64> = flow.iter().map(|f| f.1).collect();
    let went: Vec<f64> = flow.iter().map(|f| f.2).collect();

    // this month so far against last month
    let (now, last) = rp::pace(c, today)?;
    let before_name = month_name(
        &today
            .with_day(1)
            .and_then(|d| d.checked_sub_months(chrono::Months::new(1)))
            .map(|d| d.format("%Y-%m").to_string())
            .unwrap_or_default(),
        "%B",
    );
    let so_far = now.last().copied().unwrap_or(0.0);
    let then = last
        .get(now.len().saturating_sub(1))
        .or(last.last())
        .copied()
        .unwrap_or(0.0);
    let pace_note = format!(
        "{} spent by {}; {} by the same day of {}.",
        money(Some(so_far), false),
        today.format("%b %-d"),
        money(Some(then), false),
        before_name
    );
    let ends = last.len().max(1) - 1;
    b += &format!(
        "<div class='two even'><section class=panel><h2>Money in and out</h2>{}</section>\
         <section class=panel><h2>{this_name} so far</h2><p class=mut>{}</p>{}</section></div>",
        chart::in_out(&month_labels(&keys), &came, &went, "Left over", 220),
        esc(&pace_note),
        chart::lines(
            &[
                chart::Series {
                    name: this_name.clone(),
                    values: now
                },
                chart::Series {
                    name: before_name,
                    values: last
                }
            ],
            &[
                (0, "1".into()),
                (14, "15".into()),
                (ends, (ends + 1).to_string())
            ],
            180
        )
    );

    // categories over the months
    let (ckeys, cats) = rp::category_months(c, today, 12, 6)?;
    let first = first_month(ckeys.len(), |i| cats.iter().any(|(_, v)| v[i] > 0.0));
    let series: Vec<chart::Series> = cats
        .iter()
        .map(|(n, v)| chart::Series {
            name: n.clone(),
            values: v[first..].to_vec(),
        })
        .collect();
    b += &format!(
        "<section class=panel><h2>Spending by category</h2>{}</section>",
        chart::stacked(&month_labels(&ckeys[first..]), &series, 240)
    );

    // this month's categories against the three months before
    let before: Vec<String> = rp::month_keys(today, 4)[..3].to_vec();
    let mut usual: std::collections::HashMap<String, f64> = Default::default();
    for m in &before {
        for (k, v) in rp::categories(c, m)? {
            *usual.entry(k).or_insert(0.0) += v / 3.0;
        }
    }
    let rows: Vec<chart::Bar> = rp::categories(c, &this_key)?
        .into_iter()
        .take(10)
        .map(|(k, v)| chart::Bar {
            href: Some(format!(
                "/tx?category={}&days=31",
                k.to_uppercase().replace(' ', "_")
            )),
            mark: usual.get(&k).copied(),
            note: usual.get(&k).map(|u| {
                if v > *u * 1.25 && v - u > 20.0 {
                    format!("{} above usual", money(Some(v - u), false))
                } else {
                    format!("usual {}", money(Some(*u), false))
                }
            }),
            label: k,
            value: v,
        })
        .collect();
    let since = (today - Duration::days(90)).to_string();
    let payees: Vec<chart::Bar> = rp::top_payees(c, &since, &today.to_string(), 10)?
        .into_iter()
        .map(|(name, words, v, n)| chart::Bar {
            label: name,
            value: v,
            mark: None,
            href: Some(format!("/tx?q={}&days=90", words.replace(' ', "+"))),
            note: Some(format!("{n} charge{}", if n == 1 { "" } else { "s" })),
        })
        .collect();
    b += &format!(
        "<div class=two><section class=panel><h2>{this_name} by category</h2>{}</section>\
         <section class=panel><h2>Top merchants</h2><p class=mut>The last 90 days.</p>{}</section></div>",
        chart::bars(&rows, Some("The average of the three months before")),
        chart::bars(&payees, None)
    );

    // each day of the last six months
    let start = today - Duration::days(7 * 26 - 1);
    let days = rp::daily(c, &start.to_string())?;
    b += &format!(
        "<section class=panel><h2>Spending each day</h2><p class=mut>The last six months; point at a day to see \
         what it spent.</p>{}</section>",
        chart::calendar(&days, start, today)
    );
    Ok(b)
}

pub fn dashboard(c: &Connection, today: NaiveDate, flash: &str) -> rusqlite::Result<String> {
    let (accounts, assets, debts) = rp::balances(c)?;
    let months = rp::months(c, today, 12)?;
    let (this, before) = (&months[months.len() - 1], &months[months.len() - 2]);
    let regular: Vec<rp::Recurring> = rp::recurring(c, today)?
        .into_iter()
        .filter(|r| r.active)
        .collect();
    let newest: Option<String> =
        c.query_row("SELECT MAX(date) FROM transactions", [], |r| r.get(0))?;
    let mut head = format!(
        "<h1>Overview</h1><p class=lead>{}{}</p><div class=figs>",
        today.format("%A, %B %-d"),
        newest
            .map(|d| format!(". The newest transaction is from {}.", day(&d, today)))
            .unwrap_or_else(|| ".".into())
    );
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
            "<div class=fig><span>Income in {}</span><b>{}</b><small>{}: {}</small></div>\
             <div class=fig><span>Left over in {}</span><b>{}</b><small>{}: {}</small></div>",
            month_name(&this.0, "%B"),
            esc(&money(Some(came), false)),
            month_name(&before.0, "%B"),
            esc(&money(Some(came_before), false)),
            month_name(&this.0, "%B"),
            esc(&money(Some(came - this.1), false)),
            month_name(&before.0, "%B"),
            esc(&money(Some(came_before - before.1), false))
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
    b += &overview_charts(c, today)?;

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
        tx_table(c, &recent, today, false)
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
