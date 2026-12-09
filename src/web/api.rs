//! What girfan's browser extension asks of girfan. The extension watches the downloads of your
//! bank's sites; when one finishes it sends the file's name, and girfan reads that file from the
//! downloads folder and imports it. Each request carries the pairing code shown in Settings.
//!
//! - POST /api/download, the file's name as the body: imports the file.
//! - GET /api/status: each account and the date of its newest transaction, as JSON.

use super::*;

/// The settings key of the pairing code.
pub(super) const CODE: &str = "extension_code";

/// The folder the extension's downloads are read from: GIRFAN_DOWNLOADS, else ~/Downloads.
pub(super) fn downloads() -> Option<PathBuf> {
    std::env::var_os("GIRFAN_DOWNLOADS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")))
        .filter(|d| d.is_dir())
}

/// The pairing code, if one was made.
pub(super) fn code(c: &Connection) -> Option<String> {
    c.query_row("SELECT value FROM settings WHERE key = ?1", [CODE], |r| {
        r.get(0)
    })
    .ok()
}

/// Makes a new pairing code; the old one stops working.
pub(super) fn new_code(db: &mut Database) -> String {
    let code = hex(&random::<16>());
    match db.write(|c| {
        c.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [CODE, code.as_str()],
        )
        .map_err(|e| e.to_string())
    }) {
        Ok(_) => "Made a new pairing code: type it in girfan's extension.".into(),
        Err(e) => e,
    }
}

/// The Settings section of the extension: girfan's address, the pairing code, the folder.
pub(super) fn section(c: &Connection, host: &str, downloads: Option<&Path>) -> String {
    let code = match code(c) {
        Some(k) => format!(
            "<p>Pairing code: <code>{}</code></p><form method=post action='/settings/extension'>\
             <button class=quiet>Make a new code</button></form>",
            esc(&k)
        ),
        None => "<form method=post action='/settings/extension'><button>Make a pairing code</button></form>"
            .into(),
    };
    let folder = match downloads {
        Some(d) => format!(
            "girfan reads the files from <code>{}</code>.",
            esc(&d.display().to_string())
        ),
        None => "girfan has no downloads folder to read the files from: set GIRFAN_DOWNLOADS to the \
                 folder your browser saves downloads in (in Docker, mount that folder and set it to where \
                 it is mounted)."
            .into(),
    };
    format!(
        "<section class=panel><h2>Browser extension</h2><p class=mut>girfan's extension (the <code>extension</code> \
         folder of girfan) sends each statement or export you download from your bank's site to girfan, so it \
         goes in by itself. In the extension, type girfan's address <code>http://{}</code> and the pairing code. \
         {folder}</p>{code}</section>",
        esc(host)
    )
}

/// The answer to the extension's request REQ for PATH.
pub(super) fn answer(app: &mut App, req: &mut Request, path: &str) -> Page {
    let given = header(req, "Authorization")
        .and_then(|a| a.strip_prefix("Bearer "))
        .unwrap_or("")
        .trim()
        .to_string();
    let Some(code) = code(&app.db.conn) else {
        return reply(
            403,
            "text/plain",
            "Make a pairing code in girfan's Settings first.",
            &[],
        );
    };
    if !same(&given, &code) {
        return reply(
            403,
            "text/plain",
            "The pairing code is not girfan's: copy it again from Settings.",
            &[],
        );
    }
    match (req.method(), path) {
        (Method::Post, "/api/download") => {
            let mut name = String::new();
            let _ = req.as_reader().take(1000).read_to_string(&mut name);
            let (code, text) = app.import_download(name.trim());
            reply(code, "text/plain; charset=utf-8", text, &[])
        }
        (Method::Get, "/api/status") => match status(&app.db.conn) {
            Ok(json) => reply(200, "application/json", json, &[]),
            Err(e) => reply(500, "text/plain", e.to_string(), &[]),
        },
        _ => reply(404, "text/plain", "not found", &[]),
    }
}

/// The file kinds girfan reads.
const KINDS: &[&str] = &[
    "csv", "ofx", "qfx", "qbo", "pdf", "xlsx", "xls", "ods", "json",
];

impl App<'_> {
    /// Imports the file NAME of the downloads folder: (status code, what happened).
    fn import_download(&mut self, name: &str) -> (u16, String) {
        let plain = !name.is_empty()
            && !name.contains(['/', '\\', '\0'])
            && name != ".."
            && Path::new(name)
                .extension()
                .is_some_and(|x| KINDS.contains(&x.to_string_lossy().to_lowercase().as_str()));
        if !plain {
            return (400, format!("Not a statement file girfan reads: {name}"));
        }
        let Some(dir) = self.downloads.clone() else {
            return (
                409,
                "girfan has no downloads folder: see its Settings.".into(),
            );
        };
        let path = dir.join(name);
        let data = match std::fs::metadata(&path) {
            Ok(m) if m.is_file() && m.len() as usize <= UPLOAD_LIMIT => std::fs::read(&path),
            Ok(_) => {
                return (
                    413,
                    format!("{name}: not a file girfan reads, or too large"),
                );
            }
            Err(e) => Err(e),
        };
        let data = match data {
            Ok(d) => d,
            Err(e) => return (404, format!("{name}: {e}")),
        };
        let since = import::last_import(&self.db.conn);
        let mut log = vec![];
        self.add(name.to_string(), data, Target::Auto, &mut log);
        let waiting = log.is_empty();
        log.extend(self.gaps(since));
        let text = if waiting {
            format!("{name}: girfan needs to know its columns; see its Import page.")
        } else {
            log.join("\n")
        };
        // the next page shows it too
        let earlier = std::mem::take(&mut self.flash);
        self.flash = text.clone() + if earlier.is_empty() { "" } else { "\n" } + &earlier;
        (200, text)
    }
}

/// Each account and the date of its newest transaction, and whether newer files are due.
fn status(c: &Connection) -> rusqlite::Result<String> {
    let accounts: Vec<serde_json::Value> = rp::coverage(c, Local::now().date_naive())?
        .into_iter()
        .map(|k| {
            serde_json::json!({
                "name": k.name,
                "newest": k.last.map(|d| d.to_string()),
                "late": k.late || k.last.is_none(),
            })
        })
        .collect();
    Ok(serde_json::json!({ "accounts": accounts }).to_string())
}
