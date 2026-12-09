# girfan

Your bank accounts, credit cards and spending in one place, on your own computer. girfan reads
the statement files your banks and cards let you download; everything it keeps is encrypted on
disk. It has a dashboard in the terminal and the same dashboard as a local web page.

*Girfan* (گیرفان) is Kurdish for "pocket".

## What it shows

- Spending per month, this month by category, and income
- Recurring charges: subscriptions and bills, what they cost a month and a year, when each
  comes next, and which have stopped
- Transactions across all accounts, by month, with search
- Walmart orders: by category, item and store, what each thing cost every time you bought
  it, how prices changed, what came canceled or unavailable, and the card charge that paid
  for each order
- Balances and net worth, where the statement files give balances (OFX, QFX and QBO do)
- Alerts: large charges, and subscriptions whose price went up

## Security

- girfan does not connect to the internet: it reads only the statement files you give it,
  and never needs your bank login.
- The database is opened in memory only and saved encrypted (AES-256-GCM). Its key is in a
  file encrypted with your passphrase (scrypt). Files are readable by you only.
- The web page listens on 127.0.0.1 only, while it runs, and needs a one-time address. It
  loads nothing from outside. Its one script, served by girfan itself, saves a choice as you
  make it and sends many files in parts; every page works without it.
- The browser extension (see below) tells girfan only the names of the files you download
  from your bank's sites, with a pairing code; girfan reads them from your downloads folder.

## Install

```sh
cargo build --release
cp target/release/girfan ~/.local/bin/
```

### Docker

```sh
./start.sh                       # build and start girfan; it keeps running, also after a restart
```

The first build takes a few minutes; later ones, after `git pull`, take seconds. Then open <http://127.0.0.1:8080> on that computer. The first time, choose a passphrase there
(at least 12 characters, typed twice); later, type it to unlock your data. The passphrase is
not stored: after a restart, girfan is locked until you type it again, and Lock on the page
locks it at once. `docker compose down` stops girfan.

The page is published on that computer's 127.0.0.1:8080 only. The encrypted data and the
inbox are in `./data/girfan/`; files put in the inbox are read when you open the page. Other
commands work too, such as `docker compose run --rm girfan dash`, and
`docker compose run --rm test` runs the tests. `GIRFAN_DATA` and `GIRFAN_PORT` change the
folder and the port.

**Your accounts.** A file `accounts.csv` sets up your accounts before any statement arrives,
each with its inbox folder and ready to choose on the Import page:

```
account,kind
Checking,bank
Travel Card,card
```

Put it in `./config/`, or keep it in a private git repository and name that repository in
`.env` (`GIRFAN_CONFIG_GIT=https://github.com/you/your-repo.git`): `start.sh` then clones it,
and pulls it each time. Outside Docker, `GIRFAN_ACCOUNTS` names the file.

## Use

```sh
girfan import FILE...          # read statement files
girfan                         # the dashboard in the terminal
girfan web                     # the dashboard in your browser
girfan serve                   # the dashboard kept running, unlocked on the page
```

Other commands: `tx` (search transactions), `banks` (your accounts), `set big-charge` /
`set due-days` for the alerts, and `check` and `pdf-layout` (see Checking files below). Run `girfan help` for details. The Settings page of the web
dashboard sets the alerts too, whether each account is a bank account or a credit card, and
the theme of the pages: Denim, Sage, Night, Plum or Ocean, or Automatic (Denim, or Night when
your device is set to dark). A choice there, on the Merchants page or on an item's page is
saved as you make it. On a phone, the pages used most are along the bottom of the screen.

## Statement files

girfan reads the statement files banks let you download: OFX, QFX and QBO (such as Apple
Card's export from the Wallet app), CSV, spreadsheets (xlsx, xls and ods: each sheet with a line
of columns is read as a CSV file would be), and PDF statements. Prefer OFX, QFX or QBO where your
bank offers them: they name the account and give each transaction an id, so files that
overlap add nothing twice. Such a file goes to the account you choose, else to the account
its card's files went to before, else to an account whose name is in the bank's or the file's
name (when that account's last digits, if known, are the file's), else to a new account. CSV files and PDF statements carry no ids; girfan tells their
transactions apart by date, amount and description.

