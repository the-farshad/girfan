//! The Walmart pages: what was bought, where and when, what each thing cost over time, and the
//! card charge that paid for each order. Every item, category, store and order links to its
//! own view.

use super::*;
use rp::Shop;

/// The periods the Walmart page can show, in months; 0 is all of them.
const PERIODS: &[(usize, &str)] = &[(12, "12 months"), (24, "2 years"), (0, "All")];

/// The address of the Walmart page for SHOP over MONTHS.
fn walmart_link(shop: &Shop, months: usize) -> String {
    let mut q = vec![];
    if let Some(v) = &shop.category {
        q.push(format!("category={}", encode(v)));
    }
    if let Some(v) = &shop.store {
        q.push(format!("store={}", encode(v)));
    }
    if months != 12 {
        q.push(format!("months={months}"));
    }
    if q.is_empty() {
        "/walmart".into()
    } else {
        format!("/walmart?{}", q.join("&"))
    }
}

fn item_link(name: &str) -> String {
    format!("/walmart/item?name={}", encode(name))
}

fn order_link(id: &str) -> String {
    format!("/walmart/order?id={}", encode(id))
}

/// "3" or "1.5" things.
fn count(q: f64) -> String {
    if (q - q.round()).abs() < 0.005 {
        format!("{q:.0}")
    } else {
        format!("{q:.2}")
    }
}

/// A figure's note on how NOW compares with BEFORE: "up $12.00 (8%) on WHEN", colored.
fn compared(now: f64, before: f64, when: &str) -> String {
    if before <= 0.005 {
        return format!("<small>nothing in {}</small>", esc(when));
    }
    let (text, class) = change(now, before);
    format!(
        "<small><span class='delta {class}'>{}</span> on {}</small>",
        esc(&text),
        esc(when)
    )
}

/// The day MONTHS months before TODAY (the day after, so the period is MONTHS long).
fn months_before(today: NaiveDate, months: usize) -> NaiveDate {
    today
        .checked_sub_months(chrono::Months::new(months as u32))
        .map_or(today, |d| d + Duration::days(1))
}

/// Spending each month as columns, with the same month a year before marked when there is one.
fn months_chart(
    c: &Connection,
    today: NaiveDate,
    n: usize,
    shop: &Shop,
    name: &str,
) -> rusqlite::Result<String> {
    // the months shown, after the 12 a year before them
    let all = rp::walmart_months(c, today, n + 12, shop)?;
    let spent: Vec<f64> = all.iter().map(|m| m.1).collect();
    let now = &all[12..];
    let first = first_month(now.len(), |i| now[i].1 > 0.0);
    let now = &now[first..];
    let past = &spent[first..first + now.len()];
    let keys: Vec<String> = now.iter().map(|m| m.0.clone()).collect();
    let values: Vec<f64> = now.iter().map(|m| m.1).collect();
    let before = past
        .iter()
        .any(|v| *v > 0.0)
        .then_some(("The same month a year before", past));
    Ok(chart::columns_vs(
        &month_labels(&keys),
        &values,
        name,
        before,
        200,
    ))
}

/// The rows of a table that link to an item's page.
fn item_rows(rows: &[(String, f64, f64)]) -> String {
    rows.iter()
        .map(|(k, q, v)| {
            format!(
                "<tr class=go><td><a class=open href='{}'>{}</a></td><td class=n>{}</td><td class=n>{}</td></tr>",
                esc(&item_link(k)),
                esc(k),
                count(*q),
                esc(&money(Some(*v), false))
            )
        })
        .collect()
}

/// Orders as a table whose rows open each order.
fn order_table(orders: &[rp::Order], today: NaiveDate) -> String {
    let rows: String = orders
        .iter()
        .map(|o| {
            format!(
                "<tr class=go><td class=date>{}</td><td><a class=open href='{}'>{}</a><span class=sub>{}</span></td>\
                 <td class=n>{}</td><td class=n>{}</td><td class=mut>{}</td></tr>",
                esc(&day(&o.date, today)),
                esc(&order_link(&o.id)),
                esc(&capitalized(
                    &o.kind
                        .as_deref()
                        .unwrap_or("Order")
                        .replace('_', " ")
                        .to_lowercase()
                )),
                esc(&o.store),
                o.items,
                esc(&money(o.total, false)),
                esc(o.status.as_deref().unwrap_or(""))
            )
        })
        .collect();
    format!(
        "<div class=wrap><table><tr><th>Date</th><th>Order</th><th class=n>Items</th><th class=n>Total</th>\
         <th>Status</th></tr>{rows}</table></div>"
    )
}

