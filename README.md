# Meritax

A Windows desktop app that tracks an ETF portfolio and calculates the Belgian capital gains tax that started in 2026, with an Android app that shows the same portfolio on your phone. It is written in Rust, with a Dutch interface.

It is a calculation aid, not tax advice.

## What it does

- Shows a dashboard with the portfolio's growth, return, monthly results, regions, countries and costs.
- Lists positions with their gain of the day, the last months, this year or in total, and how much gain is still free of tax this year.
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

## On your phone

The Android app shows what you enter on your PC. It has the dashboard, positions, transactions and tax, and it can simulate a sale, plan the year end, advise on a deposit and project growth. Entering and changing transactions happens on the PC. It needs Android 9 or later.

1. On the phone, download the `.apk` file from the [releases](https://github.com/jonasbo/meritax/releases) and open it. Android asks once whether your browser may install apps.
2. On the PC, go to "Beheer", "Delen met je telefoon", and choose a folder that your phone can also see, such as one in OneDrive or Google Drive.
3. On the phone, type the code that the PC shows and choose the file `meritax-telefoon.mtx`.

The PC writes the file again after every change. The phone reads it when the app opens, every five minutes while it is open, and when you tap the refresh button. It keeps its own copy, so it also works without a connection, and gets prices itself.

The file is encrypted with XChaCha20-Poly1305. Its key comes from the random code of 24 digits, which only your two devices have, so the cloud service can't read your portfolio. "Stoppen en bestand verwijderen" ends the sharing; sharing again makes a new code.

### The lock

When you open the app or come back to it, it asks for your fingerprint, or else for the PIN, pattern or password of the phone. Android checks these; the app never sees them. The list of recent apps does not show your portfolio once you have left the app. The widget stays visible.

The lock is on by default. You can turn it off under "Meer", "Instellingen". Without a screen lock on the phone there is nothing to ask for, so the app opens.

### The widget

"Dagresultaat" in Android's list of widgets shows the day's result in percent and in whole euros, side by side. While newer prices load, or if they could not be loaded, it shows dashes instead of the old figures. It takes two cells. Tap it to open the app.

It reads the shared file and updates the prices at most every 15 minutes, only while the screen is on. After the phone was asleep, it catches up when you turn the screen on. It does nothing while the exchanges are closed, as described under [Prices](#prices).

## Your data

Unless you share it with your phone, everything stays in one SQLite file on your computer: `%LOCALAPPDATA%\meritax\meritax.db`. Set `MERITAX_DB` to use another file. Three services are asked for data, and nothing else leaves your computer:

- Updating prices sends ticker symbols and the date of your first holding to Yahoo Finance, to get current and past prices and share splits. This happens every 15 minutes while the exchanges are open, and when you click "Koersen bijwerken".
- When a dollar transaction has no exchange rate, the app sends its date to the European Central Bank to get the rate. This also happens at the start of the app, while you fill in the form and while you check a bank file.
- At its start and then once a day, the installed app asks GitHub whether there is a newer version. It sends nothing about you or your portfolio, and downloads an update only when you click for it.

This repository is public. Never commit a database or a real `transacties.json`; both are in `.gitignore`, and all sample data is invented.

## In the notification area

Minimizing the window keeps Meritax running in the notification area. Its icon is the day's return in percent, in green for a gain and red for a loss, and pointing at it shows the amount. Click the icon to open the window, or right-click it to update the prices or to quit. Closing the window quits the app. Windows may hide a new icon behind the arrow beside the clock; drag it to the taskbar to keep it in sight.

Under "Beheer" you can change how often prices update (15 minutes at the least) or turn that off, and start Meritax with Windows. Started that way, it shows only the icon.

## Importing a bank's file

"Importeer bankbestand" on the "Transacties" screen reads any CSV or Excel table with one transaction per row. It guesses which column holds what from the column names; you correct that where needed, and it is remembered for the next file with the same columns.

Nothing is stored until you confirm. Rows already recorded, rows whose amounts don't add up and rows that may already be in your opening position are left out unless you switch them on. The app backs up the database first, and checks with the tax engine that you never sell more than you hold.

## The year-end planner

Selling and buying back resets the purchase price, so a gain within this year's exemption is not taxed later. The planner sells the oldest units first, stays within every owner's exemption with a margin for rising prices, and leaves out orders that cost more than they can save. It counts the stock exchange tax on both orders, broker fees, the spread and the additional exemption you no longer carry over. It proposes whole units and orders nothing.

Number 101 of circular 2026/C/74 says that you choose when to take gains, and that making the best use of the exemptions is not abuse. The part of the circular that was readable says nothing explicit about buying back the same fund straight away.

## The growth chart

The value of each day is the units held times that day's closing price. Without a price from the last week, the last known one is used and the line is dashed. The return is time-weighted, so money added or taken out does not count as gain. Units without a purchase date are counted from 31 December 2025.

## Gains per position

Above the positions you choose the period: the day of the newest prices, one, three or six months, this year, one year, or the total. The app remembers it on each device.

For a period, the result is the change in value without the money you added or took out, and the percentage is time-weighted, as in the growth chart. A position you bought within the period counts from its purchase, and units you sold count until their sale. The total is the gain for the tax on the units you still hold. Without a quote there is a dash, and "geschat" means that some days had no recent price.

## Prices

Prices update by themselves only when they can have changed: while the exchange of an ETF is open, and once after it closed. In the evening, at the weekend and on holidays nothing is asked for. `crates/store/src/exchanges.rs` has the opening hours and holidays, by the end of the ticker, such as `.AS` for Amsterdam. An exchange that is not in it counts as closed at the weekend only. An ETF without a price is always looked up, and "Koersen bijwerken" always asks for everything.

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

The Android app also needs JDK 21, the Android SDK with platform 36 and NDK 30.0.16248370, and:

```
rustup target add aarch64-linux-android
cargo install cargo-ndk
cd android
./gradlew assembleRelease
```

For the emulator on a PC, add `-Pmeritax.abis=x86_64` and that Rust target. To see the phone screens without Android, run the `screenshots` example as its first lines explain.

## Release

Raise `version` in `Cargo.toml` and merge that into `main`. The Windows workflow tests the installer and an update, and publishes a [GitHub release](https://github.com/jonasbo/meritax/releases) if that version has none yet. Installed apps find it at their next start.

[Velopack](https://velopack.io) makes the installer and the update package. Its package ID is `MeritaxApp` and must not become `meritax`: Velopack installs into `%LOCALAPPDATA%\<package ID>` and empties that folder when it installs or uninstalls, and `%LOCALAPPDATA%\meritax` holds the database.

The release also has the Android app. It is signed with the secrets `ANDROID_KEYSTORE` (a Java keystore with a key named `meritax`, in base64) and `ANDROID_KEYSTORE_PASSWORD`; without them nothing is released. Keep that keystore safe: Android refuses an update that is signed with another key.

## Icon

`crates/app/icon/icon.svg` is the design. `icon-small.svg` is a simpler version with thicker lines, for the window and for sizes up to 40 pixels. `icon.ico` holds both, from 16 to 256 pixels, for the program and the installer. Make it again when you change a drawing.

## Code

| Crate | Job |
| --- | --- |
| `crates/core` | Tax engine, without any input or output |
| `crates/store` | SQLite, import, prices and the encrypted copy for the phone |
| `crates/app` | Slint interface, for the desktop and the phone |
| `crates/android` | Where Android starts the interface |
| `android` | Gradle project that makes the Android app |

## Licence

The code in this repository is under the [MIT licence](LICENSE). The interface uses [Slint](https://slint.dev) under its [royalty-free licence](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md), which is why the "Over" screen credits Slint. If you distribute your own build, you need to follow one of Slint's licences too.
