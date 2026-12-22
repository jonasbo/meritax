use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Utc};
use meritax_core::*;
use rusqlite::{Connection, TransactionBehavior};
use rust_decimal::Decimal;

use crate::num::Num;
use crate::old_file::{Etf, File, Positie, Transactie};
use crate::store::{self, check, load_portfolio};
use crate::{Allocation, Quote, Result, Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub positions: Vec<PositionCheck>,
    /// References (or descriptions) of trades without an exchange rate.
    pub needs_review: Vec<String>,
}

/// Compares one position in the old file with the same position after import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionCheck {
    pub isin: String,
    pub old_quantity: Decimal,
    pub new_quantity: Decimal,
    pub old_cost_eur: Decimal,
    pub new_cost_eur: Decimal,
    /// Known fees on 2026 purchases, which the old file counted as cost.
    pub fees_eur: Decimal,
    /// Quantities are equal and the cost differs only by the fees.
    pub ok: bool,
}

impl ImportReport {
    pub fn all_ok(&self) -> bool {
        self.positions.iter().all(|p| p.ok)
    }
}

/// Imports the old page's file into an empty database, in one transaction.
/// Never writes to `path`. Imports nothing if a check fails to run or a quantity differs.
pub fn import_transacties(store: &mut Store, path: &Path) -> Result<ImportReport> {
    require_empty(&store.conn)?;
    let file = read(path)?;
    store.backup()?;
    let tx = store
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Again, now that no one else can write.
    require_empty(&tx)?;
    let imported = insert(&tx, &file)?;
    let report = compare(&load_portfolio(&tx)?, imported)?;
    tx.commit()?;
    Ok(report)
}

fn require_empty(conn: &Connection) -> Result<()> {
    if store::is_empty(conn)? {
        Ok(())
    } else {
        Err(StoreError::NotEmpty)
    }
}

fn read(path: &Path) -> Result<File> {
    let bytes = std::fs::read(path)?;
    let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    serde_json::from_slice(json).map_err(|e| StoreError::Json(e.to_string()))
}

fn bad(message: impl Into<String>) -> StoreError {
    StoreError::Json(message.into())
}

fn date(text: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| bad(format!("'{text}' is not a date")))
}

fn num(value: Option<Num>) -> Option<Decimal> {
    value.map(|n| n.0)
}

/// What the old file said about one position.
#[derive(Default)]
struct Old {
    isin: String,
    quantity: Decimal,
    cost_eur: Decimal,
    transactions: usize,
}

struct Imported {
    positions: BTreeMap<(AccountId, InstrumentId), Old>,
    needs_review: Vec<String>,
}

fn insert(conn: &Connection, file: &File) -> Result<Imported> {
    let person = store::insert_person(conn, "Ik")?;
    let instruments = insert_instruments(conn, file)?;
    let mut accounts = HashMap::new();
    let mut imported = Imported {
        positions: BTreeMap::new(),
        needs_review: Vec::new(),
    };
    for position in &file.portefeuille.posities {
        let instrument = *instruments
            .get(position.isin.as_str())
            .ok_or_else(|| bad(format!("{} is not listed under etfs", position.isin)))?;
        let account = match accounts.get(position.broker.as_str()) {
            Some(&id) => id,
            None => {
                let id = insert_account(conn, person, &position.broker)?;
                accounts.insert(position.broker.as_str(), id);
                id
            }
        };
        // The same instrument can be listed twice for one broker; compare the sum.
        let old = imported.positions.entry((account, instrument)).or_default();
        old.isin.clone_from(&position.isin);
        old.quantity += position.aantal.0;
        old.cost_eur += num(position.fiscale_aanschafwaarde_eur).unwrap_or_default();
        old.transactions += position.transacties.len();
        for t in &position.transacties {
            if t.synthetisch == Some(true) {
                store::insert_opening(conn, &opening(position, t, account, instrument)?)?;
            } else {
                let trade = trade(t, account, instrument)?;
                store::insert_trade(conn, &trade)?;
                if trade.currency != Currency::Eur && trade.fx_rate.is_none() {
                    imported.needs_review.push(describe(&position.isin, &trade));
                }
            }
        }
    }
    Ok(imported)
}

fn describe(isin: &str, trade: &Trade) -> String {
    match &trade.reference {
        Some(reference) => reference.clone(),
        None => format!("{isin} {}", trade.trade_date),
    }
}

