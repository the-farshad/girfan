//! Walmart order history, from the CSV files of Walmart's data export: one with a line per
//! order, one with a line per item. The card statements already hold what each order cost, so
//! orders are kept apart from the transactions, as the detail of what was bought, and nothing
//! here counts as spending a second time. Names, addresses, delivery notes, tracking numbers
//! and receipt barcodes are not read.

use crate::csv::{parse_amount, parse_date};
use crate::import::record;
use crate::store::Database;
use crate::util::digest;
use rusqlite::params;
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub enum Kind {
    Orders,
    Items,
}

fn col(header: &[String], name: &str) -> Option<usize> {
    header
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case(name))
}

/// Which Walmart file HEADER is the header of, if any.
pub fn kind(header: &[String]) -> Option<Kind> {
    let has = |n| col(header, n).is_some();
    match (has("order number"), has("product name"), has("order total")) {
        (true, true, _) => Some(Kind::Items),
        (true, false, true) => Some(Kind::Orders),
        _ => None,
    }
}

/// Imports a Walmart file whose header is ROWS[0], and returns the line to show. A later
/// export updates the orders and items an earlier one added.
pub fn import(
    db: &mut Database,
    file: &str,
    kind: Kind,
    rows: &[Vec<String>],
) -> Result<String, String> {
    let head = &rows[0];
    let get = |r: &Vec<String>, name: &str| {
        col(head, name)
            .and_then(|i| r.get(i))
            .map(|c| c.trim().trim_matches('\'').to_string())
            .filter(|c| !c.is_empty())
    };
    let money =
        |r: &Vec<String>, name: &str| get(r, name).and_then(|c| parse_amount(&c)).unwrap_or(0.0);
    let lines: Vec<(&Vec<String>, String, String)> = rows[1..]
        .iter()
        .filter_map(|r| {
            let order = get(r, "order number")?;
            let date = parse_date(&get(r, "order date")?)?;
            Some((r, order, date))
        })
        .collect();
    if lines.is_empty() {
        return Err(format!("{file}: no Walmart orders found"));
    }
    db.write(|c| {
        let e = |e: rusqlite::Error| e.to_string();
        let mut added = 0;
        // the same item twice in one order is two lines
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (r, order, date) in &lines {
            match kind {
                Kind::Orders => {
                    let fees = money(r, "delivery charges")
                        + money(r, "3 hours or less fee")
                        + money(r, "bag fee")
                        - money(r, "returned 3 hours or less fee").abs();
                    added += c
                        .execute("INSERT OR IGNORE INTO orders (order_id) VALUES (?1)", [order])
                        .map_err(e)?;
                    c.execute(
                        "UPDATE orders SET date = ?2, type = ?3, status = ?4, store = ?5, fulfillment = ?6, subtotal = ?7, \
                         savings = ?8, fees = ?9, tax = ?10, tip = ?11, refund = ?12, total = ?13, payment = ?14 \
                         WHERE order_id = ?1",
                        params![
                            order,
                            date,
                            get(r, "order type"),
                            get(r, "order status"),
                            get(r, "store"),
                            get(r, "fulfillment"),
                            money(r, "subtotal"),
                            money(r, "savings").abs(),
                            fees,
                            money(r, "tax"),
                            money(r, "tip"),
                            money(r, "refund").abs(),
                            money(r, "order total"),
                            get(r, "payment method")
                        ],
                    )
                    .map_err(e)?;
                }
                Kind::Items => {
                    let item = get(r, "walmart item id")
                        .or_else(|| get(r, "product name"))
                        .unwrap_or_default();
                    let same = format!("{order}|{item}");
                    let n = seen.entry(same.clone()).or_insert(0);
                    *n += 1;
                    let key = digest(&format!("{same}|{}", *n - 1), 20);
                    let quantity = get(r, "quantity")
                        .and_then(|q| parse_amount(&q))
                        .unwrap_or(1.0);
                    let price = match money(r, "price") {
                        0.0 => money(r, "price each") * quantity,
                        p => p,
                    };
                    added += c
                        .execute(
                            "INSERT OR IGNORE INTO order_items (item_key, order_id) VALUES (?1, ?2)",
                            params![key, order],
                        )
                        .map_err(e)?;
                    c.execute(
                        "UPDATE order_items SET date = ?2, name = ?3, quantity = ?4, price = ?5, savings = ?6, \
                         category = ?7, budget = ?8, status = ?9 WHERE item_key = ?1",
                        params![
                            key,
                            date,
                            get(r, "product name"),
                            quantity,
                            price,
                            money(r, "savings").abs(),
                            get(r, "category"),
                            get(r, "budget category"),
                            get(r, "delivery status")
                        ],
                    )
                    .map_err(e)?;
                }
            }
        }
        let dates: Vec<&str> = lines.iter().map(|(_, _, d)| d.as_str()).collect();
        let (what, format) = match kind {
            Kind::Orders => ("orders", "Walmart orders"),
            Kind::Items => ("items", "Walmart items"),
        };
        record(c, file, "Walmart", format, &dates, added)?;
        Ok(format!(
            "Walmart: {added} new of {} {what} in {file}",
            lines.len()
        ))
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::import::{Outcome, Target, statement};
    use crate::store::Secrets;
    use crate::store::tests::TempDir;

    pub const ORDERS: &str = "Order Number,Order Date,Order Type,Data,Items,Subtotal (Before Savings),Savings,Promo Code Amount,\
        Subtotal,Delivery Charges,3 Hours or Less Fee,Returned 3 Hours or Less Fee,Bag Fee,Tax,Tip,Refund,Donations,\
        Other Adjustments,Other Adjustments Amount,Order Total,Payment Method,Payment Split,Payment Messages,Seller(s),\
        Fulfillment,Delivered Date,Ship To,Delivery Instructions,Receipt Barcode,Order Status,Late Delivery,Store,\
        Return Window,Items Not Fulfilled\n\
        2000001,11/02/2026,Delivery,,3,30.00,2.00,0,28.00,6.95,0,0,0,1.50,5.00,0,0,,0,41.45,Card ending in 0000,,,Walmart,\
        Delivery,11/02/2026,SOMEONE,LEAVE AT DOOR,000,Delivered,,Store 0,,\n";
    pub const ITEMS: &str = "Order Number,Order Date,Product Name,Quantity,Price,Delivery Status,Product Link,Price Each,\
        Was Price,Savings,Price per Unit,Category,Note,Returnable,Walmart Item ID,Budget Category\n\
        2000001,11/02/2026,Milk 1 gal,2,7.00,Delivered,https://example.com/1,3.50,,0,,Food,,No,111,Groceries\n\
        2000001,11/02/2026,Paper towels,1,12.00,Delivered,https://example.com/2,12.00,14.00,2.00,,Household,,Yes,222,Household\n\
        2000001,11/02/2026,Batteries,1,9.00,Canceled,https://example.com/3,9.00,,0,,Electronics,,Yes,333,Household\n";

    #[test]
    fn the_newer_orders_file() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let orders = "Order Number,Order Date,Items,Address Recipient,Shipping Address,Delivery Instructions,\
            Payment Method,Payment Messages,Payment Split,Subtotal (Before Savings),Savings,Promo Code Amount,Subtotal,\
            Delivery Charges,3 Hours or Less Fee,Returned 3 Hours or Less Fee,Bag Fee,Tax,Tip,Refund,Donations,\
            Other Adjustments,Order Total,Seller(s),Fulfillment,Delivered Date,Tracking Numbers,Receipt Barcode URL,\
            Order Type,Order Status,Late Delivery,Store,Return Window,Items Not Fulfilled\n\
            3000001,\"Dec 06, 2026\",4,SOMEONE,1 MAIN ST,LEAVE AT DOOR,Card ending in 0000,,Card ending in 0000: $21.50,\
            0,0,,21.50,0,,0,0,0,,,,,21.50,,IN_STORE,,TRACK000,https://example.com/barcode,IN_STORE,In store,,Store 0,,\n";
        match statement(
            &mut db,
            "orders.csv",
            orders.as_bytes(),
            &Target::Auto,
            None,
        )
        .unwrap()
        {
            Outcome::Done(m) => assert_eq!(m, "Walmart: 1 new of 1 orders in orders.csv"),
            Outcome::Setup => panic!("Walmart files need no setup"),
        }
        let (date, total, store): (String, f64, String) = db
            .conn
            .query_row("SELECT date, total, store FROM orders", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!(
            (date.as_str(), total, store.as_str()),
            ("2026-12-06", 21.5, "Store 0")
        );
        let kept: String = db
            .conn
            .query_row("SELECT * FROM orders", [], |r| {
                (0..14)
                    .map(|i| {
                        r.get::<_, Option<rusqlite::types::Value>>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .collect()
            })
            .unwrap();
        assert!(
            !kept.contains("MAIN ST")
                && !kept.contains("SOMEONE")
                && !kept.contains("TRACK")
                && !kept.contains("barcode")
        );
    }

    #[test]
    fn orders_and_items_are_kept_apart_and_updated() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let run = |db: &mut Database, file: &str, text: &str| match statement(
            db,
            file,
            text.as_bytes(),
            &Target::Auto,
            None,
        )
        .unwrap()
        {
            Outcome::Done(m) => m,
            Outcome::Setup => panic!("Walmart files need no setup"),
        };
        assert_eq!(
            run(&mut db, "orders.csv", ORDERS),
            "Walmart: 1 new of 1 orders in orders.csv"
        );
        assert_eq!(
            run(&mut db, "items.csv", ITEMS),
            "Walmart: 3 new of 3 items in items.csv"
        );
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let spent: f64 = crate::report::walmart_by(&db.conn, "category", "2026-01-01", 20)
            .unwrap()
            .iter()
            .map(|r| r.2)
            .sum();
        assert_eq!(spent, 19.0); // the canceled batteries left out
        let html = crate::web::walmart_page(&db.conn, today).unwrap();
        assert!(
            html.contains("Paper towels")
                && html.contains("$41.45")
                && html.contains("Card ending in 0000")
        );
        assert!(!html.contains("LEAVE AT DOOR") && !html.contains("SOMEONE"));
        // a later export: nothing new, but the canceled item is delivered after all
        assert_eq!(
            run(
                &mut db,
                "items2.csv",
                &ITEMS.replace("Canceled", "Delivered")
            ),
            "Walmart: 0 new of 3 items in items2.csv"
        );
        let one = |sql: &str| -> f64 { db.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(one("SELECT fees FROM orders"), 6.95);
        assert_eq!(
            one("SELECT COUNT(*) FROM order_items WHERE status = 'Delivered'"),
            3.0
        );
        assert_eq!(one("SELECT COUNT(*) FROM transactions"), 0.0); // no spending added
        let stored: String = db
            .conn
            .query_row("SELECT group_concat(name, '|') FROM order_items", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(!stored.contains("example.com"));
    }
}
