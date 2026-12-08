//! girfan: your bank accounts, cards and spending, kept on your own computer.

mod csv;
mod import;
mod ofx;
mod report;
mod store;
mod tui;
mod util;
mod walmart;
mod web;

use chrono::{Duration, Local};
use clap::{Parser, Subcommand, ValueEnum};
use report::Filter;
use rusqlite::params;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use store::{Ctx, Database, Secrets};

#[derive(Parser)]
#[command(
    name = "girfan",
    version,
    about = "Your bank accounts, cards and spending, on your own computer.\n\
                                             Read from your statement files; everything is stored encrypted here."
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the dashboard in the terminal (the default)
    Dash,
    /// List transactions
    Tx {
        /// Words in the description, merchant or category
        words: Vec<String>,
        /// Only the last N days
        #[arg(long)]
        days: Option<i64>,
        /// Only accounts whose bank, name or last 4 digits match
        #[arg(long)]
        account: Option<String>,
        /// At most this many
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Keep the dashboard running for your browser, as on a server or in Docker: it stays
    /// locked until you type your passphrase on the page
    Serve,
    /// Show the dashboard in your browser
    Web {
        /// Print the address instead of opening a browser
        #[arg(long)]
        no_browser: bool,
    },
    /// Import statement files: OFX, QFX or QBO (such as Apple Card's export), or CSV
    Import {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// For OFX, QFX and QBO, the account name to show (default: taken from the file); for
        /// CSV, an account girfan already has (default: the one used for the same columns last)
        #[arg(long)]
        name: Option<String>,
    },
    /// List your accounts
    Banks,
    /// Alert settings: big-charge in dollars (default 500), due-days (default 5)
    Set { key: SetKey, value: f64 },
}

#[derive(Clone, ValueEnum)]
enum SetKey {
    BigCharge,
    DueDays,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("girfan: {e}");
            ExitCode::FAILURE
        }
    }
}

fn sql(e: rusqlite::Error) -> String {
    format!("database: {e}")
}

fn run(cli: Cli) -> Result<(), String> {
    let ctx = Ctx::from_env();
    if let Some(Cmd::Serve) = cli.cmd {
        return web::serve_locked(ctx.dir);
    }
    let mut secrets = Secrets::load(&ctx)?;
    let cmd = cli.cmd.unwrap_or(Cmd::Dash);

    let mut db = Database::open(&ctx, &mut secrets)?;
    for m in import::refresh(&ctx, &mut db) {
        eprintln!("girfan: {m}");
    }
    let today = Local::now().date_naive();
    let style = tui::Style::new(std::io::stdout().is_terminal());
    match cmd {
        Cmd::Dash => print!(
            "{}",
            tui::dashboard(&db.conn, today, &style, tui::width()).map_err(sql)?
        ),
        Cmd::Tx {
            words,
            days,
            account,
            limit,
        } => {
            let filter = Filter {
                text: Some(words.join(" ")),
                since: days
                    .filter(|d| *d > 0)
                    .map(|d| (today - Duration::days(d)).to_string()),
                account,
                limit,
                ..Filter::default()
            };
            let rows = report::transactions(&db.conn, &filter).map_err(sql)?;
            println!(
                "{}",
                tui::transaction_lines(&rows, &style, tui::width()).join("\n")
            );
        }
        Cmd::Serve => unreachable!("handled before the secrets are opened"),
        Cmd::Web { no_browser } => web::serve(&ctx, &mut db, !no_browser)?,
        Cmd::Import { files, name } => {
            let target = name.map_or(import::Target::Auto, import::Target::Named);
            for f in files {
                let data = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                let file = f
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                match import::statement(&mut db, &file, &data, &target, None)? {
                    import::Outcome::Done(m) => eprintln!("girfan: {m}"),
                    import::Outcome::Setup => eprintln!(
                        "girfan: {file}: new CSV columns; add one such file on the Import page of girfan web, \
                         and this command reads the rest"
                    ),
                }
            }
        }
        Cmd::Banks => {
            let mut st = db
                .conn
                .prepare("SELECT COALESCE(name, ''), mask, type FROM accounts ORDER BY name")
                .map_err(sql)?;
            let rows: Vec<(String, Option<String>, Option<String>)> = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(sql)?
                .collect::<rusqlite::Result<_>>()
                .map_err(sql)?;
            for (name, mask, kind) in &rows {
                let shown =
                    name.clone() + &mask.as_ref().map(|m| format!(" ··{m}")).unwrap_or_default();
                let kind = if report::is_debt(kind.as_deref()) {
                    "credit card"
                } else {
                    "bank account"
                };
                println!("{shown:<40} {kind}");
            }
            if rows.is_empty() {
                eprintln!("girfan: no accounts yet; import a statement file: girfan import FILE");
            }
        }
        Cmd::Set { key, value } => {
            let key = match key {
                SetKey::BigCharge => "big_charge",
                SetKey::DueDays => "due_days",
            };
            db.write(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                    params![key, value.to_string()],
                )
                .map_err(sql)
            })?;
            eprintln!("girfan: {} set to {value}", key.replace('_', "-"));
        }
    }
    Ok(())
}