- **Import page:** `girfan web`, then Import, and choose files, as many as you like: they go
  in parts, with a bar that shows how far it got. The first CSV file with new
  columns shows its first lines and asks which column is the date, description, amount, and
  so on; later files with the same columns are read directly.
- **Inbox:** put files in `~/.local/share/girfan/inbox/`. girfan reads them whenever it
  starts, then deletes them; files it cannot read stay, with a message. A CSV file whose
  account girfan cannot tell goes in a folder named after its account (`inbox/Checking/`).
- **Command:** `girfan import FILE...`, with `--name ACCOUNT` to choose a CSV file's account.

girfan finds the account of each CSV file by itself, in this order: an account whose whole
name is in the file's name or in a title line above its columns (such as "Checking
Transactions Jan 01 - Dec 06"); the account that files with the same columns went to last
time; and, for the card exports girfan knows by their columns, the account named after that
card, or a new account for it. When none of these tells, the Import page asks. Choosing an
account on the Import page sends the files there instead.
- **Walmart:** the order and item CSV files of Walmart's data export are known by their
  columns, and so is the file Walmart lets you download for each order (xlsx: its items, then
  its details). So are the exports of the Walmart Invoice Exporter browser extension: its CSV
  files, its Excel workbook (an Orders and an Items sheet), its Quick Export and its JSON; an
  item already read from another of them is not counted twice, and a Quick Export item without
  a price yet is left for the full export. An order's own file adds its items, and the order itself when the orders export
  does not have it. The Walmart page shows what you bought, by month, category, item and store; it adds
  nothing to your spending, since your card statements already hold those charges. Names,
  addresses, delivery notes, tracking numbers and receipt barcodes are not read.
  - Each category and store opens the page for it alone, over 12 months, 2 years or all
    the time, against the same span before.
  - Each item opens its own page: its price each time you bought it, what it cost each
    month against the same month a year before, and every purchase.
  - Each item has a category: the one Walmart's file gives, or else the one the words in its
    name tell ("eggs" and "milk" are Food, "detergent" Household, "shampoo" Personal care),
    or Other when no word tells. On the item's page you can choose another category; it
    holds for every purchase of that item, earlier and later.
  - "Prices you paid" compares, each month, what you paid for things you had bought
    before with the first price you paid for them.
  - "At a glance": what an order cost on average, the biggest order, the day of the week
    you order most, and what you buy most often. "Not as ordered": the items canceled,
    returned, refunded, unavailable or substituted, and what they cost.
  - The orders and their items of the period shown download as CSV files with the columns
    Walmart Invoice Exporter uses, which girfan reads back. Each order prints as a receipt.
  - Each order opens its items, what its total is made of, and the card charge that paid
    for it: a Walmart charge of the same amount from 3 days before the order to 10 days
    after, or, for an order paid in parts, of each card's part. Walmart charges on the
    transaction lists link back to their order.

**PDF statements.** For banks and cards that offer only PDF statements, girfan reads the text
of the PDF with `pdftotext` (from Poppler, the `poppler-utils` package; the Docker image has
it), through a pipe, so the statement is not written to disk. In the text it finds the
statement period, the account's last four digits, the opening and closing balances, and each
line with a date, a description and an amount. Whether an amount is money in or out comes from
its column (Deposits, Withdrawals), else its sign, else its section (Payments and credits,
Purchases). The lines are then added up and checked against the opening and closing balances.
A statement that holds several accounts, such as a credit union's savings and checking, each
under a heading with its id and with its own balances, is read as one part per account: the
lines of each are checked against its own balances and go to their own account.

A statement whose lines add up goes in by itself when girfan knows its account: by its name in
the file's name or first lines, or by its last digits. Otherwise the Import page shows what
girfan read, for checking, and asks for the account; its last digits are kept, so the next
statements of the account go in by themselves. For a statement that holds several accounts,
the Import page asks for the account of each, once; the next statements of the same accounts
go in by themselves. Scanned statements (pictures of the pages, without text) cannot be read.

