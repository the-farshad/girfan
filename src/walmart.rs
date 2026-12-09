//! Walmart order history, from the files of Walmart's data export (one with a line per order,
//! one with a line per item) and from the file Walmart lets you download for each order (its
//! items, then its details). The card statements already hold what each order cost, so orders
//! are kept apart from the transactions, as the detail of what was bought, and nothing here
//! counts as spending a second time. Names, addresses, delivery notes, tracking numbers and
//! receipt barcodes are not read.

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

/// Other names of the columns girfan reads: Walmart Invoice Exporter's combined workbook and
/// Quick Export say "Qty", "Item", "Status" and "Driver Tip".
const SAME: &[(&str, &str)] = &[
    ("quantity", "qty"),
    ("product name", "item"),
    ("delivery status", "status"),
    ("order status", "status"),
    ("tip", "driver tip"),
];

fn col(header: &[String], name: &str) -> Option<usize> {
    let find = |n: &str| header.iter().position(|h| h.trim().eq_ignore_ascii_case(n));
    find(name).or_else(|| {
        SAME.iter()
            .find(|(k, _)| *k == name)
            .and_then(|(_, other)| find(other))
    })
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

/// The details of an order in its own file that girfan reads; others, such as the name of whom
/// it was for, are left out.
const DETAILS: &[&str] = &[
    "order number",
    "order date",
    "order type",
    "order status",
    "store",
    "fulfillment",
    "subtotal",
    "savings",
    "delivery charges",
    "3 hours or less fee",
    "returned 3 hours or less fee",
    "bag fee",
    "tax",
    "tip",
    "refund",
    "order total",
    "payment method",
    "payment split",
];

/// A Walmart order's own file, as Walmart lets you download each order: a line per item under
/// columns (Product Name, Quantity, Price …), then the order's details, a label and its value
/// on each line (Order Number, Order Date, Order Total …). Returned as the rows of an orders
/// file of that one order and of an items file of its items, which carry the order's number
/// and date. None for any other file.
pub fn order_file(rows: &[Vec<String>]) -> Option<(crate::csv::Rows, crate::csv::Rows)> {
    let h = crate::csv::header(rows)?;
    let head = &rows[h];
    if col(head, "product name").is_none() || col(head, "order number").is_some() {
        return None;
    }
    // a line of the details: a label girfan reads, its value, and nothing else
    let label = |r: &Vec<String>| {
        let known = r
            .first()
            .is_some_and(|l| DETAILS.iter().any(|d| l.trim().eq_ignore_ascii_case(d)));
        (known && r.iter().skip(2).all(|c| c.trim().is_empty())).then(|| r[0].trim().to_string())
    };
    let first = rows[h + 1..].iter().position(|r| label(r).is_some())? + h + 1;
    let (mut labels, mut values) = (vec![], vec![]);
    for r in &rows[first..] {
        if let Some(l) = label(r) {
            labels.push(l);
            values.push(r.get(1).map(|v| v.trim().to_string()).unwrap_or_default());
        }
    }
    let value = |name: &str| {
        labels
            .iter()
            .position(|l| l.eq_ignore_ascii_case(name))
            .map(|i| values[i].clone())
    };
    let (number, date) = (value("order number")?, value("order date")?);
    let mut items = vec![
        ["Order Number".to_string(), "Order Date".to_string()]
            .into_iter()
            .chain(head.iter().cloned())
            .collect::<Vec<_>>(),
    ];
    for r in &rows[h + 1..first] {
        items.push(
            [number.clone(), date.clone()]
                .into_iter()
                .chain(r.iter().cloned())
                .collect(),
        );
    }
    Some((vec![labels, values], items))
}

/// The lines of ROWS (a header, then lines) with an order number and a date, each with the
/// two, and why any other line was left out.
#[allow(clippy::type_complexity)]
fn dated(rows: &[Vec<String>]) -> (Vec<(&Vec<String>, String, String)>, Vec<String>) {
    let head = &rows[0];
    let get = |r: &Vec<String>, name: &str| cell(head, r, name);
    let mut skipped = vec![];
    let mut lines = vec![];
    for (n, r) in rows[1..].iter().enumerate() {
        let why = match (get(r, "order number"), get(r, "order date")) {
            (None, _) => "no order number".to_string(),
            (_, None) => "no order date".to_string(),
            (Some(order), Some(date)) => match parse_date(&date) {
                Some(d) => {
                    lines.push((r, order, d));
                    continue;
                }
                None => format!("a date girfan cannot read: {date}"),
            },
        };
        skipped.push(format!("line {}: {why}", n + 2));
    }
    (lines, skipped)
}

/// The cell of line R under the column NAME of HEAD, without the quote some exports put
/// before numbers; None when empty.
fn cell(head: &[String], r: &[String], name: &str) -> Option<String> {
    col(head, name)
        .and_then(|i| r.get(i))
        .map(|c| c.trim().trim_matches('\'').to_string())
        .filter(|c| !c.is_empty())
}

/// Imports a Walmart file (a SOURCE: CSV or spreadsheet) whose header is ROWS[0], and returns
/// the line to show. A later export updates the orders and items an earlier one added.
pub fn import(
    db: &mut Database,
    file: &str,
    source: &str,
    kind: Kind,
    rows: &[Vec<String>],
) -> Result<String, String> {
    let (lines, skipped) = dated(rows);
    if lines.is_empty() {
        return Err(format!("{file}: no Walmart orders found"));
    }
    let dates: Vec<&str> = lines.iter().map(|(_, _, d)| d.as_str()).collect();
    let mut check = crate::import::Check {
        format: match kind {
            Kind::Orders => format!("Walmart orders ({source}), known by its columns"),
            Kind::Items => format!("Walmart items ({source}), known by its columns"),
        },
        account: "Walmart's files need no account".into(),
        skipped_count: skipped.len(),
        skipped: skipped.into_iter().take(20).collect(),
        ..Default::default()
    };
    let mut ids = vec![];
    db.write(|c| {
        let added = put(c, kind, &rows[0], &lines, &mut check, &mut ids)?;
        let (what, format) = match kind {
            Kind::Orders => ("orders", "Walmart orders"),
            Kind::Items => ("items", "Walmart items"),
        };
        record(c, file, "Walmart", format, &dates, &ids, added, &check)?;
        Ok(check.message(&format!(
            "Walmart: {added} new of {} {what} in {file}",
            lines.len()
        )))
    })
}

/// Imports a Walmart order's own file (see order_file()), from the rows of its ORDER and of its
/// ITEMS: the items, and the order when no other file brought it in (Walmart's orders export
/// tells more of it, such as its store and savings, and is kept).
pub fn import_order(
    db: &mut Database,
    file: &str,
    source: &str,
    order: &[Vec<String>],
    items: &[Vec<String>],
) -> Result<String, String> {
    let (details, _) = dated(order);
    let Some((_, number, date)) = details.first() else {
        return Err(format!("{file}: the order's number or date cannot be read"));
    };
    let (lines, skipped) = dated(items);
    let mut check = crate::import::Check {
        format: format!("Walmart order with its items ({source}), known by its columns"),
        account: "Walmart's files need no account".into(),
        skipped_count: skipped.len(),
        skipped: skipped.into_iter().take(20).collect(),
        ..Default::default()
    };
    let total = cell(&order[0], &order[1], "order total").and_then(|t| parse_amount(&t));
    let mut ids = vec![format!("o:{number}")];
    db.write(|c| {
        let known = c
            .query_row("SELECT 1 FROM orders WHERE order_id = ?1", [number], |_| {
                Ok(())
            })
            .is_ok();
        let mut added = 0;
        if !known {
            added += put(
                c,
                Kind::Orders,
                &order[0],
                &details,
                &mut check,
                &mut vec![],
            )?;
        }
        added += put(c, Kind::Items, &items[0], &lines, &mut check, &mut ids)?;
        check.money_out = total.unwrap_or(check.money_out);
        record(
            c,
            file,
            "Walmart",
            "Walmart order",
            &[date.as_str()],
            &ids,
            added,
            &check,
        )?;
        Ok(check.message(&format!(
            "Walmart: {} new of {} items{} in {file}",
            added - usize::from(!known),
            lines.len(),
            if known { "" } else { ", and their order" }
        )))
    })
}

/// The orders of Walmart Invoice Exporter's JSON export (a list of orders, each with its items),
/// as the rows of an orders file and of an items file. None for any other text.
pub fn json(text: &str) -> Option<(crate::csv::Rows, crate::csv::Rows)> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if !t.starts_with('[') {
        return None;
    }
    let orders: Vec<serde_json::Value> = serde_json::from_str(t).ok()?;
    if orders.is_empty() || !orders.iter().all(|o| o.get("orderNumber").is_some()) {
        return None;
    }
    let text = |v: Option<&serde_json::Value>| match v {
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(serde_json::Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    // the columns of the CSV export, and the field each comes from
    const ORDER: &[(&str, &str)] = &[
        ("Order Number", "orderNumber"),
        ("Order Date", "orderDate"),
        ("Subtotal (Before Savings)", "subtotalBeforeSavings"),
        ("Savings", "savings"),
        ("Subtotal", "orderSubtotal"),
        ("Delivery Charges", "deliveryCharges"),
        ("3 Hours or Less Fee", "threeHoursOrLessFee"),
        (
            "Returned 3 Hours or Less Fee",
            "returnedThreeHoursOrLessFee",
        ),
        ("Bag Fee", "bagFee"),
        ("Tax", "tax"),
        ("Tip", "tip"),
        ("Refund", "refund"),
        ("Order Total", "orderTotal"),
        ("Payment Method", "paymentMethods"),
        ("Payment Split", "paymentSplit"),
        ("Fulfillment", "fulfillmentTypes"),
        ("Store", "storeName"),
    ];
    const ITEM: &[(&str, &str)] = &[
        ("Product Name", "productName"),
        ("Quantity", "quantity"),
        ("Price", "price"),
        ("Delivery Status", "deliveryStatus"),
        ("Price Each", "unitPrice"),
        ("Category", "category"),
        ("Walmart Item ID", "usItemId"),
        ("Budget Category", "budgetCategory"),
    ];
    let own =
        |names: &'static [(&'static str, &'static str)]| names.iter().map(|(h, _)| h.to_string());
    let mut order_rows = vec![
        own(ORDER)
            .chain(["Order Type".into(), "Order Status".into()])
            .collect::<Vec<_>>(),
    ];
    let mut item_rows = vec![
        ["Order Number".to_string(), "Order Date".to_string()]
            .into_iter()
            .chain(own(ITEM))
            .collect::<Vec<_>>(),
    ];
    for o in &orders {
        let field = |k: &str| text(o.get(k));
        let mut row: Vec<String> = ORDER.iter().map(|(_, k)| field(k)).collect();
        // what was paid with each card, when the order says it in parts
        if row[14].is_empty()
            && let Some(parts) = o.get("paymentMethodDetails").and_then(|d| d.as_array())
        {
            row[14] = parts
                .iter()
                .filter_map(|p| {
                    let amount = text(p.get("amount"));
                    let who = [text(p.get("brand")), text(p.get("ending"))].join(" ");
                    (!amount.is_empty()).then(|| format!("{}: {amount}", who.trim()))
                })
                .collect::<Vec<_>>()
                .join("; ");
        }
        row.push(
            if o.get("isInStore").and_then(|v| v.as_bool()) == Some(true) {
                "In-store".into()
            } else {
                field("orderType")
            },
        );
        row.push(match field("orderStatus") {
            s if s.is_empty()
                && o.get("noChargedItems").and_then(|v| v.as_bool()) == Some(true) =>
            {
                "Canceled".into()
            }
            s => s,
        });
        for item in o
            .get("items")
            .and_then(|i| i.as_array())
            .into_iter()
            .flatten()
        {
            item_rows.push(
                [field("orderNumber"), field("orderDate")]
                    .into_iter()
                    .chain(ITEM.iter().map(|(_, k)| text(item.get(k))))
                    .collect(),
            );
        }
        order_rows.push(row);
    }
    Some((order_rows, item_rows))
}

/// Imports Walmart Invoice Exporter's JSON export (see json()): its orders and their items.
pub fn import_json(
    db: &mut Database,
    file: &str,
    orders: &[Vec<String>],
    items: &[Vec<String>],
) -> Result<String, String> {
    let (lines, skipped) = dated(orders);
    if lines.is_empty() {
        return Err(format!("{file}: no Walmart orders found"));
    }
    let (item_lines, _) = dated(items);
    let dates: Vec<&str> = lines.iter().map(|(_, _, d)| d.as_str()).collect();
    let mut check = crate::import::Check {
        format: "Walmart orders with their items (JSON of Walmart Invoice Exporter), known by its fields".into(),
        account: "Walmart's files need no account".into(),
        skipped_count: skipped.len(),
        skipped: skipped.into_iter().take(20).collect(),
        ..Default::default()
    };
    let mut ids = vec![];
    db.write(|c| {
        let orders_added = put(c, Kind::Orders, &orders[0], &lines, &mut check, &mut ids)?;
        let total = check.money_out;
        let items_added = put(c, Kind::Items, &items[0], &item_lines, &mut check, &mut ids)?;
        check.money_out = total;
        record(
            c,
            file,
            "Walmart",
            "Walmart orders",
            &dates,
            &ids,
            orders_added + items_added,
            &check,
        )?;
        Ok(check.message(&format!(
            "Walmart: {orders_added} new of {} orders and {items_added} new of {} items in {file}",
            lines.len(),
            item_lines.len()
        )))
    })
}

/// Puts LINES (each with its order number and date) of a KIND of file whose header is HEAD
/// into the database: each order or item added or brought up to date, and its id kept in IDS,
/// with what it cost in CHECK. Says how many are new.
fn put(
    c: &rusqlite::Connection,
    kind: Kind,
    head: &[String],
    lines: &[(&Vec<String>, String, String)],
    check: &mut crate::import::Check,
    ids: &mut Vec<String>,
) -> Result<usize, String> {
    let get = |r: &Vec<String>, name: &str| cell(head, r, name);
    let money =
        |r: &Vec<String>, name: &str| get(r, name).and_then(|c| parse_amount(&c)).unwrap_or(0.0);
    let e = |e: rusqlite::Error| e.to_string();
    let mut added = 0;
    {
        // the same item twice in one order is two lines
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (r, order, date) in lines {
            match kind {
                Kind::Orders => {
                    let fees = money(r, "delivery charges")
                        + money(r, "3 hours or less fee")
                        + money(r, "bag fee")
                        - money(r, "returned 3 hours or less fee").abs();
                    added += c
                        .execute(
                            "INSERT OR IGNORE INTO orders (order_id) VALUES (?1)",
                            [order],
                        )
                        .map_err(e)?;
                    ids.push(format!("o:{order}"));
                    check.money_out += money(r, "order total");
                    c.execute(
                        "UPDATE orders SET date = ?2, type = ?3, status = ?4, store = ?5, fulfillment = ?6, subtotal = ?7, \
                         savings = ?8, fees = ?9, tax = ?10, tip = ?11, refund = ?12, total = ?13, payment = ?14, \
                         split = ?15 WHERE order_id = ?1",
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
                            get(r, "payment method"),
                            get(r, "payment split")
                        ],
                    )
                    .map_err(e)?;
                }
                Kind::Items => {
                    let name = get(r, "product name");
                    // a summary's item whose price is not known yet is left for the full export
                    if get(r, "price").is_none() && get(r, "price each").is_none() {
                        check.skipped_count += 1;
                        if check.skipped.len() < 20 {
                            check.skipped.push(format!(
                                "an item of order {order} without a price: the full export has it"
                            ));
                        }
                        continue;
                    }
                    let item = get(r, "walmart item id")
                        .or_else(|| name.clone())
                        .unwrap_or_default();
                    let same = format!("{order}|{item}");
                    let n = seen.entry(same.clone()).or_insert(0);
                    *n += 1;
                    let n = *n;
                    // the same line of the order from another export (which may not give the
                    // item's id) is the same item
                    let named = seen
                        .entry(format!(
                            "{order}|name|{}",
                            name.as_deref().unwrap_or_default()
                        ))
                        .or_insert(0);
                    *named += 1;
                    let before: Option<String> = c
                        .query_row(
                            "SELECT item_key FROM order_items WHERE order_id = ?1 AND name = ?2 \
                             ORDER BY rowid LIMIT 1 OFFSET ?3",
                            params![order, name, *named as i64 - 1],
                            |r| r.get(0),
                        )
                        .ok();
                    let key = before.unwrap_or_else(|| digest(&format!("{same}|{}", n - 1), 20));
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
                    ids.push(format!("i:{key}"));
                    check.money_out += price;
                    c.execute(
                        "UPDATE order_items SET date = ?2, name = ?3, quantity = ?4, price = ?5, savings = ?6, \
                         source_category = ?7, budget = ?8, status = ?9, \
                         category = COALESCE((SELECT category FROM item_categories WHERE name = ?3), ?7, ?10) \
                         WHERE item_key = ?1",
                        params![
                            key,
                            date,
                            name,
                            quantity,
                            price,
                            money(r, "savings").abs(),
                            get(r, "category"),
                            get(r, "budget category"),
                            get(r, "delivery status"),
                            guess(name.as_deref().unwrap_or_default())
                        ],
                    )
                    .map_err(e)?;
                }
            }
        }
    }
    Ok(added)
}

/// The categories an item can have.
pub const CATEGORIES: &[&str] = &[
    "Food",
    "Household",
    "Personal care",
    "Health",
    "Baby",
    "Pets",
    "Clothing",
    "Home",
    "Electronics",
    "Toys",
    "Sports and outdoors",
    "Auto",
    "Office and school",
    "Other",
];

/// Words in an item's name (whole words, in this order; a last word also as its plural) and the
/// category they tell. The first group with a match wins, so the groups whose words are found in
/// other names come later: "Strawberry Lip Balm" is personal care, and Food, whose words are
/// often flavors and scents, is near the end; brands come after what the name says the item is.
#[rustfmt::skip]
const GUESS: &[(&str, &[&str])] = &[
    ("Food", &[
        "hot dog", "corn dog", "baby carrot", "baby spinach", "baby back", "baby bella", "baby ruth",
        "pot pie", "pot roast", "kit kat", "goldfish crackers", "animal crackers", "gummy bear",
        "fruit snacks", "angel hair", "microwave popcorn", "cotton candy", "plant based",
        "vitamin d milk", "vitamin water", "sports drink", "party mix", "kettle cooked",
        "garden salad", "olive garden", "shelf stable", "planters",
    ]),
    ("Home", &["air conditioner", "water filter"]),
    ("Auto", &["car battery", "automotive battery", "car wash", "jumper cables", "motor oil"]),
    ("Pets", &[
        "dog", "cat", "puppy", "kitten", "pet", "kitty", "litter", "kibble", "purina", "pedigree",
        "friskies", "meow mix", "fancy feast", "iams", "blue buffalo", "milk bone", "greenies", "beneful",
        "ol' roy", "pure balance", "special kitty", "vibrant life", "fish food", "bird seed", "birdseed",
        "aquarium", "flea", "rawhide", "hamster", "guinea pig",
    ]),
    ("Baby", &[
        "baby wipes", "baby food", "baby formula", "breast pump", "infant", "newborn", "toddler", "diaper", "pacifier", "sippy", "teether", "teething",
        "onesie", "stroller", "crib", "car seat", "high chair", "similac", "enfamil", "gerber",
        "pampers", "huggies", "luvs", "parent's choice", "desitin", "pull ups", "training pants",
    ]),
    ("Health", &[
        "rx", "prescription", "pharmacy", "medicine", "medication", "pain relief", "pain reliever",
        "ibuprofen", "acetaminophen", "aspirin", "naproxen", "tylenol", "advil", "motrin", "aleve",
        "excedrin", "allergy", "antihistamine", "cetirizine", "loratadine", "fexofenadine",
        "diphenhydramine", "zyrtec", "claritin", "allegra", "benadryl", "flonase", "nasal spray",
        "cold & flu", "cough", "nyquil", "dayquil", "mucinex", "robitussin", "theraflu", "vicks",
        "decongestant", "sudafed", "lozenge", "antacid", "tums", "pepcid", "famotidine", "omeprazole",
        "prilosec", "nexium", "pepto", "imodium", "laxative", "miralax", "dulcolax", "stool softener",
        "metamucil", "multivitamin", "gummy vitamin", "vitamin gummies", "supplement", "melatonin",
        "fish oil", "emergen c", "caplet",
        "softgel", "bandage", "band aid", "first aid", "gauze", "medical tape", "thermometer",
        "pregnancy test", "condom", "contact lens", "saline", "eye drops", "reading glasses",
        "hydrocortisone", "neosporin", "antibiotic", "ointment", "heating pad", "ice pack",
        "blood pressure", "glucose", "test strip", "covid", "test kit", "epsom", "nicotine",
        "nicorette", "knee brace", "denture", "lice", "athlete's foot", "antifungal", "sleep aid",
        "zzzquil", "unisom",
    ]),
    ("Household", &["dish soap", "dishwashing", "dishwasher", "laundry", "detergent", "facial tissue"]),
    ("Personal care", &[
        "shampoo", "conditioner", "body wash", "shower gel", "soap", "toothpaste", "toothbrush",
        "floss", "mouthwash", "deodorant", "antiperspirant", "razor", "shaving", "shave", "lotion",
        "moisturizer", "sunscreen", "sunblock", "lip balm", "chapstick", "makeup", "mascara",
        "eyeliner", "lipstick", "lip gloss", "concealer", "nail polish", "cotton swab", "cotton ball",
        "q-tips", "tampon", "maxi pad", "panty liner", "feminine", "hair dryer", "hair spray",
        "hairspray", "hair gel", "hair color", "hair dye", "hair tie", "hair brush", "comb",
        "face wash", "facial", "body scrub", "cleanser", "skin care", "skincare", "serum", "perfume", "cologne",
        "body spray", "face mask", "sheet mask", "gillette", "colgate", "listerine", "oral b",
        "schick", "pantene", "tresemme", "herbal essences", "aveeno", "cetaphil", "cerave",
        "neutrogena", "olay", "nivea", "vaseline", "jergens", "old spice", "irish spring",
    ]),
    ("Household", &[
        "paper towel", "toilet paper", "bath tissue", "tissue", "kleenex", "napkin", "paper plate",
        "trash bag", "garbage bag", "kitchen bag", "storage bag", "sandwich bag", "freezer bag",
        "ziploc", "hefty", "aluminum foil", "foil", "plastic wrap", "cling wrap", "parchment",
        "wax paper", "fabric softener", "dryer sheet", "bleach", "stain remover", "oxiclean",
        "cleaner", "cleaning", "disinfecting", "disinfectant", "sanitizer", "lysol", "clorox",
        "windex", "pine-sol", "mr clean", "scrub", "scrubber", "sponge", "scouring", "dawn",
        "cascade", "tide", "gain", "downy", "purex", "air freshener", "febreze", "glade", "odor",
        "battery", "batteries", "duracell", "energizer", "light bulb", "led bulb", "lighter", "matches",
        "broom", "mop", "dustpan", "swiffer", "duster", "rubber gloves", "nitrile gloves",
        "disposable gloves", "wipes", "insect", "bug spray", "ant killer", "ant bait", "roach",
        "mouse trap", "mousetrap", "raid", "pest", "repellent", "fly trap", "water softener",
        "drain", "plunger", "toilet bowl",
    ]),
    ("Office and school", &[
        "printer paper", "copy paper", "construction paper", "notebook paper", "cardstock",
        "notebook", "composition book", "pen", "pencil", "marker", "highlighter", "crayon",
        "crayola", "glue", "glue stick", "scissors", "binder", "folder", "envelope", "stapler",
        "staples", "sticky notes", "post-it", "index cards", "eraser", "ruler", "calculator",
        "backpack", "pen+gear", "school supplies", "scotch tape", "packing tape", "planner",
        "sharpie", "dry erase", "whiteboard",
    ]),
    ("Electronics", &[
        "phone", "iphone", "smartphone", "phone case", "screen protector", "charger", "charging",
        "cable", "usb", "usb-c", "lightning", "hdmi", "headphones", "earbuds", "earphones", "airpods",
        "headset", "speaker", "bluetooth", "tv", "television", "roku", "fire stick", "chromecast",
        "laptop", "computer", "chromebook", "ipad", "monitor", "keyboard", "wireless mouse",
        "printer", "ink", "toner", "sd card", "memory card", "flash drive", "hard drive", "ssd",
        "router", "modem", "wifi", "onn", "power bank", "smart watch", "smartwatch", "fitbit",
        "video game", "playstation", "ps5", "ps4", "xbox", "nintendo", "gaming", "controller",
        "camera", "webcam", "alexa", "echo dot", "airtag", "surge protector", "power strip",
        "adapter", "sim card", "tracfone", "straight talk", "dvd", "blu-ray",
    ]),
    ("Toys", &[
        "toy", "lego", "doll", "barbie", "puzzle", "plush", "stuffed animal", "action figure",
        "board game", "card game", "game", "playset", "play set", "hot wheels", "matchbox", "nerf",
        "play-doh", "playdoh", "squishmallow", "teddy bear", "fidget", "slime", "rc car",
        "remote control car", "pokemon", "uno", "monopoly", "jenga", "kinetic sand",
        "building blocks", "fisher-price", "little tikes", "paw patrol",
    ]),
    ("Clothing", &[
        "shirt", "t-shirt", "tee", "blouse", "tank top", "polo", "pants", "jeans", "shorts",
        "leggings", "joggers", "sweatpants", "dress", "skirt", "sweater", "cardigan", "hoodie",
        "sweatshirt", "jacket", "coat", "vest", "socks", "sock", "underwear", "briefs", "boxers",
        "panties", "bra", "bralette", "pajama", "pajamas", "sleepwear", "robe", "shoe", "sneaker",
        "sandal", "flip flops", "boot", "slipper", "hat", "beanie", "gloves", "mittens", "scarf",
        "swimsuit", "swim trunks", "bikini", "belt", "george", "time and tru", "athletic works",
        "wonder nation", "no boundaries", "terra & sky", "hanes", "fruit of the loom", "gildan",
    ]),
    ("Auto", &[
        "oil filter", "car", "automotive", "vehicle", "windshield", "wiper", "tire",
        "antifreeze", "coolant", "fuel", "gas can", "transmission fluid", "brake", "spark plug",
        "headlight", "pennzoil", "mobil 1", "castrol", "valvoline", "rain-x", "armor all",
        "prestone", "super tech", "everstart",
    ]),
    ("Sports and outdoors", &[
        "bike", "bicycle", "helmet", "basketball", "football", "soccer", "baseball", "softball",
        "volleyball", "tennis", "golf", "pickleball", "yoga", "dumbbell", "kettlebell", "exercise",
        "fitness", "resistance band", "jump rope", "camping", "tent", "sleeping bag", "cooler",
        "lantern", "fishing", "tackle", "fishing line", "lure", "hunting", "ammo", "ammunition",
        "kayak", "paddle", "pool", "propane", "ozark trail", "coleman", "hiking", "sled",
        "skateboard", "scooter", "trampoline", "frisbee", "sports",
    ]),
    ("Home", &[
        "furniture", "chair", "dining table", "coffee table", "side table", "end table",
        "folding table", "tablecloth", "desk", "shelf", "shelves", "bookcase", "dresser",
        "nightstand", "cabinet", "storage bin", "bin", "basket", "hanger", "towel", "washcloth",
        "shower curtain", "bath mat", "rug", "mat", "sheet set", "sheets", "pillow", "pillowcase",
        "blanket", "comforter", "duvet", "quilt", "mattress", "curtain", "blinds", "lamp", "decor",
        "frame", "mirror", "vase", "candle", "wall art", "clock", "cookware", "frying pan",
        "skillet", "saucepan", "sheet pan", "baking pan", "baking sheet", "cake pan", "muffin pan",
        "knife", "knives", "cutlery", "flatware", "silverware", "utensil", "spatula", "whisk",
        "ladle", "tongs", "cutting board", "colander", "strainer", "measuring cup",
        "measuring spoons", "mixing bowl", "dinnerware", "dish set", "mug", "tumbler",
        "water bottle", "wine glass", "drinking glasses", "pitcher", "food storage",
        "storage container", "tupperware", "lunch box", "lunchbox", "coffee maker",
        "coffee machine", "air fryer", "blender", "toaster", "microwave oven", "instant pot",
        "slow cooker", "crock-pot", "electric kettle", "tea kettle", "mixer", "vacuum", "fan", "heater", "air purifier",
        "humidifier", "dehumidifier", "ironing board", "steam iron", "hammer",
        "screwdriver", "drill", "tool", "toolbox", "wrench", "pliers", "tape measure", "duct tape",
        "extension cord", "hook", "command strips", "screws", "paint", "paint brush", "caulk",
        "smoke detector", "padlock", "live plant", "indoor plant", "artificial plant", "houseplant",
        "potting soil", "soil", "mulch", "fertilizer", "gardening", "hose", "flower pot", "flowers", "bouquet", "gift bag", "gift wrap",
        "wrapping paper", "party supplies", "party favors", "balloon", "mainstays", "better homes",
        "hart", "holiday time", "hyde & eek",
    ]),
    ("Health", &["equate"]),
    ("Food", &[
        "milk", "cheese", "butter", "yogurt", "yoghurt", "cream cheese", "sour cream", "creamer",
        "half and half", "cottage cheese", "egg", "whipped", "ice cream", "mozzarella", "cheddar",
        "parmesan", "bread", "bagel", "bun", "tortilla", "muffin", "croissant", "donut", "doughnut",
        "cake", "cupcake", "cookie", "brownie", "pie", "roll", "biscuit", "pancake", "waffle",
        "rice", "pasta", "spaghetti", "noodle", "macaroni", "ramen", "cereal", "oatmeal", "oats",
        "granola", "flour", "cornmeal", "quinoa", "chicken", "beef", "pork", "bacon", "sausage",
        "ham", "turkey", "steak", "salmon", "tuna", "shrimp", "fish", "tilapia", "crab", "jerky",
        "pepperoni", "salami", "deli", "meatball", "meat", "ribs", "wings", "nugget", "patties",
        "fresh", "banana", "apple", "orange", "grape", "strawberry", "blueberry", "raspberry",
        "blackberry", "berry", "lemon", "lime", "avocado", "pineapple", "mango", "peach", "pear",
        "plum", "cherry", "watermelon", "melon", "cantaloupe", "kiwi", "fruit", "vegetable",
        "veggie", "potato", "tomato", "onion", "garlic", "pepper", "carrot", "celery", "broccoli",
        "cauliflower", "lettuce", "spinach", "kale", "cabbage", "cucumber", "zucchini", "squash",
        "corn", "peas", "bean", "mushroom", "salad", "cilantro", "parsley", "jalapeno", "ginger",
        "sugar", "salt", "spice", "seasoning", "cinnamon", "vanilla", "baking soda",
        "baking powder", "yeast", "sauce", "ketchup", "mustard", "mayonnaise", "mayo", "dressing",
        "salsa", "vinegar", "olive oil", "vegetable oil", "canola oil", "avocado oil",
        "coconut oil", "cooking spray", "soup", "broth", "peanut butter", "jelly", "jam", "honey",
        "syrup", "nutella", "hummus", "dip", "gravy", "marinara", "alfredo", "pesto", "pickle",
        "olives", "chili", "chips", "crackers", "pretzels", "popcorn", "nuts", "almond", "peanut",
        "cashew", "pistachio", "walnut", "pecan", "trail mix", "snack", "candy", "chocolate",
        "gum", "oreo", "doritos", "cheetos", "pringles", "lay's", "ritz", "cheez-it", "granola bar",
        "protein bar", "jell-o", "pudding", "gummy", "water", "sparkling", "soda", "juice",
        "lemonade", "coffee", "tea", "k-cup", "espresso", "latte", "drink", "beverage", "gatorade",
        "powerade", "energy drink", "red bull", "monster energy", "coca-cola", "coke", "pepsi",
        "sprite", "dr pepper", "mountain dew", "fanta", "beer", "wine", "seltzer", "kombucha",
        "smoothie", "frozen", "pizza", "burrito", "taco", "lasagna", "entree", "meal", "sandwich",
        "fries", "tater tots", "ice", "popsicle", "kraft", "oscar mayer", "tyson",
        "hormel", "campbell's", "kellogg's", "general mills", "quaker", "nabisco", "frito-lay",
        "hershey's", "reese's", "snickers", "skittles", "starburst", "twix", "lunchables",
        "velveeta", "jif", "skippy", "smucker's", "heinz", "hellmann's", "ragu", "prego",
        "barilla", "banquet", "stouffer's", "totino's", "digiorno", "eggo", "pop-tarts",
        "cheerios", "folgers", "maxwell house", "starbucks", "great value", "marketside",
        "freshness guaranteed", "sam's choice", "bettergoods", "organic", "half & half", "cream",
        "kefir", "ghee", "margarine", "feta", "brie", "gouda", "provolone", "ricotta", "swiss",
        "colby", "monterey jack", "naan", "pita", "brioche", "ciabatta", "baguette", "sourdough",
        "focaccia", "scone", "pastry", "pastries", "danish", "cheesecake", "tart", "loaf", "toast",
        "biscotti", "wafer", "croutons", "stuffing", "tofu", "tempeh", "lentil", "chickpea",
        "garbanzo", "hummus", "edamame", "seaweed", "sushi", "dumpling", "kimchi", "curry",
        "masala", "paneer", "tahini", "maple", "agave", "molasses", "cocoa", "sesame oil",
        "shortening", "raisin", "cranberry", "dates", "fig", "prune", "coconut", "papaya", "guava",
        "pomegranate", "clementine", "mandarin", "nectarine", "apricot", "plantain", "yam", "beet",
        "radish", "turnip", "asparagus", "artichoke", "eggplant", "okra", "leek", "scallion",
        "shallot", "chives", "basil", "mint", "dill", "rosemary", "thyme", "oregano", "cumin",
        "paprika", "turmeric", "arugula", "romaine", "spring mix", "coleslaw", "sprouts",
        "bok choy", "brussels", "applesauce", "fruit cup", "muesli", "bran", "flakes", "drink mix",
        "hot chocolate", "cider", "tonic", "ginger ale", "cola", "matcha", "chai", "decaf",
        "whiskey", "vodka", "tequila", "rum", "liquor", "fillet", "filet", "tenderloin", "loin",
        "chops", "roast", "rotisserie", "drumstick", "thighs", "breast", "lamb", "veal", "bison",
        "cod", "halibut", "catfish", "trout", "sardines", "anchovies", "lobster", "scallops",
        "clams", "mussels", "oysters", "calamari", "enchilada", "quesadilla", "tamale",
        "empanada", "pierogi", "wonton", "wrap", "panini", "sliders", "burger", "hamburger",
        "cheeseburger", "stew", "chowder", "bisque", "mashed", "hash browns", "tots", "nachos",
        "queso", "guacamole", "spread", "relish", "bbq", "barbecue", "teriyaki", "sriracha",
        "glaze", "marinade", "bouillon", "extract", "sprinkles", "frosting", "icing", "sweetener",
        "stevia", "splenda", "preserves", "marmalade", "crisps", "sunflower seeds",
        "pumpkin seeds", "chia", "flax", "mints", "lollipop", "licorice", "marshmallow", "caramel",
        "toffee", "fudge", "truffle", "jello",
    ]),
    // words that tell another category only when no word above tells the item is food
    ("Health", &[
        "vitamin", "probiotic", "collagen", "biotin", "zinc", "magnesium", "omega 3", "elderberry",
    ]),
    ("Baby", &["baby"]),
    ("Home", &[
        "pioneer woman", "way to celebrate", "christmas", "halloween", "easter", "valentine's",
        "ornament", "wreath", "decoration",
    ]),
];

/// GUESS as one pattern per group, over a name as `spaced()` gives it.
static GUESSES: std::sync::LazyLock<regex::RegexSet> = std::sync::LazyLock::new(|| {
    let group = |words: &[&str]| {
        let each: Vec<String> = words
            .iter()
            .map(|w| {
                let w = crate::category::spaced(w);
                let w = regex::escape(w.trim());
                match w.strip_suffix('y') {
                    Some(stem) => format!("{w}s?|{stem}ies"),
                    None => format!("{w}(?:s|es)?"),
                }
            })
            .collect();
        format!(" (?:{}) ", each.join("|"))
    };
    regex::RegexSet::new(GUESS.iter().map(|(_, words)| group(words))).expect("item words")
});

/// The category the words of an item's NAME tell, if any.
pub fn guess(name: &str) -> Option<&'static str> {
    let first = GUESSES
        .matches(&crate::category::spaced(name))
        .iter()
        .next()?;
    Some(GUESS[first].0)
}