fn insert_account(conn: &Connection, person: PersonId, broker: &str) -> Result<AccountId> {
    store::insert_account(
        conn,
        &Account {
            id: 0,
            name: broker.to_owned(),
            broker: broker.to_owned(),
            owners: vec![OwnerShare {
                person_id: person,
                share: Decimal::ONE,
            }],
        },
    )
}

/// Inserts every ETF with its countries and latest price; returns the ids by ISIN.
fn insert_instruments<'a>(
    conn: &Connection,
    file: &'a File,
) -> Result<HashMap<&'a str, InstrumentId>> {
    let as_of = file.portefeuille.stand_op.as_deref();
    let mut ids = HashMap::new();
    for etf in &file.etfs {
        let id = store::insert_instrument(conn, &instrument(etf)?)?;
        ids.insert(etf.isin.as_str(), id);
        for land in etf.landen.iter().flatten() {
            store::insert_allocation(
                conn,
                &Allocation {
                    instrument_id: id,
                    country: land.land.clone(),
                    region: land.regio.clone().unwrap_or_default(),
                    pct: land.pct.0,
                },
            )?;
        }
        if let Some(quote) = quote(etf, id, as_of)? {
            store::insert_quote(conn, &quote)?;
        }
    }
    Ok(ids)
}

fn instrument(etf: &Etf) -> Result<Instrument> {
    let category = etf.categorie.clone().unwrap_or_default();
    let name = [&etf.justetf_naam, &etf.naam]
        .into_iter()
        .flatten()
        .find(|n| !n.is_empty())
        .unwrap_or(&etf.isin);
    Ok(Instrument {
        id: 0,
        isin: etf.isin.clone(),
        ticker: etf.ticker.clone().filter(|t| !t.is_empty()),
        name: name.clone(),
        ter_pct: num(etf.ter_pct),
        holds_bonds: holds_bonds(&category),
        exchange_tax: None,
        category,
        close_2025: close_2025(etf)?,
    })
}

fn holds_bonds(category: &str) -> bool {
    let category = category.to_lowercase();
    [
        "bond",
        "oblig",
        "mixed",
        "multi-asset",
        "multi asset",
        "gemengd",
    ]
    .iter()
    .any(|word| category.contains(word))
}

fn close_2025(etf: &Etf) -> Result<Option<Close2025>> {
    let Some(close) = &etf.slotkoers_2025 else {
        return Ok(None);
    };
    let Some(price_eur) = num(close.koers_eur) else {
        return Ok(None);
    };
    let day = close
        .datum
        .as_deref()
        .ok_or_else(|| bad(format!("{}: slotkoers_2025 has no datum", etf.isin)))?;
    Ok(Some(Close2025 {
        price_eur,
        date: date(day)?,
        source: close.bron.clone().unwrap_or_default(),
    }))
}

/// The price in the file, if it says what moment it belongs to.
fn quote(etf: &Etf, id: InstrumentId, as_of: Option<&str>) -> Result<Option<Quote>> {
    let Some(price_eur) = num(etf.koers_eur) else {
        return Ok(None);
    };
    let at: DateTime<Utc> = match (etf.koers_tijd.as_deref(), as_of) {
        (Some(time), _) => DateTime::parse_from_rfc3339(time)
            .map_err(|_| bad(format!("'{time}' is not a time")))?
            .to_utc(),
        (None, Some(day)) => date(day)?.and_time(NaiveTime::MIN).and_utc(),
        (None, None) => return Ok(None),
    };
    Ok(Some(Quote {
        instrument_id: id,
        price_eur,
        at,
        source: "import".into(),
    }))
}

/// Units from before 2026, which the old file records as a made-up purchase.
fn opening(
    position: &Positie,
    t: &Transactie,
    account_id: AccountId,
    instrument_id: InstrumentId,
) -> Result<OpeningPosition> {
    if t.soort.as_deref().is_some_and(|s| s != "aankoop") {
        return Err(bad(format!(
            "{}: a synthetic transaction must be an aankoop",
            position.isin
        )));
    }
    // The average is in the position's currency; for other currencies use the EUR total.
    let average_price_eur = match position.koers_munt.as_deref() {
        None | Some("EUR") => num(t.gemiddelde_aankoopkoers),
        Some(_) => num(t.aankoopwaarde_eur).and_then(|total| total.checked_div(t.aantal.0)),
    };
    Ok(OpeningPosition {
        id: 0,
        account_id,
        instrument_id,
        quantity: t.aantal.0,
        average_price_eur,
    })
}