pub(crate) fn walmart_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
    flash: &str,
) -> rusqlite::Result<String> {
    let some = |k: &str| Some(param(q, k).trim().to_string()).filter(|v| !v.is_empty());
    let shop = Shop {
        category: some("category"),
        store: some("store"),
        item: None,
    };
    let first: Option<String> = c.query_row("SELECT MIN(date) FROM orders", [], |r| r.get(0))?;
    let Some(first) = first.and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()) else {
        let body = "<section class='panel empty'><h2>No Walmart orders yet</h2><p>Import the file Walmart lets you \
                    download for each order (xlsx), or the order and item files of Walmart's data export, and this page \
                    shows what you bought, where, and how prices changed. You can choose all the files at once.</p>\
                    <a class=button href='/import'>Import files</a></section>";
        return Ok(page(
            "/walmart",
            "girfan · walmart",
            "<h1>Walmart</h1>",
            body,
            flash,
        ));
    };
    let asked = param(q, "months").parse::<usize>().unwrap_or(12);
    let months = PERIODS.iter().find(|p| p.0 == asked).map_or(12, |p| p.0);
    // all of it: from the month of the first order
    let n = match months {
        0 => ((today.year() - first.year()) * 12 + today.month() as i32 - first.month() as i32 + 1)
            .clamp(1, 120) as usize,
        m => m,
    };
    let since = months_before(today, n).to_string();
    let before = months_before(today, 2 * n).to_string();
    let when = match months {
        12 => "the 12 months before".to_string(),
        0 => "the time before".to_string(),
        m => format!("the {m} months before"),
    };
    let now = rp::walmart_spent(c, &shop, &since, "")?;
    let was = rp::walmart_spent(c, &shop, &before, &since)?;
    let (index, overall) = rp::walmart_index(c, today, n, &shop)?;
    let period = match months {
        0 => format!("since {}", first.format("%B %Y")),
        12 => "last 12 months".into(),
        m => format!("last {} years", m / 12),
    };
    let title = shop
        .category
        .as_deref()
        .or(shop.store.as_deref())
        .unwrap_or("Walmart");
    let mut figs = format!(
        "<div class=fig><span>Spent, {period}</span><b>{}</b>{}</div>\
         <div class=fig><span>Orders</span><b>{}</b><small>{} thing{} bought</small></div>",
        esc(&money(Some(now.spent), false)),
        if months == 0 {
            String::new()
        } else {
            compared(now.spent, was.spent, &when)
        },
        now.orders,
        count(now.bought),
        if (now.bought - 1.0).abs() < 0.005 {
            ""
        } else {
            "s"
        }
    );
    figs += &format!(
        "<div class=fig><span>Saved</span><b>{}</b><small>{}</small></div>",
        esc(&money(Some(now.savings), false)),
        if shop.some_items() {
            "on these items".to_string()
        } else {
            format!(
                "fees {}, tips {}",
                money(Some(now.fees), false),
                money(Some(now.tips), false)
            )
        }
    );
    if let Some(p) = overall {
        figs += &format!(
            "<div class=fig><span>Prices you paid</span><b>{}</b><small>for things bought again, against their \
             first price</small></div>",
            esc(&chart::percent(p))
        );
    }
    // the filters: the period, and the category or store shown
    let periods: String = PERIODS
        .iter()
        .map(|(m, name)| {
            format!(
                "<a class='chip{}' href='{}'>{name}</a>",
                if *m == months { " on" } else { "" },
                esc(&walmart_link(&shop, *m))
            )
        })
        .collect();
    let mut chips = String::new();
    for (what, value, without) in [
        (
            "Category",
            &shop.category,
            Shop {
                category: None,
                ..shop.clone()
            },
        ),
        (
            "Store",
            &shop.store,
            Shop {
                store: None,
                ..shop.clone()
            },
        ),
    ] {
        if let Some(v) = value {
            chips += &format!(
                "<a class='chip on' href='{}' title='Show all of Walmart'>{what}: {} <span aria-hidden=true>×</span></a>",
                esc(&walmart_link(&without, months)),
                esc(v)
            );
        }
    }
    let lead = if shop == Shop::default() {
        "What you bought at Walmart. Your card statements already hold these orders, so nothing here counts as \
         spending twice; canceled and returned items are left out."
            .to_string()
    } else {
        format!(
            "Your Walmart purchases {}. <a href='{}'>All of Walmart</a>",
            match (&shop.category, &shop.store) {
                (Some(_), Some(s)) => format!("in this category at {}", esc(s)),
                (Some(_), None) => "in this category".into(),
                _ => "at this store".into(),
            },
            esc(&walmart_link(&Shop::default(), months))
        )
    };
    let head = format!(
        "<h1>{}</h1><p class=lead>{lead}</p><div class=figs>{figs}</div>",
        esc(title)
    );
    let mut b = format!("<div class=filters>{periods}{chips}</div>");
    b += &format!(
        "<section class=panel><h2>Spent each month</h2><p class=mut>{}</p>{}</section>",
        if shop.some_items() {
            "What these items cost, without tax."
        } else {
            "Order totals, with tax and fees; the mark on each month is the same month a year before."
        },
        months_chart(c, today, n, &shop, "Spent")?
    );
    // over the months by category, or within a category by item
    let by = if shop.category.is_some() {
        "name"
    } else {
        "category"
    };
    let (keys, groups) = rp::walmart_by_month(c, today, n, 6, by, &shop)?;
    let start = first_month(keys.len(), |i| groups.iter().any(|(_, v)| v[i] > 0.0));
    let series: Vec<chart::Series> = groups
        .iter()
        .map(|(name, v)| chart::Series {
            name: name.clone(),
            values: v[start..].to_vec(),
        })
        .collect();
    b += &format!(
        "<section class=panel><h2>{} over the months</h2>{}</section>",
        if by == "name" {
            "By item"
        } else {
            "By category"
        },
        chart::stacked(&month_labels(&keys[start..]), &series, 220)
    );
    // shares, and the top items
    let shares: Vec<chart::Bar> = rp::walmart_by(c, by, &shop, &since, 12)?
        .into_iter()
        .map(|(k, n, v)| chart::Bar {
            href: Some(if by == "name" {
                item_link(&k)
            } else {
                walmart_link(
                    &Shop {
                        category: Some(k.clone()),
                        ..shop.clone()
                    },
                    months,
                )
            }),
            label: k,
            value: v,
            mark: None,
            note: Some(format!("{} bought", count(n))),
        })
        .collect();
    let top = rp::walmart_by(c, "name", &shop, &since, 12)?;
    b += &format!(
        "<div class=two><section class=panel><h2>{}</h2><p class=mut>Items, without tax, {period}; open one to see \
         it alone.</p>{}</section><section class=panel><h2>Top items</h2><div class=wrap><table><tr><th>Item</th>\
         <th class=n>Bought</th><th class=n>Spent</th></tr>{}</table></div></section></div>",
        if by == "name" {
            "Where the money went"
        } else {
            "By category"
        },
        chart::donut(&shares, "items"),
        item_rows(&top)
    );
    // stores, when there is more than one to choose from
    let stores = rp::walmart_stores(c, &since)?;
    if shop.store.is_none() && stores.len() > 1 {
        let bars: Vec<chart::Bar> = stores
            .iter()
            .map(|(s, n, v)| chart::Bar {
                label: s.clone(),
                value: *v,
                mark: None,
                href: Some(walmart_link(
                    &Shop {
                        store: Some(s.clone()),
                        ..shop.clone()
                    },
                    months,
                )),
                note: Some(format!("{n} order{}", if *n == 1 { "" } else { "s" })),
            })
            .collect();
        b += &format!(
            "<section class=panel><h2>Where</h2><p class=mut>Order totals by store, {period}; \"Online\" is an order \
             without one.</p>{}</section>",
            chart::bars(&bars, None)
        );
    }
    // what prices did
    let keys = rp::month_keys(today, n);
    let mut points = vec![];
    for (k, v) in keys.iter().zip(&index) {
        let Some(v) = v else { continue };
        let Ok(d) = NaiveDate::parse_from_str(&format!("{k}-15"), "%Y-%m-%d") else {
            continue;
        };
        points.push(chart::Point {
            date: d,
            value: *v,
            tip: format!(
                "{}: {} {} than the first price",
                month_name(k, "%B %Y"),
                chart::percent(v.abs()).trim_start_matches('+'),
                if *v < 0.0 { "less" } else { "more" }
            ),
        });
    }
    let index_chart = if points.len() >= 2 {
        let from =
            NaiveDate::parse_from_str(&format!("{}-01", keys[0]), "%Y-%m-%d").unwrap_or(today);
        points.insert(
            0,
            chart::Point {
                date: from,
                value: 0.0,
                tip: "The first price of each item".into(),
            },
        );
        format!(
            "<p class=mut>Each month, what things you had bought before cost against the first price you paid for them \
             {period}: above 0, they cost more.</p>{}",
            chart::dated(
                &points,
                from,
                today,
                false,
                chart::percent,
                "Price change",
                180
            )
        )
    } else {
        String::new()
    };
    let mut prices = String::new();
    for p in rp::walmart_prices(c, &shop, &since)?.iter().take(20) {
        let (d, class) = change(p.last, p.first);
        prices += &format!(
            "<tr class=go><td><a class=open href='{}'>{}</a><span class=sub>bought on {} days</span></td>\
             <td class=spk>{}</td><td class=n>{}<span class=sub>{}</span></td><td class=n>{}<span class=sub>{}</span></td>\
             <td class='n {class}'>{}</td></tr>",
            esc(&item_link(&p.name)),
            esc(&p.name),
            p.times,
            chart::spark_span(&p.history),
            esc(&money(Some(p.first), false)),
            esc(&day(&p.first_date, today)),
            esc(&money(Some(p.last), false)),
            esc(&day(&p.last_date, today)),
            esc(&d)
        );
    }
    let prices = if prices.is_empty() {
        format!("<p class=mut>Nothing bought again at another price, {period}.</p>")
    } else {
        format!(
            "<div class=wrap><table><tr><th>Item</th><th class=spk>Its price</th><th class=n>First</th><th class=n>Latest</th>\
             <th class=n>Change</th></tr>{prices}</table></div>"
        )
    };
    b += &format!(
        "<section class=panel><h2>Prices you paid</h2>{index_chart}<h3>Things whose price changed</h3>\
         <p class=mut>The price is for one; the largest change first.</p>{prices}</section>"
    );
    if shop == Shop::default() {
        b += &facts_and_missed(c, today, &since, &period)?;
    }
    let orders = rp::walmart_orders(c, &shop, 15)?;
    let span = if months == 12 {
        String::new()
    } else {
        format!("?months={months}")
    };
    b += &format!(
        "<section class=panel><h2>Latest orders</h2>{}<p class=mut>Download the orders, {period}, with the columns \
         Walmart Invoice Exporter uses: <a href='/walmart/orders.csv{span}'>orders (CSV)</a>, \
         <a href='/walmart/items.csv{span}'>their items (CSV)</a>.</p></section>",
        order_table(&orders, today)
    );
    Ok(page(
        "/walmart",
        &format!("girfan · {}", title.to_lowercase()),
        &head,
        &b,
        flash,
    ))
}

