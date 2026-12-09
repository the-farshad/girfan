//! OFX and QFX statement files (Apple Card's export, or any bank's download).
//!
//! Both the older SGML form (tags without closing tags) and the XML form are read. Amounts are
//! stored positive for money going out, so OFX amounts (negative for money going out) change
//! sign.

use crate::import::{Target, classify, record};
use crate::store::Database;
use crate::util::{digest, now};
use regex::Regex;
use rusqlite::params;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

pub struct Txn {
    pub fitid: String,
    pub date: String,
    pub amount: f64,
    pub name: String,
    pub kind: String,
}

pub struct Statement {
    pub card: bool,
    pub account: String,
    pub org: String,
    pub balance: Option<f64>,
    pub txns: Vec<Txn>,
}

fn re(pattern: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a valid pattern"))
}

fn tags(block: &str) -> HashMap<String, String> {
    static TAG: OnceLock<Regex> = OnceLock::new();
    re(r"<([A-Za-z0-9.]+)>([^<\r\n]*)", &TAG)
        .captures_iter(block)
        .filter(|c| !c[2].trim().is_empty())
        .map(|c| (c[1].to_uppercase(), c[2].trim().to_string()))
        .collect()
}

fn date(value: &str) -> Option<String> {
    let d = value.get(..8)?;
    d.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..8]))
}

pub fn parse(text: &str) -> Statement {
    static CARD: OnceLock<Regex> = OnceLock::new();
    static ACCT: OnceLock<Regex> = OnceLock::new();
    static ORG: OnceLock<Regex> = OnceLock::new();
    static BAL: OnceLock<Regex> = OnceLock::new();
    static TRN: OnceLock<Regex> = OnceLock::new();
    let card = re(r"(?i)<CCSTMTRS>", &CARD).is_match(text);
    let one = |r: &Regex| {
        r.captures(text)
            .map(|c| c[1].trim().to_string())
            .unwrap_or_default()
    };
    let account = one(re(r"(?i)<ACCTID>([^<\r\n]+)", &ACCT));
    let org = one(re(r"(?i)<ORG>([^<\r\n]+)", &ORG));
    let balance = re(r"(?is)<LEDGERBAL>(.*?)</LEDGERBAL>", &BAL)
        .captures(text)
        .and_then(|c| {
            tags(&c[1])
                .get("BALAMT")
                .and_then(|v| v.parse::<f64>().ok())
        })
        .map(|b| if card { -b } else { b }); // a card's balance is what you owe
    let txns = re(r"(?is)<STMTTRN>(.*?)</STMTTRN>", &TRN)
        .captures_iter(text)
        .filter_map(|c| {
            let t = tags(&c[1]);
            let amount = t.get("TRNAMT")?.parse::<f64>().ok()?;
            Some(Txn {
                fitid: t.get("FITID").cloned().unwrap_or_else(|| digest(&c[1], 40)),
                date: date(t.get("DTPOSTED")?)?,
                amount: -amount,
                name: t
                    .get("NAME")
                    .or(t.get("MEMO"))
                    .or(t.get("PAYEE"))
                    .cloned()
                    .unwrap_or_else(|| "?".into()),
                kind: t
                    .get("TRNTYPE")
                    .map(|s| s.to_uppercase())
                    .unwrap_or_default(),
            })
        })
        .collect();
    Statement {
        card,
        account,
        org,
        balance,
        txns,
    }
}

/// The account the OFX statement ST of FILE goes to: the one TARGET names, else the one this
/// card's files went to before, else an account whose name is in the bank's or file's name (and
/// whose last digits, if known, are the file's), else one of its own. (account id, the name to
/// give it, how it was found.)
fn account_for(
    c: &rusqlite::Connection,
    st: &Statement,
    stem: &str,
    mask: &str,
    target: &Target,
) -> Result<(String, Option<String>, &'static str), String> {
    let own = format!("ofx:{}", digest(&format!("{}|{}", st.org, st.account), 16));
    let exists = |id: &str| {
        c.query_row("SELECT 1 FROM accounts WHERE account_id = ?1", [id], |_| {
            Ok(())
        })
        .is_ok()
    };
    Ok(match target {
        Target::Account(id) if exists(id) => (id.clone(), None, "chosen for the file"),
        Target::Account(_) => return Err("no such account".into()),
        Target::Named(n) => match crate::import::account_named(c, n) {
            Some(id) => (id, None, "given by name"),
            None => (
                own,
                Some(n.trim().to_string()),
                "a new account, named as given",
            ),
        },
        Target::New { name, .. } => (
            crate::import::account_id(name),
            Some(name.trim().to_string()),
            "a new account, made for the file",
        ),
        Target::Auto => {
            let before: Option<String> = c
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    [format!("ofx_account:{own}")],
                    |r| r.get(0),
                )
                .ok()
                .filter(|id: &String| exists(id));
            let other_digits = |id: &String| {
                c.query_row(
                    "SELECT 1 FROM accounts WHERE account_id = ?1 AND COALESCE(mask, '') NOT IN ('', ?2)",
                    [id, mask],
                    |_| Ok(()),
                )
                .is_ok()
            };
            if let Some(id) = before {
                (id, None, "the account this card's files went to before")
            } else if exists(&own) {
                (own, None, "the account number in the file")
            } else if let Some(id) = crate::import::named_in(c, &format!("{} {stem}", st.org))
                .filter(|id| !id.starts_with("ofx:") && !other_digits(id))
            {
                (id, None, "its name is in the bank's or the file's name")
            } else {
                (
                    own,
                    None,
                    "a new account for the account number in the file",
                )
            }
        }
    })
}

