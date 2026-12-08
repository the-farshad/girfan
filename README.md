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
- Walmart orders by category and item
- Balances and net worth, where the statement files give balances (OFX, QFX and QBO do)
- Alerts: large charges, and subscriptions whose price went up

## Security

- girfan does not connect to the internet: it reads only the statement files you give it,
  and never needs your bank login.
- The database is opened in memory only and saved encrypted (AES-256-GCM). Its key is in a
  file encrypted with your passphrase (scrypt). Files are readable by you only.
- The web page listens on 127.0.0.1 only, while it runs, and needs a one-time address. It
  loads nothing from outside.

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

Other commands: `tx` (search transactions), `banks` (your accounts), and `set big-charge` /
`set due-days` for the alerts. Run `girfan help` for details.

## Statement files

girfan reads the statement files banks let you download: OFX, QFX and QBO
(such as Apple Card's export from the Wallet app) and CSV. Prefer OFX, QFX or QBO where your
bank offers them: they name the account and give each transaction an id, so files that
overlap add nothing twice. CSV files carry no ids; girfan tells their transactions apart by
date, amount and description.

- **Import page:** `girfan web`, then Import, and choose files. The first CSV file with new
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
  columns. The Walmart page shows what you bought, by category and item; it adds nothing to
  your spending, since your card statements already hold those charges. Names, addresses,
  delivery notes, tracking numbers and receipt barcodes are not read.

Uploaded files are held in memory only until they are read. The Import page lists every file
imported, with its account, period and number of new transactions.

## Recurring charges

The Recurring page lists the charges that come back on a schedule: weekly, every two weeks,
monthly, every three or six months, or yearly. girfan groups charges by payee (the words of
the description, without the phone, store and reference numbers that change), and keeps a
group when most of its charges are the usual time apart: three charges or more, or two for a
yearly or half-yearly one. Weekly and two-weekly charges must also cost about the same each
time, so groceries are not taken for a subscription. A payee that bills several plans, such
as an app store, is split by amount.

For each one the page shows the next date, the amount (an average for bills that vary), and
the cost in a year. A charge missing from the newer statements of its account is listed as no
longer charged. The overview shows what comes up in the next 30 days; a bill of about its usual
amount is not reported as a large charge, and a subscription whose price went up is.

## Data

Data is kept in `~/.local/share/girfan/` (or `$XDG_DATA_HOME/girfan/`). For unattended imports,
`GIRFAN_PASSPHRASE_FILE` names a file holding the passphrase; anyone who can read that file
can unlock your secrets.

## Tests

```sh
cargo test
```

The tests need no network.

## License

GNU General Public License v3.0; see [LICENSE](LICENSE).