fn trade(t: &Transactie, account_id: AccountId, instrument_id: InstrumentId) -> Result<Trade> {
    let side = match t.soort.as_deref() {
        Some("aankoop") => Side::Buy,
        Some("verkoop") => Side::Sell,
        other => {
            return Err(bad(format!(
                "unknown transaction type '{}'",
                other.unwrap_or("")
            )));
        }
    };
    let currency = match t.prijs_munt.as_deref() {
        Some("EUR") => Currency::Eur,
        Some("USD") => Currency::Usd,
        other => return Err(bad(format!("unknown currency '{}'", other.unwrap_or("")))),
    };
    let price = num(t.prijs_per_stuk).ok_or_else(|| bad("a transaction has no prijs_per_stuk"))?;
    Ok(Trade {
        id: 0,
        account_id,
        instrument_id,
        order_date: t.orderdatum.as_deref().map(date).transpose()?,
        trade_date: date(&t.uitvoeringsdatum)?,
        side,
        quantity: t.aantal.0,
        price,
        currency,
        fx_rate: None,
        fees_eur: num(t.kosten_eur),
        net_eur: num(t.netto_bedrag_eur),
        tax_withheld_eur: None,
        reference: t.referentie.clone(),
    })
}

/// Checks every old position against the engine. A different quantity is an error.
fn compare(portfolio: &Portfolio, imported: Imported) -> Result<ImportReport> {
    let report = check(portfolio)?;
    let positions: Vec<PositionCheck> = imported
        .positions
        .into_iter()
        .map(|(key, old)| position_check(portfolio, &report, key, old))
        .collect();
    let differing: Vec<&str> = positions
        .iter()
        .filter(|p| p.old_quantity != p.new_quantity)
        .map(|p| p.isin.as_str())
        .collect();
    if !differing.is_empty() {
        return Err(StoreError::ImportMismatch(differing.join(", ")));
    }
    Ok(ImportReport {
        positions,
        needs_review: imported.needs_review,
    })
}

fn position_check(
    portfolio: &Portfolio,
    report: &Report,
    (account, instrument): (AccountId, InstrumentId),
    old: Old,
) -> PositionCheck {
    let now = report
        .positions
        .iter()
        .find(|p| p.account_id == account && p.instrument_id == instrument);
    // A position sold down to zero is not in the report.
    let new_quantity = now.map_or(Decimal::ZERO, |p| p.quantity);
    let new_cost = now.map_or(Some(Decimal::ZERO), |p| p.tax_cost_eur);
    let trades: Vec<&Trade> = portfolio
        .trades
        .iter()
        .filter(|t| t.account_id == account && t.instrument_id == instrument)
        .collect();
    let fees_eur = remaining_fees(&trades, new_quantity);
    // The old page sold at average cost, so after a sale the costs are not comparable.
    let sold = trades.iter().any(|t| t.side == Side::Sell);
    let tolerance = Decimal::new(2, 2) * Decimal::from(old.transactions);
    let cost_ok =
        sold || new_cost.is_some_and(|cost| (old.cost_eur - cost - fees_eur).abs() <= tolerance);
    PositionCheck {
        ok: old.quantity == new_quantity && cost_ok,
        isin: old.isin,
        old_quantity: old.quantity,
        new_quantity,
        old_cost_eur: old.cost_eur,
        new_cost_eur: new_cost.unwrap_or_default(),
        fees_eur,
    }
}

/// Fees of the 2026+ purchases still held. FIFO leaves the newest units, so walk backwards.
/// `trades` must be in date order.
fn remaining_fees(trades: &[&Trade], mut remaining: Decimal) -> Decimal {
    let mut fees = Decimal::ZERO;
    let recent = trades
        .iter()
        .rev()
        .filter(|t| t.side == Side::Buy && t.trade_date.year() >= 2026);
    for buy in recent {
        let held = remaining.min(buy.quantity);
        if held <= Decimal::ZERO {
            break;
        }
        let paid = buy.fees_eur.unwrap_or_default();
        fees += if held == buy.quantity {
            paid
        } else {
            (paid * held / buy.quantity).round_dp(2)
        };
        remaining -= held;
    }
    fees
}
