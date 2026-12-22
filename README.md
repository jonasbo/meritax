# meritax

A Windows desktop app that tracks an ETF portfolio and calculates the Belgian capital gains tax that started in 2026. It is written in Rust, with a Dutch interface.

It is a calculation aid, not tax advice.

## What it does

- Shows a dashboard with the portfolio's growth, return, monthly results, regions, countries and costs.
- Lists positions with their unrealised gains, and how much gain is still free of tax this year.
- Calculates gains with the oldest units sold first, per securities account, and leaves fees out.
- Follows share splits, so units and prices from before a split stay as you entered them.
- Values units bought before 2026 at the closing price of 31 December 2025, or at a higher average purchase price for sales until the end of 2030.
- Applies losses, the yearly exemption and the carried-over exemption per person, and splits joint accounts.
- Shows what a sale would cost in tax before you make it.
- Imports transactions from the CSV or Excel file that your bank or broker exports.
- Compares your mix of regions, emerging markets, gold and silver with a target, and suggests what to buy with your next deposit.
- Projects the portfolio from a monthly deposit and an expected return, after tax and inflation.
- Plans the year end: which units to sell and buy back so that their gain uses up your exemption, what that costs, and how likely later tax must be for it to pay off.
- Knows the stock exchange tax per ETF (0.12%, 0.35% or 1.32%), and marks it as estimated until you fill it in.
- Exports the sales and yearly results as CSV.
- Updates prices by itself and keeps running in the notification area, where its icon shows the day's result.

Bond funds, crypto, options, insurance products and holdings of 20% or more are not supported. The tax rules follow published summaries of the law and of circular 2026/C/74, not the full text of the circular.

## Install

Download [the installer](https://github.com/jonasbo/meritax/releases/latest/download/MeritaxApp-win-Setup.exe) from the [releases](https://github.com/jonasbo/meritax/releases). It needs no administrator rights. The installer is not signed, so Windows may warn about an unknown publisher.

When there is a newer version, a button at the top of the app leads to "Over", where you install it. Your database stays where it is when you update or uninstall.

## Your data

Everything stays in one SQLite file on your computer: `%LOCALAPPDATA%\meritax\meritax.db`. Set `MERITAX_DB` to use another file. Three services are asked for data, and nothing else leaves your computer:

- Updating prices sends ticker symbols and the date of your first holding to Yahoo Finance, to get current and past prices and share splits. This happens at the start, then every 15 minutes, and when you click "Koersen bijwerken".
- When a dollar transaction has no exchange rate, the app sends its date to the European Central Bank to get the rate. This also happens at the start of the app, while you fill in the form and while you check a bank file.
- At its start and then once a day, the installed app asks GitHub whether there is a newer version. It sends nothing about you or your portfolio, and downloads an update only when you click for it.

This repository is public. Never commit a database or a real `transacties.json`; both are in `.gitignore`, and all sample data is invented.

## In the notification area

Closing the window keeps meritax running in the notification area. Its icon is the day's return in percent, in green for a gain and red for a loss, and pointing at it shows the amount. Click the icon to open the window, or right-click it to update the prices or to quit. Windows may hide a new icon behind the arrow beside the clock; drag it to the taskbar to keep it in sight.

Under "Beheer" you can change how often prices update (15 minutes at the least) or turn that off, let closing the window quit the app, and start meritax with Windows. Started that way, it shows only the icon.

## Importing a bank's file

"Importeer bankbestand" on the "Transacties" screen reads any CSV or Excel table with one transaction per row. It guesses which column holds what from the column names; you correct that where needed, and it is remembered for the next file with the same columns.

Nothing is stored until you confirm. Rows already recorded, rows whose amounts don't add up and rows that may already be in your opening position are left out unless you switch them on. The app backs up the database first, and checks with the tax engine that you never sell more than you hold.

## The year-end planner

Selling and buying back resets the purchase price, so a gain within this year's exemption is not taxed later. The planner sells the oldest units first, stays within every owner's exemption with a margin for rising prices, and leaves out orders that cost more than they can save. It counts the stock exchange tax on both orders, broker fees, the spread and the additional exemption you no longer carry over. It proposes whole units and orders nothing.

Number 101 of circular 2026/C/74 says that you choose when to take gains, and that making the best use of the exemptions is not abuse. The part of the circular that was readable says nothing explicit about buying back the same fund straight away.

## The growth chart

The value of each day is the units held times that day's closing price. Without a price from the last week, the last known one is used and the line is dashed. The return is time-weighted, so money added or taken out does not count as gain. Units without a purchase date are counted from 31 December 2025.

## Exchange rates and share splits

Prices in dollars, pounds and pence are converted to euros at Yahoo's rate: the current one for the current price, and that of the day for past prices.

A dollar transaction without a rate of its own uses the ECB's reference rate of its execution date, or of the last working day before it. The rate you type always wins. Until a rate is known, the cost is estimated from the net amount.

Enter transactions and the closing price of 2025 as they were on their own day. A split changes everything before its date. "Koersen bijwerken" records the splits that Yahoo reports. If you held units before such a split, a bar at the top asks whether to convert them or whether you already entered them in new units; nothing is converted until you answer. Under "Beheer" you can change that answer, or add a split yourself. Units after a reverse split are rounded to 6 decimals.

## The target mix

An ETF counts for each region by its stored split, which you can change under "Beheer". A fund without a split counts as gold or silver if its name or category says so, unless it is about mining. The suggestion only buys, in whole units, and picks the combination with the smallest squared distance to the target. Fees and the stock exchange tax are left out.

## The projection

Every year has the same return, so it is a calculation and not a forecast. The tax is what selling everything on that date would cost, with the exemptions per owner. Years without their own amounts under "Beheer" use the latest known ones.

## Build

Install [Rust](https://rustup.rs) and, on Windows, the Visual Studio C++ build tools. Then:

```
cargo run --release -p meritax-app
cargo test --workspace
```

To check whether an old `transacties.json` imports cleanly, without storing or printing any amounts:

```
cargo run -p meritax-store --example check_import -- path\to\transacties.json
```

## Release

Raise `version` in `Cargo.toml` and merge that into `main`. The Windows workflow tests the installer and an update, and publishes a [GitHub release](https://github.com/jonasbo/meritax/releases) if that version has none yet. Installed apps find it at their next start.

[Velopack](https://velopack.io) makes the installer and the update package. Its package ID is `MeritaxApp` and must not become `meritax`: Velopack installs into `%LOCALAPPDATA%\<package ID>` and empties that folder when it installs or uninstalls, and `%LOCALAPPDATA%\meritax` holds the database.

## Icon

`crates/app/icon/icon.svg` is the design. `icon-small.svg` is a simpler version with thicker lines, for the window and for sizes up to 40 pixels. `icon.ico` holds both, from 16 to 256 pixels, for the program and the installer. Make it again when you change a drawing.

## Code

| Crate | Job |
| --- | --- |
| `crates/core` | Tax engine, without any input or output |
| `crates/store` | SQLite, import and prices |
| `crates/app` | Slint interface |

## Licence

The code in this repository is under the [MIT licence](LICENSE). The interface uses [Slint](https://slint.dev) under its [royalty-free licence](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md), which is why the "Over" screen credits Slint. If you distribute your own build, you need to follow one of Slint's licences too.