/// What stands out among the orders since SINCE, and the items not had as ordered.
fn facts_and_missed(
    c: &Connection,
    today: NaiveDate,
    since: &str,
    period: &str,
) -> rusqlite::Result<String> {
    let f = rp::walmart_facts(c, since)?;
    if f.orders == 0 {
        return Ok(String::new());
    }
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let mut facts = format!(
        "<tr><td>An order, on average</td><td class=n>{}<span class=sub>{:.1} things</span></td></tr>",
        esc(&money(Some(f.average), false)),
        f.items_each
    );
    if let Some((id, date, total)) = &f.biggest {
        facts += &format!(
            "<tr><td>The biggest order</td><td class=n><a href='{}'>{}</a><span class=sub>{}</span></td></tr>",
            esc(&order_link(id)),
            esc(&money(Some(*total), false)),
            esc(&day(date, today))
        );
    }
    if let Some((d, n)) = f.busiest {
        facts += &format!(
            "<tr><td>The day you order most</td><td class=n>{}<span class=sub>{n} of {} orders</span></td></tr>",
            DAYS[d as usize % 7],
            f.orders
        );
    }
    if let Some((name, n)) = &f.most {
        facts += &format!(
            "<tr><td>Bought most often</td><td class=n><a href='{}'>{}</a><span class=sub>in {n} orders</span></td></tr>",
            esc(&item_link(name)),
            esc(name)
        );
    }
    let (by, latest) = rp::walmart_missed(c, since, 12)?;
    let missed = if by.is_empty() {
        format!("<p class=mut>Every item came as ordered, {period}.</p>")
    } else {
        let kinds: String = by
            .iter()
            .map(|(status, n, cost)| {
                format!(
                    "<tr><td>{}</td><td class=n>{n}</td><td class=n>{}</td></tr>",
                    esc(status),
                    esc(&money(Some(*cost), false))
                )
            })
            .collect();
        let items: String = latest
            .iter()
            .map(|m| {
                format!(
                    "<tr class=go><td class=date>{}</td><td><a class=open href='{}'>{}</a><span class=sub>{}</span></td>\
                     <td class=n>{}</td></tr>",
                    esc(&day(&m.date, today)),
                    esc(&order_link(&m.order)),
                    esc(&m.name),
                    esc(&m.status),
                    esc(&money(Some(m.price), false))
                )
            })
            .collect();
        format!(
            "<table><tr><th>As it ended</th><th class=n>Items</th><th class=n>Their price</th></tr>{kinds}</table>\
             <h3>The latest</h3><div class=wrap><table>{items}</table></div>"
        )
    };
    Ok(format!(
        "<div class=two><section class=panel><h2>At a glance</h2><p class=mut>The orders {period}.</p>\
         <table>{facts}</table></section><section class=panel><h2>Not as ordered</h2><p class=mut>Items canceled, \
         returned, refunded, unavailable or substituted, {period}.</p>{missed}</section></div>"
    ))
}

