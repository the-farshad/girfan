//! Categories: the one a file gives, built-in rules for common payees when it gives none, and
//! your own rules, which choose the category of every transaction of a payee.
//!
//! The category a file gave is kept in `source_category`; `category` is the one shown, worked
//! out again by `apply()` whenever files or rules change: your rule for the payee, else the
//! file's category, else a built-in rule.

use crate::report::{label, payee};
use rusqlite::{Connection, params};
use std::collections::HashMap;

/// The categories to choose from, as stored.
pub const ALL: &[&str] = &[
    "FOOD_AND_DRINK",
    "GENERAL_MERCHANDISE",
    "RENT_AND_UTILITIES",
    "TRANSPORTATION",
    "TRAVEL",
    "ENTERTAINMENT",
    "MEDICAL",
    "PERSONAL_CARE",
    "GENERAL_SERVICES",
    "HOME_IMPROVEMENT",
    "GOVERNMENT_AND_NON_PROFIT",
    "LOAN_PAYMENTS",
    "BANK_FEES",
    "INCOME",
    "TRANSFER_IN",
    "TRANSFER_OUT",
];

/// Words in a payee's name (whole words, in this order), and the category they mean. The first
/// match wins, so longer and more particular names come first.
#[rustfmt::skip]
const RULES: &[(&str, &str)] = &[
    // rent, bills and phones
    ("property management", "RENT_AND_UTILITIES"), ("rent", "RENT_AND_UTILITIES"),
    ("apartments", "RENT_AND_UTILITIES"), ("apts", "RENT_AND_UTILITIES"), ("leasing", "RENT_AND_UTILITIES"),
    ("power", "RENT_AND_UTILITIES"), ("electric", "RENT_AND_UTILITIES"), ("energy", "RENT_AND_UTILITIES"),
    ("utilities", "RENT_AND_UTILITIES"), ("utility", "RENT_AND_UTILITIES"), ("water", "RENT_AND_UTILITIES"),
    ("sewer", "RENT_AND_UTILITIES"), ("natural gas", "RENT_AND_UTILITIES"), ("verizon", "RENT_AND_UTILITIES"),
    ("t mobile", "RENT_AND_UTILITIES"), ("tmobile", "RENT_AND_UTILITIES"), ("comcast", "RENT_AND_UTILITIES"),
    ("xfinity", "RENT_AND_UTILITIES"), ("spectrum", "RENT_AND_UTILITIES"), ("internet", "RENT_AND_UTILITIES"),
    ("wireless", "RENT_AND_UTILITIES"), ("mint mobile", "RENT_AND_UTILITIES"), ("visible", "RENT_AND_UTILITIES"),
    ("cricket", "RENT_AND_UTILITIES"), ("google fi", "RENT_AND_UTILITIES"),
    // streaming, games and shows
    ("netflix", "ENTERTAINMENT"), ("spotify", "ENTERTAINMENT"), ("hulu", "ENTERTAINMENT"),
    ("disney", "ENTERTAINMENT"), ("disneyplus", "ENTERTAINMENT"), ("youtube", "ENTERTAINMENT"),
    ("hbo", "ENTERTAINMENT"), ("paramount", "ENTERTAINMENT"), ("peacock", "ENTERTAINMENT"),
    ("audible", "ENTERTAINMENT"), ("steam", "ENTERTAINMENT"), ("playstation", "ENTERTAINMENT"),
    ("xbox", "ENTERTAINMENT"), ("nintendo", "ENTERTAINMENT"), ("cinema", "ENTERTAINMENT"),
    ("cinemas", "ENTERTAINMENT"), ("theatre", "ENTERTAINMENT"), ("theater", "ENTERTAINMENT"),
    ("ticketmaster", "ENTERTAINMENT"),
    // food
    ("whole foods", "FOOD_AND_DRINK"), ("trader joe", "FOOD_AND_DRINK"), ("grocery", "FOOD_AND_DRINK"),
    ("groceries", "FOOD_AND_DRINK"), ("supermarket", "FOOD_AND_DRINK"), ("kroger", "FOOD_AND_DRINK"),
    ("aldi", "FOOD_AND_DRINK"), ("safeway", "FOOD_AND_DRINK"), ("albertsons", "FOOD_AND_DRINK"),
    ("king soopers", "FOOD_AND_DRINK"), ("smiths", "FOOD_AND_DRINK"), ("publix", "FOOD_AND_DRINK"),
    ("heb", "FOOD_AND_DRINK"), ("wegmans", "FOOD_AND_DRINK"), ("restaurant", "FOOD_AND_DRINK"),
    ("cafe", "FOOD_AND_DRINK"), ("coffee", "FOOD_AND_DRINK"), ("starbucks", "FOOD_AND_DRINK"),
    ("dunkin", "FOOD_AND_DRINK"), ("mcdonald", "FOOD_AND_DRINK"), ("mcdonalds", "FOOD_AND_DRINK"),
    ("chipotle", "FOOD_AND_DRINK"), ("panera", "FOOD_AND_DRINK"), ("pizza", "FOOD_AND_DRINK"),
    ("diner", "FOOD_AND_DRINK"), ("grill", "FOOD_AND_DRINK"), ("taco", "FOOD_AND_DRINK"),
    ("burger", "FOOD_AND_DRINK"), ("wendys", "FOOD_AND_DRINK"), ("chick fil", "FOOD_AND_DRINK"),
    ("bakery", "FOOD_AND_DRINK"), ("doordash", "FOOD_AND_DRINK"), ("uber eats", "FOOD_AND_DRINK"),
    ("grubhub", "FOOD_AND_DRINK"), ("kitchen", "FOOD_AND_DRINK"),
    // getting around
    ("shell", "TRANSPORTATION"), ("exxon", "TRANSPORTATION"), ("exxonmobil", "TRANSPORTATION"),
    ("chevron", "TRANSPORTATION"), ("mobil", "TRANSPORTATION"), ("bp", "TRANSPORTATION"),
    ("sinclair", "TRANSPORTATION"), ("maverik", "TRANSPORTATION"), ("conoco", "TRANSPORTATION"),
    ("phillips", "TRANSPORTATION"), ("valero", "TRANSPORTATION"), ("loves", "TRANSPORTATION"),
    ("fuel", "TRANSPORTATION"), ("parking", "TRANSPORTATION"), ("uber", "TRANSPORTATION"),
    ("lyft", "TRANSPORTATION"), ("transit", "TRANSPORTATION"), ("toll", "TRANSPORTATION"),
    ("car wash", "TRANSPORTATION"), ("autozone", "TRANSPORTATION"), ("jiffy lube", "TRANSPORTATION"),
    // travel
    ("airlines", "TRAVEL"), ("airline", "TRAVEL"), ("airways", "TRAVEL"), ("southwest", "TRAVEL"),
    ("frontier", "TRAVEL"), ("hotel", "TRAVEL"), ("hotels", "TRAVEL"), ("marriott", "TRAVEL"),
    ("hilton", "TRAVEL"), ("airbnb", "TRAVEL"), ("expedia", "TRAVEL"), ("booking com", "TRAVEL"),
    ("amtrak", "TRAVEL"), ("greyhound", "TRAVEL"),
    // health
    ("pharmacy", "MEDICAL"), ("cvs", "MEDICAL"), ("walgreens", "MEDICAL"), ("clinic", "MEDICAL"),
    ("hospital", "MEDICAL"), ("dental", "MEDICAL"), ("dentist", "MEDICAL"), ("medical", "MEDICAL"),
    ("optometry", "MEDICAL"), ("health", "MEDICAL"),
    // personal care
    ("fitness", "PERSONAL_CARE"), ("gym", "PERSONAL_CARE"), ("salon", "PERSONAL_CARE"),
    ("barber", "PERSONAL_CARE"), ("spa", "PERSONAL_CARE"),
    // shopping
    ("amazon", "GENERAL_MERCHANDISE"), ("amzn", "GENERAL_MERCHANDISE"), ("walmart", "GENERAL_MERCHANDISE"),
    ("target", "GENERAL_MERCHANDISE"), ("best buy", "GENERAL_MERCHANDISE"), ("costco", "GENERAL_MERCHANDISE"),
    ("sams club", "GENERAL_MERCHANDISE"), ("ebay", "GENERAL_MERCHANDISE"), ("etsy", "GENERAL_MERCHANDISE"),
    ("ikea", "GENERAL_MERCHANDISE"), ("dollar tree", "GENERAL_MERCHANDISE"), ("dollar general", "GENERAL_MERCHANDISE"),
    ("home depot", "HOME_IMPROVEMENT"), ("lowes", "HOME_IMPROVEMENT"), ("ace hardware", "HOME_IMPROVEMENT"),
    // services
    ("insurance", "GENERAL_SERVICES"), ("geico", "GENERAL_SERVICES"), ("progressive", "GENERAL_SERVICES"),
    ("state farm", "GENERAL_SERVICES"), ("allstate", "GENERAL_SERVICES"), ("domain", "GENERAL_SERVICES"),
    ("icloud", "GENERAL_SERVICES"), ("apple com bill", "GENERAL_SERVICES"), ("apple services", "GENERAL_SERVICES"),
    ("google storage", "GENERAL_SERVICES"), ("dropbox", "GENERAL_SERVICES"), ("usps", "GENERAL_SERVICES"),
    ("ups", "GENERAL_SERVICES"), ("fedex", "GENERAL_SERVICES"), ("tuition", "GENERAL_SERVICES"),
    ("university", "GENERAL_SERVICES"),
    // government and giving
    ("irs", "GOVERNMENT_AND_NON_PROFIT"), ("dmv", "GOVERNMENT_AND_NON_PROFIT"),
    ("donation", "GOVERNMENT_AND_NON_PROFIT"), ("church", "GOVERNMENT_AND_NON_PROFIT"),
    // fees
    ("interest charge", "BANK_FEES"), ("late fee", "BANK_FEES"), ("annual fee", "BANK_FEES"),
    ("overdraft", "BANK_FEES"), ("service fee", "BANK_FEES"), ("foreign transaction", "BANK_FEES"),
];