/// The category an item NAME is shown with: the one you chose for it, else the one Walmart's file
/// gave, else the one its name tells.
fn shown(chosen: Option<String>, source: Option<String>, name: &str) -> Option<String> {
    chosen.or(source).or_else(|| guess(name).map(String::from))
}

/// The items whose category changes with your choices and girfan's words: (item key, category).
pub fn changes(c: &rusqlite::Connection) -> rusqlite::Result<Vec<(String, Option<String>)>> {
    let mut st = c.prepare(
        "SELECT i.item_key, COALESCE(i.name, ''), i.source_category, i.category, k.category \
         FROM order_items i LEFT JOIN item_categories k ON k.name = i.name",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut out = vec![];
    for row in rows {
        let (key, name, source, now, chosen) = row?;
        let want = shown(chosen, source, &name);
        if want != now {
            out.push((key, want));
        }
    }
    Ok(out)
}

/// Sets the category of every item as changes() says; returns how many changed.
pub fn apply(c: &rusqlite::Connection) -> rusqlite::Result<usize> {
    let changed = changes(c)?;
    let mut st = c.prepare("UPDATE order_items SET category = ?2 WHERE item_key = ?1")?;
    for (key, category) in &changed {
        st.execute(params![key, category])?;
    }
    Ok(changed.len())
}

/// Chooses CATEGORY for every purchase of the item NAME, earlier and later (None goes back to the
/// file's category or the guess); returns how many purchases changed.
pub fn choose(
    c: &rusqlite::Connection,
    name: &str,
    category: Option<&str>,
) -> rusqlite::Result<usize> {
    match category {
        Some(k) => c.execute(
            "INSERT OR REPLACE INTO item_categories (name, category) VALUES (?1, ?2)",
            params![name, k],
        )?,
        None => c.execute("DELETE FROM item_categories WHERE name = ?1", [name])?,
    };
    apply(c)
}

/// The category you chose for the item NAME, and the one Walmart's file gave it, if any.
pub fn item_category(
    c: &rusqlite::Connection,
    name: &str,
) -> rusqlite::Result<(Option<String>, Option<String>)> {
    let chosen = c
        .query_row(
            "SELECT category FROM item_categories WHERE name = ?1",
            [name],
            |r| r.get(0),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    let source = c.query_row(
        "SELECT MAX(NULLIF(source_category, '')) FROM order_items WHERE name = ?1",
        [name],
        |r| r.get(0),
    )?;
    Ok((chosen, source))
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
        let spent: f64 =
            crate::report::walmart_by(&db.conn, "category", &Default::default(), "2026-01-01", 20)
                .unwrap()
                .iter()
                .map(|r| r.2)
                .sum();
        assert_eq!(spent, 19.0); // the canceled batteries left out
        let html = crate::web::walmart::walmart_page(&db.conn, today, &[], "").unwrap();
        assert!(html.contains("Paper towels") && html.contains("$41.45"));
        assert!(!html.contains("LEAVE AT DOOR") && !html.contains("SOMEONE"));
        let order = [("id".to_string(), "2000001".to_string())];
        let html = crate::web::walmart::walmart_order_page(&db.conn, today, &order)
            .unwrap()
            .unwrap();
        assert!(html.contains("paid with Card ending in 0000") && html.contains("$6.95")); // and the delivery fee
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

    /// The file Walmart lets you download for an order: its items, then its details.
    fn order_xlsx(number: &str, date: &str, total: &str) -> Vec<u8> {
        let head = vec![
            "Product Name",
            "Quantity",
            "Price",
            "Delivery Status",
            "Product Link",
            "Variation",
            "Walmart Item ID",
            "Budget Category",
        ];
        let item = |name, q, price, id| vec![name, q, price, "In store", name, "", id, ""];
        let detail = |l, v| vec![l, v];
        crate::csv::tests::xlsx(&[(
            "Order Details",
            vec![
                head,
                item("Bananas, Each", "2.5", "1.20", "100"),
                item("Milk 1 gal", "1", "3.50", "111"),
                detail("Order Number", number),
                detail("Order Date", date),
                detail("Name", "SOMEONE PRIVATE"),
                detail("Payment Method", "Card ending in 0000"),
                detail("Subtotal", "4.70"),
                detail("Bag Fee", "0"),
                detail("Tax", "0.30"),
                detail("Order Total", total),
                detail("Fulfillment", "IN_STORE"),
                detail("Payment Split", "Card ending in 0000: $5.00"),
                detail("Order Type", "IN_STORE"),
            ],
        )])
    }

    #[test]
    fn an_order_of_its_own_file() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let done = |db: &mut Database, file: &str, data: &[u8]| match statement(
            db,
            file,
            data,
            &Target::Auto,
            None,
        )
        .unwrap()
        {
            Outcome::Done(m) => m,
            Outcome::Setup => panic!("Walmart files need no setup"),
        };
        let number = "200012345678901234567";
        let file = order_xlsx(number, "Jun 05, 2026", "5.00");
        assert_eq!(
            done(&mut db, "order.xlsx", &file),
            "Walmart: 2 new of 2 items, and their order in order.xlsx"
        );
        let c = &db.conn;
        let order: (String, f64, String, String) = c
            .query_row(
                "SELECT date, total, type, split FROM orders WHERE order_id = ?1",
                [number],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            order,
            (
                "2026-06-05".into(),
                5.0,
                "IN_STORE".into(),
                "Card ending in 0000: $5.00".into()
            )
        );
        // the price is what the line cost: 2.5 lb of bananas for $1.20
        let items: Vec<(String, f64, f64)> = c
            .prepare(
                "SELECT name, quantity, price FROM order_items WHERE order_id = ?1 ORDER BY name",
            )
            .unwrap()
            .query_map([number], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            items,
            [
                ("Bananas, Each".into(), 2.5, 1.2),
                ("Milk 1 gal".into(), 1.0, 3.5)
            ]
        );
        // the name of whom the order was for is not read
        let kept: i64 = c
            .query_row(
                "SELECT (SELECT COUNT(*) FROM orders WHERE COALESCE(type, '') || COALESCE(status, '') || \
                 COALESCE(store, '') || COALESCE(fulfillment, '') || COALESCE(payment, '') || COALESCE(split, '') \
                 LIKE '%SOMEONE%') + (SELECT COUNT(*) FROM imports WHERE notes LIKE '%SOMEONE%')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, 0);
        assert_eq!(
            done(&mut db, "again.xlsx", &file),
            "Walmart: 0 new of 2 items in again.xlsx"
        );

        // an order Walmart's orders export brought in keeps what it tells (its store, total)
        done(&mut db, "orders.csv", ORDERS.as_bytes());
        let m = done(
            &mut db,
            "2000001.xlsx",
            &order_xlsx("2000001", "Nov 02, 2026", "99.00"),
        );
        assert_eq!(m, "Walmart: 2 new of 2 items in 2000001.xlsx");
        let (store, total): (String, f64) = db
            .conn
            .query_row(
                "SELECT store, total FROM orders WHERE order_id = '2000001'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((store.as_str(), total), ("Store 0", 41.45));
    }

    #[test]
    fn item_categories_from_names_files_and_your_choice() {
        for (name, want) in [
            ("Great Value Large White Eggs, 12 Count", Some("Food")),
            ("Fresh Strawberries, 1 lb Container", Some("Food")),
            ("Great Value Whole Vitamin D Milk, 1 Gallon", Some("Food")),
            ("Hot Dog Buns, 8 Count", Some("Food")),
            ("Baby Carrots, 16 oz", Some("Food")),
            ("Strawberry Lip Balm, 2 Pack", Some("Personal care")),
            ("Equate Daily Body Lotion, 18 fl oz", Some("Personal care")),
            ("Equate Ibuprofen Tablets, 200 mg", Some("Health")),
            ("Rx#0000001", Some("Health")),
            ("Adult Dry Dog Food, Chicken Flavor", Some("Pets")),
            ("Lemon Dish Soap, 28 fl oz", Some("Household")),
            ("Great Value Paper Towels, 6 Rolls", Some("Household")),
            ("Parent's Choice Baby Wipes, 100 Count", Some("Baby")),
            ("Building Blocks Toys, 100 Pieces", Some("Toys")),
            ("Men's Crew Socks, 6 Pairs", Some("Clothing")),
            ("Mainstays Cotton Bath Towel, Blue", Some("Home")),
            ("Baby Gold Potatoes, 1.5 lb", Some("Food")),
            ("Shelf-Stable 2% Milk, 8 fl oz", Some("Food")),
            ("Probiotic Greek Yogurt, Vanilla", Some("Food")),
            ("Fresh Garlic Bulb, Each", Some("Food")),
            ("Vitamin C Tablets, 500 mg", Some("Health")),
            ("Baby Bottle, 9 oz", Some("Baby")),
            ("Facial Tissues, 3 Boxes", Some("Household")),
            ("A Thing With No Telling Name", None),
        ] {
            assert_eq!(guess(name), want, "{name}");
        }

        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        statement(
            &mut db,
            "order.xlsx",
            &order_xlsx("3000001", "Jun 05, 2026", "5.00"),
            &Target::Auto,
            None,
        )
        .unwrap();
        let shown = |db: &Database| -> Vec<(String, Option<String>)> {
            db.conn
                .prepare("SELECT name, category FROM order_items ORDER BY name, date")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        let food = Some("Food".to_string());
        let milk = "Milk 1 gal".to_string();
        assert_eq!(
            shown(&db),
            [
                ("Bananas, Each".into(), food.clone()),
                (milk.clone(), food.clone())
            ]
        );

        // your choice holds for every purchase of the item, also for those imported later
        let home = Some("Household".to_string());
        assert_eq!(
            db.write(|c| choose(c, &milk, Some("Household")).map_err(|e| e.to_string())),
            Ok(1)
        );
        statement(
            &mut db,
            "later.xlsx",
            &order_xlsx("3000002", "Jul 05, 2026", "5.00"),
            &Target::Auto,
            None,
        )
        .unwrap();
        let after = shown(&db);
        assert_eq!(after[2], (milk.clone(), home.clone()));
        assert_eq!(after[3], (milk.clone(), home.clone()));
        assert_eq!(
            item_category(&db.conn, &milk).unwrap(),
            (home.clone(), None)
        );

        // the category Walmart's file gives comes before the guess; taking the choice away
        // brings back what was found
        db.write(|c| {
            c.execute(
                "UPDATE order_items SET source_category = 'Produce' WHERE name = 'Bananas, Each'",
                [],
            )
            .map_err(|e| e.to_string())?;
            choose(c, &milk, None).map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(
            shown(&db)
                .into_iter()
                .map(|(_, k)| k.unwrap())
                .collect::<Vec<_>>(),
            ["Produce", "Produce", "Food", "Food"]
        );

        // a database from before keeps its items' categories as the files gave them
        db.write(|c| {
            c.execute("UPDATE order_items SET category = NULL", [])
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(changes(&db.conn).unwrap().len(), 4);
        assert_eq!(apply(&db.conn).unwrap(), 4);
        assert!(changes(&db.conn).unwrap().is_empty());

        // the item's page tells where its category came from, and offers the others
        let today = chrono::NaiveDate::from_ymd_opt(2026, 8, 1).unwrap();
        let q = vec![("name".to_string(), milk.clone())];
        let html = crate::web::walmart::walmart_item_page(&db.conn, today, &q, "")
            .unwrap()
            .unwrap();
        assert!(
            html.contains("girfan put it in Food by the words in its name.")
                && html.contains("<option value='' selected>As found: Food</option>")
                && html.contains("<option>Household</option>"),
            "{html}"
        );
    }

    #[test]
    fn walmart_invoice_exporter_workbook_quick_export_and_json() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let done = |db: &mut Database, file: &str, data: &[u8]| match statement(
            db,
            file,
            data,
            &Target::Auto,
            None,
        ) {
            Ok(Outcome::Done(m)) => m,
            other => panic!("{file}: {:?}", other.err()),
        };
        // the combined workbook: an Orders sheet and an Items sheet that says Qty and Status
        let book = crate::csv::tests::xlsx(&[
            (
                "Orders",
                vec![
                    vec![
                        "Order Number",
                        "Order Date",
                        "Order Type",
                        "Subtotal",
                        "Tax",
                        "Order Total",
                        "Payment Split",
                    ],
                    vec![
                        "5000001",
                        "Mar 03, 2026",
                        "Delivery",
                        "9.00",
                        "0.50",
                        "9.50",
                        "Card 0000: $6.00; Gift card 1111: $3.50",
                    ],
                ],
            ),
            (
                "Items",
                vec![
                    vec![
                        "Order Number",
                        "Order Date",
                        "Product Name",
                        "Qty",
                        "Price",
                        "Status",
                        "Walmart Item ID",
                    ],
                    vec![
                        "5000001",
                        "Mar 03, 2026",
                        "Oat Drink, 64 fl oz",
                        "2",
                        "7.00",
                        "Delivered",
                        "901",
                    ],
                    vec![
                        "5000001",
                        "Mar 03, 2026",
                        "Paper Towels, 6 Rolls",
                        "1",
                        "2.00",
                        "Canceled",
                        "902",
                    ],
                ],
            ),
        ]);
        let m = done(&mut db, "Walmart_Orders.xlsx", &book);
        assert!(
            m.contains("1 new of 1 orders") && m.contains("2 new of 2 items"),
            "{m}"
        );
        let items = |db: &Database| -> Vec<(String, f64, Option<String>)> {
            db.conn
                .prepare("SELECT name, quantity, status FROM order_items ORDER BY name")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(
            items(&db),
            [
                ("Oat Drink, 64 fl oz".into(), 2.0, Some("Delivered".into())),
                ("Paper Towels, 6 Rolls".into(), 1.0, Some("Canceled".into()))
            ]
        );
        // the parts of a split payment, apart by ";"
        let split: String = db
            .conn
            .query_row("SELECT split FROM orders", [], |r| r.get(0))
            .unwrap();
        assert_eq!(crate::report::order_parts(9.5, Some(&split)), [6.0, 3.5]);

        // the Quick Export: its items say Item and Qty, and have no id; one has no price yet
        let quick = "Order Number,Order Date,Item,Qty,Price,Status\n\
                     5000001,Mar 03 2026,\"Oat Drink, 64 fl oz\",2,7.00,Delivered\n\
                     5000002,Mar 09 2026,Bananas,3,,Delivered\n";
        let m = done(
            &mut db,
            "Walmart_Orders_Summary_Items.csv",
            quick.as_bytes(),
        );
        assert!(
            m.contains("0 new of 2 items") && m.contains("1 line could not be read"),
            "{m}"
        );
        assert_eq!(items(&db).len(), 2, "the same item is not counted twice");

        // the JSON export: orders with their items, and what each card paid
        let json = r#"[{"orderNumber":"5000003","orderDate":"Apr 01, 2026","isInStore":true,"orderSubtotal":"$4.00",
            "tax":"$0.20","orderTotal":"$4.20","storeName":"Store 7","paymentMethods":"Card - 0000",
            "paymentMethodDetails":[{"brand":"Card","ending":"0000","amount":"$3.20"},{"brand":"Gift card","ending":"1111","amount":"$1.00"}],
            "items":[{"productName":"Whole Milk, 1 Gallon","quantity":1,"price":"$4.00","deliveryStatus":"Purchased","usItemId":"903"}]}]"#;
        let m = done(&mut db, "Walmart_Orders.json", json.as_bytes());
        assert!(m.contains("1 new of 1 orders and 1 new of 1 items"), "{m}");
        let order: (String, String, f64, String, String) = db
            .conn
            .query_row(
                "SELECT date, type, total, store, split FROM orders WHERE order_id = '5000003'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            order,
            (
                "2026-04-01".into(),
                "In-store".into(),
                4.2,
                "Store 7".into(),
                "Card 0000: $3.20; Gift card 1111: $1.00".into()
            )
        );
        assert_eq!(
            done(&mut db, "again.json", json.as_bytes()),
            "Walmart: 0 new of 1 orders and 0 new of 1 items in again.json"
        );
        assert!(super::json(r#"[{"a":1}]"#).is_none() && super::json("[1, 2]").is_none());
    }

    #[test]
    fn facts_missed_items_and_csv_that_reads_back() {
        use crate::report as rp;
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        for (number, date, total) in [
            ("6000001", "Jun 05, 2026", "5.00"),
            ("6000002", "Jun 12, 2026", "8.00"),
        ] {
            statement(
                &mut db,
                "o.xlsx",
                &order_xlsx(number, date, total),
                &Target::Auto,
                None,
            )
            .unwrap();
        }
        db.write(|c| {
            c.execute(
                "UPDATE order_items SET status = 'Canceled' WHERE order_id = '6000002' AND name LIKE 'Milk%'",
                [],
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        let f = rp::walmart_facts(&db.conn, "2026-01-01").unwrap();
        assert_eq!((f.orders, f.average, f.items_each), (2, 6.5, 1.5), "{f:?}");
        assert_eq!(
            f.biggest,
            Some(("6000002".into(), "2026-06-12".into(), 8.0))
        );
        // both on a Friday
        assert_eq!(f.busiest, Some((5, 2)));
        assert_eq!(f.most, Some(("Bananas, Each".into(), 2)));
        let (by, latest) = rp::walmart_missed(&db.conn, "2026-01-01", 10).unwrap();
        assert_eq!(by, [("Canceled".to_string(), 1, 3.5)]);
        assert_eq!(
            (latest[0].order.as_str(), latest[0].name.as_str()),
            ("6000002", "Milk 1 gal")
        );

        // what is downloaded reads back the same
        let today = chrono::NaiveDate::from_ymd_opt(2026, 8, 1).unwrap();
        let q = vec![("months".to_string(), "0".to_string())];
        let orders = crate::web::walmart::walmart_csv(&db.conn, today, &q, "orders").unwrap();
        let items = crate::web::walmart::walmart_csv(&db.conn, today, &q, "items").unwrap();
        assert!(
            orders.starts_with("Order Number,Order Date,Order Type,")
                && orders.lines().count() == 3,
            "{orders}"
        );
        assert_eq!(items.lines().count(), 5, "{items}");
        let t2 = TempDir::new();
        let ctx2 = t2.ctx("correct horse battery staple");
        let mut again = Database::open(&ctx2, &mut Secrets::load(&ctx2).unwrap()).unwrap();
        statement(
            &mut again,
            "orders.csv",
            orders.as_bytes(),
            &Target::Auto,
            None,
        )
        .unwrap();
        statement(
            &mut again,
            "items.csv",
            items.as_bytes(),
            &Target::Auto,
            None,
        )
        .unwrap();
        let sum =
            |db: &Database, sql: &str| -> f64 { db.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        for sql in [
            "SELECT SUM(total) FROM orders",
            "SELECT SUM(price) FROM order_items",
            "SELECT SUM(quantity) FROM order_items",
            "SELECT COUNT(*) * 1.0 FROM order_items WHERE status = 'Canceled'",
        ] {
            assert_eq!(sum(&db, sql), sum(&again, sql), "{sql}");
        }
    }

    #[test]
    fn an_order_paid_in_parts() {
        use crate::report as rp;
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        db.write(|c| {
            c.execute_batch(
                "INSERT INTO accounts (account_id, name, type) VALUES ('card', 'Card', 'credit');
                 INSERT INTO orders (order_id, date, type, total, payment, split) VALUES ('8000001', '2026-05-20', \
                   'IN_STORE', 30.0, 'Card ending in 0000 || Gift card ending in 1111', \
                   'Card ending in 0000: $24.50 || Gift card ending in 1111: $5.50');
                 INSERT INTO transactions (transaction_id, account_id, date, name, amount, pending) VALUES
                   ('p', 'card', '2026-05-21', 'WAL-MART #12', 24.5, 0);",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        let c = &db.conn;
        let paid = rp::walmart_charges(
            c,
            "2026-05-20",
            30.0,
            Some("Card ending in 0000: $24.50 || Gift card ending in 1111: $5.50"),
        )
        .unwrap();
        assert_eq!(
            paid.iter()
                .map(|p| (p.date.as_str(), p.amount))
                .collect::<Vec<_>>(),
            [("2026-05-21", 24.5)]
        );
        // the card's part finds its order
        assert_eq!(
            rp::walmart_order_paid(c, "2026-05-21", 24.5)
                .unwrap()
                .as_deref(),
            Some("8000001")
        );
        assert!(
            rp::walmart_order_paid(c, "2026-05-21", 12.0)
                .unwrap()
                .is_none()
        );
        let today = chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let q = vec![("id".to_string(), "8000001".to_string())];
        let html = crate::web::walmart::walmart_order_page(c, today, &q)
            .unwrap()
            .unwrap();
        assert!(
            html.contains("paid with Card ending in 0000 and Gift card ending in 1111")
                && html.contains("which is this order: the amount of its part, a day later")
                && html.contains("It was paid in 2 parts"),
            "{html}"
        );
    }

    #[test]
    fn items_stores_prices_and_the_charges_that_paid() {
        use crate::report::{self as rp, Shop};
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let order = |id: &str, date: &str, kind: &str, total: &str, store: &str| {
            let mut f = vec![""; 34];
            (f[0], f[1], f[2], f[19], f[31]) = (id, date, kind, total, store);
            f[20] = "Card ending in 0000";
            f[9] = if kind == "Delivery" { "2.00" } else { "0" }; // the delivery fee
            f[29] = if kind == "Delivery" {
                "Delivered"
            } else {
                "In store"
            };
            f.join(",")
        };
        let orders = format!(
            "{}\n{}\n{}\n{}\n",
            ORDERS.lines().next().unwrap(),
            order("7000001", "01/10/2026", "In store", "10.60", "Store A"),
            order("7000002", "03/10/2026", "Delivery", "22.00", ""),
            order("7000003", "05/10/2026", "In store", "7.42", "Store B").replacen(
                "Card ending in 0000,,",
                "Card ending in 0000,Card ending in 0000: $7.42,",
                1
            )
        );
        let item = |id: &str, date: &str, name: &str, q: u32, price: &str, category: &str| {
            format!("{id},{date},{name},{q},{price},Delivered,,,,0,,{category},,No,{name},")
        };
        let tea = "<b>Tea</b> & 'Co' mix";
        let items = [
            ITEMS.lines().next().unwrap().to_string(),
            item("7000001", "01/10/2026", "Eggs", 1, "2.00", "Food"),
            item("7000001", "01/10/2026", "Milk", 2, "8.00", "Food"),
            item("7000002", "03/10/2026", "Eggs", 2, "4.40", "Food"),
            item("7000002", "03/10/2026", "Soap", 1, "6.00", "Household"),
            item("7000002", "03/10/2026", tea, 1, "3.00", "Food"),
            item("7000003", "05/10/2026", "Eggs", 1, "2.40", "Food"),
            item("7000003", "05/10/2026", "Milk", 1, "4.40", "Food"),
        ]
        .join("\n");
        for (file, text) in [("orders.csv", orders), ("items.csv", items)] {
            statement(&mut db, file, text.as_bytes(), &Target::Auto, None).unwrap();
        }
        db.write(|c| {
            c.execute_batch(
                "INSERT INTO accounts (account_id, name, type) VALUES ('card', 'Card', 'credit');
                 INSERT INTO transactions (transaction_id, account_id, date, name, amount, pending) VALUES
                   ('w', 'card', '2026-03-12', 'WALMART.COM 8009256278 AR', 22.0, 0),
                   ('k', 'card', '2026-01-10', 'KROGER #100', 10.6, 0);",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        let c = &db.conn;
        let shop = |category: Option<&str>, item: Option<&str>, store: Option<&str>| Shop {
            category: category.map(String::from),
            item: item.map(String::from),
            store: store.map(String::from),
        };
        let spent = |s: &Shop| rp::walmart_spent(c, s, "2025-06-02", "").unwrap();
        let all = spent(&Shop::default());
        assert_eq!((all.orders, (all.spent * 100.0).round()), (3, 4002.0));
        let food = spent(&shop(Some("Food"), None, None));
        assert_eq!((food.orders, (food.spent * 100.0).round()), (3, 2420.0)); // items, without tax
        assert_eq!(spent(&shop(None, None, Some("Online"))).spent, 22.0);
        let eggs = spent(&shop(None, Some("Eggs"), None));
        assert_eq!((eggs.bought, (eggs.spent * 100.0).round()), (4.0, 880.0));
        // before January: nothing
        let none = rp::walmart_spent(c, &Shop::default(), "", "2026-01-01").unwrap();
        assert_eq!(none.orders, 0);
        let each: Vec<f64> = rp::walmart_purchases(c, "Eggs")
            .unwrap()
            .iter()
            .map(|p| p.each)
            .collect();
        assert_eq!(each, [2.0, 2.2, 2.4]);
        // March: eggs at 2.20 against 2.00; May: eggs at 2.40 and milk at 4.40 against 2.00 and 4.00
        let today = chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let (months, overall) = rp::walmart_index(c, today, 6, &Shop::default()).unwrap();
        let pct = |v: Option<f64>| v.map(|v| (v * 1000.0).round() / 10.0);
        assert_eq!(
            months.into_iter().map(pct).collect::<Vec<_>>(),
            [None, None, Some(10.0), None, Some(13.3), None]
        );
        assert_eq!(pct(overall), Some(12.0));
        let stores = rp::walmart_stores(c, "2025-06-02").unwrap();
        assert_eq!(stores[0], ("Online".to_string(), 1, 22.0));
        // the charge of a delivery two days later, and not the grocery store's of the same amount
        let paid = rp::walmart_paid(c, "2026-03-10", 22.0).unwrap().unwrap();
        assert_eq!(
            (paid.date.as_str(), paid.account.as_str()),
            ("2026-03-12", "Card")
        );
        assert!(rp::walmart_paid(c, "2026-01-10", 10.6).unwrap().is_none());
        assert_eq!(
            rp::walmart_order_paid(c, "2026-03-12", 22.0)
                .unwrap()
                .as_deref(),
            Some("7000002")
        );
        let split: Option<String> = c
            .query_row(
                "SELECT split FROM orders WHERE order_id = '7000003'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(split.as_deref(), Some("Card ending in 0000: $7.42"));
        // an order paid in parts: the card's charge is its part, and finds the order
        assert_eq!(
            rp::order_parts(
                30.0,
                Some("Card ending in 0000: $24.50 || Gift card ending in 1111: $5.50")
            ),
            [24.5, 5.5]
        );
        assert_eq!(
            rp::order_parts(7.42, Some("Card ending in 0000: $7.42")),
            [7.42]
        );
        assert_eq!(rp::order_parts(9.0, None), [9.0]);
        // the pages: filtered, of an item, and of an order, with names escaped
        let q = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        let html = crate::web::walmart::walmart_page(c, today, &q("category", "Food"), "").unwrap();
        assert!(html.contains("<h1>Food</h1>") && html.contains("/walmart/item?name=Eggs"));
        assert!(
            html.contains("&lt;b&gt;Tea&lt;/b&gt; &amp; &#39;Co&#39; mix")
                && !html.contains("<b>Tea</b>")
        );
        assert!(html.contains("By item over the months") && !html.contains(">Soap<"));
        let html = crate::web::walmart::walmart_item_page(c, today, &q("name", "Eggs"), "")
            .unwrap()
            .unwrap();
        assert!(html.contains("up $0.40 (20%)") && html.contains("/walmart/order?id=7000003"));
        let html = crate::web::walmart::walmart_order_page(c, today, &q("id", "7000002"))
            .unwrap()
            .unwrap();
        assert!(
            html.contains("Card was charged $22.00 on Mar 12") && html.contains("2 days later")
        );
        assert!(html.contains("/walmart/item?name=Soap") && html.contains("$2.00")); // the delivery fee
        assert!(
            crate::web::walmart::walmart_order_page(c, today, &q("id", "nope"))
                .unwrap()
                .is_none()
        );
    }
}