/// Walmart's orders (WHAT "orders") or their items ("items") of the period Q asks for, as a CSV
/// file with the columns of Walmart Invoice Exporter's export, which girfan reads back.
pub(crate) fn walmart_csv(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
    what: &str,
) -> rusqlite::Result<String> {
    let months = param(q, "months").parse::<usize>().unwrap_or(12);
    let since = if months == 0 {
        String::new()
    } else {
        months_before(today, months).to_string()
    };
    // a cell as CSV, kept from being read as a formula by a spreadsheet
    let cell = |s: &str| {
        let s = if s.starts_with(['=', '+', '-', '@']) {
            format!("'{s}")
        } else {
            s.to_string()
        };
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    };
    let amount = |v: Option<f64>| v.map(|v| format!("{v:.2}")).unwrap_or_default();
    let mut out = String::new();
    if what == "orders" {
        out += "Order Number,Order Date,Order Type,Subtotal,Savings,Delivery Charges,Tax,Tip,Refund,Order Total,\
                Payment Method,Payment Split,Fulfillment,Order Status,Store\n";
        let mut st = c.prepare(
            "SELECT order_id, date, type, subtotal, savings, fees, tax, tip, refund, total, payment, split, \
             fulfillment, status, store FROM orders WHERE date >= ?1 ORDER BY date, order_id",
        )?;
        let mut rows = st.query([&since])?;
        while let Some(r) = rows.next()? {
            let text = |i: usize| -> rusqlite::Result<String> {
                Ok(cell(&r.get::<_, Option<String>>(i)?.unwrap_or_default()))
            };
            let num = |i: usize| -> rusqlite::Result<String> { Ok(amount(r.get(i)?)) };
            out += &[
                text(0)?,
                text(1)?,
                text(2)?,
                num(3)?,
                num(4)?,
                num(5)?,
                num(6)?,
                num(7)?,
                num(8)?,
                num(9)?,
                text(10)?,
                text(11)?,
                text(12)?,
                text(13)?,
                text(14)?,
            ]
            .join(",");
            out += "\n";
        }
    } else {
        out += "Order Number,Order Date,Product Name,Quantity,Price,Delivery Status,Category,Savings\n";
        let mut st = c.prepare(
            "SELECT order_id, date, name, quantity, price, status, category, savings FROM order_items \
             WHERE date >= ?1 ORDER BY date, order_id, rowid",
        )?;
        let mut rows = st.query([&since])?;
        while let Some(r) = rows.next()? {
            let text = |i: usize| -> rusqlite::Result<String> {
                Ok(cell(&r.get::<_, Option<String>>(i)?.unwrap_or_default()))
            };
            let quantity: Option<f64> = r.get(3)?;
            out += &[
                text(0)?,
                text(1)?,
                text(2)?,
                quantity.map(count).unwrap_or_default(),
                amount(r.get(4)?),
                text(5)?,
                text(6)?,
                amount(r.get(7)?),
            ]
            .join(",");
            out += "\n";
        }
    }
    Ok(out)
}

