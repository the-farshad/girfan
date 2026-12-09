# Roadmap

girfan reads the statement files of banks and cards, checks them, and shows where the money
goes. Everything stays encrypted on your own computer; nothing is sent anywhere. This is the
plan, in the order the work is done. Each step ends with tests and a look at the pages in light
and dark mode, on a wide screen and a phone.

## 1. Control over your data

- [x] Each imported file keeps a list of the lines it holds, so it can be taken back out.
- [x] Delete an imported file: a page says what goes (transactions, orders, items, period,
      account) before anything is deleted; lines that another file also holds stay.
- [x] Delete an account, with its transactions and its files.
- [x] A check of every file: the format and how girfan knew it, the account and how girfan
      found it, the period, lines read, new and already there, lines that could not be read
      and why, money out and in, overlap with earlier files, gaps between files, dates in
      the future.
- [x] The history of imports shows each file's check.
- [x] Coverage of each account: the months its files cover, gaps marked, and when the next
      file is due; the Import page lists the files to download, and an alert says when one
      is late.
- [x] The Import page shows what each known file looks like (its columns).
- [x] The inbox is read every minute while girfan is unlocked, not only when a page opens.

## 2. Charts

- [x] A chart module drawing SVG on the server (no scripts, nothing loaded from outside):
      bars, paired bars for money in and out, stacked bars, horizontal bars, lines, small
      trend lines, and a calendar of days.
- [x] Colors checked for color-blind readers and for contrast in light and dark mode; a
      legend for two series or more; each chart's figures also as a table.

## 3. Overview

- [x] Figures: spent this month against last month, income, money left over, recurring
      charges a month.
- [x] Money in and out for each of the last 12 months, with what was left over.
- [x] Spending by category for each of the last 12 months.
- [x] This month by category against the average of the three months before.
- [x] Top merchants of the last 90 days.
- [x] A calendar of daily spending over the last six months.

## 4. Categories that are right

- [x] Built-in rules for common payees and bills (rent, utilities, phone, insurance,
      subscriptions, groceries, fuel, restaurants, pharmacies, travel, shopping) when the
      bank gives no category.
- [x] Your own rules: choose the category of a payee once, and it applies to every
      transaction of that payee, earlier and later.
- [x] Walmart items: a category from the words in each item's name when Walmart's file
      gives none, and your own choice on the item's page for every purchase of the item.

## 5. Pages for looking closer

- [x] Spending: a period to choose, each category against the period before, with its
      trend.
- [x] Merchants: who gets your money, how often, how much, the trend, and their category.
- [x] Accounts: each account's coverage, balance, money in and out by month, top merchants
      and files; delete from here.
- [x] Transactions: a chart of the shown transactions by month, more filters (money in or
      out, amounts), and a download of the shown transactions as CSV.

## 6. Walmart and recurring charges

- [x] Walmart: spending by month, categories over time, savings, and price changes of
      items bought again.
- [x] Recurring: the next 30 days on a timeline, the cost by category, and price changes.

## 7. Project

- [x] The web module split into parts: server, pages, charts.
- [x] Tests on GitHub for each push: formatting, lints and tests.
- [x] Settings page: alert limits and accounts.

## 8. PDF statements

- [x] Text from PDF statements, and the transaction lines in it (date, description,
      amount), the statement period and the account's last digits.
- [x] Each PDF's lines checked against its opening and closing balances. One that adds up
      and whose account girfan knows goes in by itself; otherwise the Import page shows what
      girfan read, for checking, as it does for the first CSV file of new columns.
- [x] Statements that hold several accounts (a credit union's savings and checking), each
      under a heading with its id and with its own balances: each account's lines are checked
      against its own balances and go to their own account; after the first statement, the
      next ones go in by themselves.
- [x] More layouts: dates such as SEP14 and 11-30-26, a "-" printed after every amount,
      balance forward and ending balance as dated lines, a member number under its label, a
      summary laid out beside the due date, and lines with only a balance.
- [x] Gaps between files said once all the files of an import are in, so files imported
      out of order do not report gaps that the others fill.
- [x] Spreadsheets (xlsx, xls, ods): each sheet with a line of columns is read as a CSV file.
- [x] Walmart's file for each order (xlsx): its items, and the order when the orders export
      does not have it; the name it gives is not read.

## 9. Walmart to the item, and themes

- [x] Every Walmart category, store, item and order opens a view of its own; filters for
      12 months, 2 years or all, each against the span before.
- [x] An item's price each time it was bought, on a time scale, and its spending by month
      against the same month a year before.
- [x] What you paid for things bought again against their first price, month by month.
- [x] Each order's items and total, and the card charge that paid for it; Walmart charges
      on the transaction lists open their order.
- [x] A menu down the side with an icon for each page, and rows that open with a click
      anywhere on them.
- [x] Themes chosen in Settings: Automatic, Denim, Sage, Night, Plum and Ocean, with the
      chart colors checked against each.
- [x] `girfan check`: how girfan reads files, as counts and with every letter and digit of
      their contents hidden, so a file it misreads can be reported without showing it. It
      answers the Import page's questions as you would, with a new account, so it shows how
      many files would need you; for a statement whose lines do not add up, it names the
      lines with an amount the size of the gap.

## 10. Walmart Invoice Exporter, the browser extension, and a new look

- [x] Walmart Invoice Exporter's exports: its Excel workbook (Qty and Status columns), Quick
      Export and JSON, besides its CSV files; payments in parts apart by ";" as well as "||".
- [x] Walmart: what stands out (average and biggest order, busiest day, most bought), the
      items not had as ordered, CSV downloads of orders and items, and printable receipts.
- [x] An OFX, QFX or QBO file goes to the account chosen for it, or to the one named after
      its card, instead of always to an account of its own.
- [x] Delete all data from Settings, with nothing erased left in the saved file.
- [x] Choices saved as they are made, filters shown as they change, and many files imported
      in parts with progress, by one small script served by girfan.
- [x] A browser extension that sends the statements downloaded from your bank's sites to
      girfan, with a pairing code.
- [x] A new look: an indigo denim menu with a stitched edge, serif headings, the figures in
      one strip, fewer boxes, a tab bar on phones, and an indigo-led chart palette checked
      for color vision.
- [ ] Business expenses: mark an order's items as business purchases, and download them.
- [ ] Reconciliation: for one card, each Walmart charge with its order, and the ones
      without.