/// Adds the OFX statement TEXT, from FILE, to the account TARGET tells (see account_for()):
/// (account name, new transactions, transactions, what girfan found in it).
pub fn import(
    db: &mut Database,
    file: &str,
    text: &str,
    target: &Target,
) -> Result<(String, usize, usize, crate::import::Check), String> {
    let st = parse(text);
    if st.txns.is_empty() && st.balance.is_none() {
        return Err(format!("{file}: no OFX transactions or balance found"));
    }
    let stem = Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mask: String = st
        .account
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    db.write(|c| {
        let (account_id, name, how) = account_for(c, &st, &stem, &mask, target).map_err(|e| format!("{file}: {e}"))?;
        // an account kept: its name and last digits stay, unless a name is given
        let new_name = name.clone().or_else(|| Some(st.org.clone()).filter(|o| !o.is_empty())).unwrap_or(stem.clone());
        c.execute("INSERT INTO accounts (account_id, institution, name, mask, type, current, updated) \
                   VALUES (?1, ?2, ?2, ?3, ?4, ?5, ?6) \
                   ON CONFLICT (account_id) DO UPDATE SET name = COALESCE(?7, name), mask = COALESCE(mask, excluded.mask), \
                   type = excluded.type, current = COALESCE(excluded.current, current), updated = excluded.updated",
                  params![account_id, new_name, Some(&mask).filter(|m| !m.is_empty()), if st.card { "credit" } else { "depository" },
                          st.balance, now(), name])
            .map_err(|e| e.to_string())?;
        // the next file of this card goes to the same account
        let own = format!("ofx:{}", digest(&format!("{}|{}", st.org, st.account), 16));
        if account_id != own {
            c.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", params![format!("ofx_account:{own}"), account_id])
                .map_err(|e| e.to_string())?;
        }
        let shown: String = c.query_row("SELECT COALESCE(name, '') FROM accounts WHERE account_id = ?1", [&account_id], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let dates: Vec<&str> = st.txns.iter().map(|t| t.date.as_str()).collect();
        let mut check = crate::import::Check {
            format: format!(
                "{} statement",
                Path::new(file)
                    .extension()
                    .map_or("OFX".into(), |x| x.to_string_lossy().to_uppercase())
            ),
            account: how.into(),
            warnings: crate::import::warnings(&dates),
            ..Default::default()
        };
        let mut ids = vec![];
        let mut added = 0;
        for t in &st.txns {
            let rule = if st.card && t.amount < 0.0 && t.kind.contains("PAYMENT") {
                Some(("LOAN_PAYMENTS", crate::report::CARD_PAYMENT))
            } else {
                classify(&t.name, t.amount, st.card)
            };
            let (category, detail) = (rule.map(|r| r.0), rule.map(|r| r.1));
            let id = format!("ofx:{}", digest(&format!("{account_id}|{}", t.fitid), 20));
            added += c.execute("INSERT OR IGNORE INTO transactions (transaction_id, account_id, date, name, amount, category, \
                                detail, pending, source_category) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?6)",
                               params![id, account_id, t.date, t.name, t.amount, category, detail])
                .map_err(|e| e.to_string())?;
            if t.amount > 0.0 {
                check.money_out += t.amount;
            } else {
                check.money_in -= t.amount;
            }
            ids.push(format!("t:{id}"));
        }
        record(c, file, &account_id, "OFX", &dates, &ids, added, &check)?;
        crate::category::apply(c).map_err(|e| e.to_string())?;
        Ok((shown, added, st.txns.len(), check))
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::store::Secrets;
    use crate::store::tests::TempDir;

    pub const CARD_OFX: &str = "OFXHEADER:100
DATA:OFXSGML
<OFX><SIGNONMSGSRSV1><SONRS><FI><ORG>Apple Card<FID>1</FI></SONRS></SIGNONMSGSRSV1>
<CREDITCARDMSGSRSV1><CCSTMTTRNRS><CCSTMTRS><CURDEF>USD<CCACCTFROM><ACCTID>123456789012</CCACCTFROM>
<BANKTRANLIST>
<STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261102120000<TRNAMT>-42.50<FITID>A1<NAME>Corner Grocery</STMTTRN>
<STMTTRN><TRNTYPE>PAYMENT<DTPOSTED>20261105<TRNAMT>300.00<FITID>A2<NAME>ACH Deposit Payment</STMTTRN>
</BANKTRANLIST>
<LEDGERBAL><BALAMT>-512.25<DTASOF>20261130</LEDGERBAL>
</CCSTMTRS></CCSTMTTRNRS></CREDITCARDMSGSRSV1></OFX>
";
    const BANK_OFX: &str = "<?xml version=\"1.0\"?><OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><BANKACCTFROM><ACCTID>9876</ACCTID></BANKACCTFROM>
<BANKTRANLIST><STMTTRN><TRNTYPE>CREDIT</TRNTYPE><DTPOSTED>20261101</DTPOSTED><TRNAMT>1500.00</TRNAMT><FITID>B1</FITID><NAME>Payroll</NAME></STMTTRN></BANKTRANLIST>
<LEDGERBAL><BALAMT>2400.10</BALAMT><DTASOF>20261101</DTASOF></LEDGERBAL></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>";

    #[test]
    fn card_statement_in_sgml() {
        let st = parse(CARD_OFX);
        assert!(st.card);
        assert_eq!(st.balance, Some(512.25)); // owed
        assert_eq!(
            st.txns.iter().map(|t| t.amount).collect::<Vec<_>>(),
            vec![42.5, -300.0]
        );
        assert_eq!(st.txns[0].date, "2026-11-02");
    }

    #[test]
    fn bank_statement_in_xml() {
        let st = parse(BANK_OFX);
        assert!(!st.card);
        assert_eq!(st.balance, Some(2400.10));
        assert_eq!(st.txns[0].amount, -1500.0); // money in
    }

    #[test]
    fn an_ofx_file_goes_to_the_account_chosen_or_named_after_its_card() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        let apple = crate::import::account_id("Apple");
        let other = crate::import::account_id("Travel");
        db.write(|c| {
            c.execute_batch(&format!(
                "INSERT INTO accounts (account_id, institution, name, type) VALUES \
                 ('{apple}', 'Apple', 'Apple', 'credit'), ('{other}', 'Travel', 'Travel', 'credit');"
            ))
            .map_err(|e| e.to_string())
        })
        .unwrap();
        let to = |db: &mut Database, file: &str, text: &str, target: &Target| {
            import(db, file, text, target).map(|r| (r.0, r.1, r.3.account))
        };
        let accounts = |db: &Database| -> i64 {
            db.conn
                .query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))
                .unwrap()
        };
        // the card's account, by the bank's name ("Apple Card"), takes the file's last digits
        assert_eq!(
            to(&mut db, "export.ofx", CARD_OFX, &Target::Auto),
            Ok((
                "Apple".into(),
                2,
                "its name is in the bank's or the file's name".into()
            ))
        );
        assert_eq!(accounts(&db), 2);
        // and keeps the next files of the card
        assert_eq!(
            to(&mut db, "export.ofx", CARD_OFX, &Target::Auto),
            Ok((
                "Apple".into(),
                0,
                "the account this card's files went to before".into()
            ))
        );
        // another card of the same bank, with other last digits, gets an account of its own
        let second = CARD_OFX
            .replace("123456789012", "999988887777")
            .replace("<FITID>A", "<FITID>Z");
        assert_eq!(
            to(&mut db, "second.ofx", &second, &Target::Auto).map(|r| r.0),
            Ok("Apple Card".into())
        );
        assert_eq!(accounts(&db), 3);
        // an account chosen on the Import page, or named by the inbox folder, is used
        assert_eq!(
            to(
                &mut db,
                "second.ofx",
                &second,
                &Target::Account(other.clone())
            )
            .map(|r| (r.0, r.1)),
            Ok(("Travel".into(), 2))
        );
        assert_eq!(
            to(&mut db, "second.ofx", &second, &Target::Auto).map(|r| r.0),
            Ok("Travel".into())
        );
        assert_eq!(
            to(
                &mut db,
                "export.ofx",
                CARD_OFX,
                &Target::Named("apple".into())
            )
            .map(|r| (r.0, r.1)),
            Ok(("Apple".into(), 0))
        );
        assert!(to(&mut db, "x.ofx", CARD_OFX, &Target::Account("none".into())).is_err());
        // deleting the account forgets where the card's files went
        crate::import::delete_account(&mut db, &other).unwrap();
        let kept: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM settings WHERE key LIKE 'ofx_account:%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, 1);
    }

    #[test]
    fn import_is_idempotent_and_marks_card_payments() {
        let t = TempDir::new();
        let ctx = t.ctx("correct horse battery staple");
        let mut db = Database::open(&ctx, &mut Secrets::load(&ctx).unwrap()).unwrap();
        assert_eq!(
            import(&mut db, "apple.ofx", CARD_OFX, &Target::Auto)
                .map(|r| (r.0, r.1, r.2))
                .unwrap(),
            ("Apple Card".into(), 2, 2)
        );
        assert_eq!(
            import(&mut db, "apple.ofx", CARD_OFX, &Target::Auto)
                .map(|r| (r.0, r.1, r.2))
                .unwrap(),
            ("Apple Card".into(), 0, 2)
        );
        let detail: String = db
            .conn
            .query_row(
                "SELECT detail FROM transactions WHERE amount < 0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(detail, crate::report::CARD_PAYMENT);
        let mask: String = db
            .conn
            .query_row("SELECT mask FROM accounts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mask, "9012");
    }
}