/// The page of one item: its price each time it was bought, and what it cost each month.
pub(crate) fn walmart_item_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
    flash: &str,
) -> rusqlite::Result<Option<String>> {
    let name = param(q, "name");
    let buys = rp::walmart_purchases(c, name)?;
    let (Some(first), Some(last)) = (buys.first(), buys.last()) else {
        return Ok(None);
    };
    let category = buys
        .iter()
        .rev()
        .find_map(|b| b.category.clone())
        .unwrap_or_else(|| "Other".into());
    let shop = Shop {
        item: Some(name.to_string()),
        ..Shop::default()
    };
    let since = months_before(today, 12).to_string();
    let now = rp::walmart_spent(c, &shop, &since, "")?;
    let was = rp::walmart_spent(c, &shop, &months_before(today, 24).to_string(), &since)?;
    let low = buys.iter().map(|b| b.each).fold(f64::MAX, f64::min);
    let high = buys.iter().map(|b| b.each).fold(0.0, f64::max);
    let days = {
        let mut d: Vec<&str> = buys.iter().map(|b| b.date.as_str()).collect();
        d.dedup();
        d.len()
    };
    let price_note = if days > 1 {
        let (text, class) = change(last.each, first.each);
        format!(
            "<small><span class='delta {class}'>{}</span> since {}</small>",
            esc(&text),
            esc(&day(&first.date, today))
        )
    } else {
        "<small>bought on one day</small>".into()
    };
    let head = format!(
        "<h1>{}</h1><p class=lead>In <a href='{}'>{}</a> at Walmart; bought on {days} day{} from {} to {}.</p>\
         <div class=figs><div class=fig><span>Price for one now</span><b>{}</b>{price_note}</div>\
         <div class=fig><span>Lowest price</span><b>{}</b><small>highest {}</small></div>\
         <div class=fig><span>Spent, last 12 months</span><b>{}</b>{}</div>\
         <div class=fig><span>Bought, last 12 months</span><b>{}</b><small>in {} order{}</small></div></div>",
        esc(name),
        esc(&walmart_link(
            &Shop {
                category: Some(category.clone()),
                ..Shop::default()
            },
            12
        )),
        esc(&category),
        if days == 1 { "" } else { "s" },
        esc(&day(&first.date, today)),
        esc(&day(&last.date, today)),
        esc(&money(Some(last.each), false)),
        esc(&money(Some(low), false)),
        esc(&money(Some(high), false)),
        esc(&money(Some(now.spent), false)),
        compared(now.spent, was.spent, "the 12 months before"),
        count(now.bought),
        now.orders,
        if now.orders == 1 { "" } else { "s" }
    );
    let date = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap_or(today);
    let points: Vec<chart::Point> = buys
        .iter()
        .map(|b| chart::Point {
            date: date(&b.date),
            value: b.each,
            tip: format!(
                "{}: {} for one, {} bought",
                date(&b.date).format("%b %-d, %Y"),
                money(Some(b.each), false),
                count(b.quantity)
            ),
        })
        .collect();
    let mut b = format!(
        "<section class=panel><h2>Price for one</h2><p class=mut>Each time you bought it; the price holds until the \
         next time.</p>{}</section>",
        chart::dated(
            &points,
            date(&first.date),
            date(&last.date),
            true,
            chart::dollars,
            "Price for one",
            200
        )
    );
    b += &format!(
        "<section class=panel><h2>Spent each month</h2><p class=mut>Without tax; the mark on each month is the same \
         month a year before.</p>{}</section>",
        months_chart(c, today, 12, &shop, "Spent")?
    );
    let mut rows = String::new();
    for (i, p) in buys.iter().enumerate().rev() {
        let step = match i.checked_sub(1).map(|j| &buys[j]) {
            Some(prev) if (p.each - prev.each).abs() >= 0.005 => {
                let (text, class) = change(p.each, prev.each);
                format!("<span class='delta {class}'>{}</span>", esc(&text))
            }
            _ => String::new(),
        };
        rows += &format!(
            "<tr class=go><td class=date>{}</td><td><a class=open href='{}'>Order {}</a></td><td class=n>{}</td>\
             <td class=n>{}</td><td class=n>{}</td><td class=n>{step}</td></tr>",
            esc(&day(&p.date, today)),
            esc(&order_link(&p.order)),
            esc(&p.order),
            count(p.quantity),
            esc(&money(Some(p.each), false)),
            esc(&money(Some(p.price), false))
        );
    }
    b += &format!(
        "<section class=panel><h2>Each time you bought it</h2><div class=wrap><table><tr><th>Date</th><th>Order</th>\
         <th class=n>Bought</th><th class=n>For one</th><th class=n>Paid</th><th class=n>Price change</th></tr>{rows}\
         </table></div></section>"
    );
    b += &category_form(c, name, &category)?;
    Ok(Some(page(
        "/walmart",
        &format!("girfan · {}", name.to_lowercase()),
        &head,
        &b,
        flash,
    )))
}

