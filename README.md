# girfan

Your bank accounts, credit cards and spending in one place, on your own computer. Bank data
comes through [Plaid](https://plaid.com); everything girfan keeps is encrypted on disk. It has a
dashboard in the terminal and the same dashboard as a local web page.

*Girfan* (گیرفان) is Kurdish for "pocket".

## What it shows

- Balances of every account, and your net worth
- Credit cards: balance, limit used, statement, minimum payment, due date
- Spending per month, and this month by category
- Transactions across all banks, with search
- Alerts: card payments due soon or overdue, cards near their limit, large charges, banks
  that need you to log in again or have not synced lately

## Security

- Read-only: girfan asks Plaid only for transactions and, where offered, card details. It
  never asks for full account numbers and cannot move money.
- Your bank login happens on your bank's page or in Plaid's window; girfan never sees it.
- The database is opened in memory only and saved encrypted (AES-256-GCM). Plaid keys, bank
  tokens and the database key are in a file encrypted with your passphrase (scrypt). Files
  are readable by you only.
- The web page listens on 127.0.0.1 only, while it runs, and needs a one-time address. It
  loads nothing from outside, except Plaid's script on the page that links a bank.

## Install

```sh
cargo build --release
cp target/release/girfan ~/.local/bin/
```

### Docker

```sh
mkdir -p data                                   # first, so the folder belongs to you
docker compose build
docker compose run --rm test                    # the tests (no network)
docker compose run --rm --service-ports girfan  # the page: open the address it prints
```

girfan asks for your passphrase each time it starts and does not store it; Ctrl-C stops it.
The page is published on that computer's 127.0.0.1:8080 only. The encrypted data and the
inbox are in `./data/girfan/`. Other commands work the same way, such as
`docker compose run --rm girfan dash`. If `id -u` is not 1000, set `GIRFAN_UID` and
`GIRFAN_GID` in a `.env` file; `GIRFAN_DATA` and `GIRFAN_PORT` change the folder and the port.

## Use

Create a free account at [dashboard.plaid.com](https://dashboard.plaid.com). Its Trial plan
allows 10 linked banks, and a removed bank does not give its slot back, so try everything in
Sandbox (fake data) first.

```sh
girfan --sandbox keys          # client_id and Sandbox secret, from the Plaid dashboard
girfan --sandbox link --test   # link Plaid's test bank
girfan --sandbox               # the dashboard
girfan --sandbox web           # the dashboard in your browser

girfan keys                    # client_id and Production secret
girfan search chase            # is a bank supported? (uses none of your links)
girfan link                    # link a bank in your browser
girfan sync                    # fetch new data
girfan                         # the dashboard
```

Other commands: `tx` (search transactions), `import` (statement files), `banks`, `unlink`, and
`set big-charge` / `set due-days` for the alerts. Run `girfan help` for details.

## Statement files

Without Plaid, girfan reads the statement files banks let you download: OFX, QFX and QBO
(such as Apple Card's export from the Wallet app) and CSV. Prefer OFX, QFX or QBO where your
bank offers them: they name the account and give each transaction an id, so files that
overlap add nothing twice. CSV files carry no ids; girfan tells their transactions apart by
date, amount and description.

- **Import page:** `girfan web`, then Import. Choose files and, for CSV, the account. The
  first CSV file with new columns shows its first lines and asks which column is the date,
  description, amount, and so on; later files with the same columns are read directly.
- **Inbox:** put files in `~/.local/share/girfan/inbox/`, CSV files in a folder named after
  their account (`inbox/Checking/`). girfan reads them whenever it starts, then deletes them;
  files it cannot read stay, with a message.
- **Command:** `girfan import FILE...`, with `--name ACCOUNT` for a CSV file.
- **Walmart:** the order and item CSV files of Walmart's data export are known by their
  columns. The Walmart page shows what you bought, by category and item; it adds nothing to
  your spending, since your card statements already hold those charges. Addresses, delivery
  notes and receipt barcodes are not read.

Uploaded files are held in memory only until they are read. The Import page lists every file
imported, with its account, period and number of new transactions.

Data is kept in `~/.local/share/girfan/` (or `$XDG_DATA_HOME/girfan/`). For unattended syncs,
`GIRFAN_PASSPHRASE_FILE` names a file holding the passphrase; anyone who can read that file
can unlock your secrets.

## Tests

```sh
cargo test
```

The tests need no network and no Plaid keys.

## License

GNU General Public License v3.0; see [LICENSE](LICENSE).
