# meritax

A Windows desktop app that tracks an ETF portfolio and calculates the Belgian capital gains tax that started in 2026. It is written in Rust, with a Dutch interface.

It is a calculation aid, not tax advice.

## What it does

- Shows positions, unrealised gains, region split and costs.
- Calculates gains with the oldest units sold first, per securities account, and leaves fees out.
- Values units bought before 2026 at the closing price of 31 December 2025, or at a higher average purchase price for sales until the end of 2030.
- Applies losses, the yearly exemption and the carried-over exemption per person, and splits joint accounts.
- Shows what a sale would cost in tax before you make it.
- Exports the sales and yearly results as CSV.

Bond funds, crypto, options, insurance products and holdings of 20% or more are not supported. The tax rules follow published summaries of the law and of circular 2026/C/74, not the full text of the circular.

## Your data

Everything stays in one SQLite file on your computer: `%LOCALAPPDATA%\meritax\meritax.db`. Set `MERITAX_DB` to use another file. "Koersen bijwerken" sends ticker symbols to Yahoo Finance, and nothing else leaves your computer.

This repository is public. Never commit a database or a real `transacties.json`; both are in `.gitignore`, and all sample data is invented.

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

| Crate | Job |
| --- | --- |
| `crates/core` | Tax engine, without any input or output |
| `crates/store` | SQLite, import and prices |
| `crates/app` | Slint interface |

## Licence

The code in this repository is under the [MIT licence](LICENSE). The interface uses [Slint](https://slint.dev) under its [royalty-free licence](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md), which is why the "Over" screen credits Slint. If you distribute your own build, you need to follow one of Slint's licences too.