/// Lowercase words one space apart, with a space at each end, for finding words in a name.
pub fn spaced(text: &str) -> String {
    let w: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    format!(" {} ", w.join(" "))
}

/// The category the built-in rules give NAME, if any.
pub fn built_in(name: &str) -> Option<&'static str> {
    let text = spaced(name);
    RULES
        .iter()
        .find(|(words, _)| text.contains(&format!(" {words} ")))
        .map(|(_, c)| *c)
}

/// Your rules: payee words and the category chosen for them.
pub fn rules(c: &Connection) -> rusqlite::Result<HashMap<String, String>> {
    c.prepare("SELECT words, category FROM rules")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

/// The category of a transaction: your rule for its payee, else the file's, else a built-in
/// rule's.
pub fn effective(
    rules: &HashMap<String, String>,
    name: &str,
    source: Option<&str>,
) -> Option<String> {
    rules
        .get(&payee(name))
        .cloned()
        .or_else(|| source.map(String::from))
        .or_else(|| built_in(name).map(String::from))
}

/// The transactions whose category changes with the current rules: (id, new category).
pub fn changes(c: &Connection) -> rusqlite::Result<Vec<(String, Option<String>)>> {
    let rules = rules(c)?;
    let mut st = c.prepare(
        "SELECT transaction_id, COALESCE(NULLIF(merchant, ''), name, ''), source_category, category FROM transactions",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    let mut out = vec![];
    for row in rows {
        let (id, name, source, now) = row?;
        let want = effective(&rules, &name, source.as_deref());
        if want != now {
            out.push((id, want));
        }
    }
    Ok(out)
}

/// Sets the category of every transaction as the rules say; returns how many changed. A card
/// payment, a transfer or income a rule moves to another category loses that mark.
pub fn apply(c: &Connection) -> rusqlite::Result<usize> {
    let changed = changes(c)?;
    let mut st = c.prepare(
        "UPDATE transactions SET category = ?2, \
         detail = CASE WHEN ?2 IS source_category THEN detail ELSE NULL END WHERE transaction_id = ?1",
    )?;
    for (id, category) in &changed {
        st.execute(params![id, category])?;
    }
    Ok(changed.len())
}

/// Sets your rule for the payee WORDS (CATEGORY None takes the rule away), then applies the
/// rules; returns how many transactions changed.
#[cfg(test)]
pub fn set_rule(c: &Connection, words: &str, category: Option<&str>) -> rusqlite::Result<usize> {
    set_rules(c, &[(words.to_string(), category.map(String::from))])
}

/// Sets your rules for payees (a category None takes the rule away), then applies the rules;
/// returns how many transactions changed.
pub fn set_rules(c: &Connection, rules: &[(String, Option<String>)]) -> rusqlite::Result<usize> {
    for (words, category) in rules {
        match category {
            Some(k) => c.execute(
                "INSERT OR REPLACE INTO rules (words, category) VALUES (?1, ?2)",
                params![words, k],
            )?,
            None => c.execute("DELETE FROM rules WHERE words = ?1", [words])?,
        };
    }
    apply(c)
}

/// (stored key, label) of every category to choose from.
pub fn choices() -> Vec<(&'static str, String)> {
    ALL.iter().map(|k| (*k, label(Some(k)))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TempDir;
    use crate::store::{Database, Secrets};

    #[test]
    fn built_in_rules_find_whole_words() {
        assert_eq!(
            built_in("RENT PAYMENT ELM ST APTS"),
            Some("RENT_AND_UTILITIES")
        );
        assert_eq!(built_in("SHELL OIL 57444"), Some("TRANSPORTATION"));
        assert_eq!(
            built_in("NETFLIX.COM 866-579-7172 CA"),
            Some("ENTERTAINMENT")
        );
        assert_eq!(built_in("PLANET FITNESS #0412"), Some("PERSONAL_CARE"));
        // a word inside another is not the word
        assert_eq!(built_in("PARENTHOOD BOOKS"), None);
        assert_eq!(built_in("SHELLFISH SHACK"), None);
    }

    #[test]
    fn the_file_then_your_rules_decide() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        db.write(|c| {
            c.execute_batch(
                "INSERT INTO transactions (transaction_id, name, amount, category, source_category, detail) VALUES
                   ('a', 'RENT PAYMENT ELM ST APTS', 1450, NULL, NULL, NULL),
                   ('b', 'CORNER SHOP', 20, 'FOOD_AND_DRINK', 'FOOD_AND_DRINK', NULL),
                   ('c', 'CORNER SHOP', 10, NULL, NULL, NULL),
                   ('d', 'DISCOVER E-PAYMENT', 300, 'LOAN_PAYMENTS', 'LOAN_PAYMENTS', 'LOAN_PAYMENTS_CREDIT_CARD_PAYMENT');",
            )
            .map_err(|e| e.to_string())?;
            apply(c).map_err(|e| e.to_string())
        })
        .unwrap();
        let cat = |db: &Database, id: &str| -> Option<String> {
            db.conn
                .query_row(
                    "SELECT category FROM transactions WHERE transaction_id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(cat(&db, "a").as_deref(), Some("RENT_AND_UTILITIES")); // built-in
        assert_eq!(cat(&db, "b").as_deref(), Some("FOOD_AND_DRINK")); // the file's
        assert_eq!(cat(&db, "c"), None);
        // your rule for the payee: both shop lines
        let n = db
            .write(|c| {
                set_rule(c, "corner shop", Some("GENERAL_MERCHANDISE")).map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(cat(&db, "c").as_deref(), Some("GENERAL_MERCHANDISE"));
        // taken away: back to the file's, and to none
        db.write(|c| set_rule(c, "corner shop", None).map_err(|e| e.to_string()))
            .unwrap();
        assert_eq!(cat(&db, "b").as_deref(), Some("FOOD_AND_DRINK"));
        assert_eq!(cat(&db, "c"), None);
        // a card payment keeps its mark until a rule moves it
        let detail: Option<String> = db
            .conn
            .query_row(
                "SELECT detail FROM transactions WHERE transaction_id = 'd'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(detail.is_some());
    }
}