/// The form that chooses the category of the item NAME, now shown in CATEGORY.
fn category_form(c: &Connection, name: &str, category: &str) -> rusqlite::Result<String> {
    let (chosen, source) = crate::walmart::item_category(c, name)?;
    let found = source
        .clone()
        .or_else(|| crate::walmart::guess(name).map(String::from));
    let how = match (&chosen, &source, &found) {
        (Some(_), _, _) => format!("You chose {category} for it."),
        (None, Some(k), _) => format!("Walmart's file puts it in {k}."),
        (None, None, Some(k)) => format!("girfan put it in {k} by the words in its name."),
        (None, None, None) => "Its name tells no category, so it is in Other.".into(),
    };
    let sel = |on: bool| if on { " selected" } else { "" };
    let mut options = format!(
        "<option value=''{}>As found: {}</option>",
        sel(chosen.is_none()),
        esc(found.as_deref().unwrap_or("Other"))
    );
    for k in crate::walmart::CATEGORIES {
        options += &format!(
            "<option{}>{}</option>",
            sel(chosen.as_deref() == Some(*k)),
            esc(k)
        );
    }
    Ok(format!(
        "<form method=post action='/walmart/item' class=panel data-autosave><h2>Category</h2><p class=mut>{} The category you \
         choose holds for every purchase of it, earlier and later.</p><input type=hidden name=name value='{}'>\
         <div class=row><label>Category<select name=category>{options}</select></label>\
         <button class=save>Save category</button></div></form>",
        esc(&how),
        esc(name)
    ))
}