When the files of an import are all in, girfan says where an account has no lines for more
than five weeks between files: a file for those weeks may be missing. Files can come in any
order; a gap that another of them fills is not reported.

**Checking files without showing them.** `girfan check FILE...` (or a folder) reads files as
an import would, into a database in memory that is not kept, and reports what girfan made of
each, without any of what it holds:

- its kind and how girfan knew it, the account it would go to and why, how many lines it read
  and why it left any out, the months they cover, and counts of money in and out, card
  payments, transfers, income and lines without a category;
- its columns and first lines, and for new columns girfan's guess of which is which; for a
  PDF statement, whether each part was found and whether its lines add up to its balances,
  with its whole layout when they do not, and the lines with an amount the size of the gap;
- for a PDF statement the Import page would ask about, what then goes in when answered there
  with a new account, so the report shows how many files would need you;
- across the files, each account, the months without any line, the gaps between files, and
  how many Walmart orders found the card charge that paid them.

Descriptions, names, amounts and dates are not shown: anything quoted from a file has its
letters as x and its digits as 9, but for the words statements use for columns and balances,
and month names. It needs no passphrase, writes nothing, and with Docker runs as:

```sh
docker compose run --rm -v /path/to/statements:/check:ro girfan check /check
```

Its report can be shared to get a file girfan misreads fixed. `girfan pdf-layout FILE` prints
the same for PDF statements alone, with the layout of each.

Uploaded files are held in memory only until they are read. The Import page lists every file
imported, with its account, period and number of new transactions.

## Browser extension

The `extension` folder holds girfan's browser extension for Chrome, Edge and Firefox. When a
statement or export you download from one of your bank's sites finishes downloading, it tells
girfan the file's name, and girfan reads the file from your downloads folder and imports it,
as if you had chosen it on the Import page. Your bank logins stay in your browser.

1. Load the folder as an unpacked extension (Chrome and Edge: Extensions, Developer mode,
   Load unpacked; Firefox: about:debugging, This Firefox, Load Temporary Add-on).
2. In girfan's Settings, make a pairing code. In the extension, type girfan's address (shown
   next to the code), the code, and your bank's sites, one per line (Capital One, Discover and
   Apple Card are there to begin with; add your credit union's).
3. girfan reads the files from `GIRFAN_DOWNLOADS`, else from `~/Downloads`. With Docker, that
   folder is mounted read-only.

The extension's button shows each account's newest transaction, the ones whose newer files
are due, and the files it sent lately.

## Recurring charges

The Recurring page lists the charges that come back on a schedule: weekly, every two weeks,
monthly, every three or six months, or yearly. girfan groups charges by payee (the words of
the description, without the phone, store and reference numbers that change), and keeps a
group when most of its charges are the usual time apart: three charges or more, or two for a
yearly or half-yearly one. Weekly and two-weekly charges must also cost about the same each
time, so groceries are not taken for a subscription. A payee that bills several plans, such
as an app store, is split by amount.

For each one the page shows the next date, the amount (an average for bills that vary), the
cost in a year, and the last change of price in a year. A timeline shows the charges of the
next 30 days. A charge missing from the newer statements of its account is listed as no
longer charged. The overview shows what comes up in the next 30 days; a bill of about its usual
amount is not reported as a large charge, and a subscription whose price went up is.

## Data

Data is kept in `~/.local/share/girfan/` (or `$XDG_DATA_HOME/girfan/`). Settings, Delete all
data, erases every account, transaction, imported file and Walmart order, and your category
rules and choices; the passphrase, the theme and the alert limits stay. For unattended imports,
`GIRFAN_PASSPHRASE_FILE` names a file holding the passphrase; anyone who can read that file
can unlock your secrets.

## Tests

```sh
cargo test
```

The tests need no network. On GitHub, each push runs the formatting check, the lints
(`cargo clippy`) and the tests.

## License

GNU General Public License v3.0; see [LICENSE](LICENSE).