/// The page of one order: its items, what its total is made of, and the charge that paid it.
pub(crate) fn walmart_order_page(
    c: &Connection,
    today: NaiveDate,
    q: &[(String, String)],
) -> rusqlite::Result<Option<String>> {
    // an order, or the one a card charge paid for
    let id = match param(q, "id") {
        "" => {
            let amount = param(q, "amount").parse().unwrap_or(0.0);
            match rp::walmart_order_paid(c, param(q, "paid"), amount)? {
                Some(id) => id,
                None => return Ok(None),
            }
        }
        id => id.to_string(),
    };
    let Some(d) = rp::walmart_order(c, &id)? else {
        return Ok(None);
    };
    let o = &d.order;
    let paid = match o.total {
        Some(t) if t > 0.0 => rp::walmart_charges(c, &o.date, t, o.split.as_deref())?,
        _ => vec![],
    };
    let kind = capitalized(
        &o.kind
            .as_deref()
            .unwrap_or("Order")
            .replace('_', " ")
            .to_lowercase(),
    );
    let see = |p: &rp::Paid| {
        format!(
            "<a href='/tx?from={}&amp;to={}&amp;min={:.2}&amp;max={:.2}'>see the charge</a>",
            esc(&p.date),
            esc(&p.date),
            p.amount,
            p.amount
        )
    };
    let charge = match paid.as_slice() {
        [] => "<div class=fig><span>Charged</span><b>Not found</b><small>in your statements so far</small></div>"
            .into(),
        [p] => format!(
            "<div class=fig><span>Charged</span><b>{}</b><small>{}, {}</small></div>",
            esc(&day(&p.date, today)),
            esc(&p.account),
            see(p)
        ),
        // paid in parts: each card's part
        parts => format!(
            "<div class=fig><span>Charged</span><b>In {} parts</b><small>{}</small></div>",
            parts.len(),
            parts
                .iter()
                .map(|p| format!(
                    "{} on {}, {}, {}",
                    esc(&money(Some(p.amount), false)),
                    esc(&day(&p.date, today)),
                    esc(&p.account),
                    see(p)
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    };
    let head = format!(
        "<h1>Walmart order of {}</h1><p class=lead>{} at <a href='{}'>{}</a>; order {}{}.</p><div class=figs>\
         <div class=fig><span>Total</span><b>{}</b><small>{} item{}</small></div>\
         <div class=fig><span>Saved</span><b>{}</b><small>tax {}</small></div>{charge}</div>\
         <p class=actions><button class='quiet print' type=button data-print>Print receipt</button></p>",
        esc(&day(&o.date, today)),
        esc(&kind),
        esc(&walmart_link(
            &Shop {
                store: Some(o.store.clone()),
                ..Shop::default()
            },
            12
        )),
        esc(&o.store),
        esc(&o.id),
        o.payment
            .as_deref()
            .map(|p| format!(", paid with {}", esc(&p.replace(" || ", " and "))))
            .unwrap_or_default(),
        esc(&money(o.total, false)),
        o.items,
        if o.items == 1 { "" } else { "s" },
        esc(&money(Some(d.savings), false)),
        esc(&money(Some(d.tax), false))
    );
    let mut rows = String::new();
    for i in &d.lines {
        let gone = i.status.as_deref().is_some_and(|s| {
            let s = s.to_lowercase();
            s.contains("cancel") || s.contains("return") || s.contains("refund")
        });
        rows += &format!(
            "<tr class=go><td><a class=open href='{}'>{}</a><span class=sub><a href='{}'>{}</a>{}</span></td>\
             <td class=n>{}</td><td class=n>{}</td><td class='n in'>{}</td></tr>",
            esc(&item_link(&i.name)),
            esc(&i.name),
            esc(&walmart_link(
                &Shop {
                    category: Some(i.category.clone()),
                    ..Shop::default()
                },
                12
            )),
            esc(&i.category),
            if gone {
                format!(
                    ", {}",
                    esc(&i.status.clone().unwrap_or_default().to_lowercase())
                )
            } else {
                String::new()
            },
            count(i.quantity),
            esc(&money(Some(i.price), false)),
            if i.savings > 0.005 {
                esc(&format!("saved {}", money(Some(i.savings), false)))
            } else {
                String::new()
            }
        );
    }
    let items = if rows.is_empty() {
        "<p class=mut>No items: import the items file of Walmart's data export to see them.</p>"
            .to_string()
    } else {
        format!(
            "<div class=wrap><table><tr><th>Item</th><th class=n>Bought</th><th class=n>Price</th><th class=n></th></tr>\
             {rows}</table></div>"
        )
    };
    let mut sum = String::new();
    for (what, v, minus) in [
        ("Items", d.subtotal + d.savings, false),
        ("Savings", d.savings, true),
        ("Fees", d.fees, false),
        ("Tax", d.tax, false),
        ("Tip", d.tip, false),
        ("Refund", d.refund, true),
    ] {
        if v.abs() > 0.005 {
            sum += &format!(
                "<tr><td>{what}</td><td class='n{}'>{}</td></tr>",
                if minus { " in" } else { "" },
                esc(&money(Some(if minus { -v } else { v }), false))
            );
        }
    }
    sum += &format!(
        "<tr class=total><td>Total</td><td class=n>{}</td></tr>",
        esc(&money(o.total, false))
    );
    let parts = o
        .total
        .map_or(0, |t| rp::order_parts(t, o.split.as_deref()).len());
    let paid_text = if paid.is_empty() {
        "<p class=mut>girfan looks for a Walmart charge of the same amount from 3 days before the order to \
         10 days after it, and found none in your statements.</p>"
            .to_string()
    } else {
        let each: String = paid
            .iter()
            .map(|p| {
                format!(
                    "<p>{} was charged {} on {}, which is this order: {}, {}.</p>",
                    esc(&p.account),
                    esc(&money(Some(p.amount), false)),
                    esc(&day(&p.date, today)),
                    if parts > 1 {
                        "the amount of its part"
                    } else {
                        "the same amount"
                    },
                    match (date_of(&p.date) - date_of(&o.date)).num_days() {
                        0 => "the same day".to_string(),
                        1 => "a day later".to_string(),
                        n if n > 1 => format!("{n} days later"),
                        n => format!("{} days before", -n),
                    }
                )
            })
            .collect();
        if parts > paid.len() {
            format!(
                "{each}<p class=mut>It was paid in {parts} parts; the others were not charged to an account girfan \
                 has statements of.</p>"
            )
        } else {
            each
        }
    };
    let b = format!(
        "<div class=two><section class=panel><h2>Items</h2>{items}</section><div class=stack>\
         <section class=panel><h2>The total</h2><table class=sum>{sum}</table></section>\
         <section class=panel><h2>The card charge</h2>{paid_text}</section></div></div>\
         <p><a href='/walmart'>All Walmart orders</a></p>"
    );
    Ok(Some(page(
        "/walmart",
        "girfan · walmart order",
        &head,
        &b,
        "",
    )))
}

fn date_of(iso: &str) -> NaiveDate {
    NaiveDate::parse_from_str(iso, "%Y-%m-%d").unwrap_or_default()
}
