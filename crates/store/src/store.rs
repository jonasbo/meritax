use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, NaiveDate, Utc};
use meritax_core::*;
use rusqlite::{Connection, Params, Row, Transaction, TransactionBehavior, params};
use rust_decimal::Decimal;

use crate::schema::{self, MIGRATIONS, State};
use crate::sql::{Cur, Day, Dec, Dir, Stamp, Tob, dec, opt_dec};
use crate::{Close, Result, StoreError};

/// Latest known price of an instrument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub instrument_id: InstrumentId,
    pub price_eur: Decimal,
    pub at: DateTime<Utc>,
    /// "yahoo", "import" or "manual".
    pub source: String,
}

/// Share of an ETF invested in one country.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allocation {
    pub instrument_id: InstrumentId,
    pub country: String,
    pub region: String,
    pub pct: Decimal,
}

/// The country name for the part of a region without known countries.
pub const UNKNOWN_COUNTRY: &str = "Overig";

/// A percentage for one region, or for gold or silver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub region: String,
    pub pct: Decimal,
}

/// One open database.
pub struct Store {
    pub(crate) conn: Connection,
    path: Option<PathBuf>,
}

/// `%LOCALAPPDATA%\meritax\meritax.db`, or the platform's equivalent.
pub fn default_path() -> Result<PathBuf> {
    let base = data_dir().ok_or_else(|| {
        StoreError::Invalid("could not find the local application data folder".into())
    })?;
    Ok(base.join("meritax").join("meritax.db"))
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn data_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        env_dir("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env_dir("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        env_dir("XDG_DATA_HOME").or_else(|| env_dir("HOME").map(|home| home.join(".local/share")))
    }
}

fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}

impl Store {
    /// Opens or creates the database, backing it up before any schema upgrade.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, MIGRATIONS)
    }

    fn open_with(path: &Path, migrations: &[&str]) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        configure(&conn)?;
        let mut store = Store {
            conn,
            path: Some(path.to_path_buf()),
        };
        // Checked before anything is written, so a newer database stays untouched.
        let state = schema::state(&store.conn, migrations)?;
        store
            .conn
            .pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        if state == State::Outdated {
            store.backup()?;
        }
        if state != State::Current {
            schema::migrate(&mut store.conn, migrations)?;
        }
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        configure(&conn)?;
        schema::migrate(&mut conn, MIGRATIONS)?;
        Ok(Store { conn, path: None })
    }

    /// Everything the engine needs.
    pub fn portfolio(&self) -> Result<Portfolio> {
        // One read transaction, so all tables are seen at the same moment.
        let tx = self.conn.unchecked_transaction()?;
        load_portfolio(&tx)
    }

    pub fn is_empty(&self) -> Result<bool> {
        is_empty(&self.conn)
    }

    /// The newest quote per instrument.
    pub fn quotes(&self) -> Result<Vec<Quote>> {
        query(
            &self.conn,
            "SELECT instrument_id, at, price_eur, source FROM price AS p
             WHERE at = (SELECT max(at) FROM price WHERE instrument_id = p.instrument_id)
             ORDER BY instrument_id",
            [],
            |r| {
                Ok(Quote {
                    instrument_id: r.get("instrument_id")?,
                    price_eur: dec(r, "price_eur")?,
                    at: r.get::<_, Stamp>("at")?.0,
                    source: r.get("source")?,
                })
            },
        )
    }

    /// Closing prices per day. Days without a stored close use a quote of that day, and the
    /// newest quote always counts, so that the last day matches the current value.
    pub fn prices(&self) -> Result<Prices> {
        let quotes = query(
            &self.conn,
            "SELECT instrument_id, at, price_eur FROM price ORDER BY at",
            [],
            |r| {
                let at = r.get::<_, Stamp>("at")?.0.date_naive();
                Ok((r.get("instrument_id")?, at, dec(r, "price_eur")?))
            },
        )?;
        let closes = query(
            &self.conn,
            "SELECT instrument_id, date, close_eur FROM price_history",
            [],
            |r| {
                let date = r.get::<_, Day>("date")?.0;
                Ok((r.get("instrument_id")?, date, dec(r, "close_eur")?))
            },
        )?;
        let newest = self
            .quotes()?
            .into_iter()
            .map(|q| (q.instrument_id, q.at.date_naive(), q.price_eur));
        let mut prices = Prices::new();
        for (id, date, price) in quotes.into_iter().chain(closes).chain(newest) {
            prices.entry(id).or_default().insert(date, price);
        }
        Ok(prices)
    }

    pub fn allocations(&self) -> Result<Vec<Allocation>> {
        query(
            &self.conn,
            "SELECT * FROM allocation ORDER BY instrument_id, rowid",
            [],
            |r| {
                Ok(Allocation {
                    instrument_id: r.get("instrument_id")?,
                    country: r.get("country")?,
                    region: r.get("region")?,
                    pct: dec(r, "pct")?,
                })
            },
        )
    }

    /// The target mix: percentages adding up to 100, or nothing if there is no target yet.
    pub fn targets(&self) -> Result<Vec<Target>> {
        query(
            &self.conn,
            "SELECT * FROM mix_target ORDER BY rowid",
            [],
            |r| {
                Ok(Target {
                    region: r.get("region")?,
                    pct: dec(r, "pct")?,
                })
            },
        )
    }

    /// Replaces the target mix.
    pub fn save_targets(&mut self, targets: &[Target]) -> Result<()> {
        let total: Decimal = targets.iter().map(|t| t.pct).sum();
        if total != Decimal::ONE_HUNDRED || targets.iter().any(|t| t.pct < Decimal::ZERO) {
            return Err(StoreError::Invalid(
                "the target mix must add up to 100%".into(),
            ));
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM mix_target", [])?;
        for target in targets {
            tx.execute(
                "INSERT INTO mix_target (region, pct) VALUES (?1, ?2)",
                params![target.region, Dec(target.pct)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The instruments that should not be suggested for a deposit.
    pub fn skipped(&self) -> Result<Vec<InstrumentId>> {
        query(
            &self.conn,
            "SELECT instrument_id FROM mix_skip ORDER BY instrument_id",
            [],
            |r| r.get(0),
        )
    }

    pub fn set_skipped(&mut self, id: InstrumentId, skip: bool) -> Result<()> {
        let sql = if skip {
            "INSERT OR IGNORE INTO mix_skip (instrument_id) VALUES (?1)"
        } else {
            "DELETE FROM mix_skip WHERE instrument_id = ?1"
        };
        self.conn.execute(sql, [id])?;
        Ok(())
    }

    /// Replaces the region split of an instrument. A region that keeps its percentage keeps its
    /// countries; any other is stored without them.
    pub fn set_split(&mut self, id: InstrumentId, split: &[Target]) -> Result<()> {
        let old = self.allocations()?;
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM allocation WHERE instrument_id = ?1", [id])?;
        for part in split.iter().filter(|p| !p.pct.is_zero()) {
            let countries: Vec<&Allocation> = old
                .iter()
                .filter(|a| a.instrument_id == id && a.region == part.region)
                .collect();
            if countries.iter().map(|a| a.pct).sum::<Decimal>() == part.pct {
                for country in countries {
                    insert_allocation(&tx, country)?;
                }
            } else {
                insert_allocation(
                    &tx,
                    &Allocation {
                        instrument_id: id,
                        country: UNKNOWN_COUNTRY.into(),
                        region: part.region.clone(),
                        pct: part.pct,
                    },
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Something typed on a screen, to show it again next time.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let values = query(
            &self.conn,
            "SELECT value FROM setting WHERE key = ?1",
            [key],
            |r| r.get(0),
        )?;
        Ok(values.into_iter().next())
    }

    pub fn save_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO setting (key, value) VALUES (?1, ?2)",
            [key, value],
        )?;
        Ok(())
    }

    pub fn add_person(&mut self, name: &str) -> Result<PersonId> {
        filled(&[name])?;
        self.validated(|tx| insert_person(tx, name))
    }

    pub fn rename_person(&mut self, id: PersonId, name: &str) -> Result<()> {
        filled(&[name])?;
        self.validated(|tx| {
            let changed = tx.execute(
                "UPDATE person SET name = ?2 WHERE id = ?1",
                params![id, name],
            )?;
            found(changed, "person", id)
        })
    }

    /// Ignores `account.id` and returns the new one. The owner shares must add up to 1.
    pub fn add_account(&mut self, account: &Account) -> Result<AccountId> {
        filled(&[&account.name, &account.broker])?;
        self.validated(|tx| insert_account(tx, account))
    }

    /// Replaces name, broker and owners of the account with the same id.
    /// Owners count for all years, so this also changes the tax of earlier sales.
    pub fn update_account(&mut self, account: &Account) -> Result<()> {
        filled(&[&account.name, &account.broker])?;
        self.validated(|tx| {
            let changed = tx.execute(
                "UPDATE account SET name = ?2, broker = ?3 WHERE id = ?1",
                params![account.id, account.name, account.broker],
            )?;
            found(changed, "account", account.id)?;
            tx.execute(
                "DELETE FROM account_owner WHERE account_id = ?1",
                [account.id],
            )?;
            insert_owners(tx, account.id, &account.owners)
        })
    }

    /// Creates the first person and their own account, in an empty database only.
    pub fn start_empty(&mut self, person: &str, account: &str, broker: &str) -> Result<()> {
        filled(&[person, account, broker])?;
        self.validated(|tx| {
            if !is_empty(tx)? {
                return Err(StoreError::NotEmpty);
            }
            let person_id = insert_person(tx, person)?;
            let account = Account {
                id: 0,
                name: account.to_owned(),
                broker: broker.to_owned(),
                owners: vec![OwnerShare {
                    person_id,
                    share: Decimal::ONE,
                }],
            };
            insert_account(tx, &account)?;
            Ok(())
        })
    }

    /// Validates with the engine first; ignores `trade.id` and returns the new one.
    pub fn add_trade(&mut self, trade: &Trade) -> Result<TradeId> {
        self.validated(|tx| insert_trade(tx, trade))
    }

    /// Adds ETFs and trades together, or nothing at all if the engine refuses the result.
    /// Trades refer to the new ETFs by the ids given here, which must not be in use.
    pub fn import_trades(&mut self, instruments: &[Instrument], trades: &[Trade]) -> Result<()> {
        for instrument in instruments {
            filled(&[&instrument.isin, &instrument.name])?;
        }
        self.validated(|tx| {
            let mut ids = HashMap::new();
            for instrument in instruments {
                unused_isin(tx, &instrument.isin, None)?;
                ids.insert(instrument.id, insert_instrument(tx, instrument)?);
            }
            for trade in trades {
                let instrument_id = ids.get(&trade.instrument_id);
                let trade = Trade {
                    instrument_id: *instrument_id.unwrap_or(&trade.instrument_id),
                    ..trade.clone()
                };
                insert_trade(tx, &trade)?;
            }
            Ok(())
        })
    }

    /// Replaces the trade with the same id, with the same validation.
    pub fn update_trade(&mut self, trade: &Trade) -> Result<()> {
        self.validated(|tx| {
            let changed = tx.execute(
                "UPDATE trade SET account_id = ?2, instrument_id = ?3, order_date = ?4,
                     trade_date = ?5, side = ?6, quantity = ?7, price = ?8, currency = ?9,
                     fx_rate = ?10, fees_eur = ?11, net_eur = ?12, tax_withheld_eur = ?13,
                     reference = ?14
                 WHERE id = ?1",
                params![
                    trade.id,
                    trade.account_id,
                    trade.instrument_id,
                    trade.order_date.map(Day),
                    Day(trade.trade_date),
                    Dir(trade.side),
                    Dec(trade.quantity),
                    Dec(trade.price),
                    Cur(trade.currency),
                    trade.fx_rate.map(Dec),
                    trade.fees_eur.map(Dec),
                    trade.net_eur.map(Dec),
                    trade.tax_withheld_eur.map(Dec),
                    trade.reference,
                ],
            )?;
            found(changed, "trade", trade.id)
        })
    }

    pub fn delete_trade(&mut self, id: TradeId) -> Result<()> {
        self.validated(|tx| {
            let changed = tx.execute("DELETE FROM trade WHERE id = ?1", [id])?;
            found(changed, "trade", id)
        })
    }

    /// Ignores `instrument.id` and returns the new one.
    pub fn add_instrument(&mut self, instrument: &Instrument) -> Result<InstrumentId> {
        filled(&[&instrument.isin, &instrument.name])?;
        self.validated(|tx| {
            unused_isin(tx, &instrument.isin, None)?;
            insert_instrument(tx, instrument)
        })
    }

    /// Replaces every field of the instrument with the same id.
    pub fn update_instrument(&mut self, instrument: &Instrument) -> Result<()> {
        filled(&[&instrument.isin, &instrument.name])?;
        self.validated(|tx| {
            unused_isin(tx, &instrument.isin, Some(instrument.id))?;
            let close = instrument.close_2025.as_ref();
            let changed = tx.execute(
                "UPDATE instrument SET isin = ?2, ticker = ?3, name = ?4, category = ?5,
                     ter_pct = ?6, holds_bonds = ?7, close_price_eur = ?8, close_date = ?9,
                     close_source = ?10, exchange_tax_pct = ?11
                 WHERE id = ?1",
                params![
                    instrument.id,
                    instrument.isin,
                    instrument.ticker,
                    instrument.name,
                    instrument.category,
                    instrument.ter_pct.map(Dec),
                    instrument.holds_bonds,
                    close.map(|c| Dec(c.price_eur)),
                    close.map(|c| Day(c.date)),
                    close.map(|c| c.source.as_str()),
                    instrument.exchange_tax.map(Tob),
                ],
            )?;
            found(changed, "instrument", instrument.id)
        })
    }

    pub fn save_quotes(&mut self, quotes: &[Quote]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for quote in quotes {
            insert_quote(&tx, quote)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Adds daily closing prices, replacing those already stored for the same day.
    pub fn save_closes(&mut self, closes: &[Close]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT OR REPLACE INTO price_history (instrument_id, date, close_eur)
                 VALUES (?1, ?2, ?3)",
            )?;
            for close in closes {
                insert.execute(params![
                    close.instrument_id,
                    Day(close.date),
                    Dec(close.price_eur)
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Units of `currency` per 1 EUR.
    pub fn save_fx_rate(
        &mut self,
        currency: Currency,
        date: NaiveDate,
        rate: Decimal,
        source: &str,
    ) -> Result<()> {
        if currency == Currency::Eur || rate <= Decimal::ZERO {
            return Err(StoreError::Invalid(
                "an exchange rate must be positive and for a foreign currency".into(),
            ));
        }
        // Trades without a rate of their own use this one, so it is checked too.
        self.validated(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO fx_rate (currency, date, rate, source)
                 VALUES (?1, ?2, ?3, ?4)",
                params![Cur(currency), Day(date), Dec(rate), source],
            )?;
            Ok(())
        })
    }

    /// Adds the year, or replaces its amounts.
    pub fn set_tax_year(&mut self, year: &TaxYear) -> Result<()> {
        if !(2026..=9999).contains(&year.year) {
            return Err(StoreError::TaxYearOutOfRange(year.year));
        }
        self.validated(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO tax_year (year, rate, exemption, carry_slice, carry_cap)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    year.year,
                    Dec(year.rate),
                    Dec(year.exemption),
                    Dec(year.carry_slice),
                    Dec(year.carry_cap),
                ],
            )?;
            Ok(())
        })
    }

    /// Copies the database to a dated file in a `backups` folder beside it. `None` in memory.
    pub fn backup(&self) -> Result<Option<PathBuf>> {
        let Some(path) = &self.path else {
            return Ok(None);
        };
        let folder = path.parent().unwrap_or(Path::new("")).join("backups");
        fs::create_dir_all(&folder)?;
        let target = unused_name(&folder, &Local::now().format("%Y%m%d-%H%M%S").to_string());
        let name = target
            .to_str()
            .ok_or_else(|| StoreError::Invalid("the backup path is not valid text".into()))?;
        self.conn.execute("VACUUM INTO ?1", [name])?;
        Ok(Some(target))
    }

    /// Applies `change` and keeps it only if the engine accepts the result.
    fn validated<T>(&mut self, change: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = change(&tx)?;
        check(&load_portfolio(&tx)?)?;
        tx.commit()?;
        Ok(value)
    }
}

fn unused_name(folder: &Path, stamp: &str) -> PathBuf {
    let mut target = folder.join(format!("meritax-{stamp}.db"));
    let mut n = 1;
    while target.exists() {
        n += 1;
        target = folder.join(format!("meritax-{stamp}-{n}.db"));
    }
    target
}

/// Runs the engine through the latest year that has a trade.
pub(crate) fn check(portfolio: &Portfolio) -> Result<Report> {
    let until = portfolio
        .trades
        .iter()
        .map(|t| t.trade_date.year())
        .fold(2026, i32::max);
    Ok(calculate(portfolio, until)?)
}

fn found(changed: usize, what: &'static str, id: i64) -> Result<()> {
    if changed == 0 {
        return Err(StoreError::NotFound(what, id));
    }
    Ok(())
}

fn filled(texts: &[&str]) -> Result<()> {
    if texts.iter().any(|t| t.trim().is_empty()) {
        return Err(StoreError::Blank);
    }
    Ok(())
}

fn unused_isin(conn: &Connection, isin: &str, own: Option<InstrumentId>) -> Result<()> {
    let taken: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM instrument WHERE isin = ?1 AND id IS NOT ?2)",
        params![isin, own],
        |r| r.get(0),
    )?;
    if taken {
        return Err(StoreError::DuplicateIsin(isin.to_owned()));
    }
    Ok(())
}

fn query<T>(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let mut statement = conn.prepare(sql)?;
    let rows = statement.query_map(params, map)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn is_empty(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT NOT (EXISTS (SELECT 1 FROM person) OR EXISTS (SELECT 1 FROM account)
             OR EXISTS (SELECT 1 FROM instrument) OR EXISTS (SELECT 1 FROM trade)
             OR EXISTS (SELECT 1 FROM opening_position))",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn load_portfolio(conn: &Connection) -> Result<Portfolio> {
    Ok(Portfolio {
        persons: query(conn, "SELECT * FROM person ORDER BY id", [], |r| {
            Ok(Person {
                id: r.get("id")?,
                name: r.get("name")?,
            })
        })?,
        accounts: load_accounts(conn)?,
        instruments: query(conn, "SELECT * FROM instrument ORDER BY id", [], instrument)?,
        // A trade without its own rate takes the saved rate of its date.
        trades: query(
            conn,
            "SELECT t.*, coalesce(t.fx_rate, f.rate) AS rate
             FROM trade AS t
             LEFT JOIN fx_rate AS f ON f.currency = t.currency AND f.date = t.trade_date
             ORDER BY t.trade_date, t.id",
            [],
            trade,
        )?,
        openings: query(
            conn,
            "SELECT * FROM opening_position ORDER BY id",
            [],
            |r| {
                Ok(OpeningPosition {
                    id: r.get("id")?,
                    account_id: r.get("account_id")?,
                    instrument_id: r.get("instrument_id")?,
                    quantity: dec(r, "quantity")?,
                    average_price_eur: opt_dec(r, "average_price_eur")?,
                })
            },
        )?,
        tax_years: query(conn, "SELECT * FROM tax_year ORDER BY year", [], |r| {
            Ok(TaxYear {
                year: r.get("year")?,
                rate: dec(r, "rate")?,
                exemption: dec(r, "exemption")?,
                carry_slice: dec(r, "carry_slice")?,
                carry_cap: dec(r, "carry_cap")?,
            })
        })?,
    })
}

fn load_accounts(conn: &Connection) -> Result<Vec<Account>> {
    let mut accounts = query(conn, "SELECT * FROM account ORDER BY id", [], |r| {
        Ok(Account {
            id: r.get("id")?,
            name: r.get("name")?,
            broker: r.get("broker")?,
            owners: Vec::new(),
        })
    })?;
    for account in &mut accounts {
        account.owners = query(
            conn,
            "SELECT * FROM account_owner WHERE account_id = ?1 ORDER BY person_id",
            [account.id],
            |r| {
                Ok(OwnerShare {
                    person_id: r.get("person_id")?,
                    share: dec(r, "share")?,
                })
            },
        )?;
    }
    Ok(accounts)
}

fn instrument(r: &Row<'_>) -> rusqlite::Result<Instrument> {
    let close_2025 = match opt_dec(r, "close_price_eur")? {
        Some(price_eur) => Some(Close2025 {
            price_eur,
            date: r.get::<_, Day>("close_date")?.0,
            source: r.get("close_source")?,
        }),
        None => None,
    };
    Ok(Instrument {
        id: r.get("id")?,
        isin: r.get("isin")?,
        ticker: r.get("ticker")?,
        name: r.get("name")?,
        category: r.get("category")?,
        ter_pct: opt_dec(r, "ter_pct")?,
        holds_bonds: r.get("holds_bonds")?,
        exchange_tax: r.get::<_, Option<Tob>>("exchange_tax_pct")?.map(|t| t.0),
        close_2025,
    })
}

fn trade(r: &Row<'_>) -> rusqlite::Result<Trade> {
    Ok(Trade {
        id: r.get("id")?,
        account_id: r.get("account_id")?,
        instrument_id: r.get("instrument_id")?,
        order_date: r.get::<_, Option<Day>>("order_date")?.map(|d| d.0),
        trade_date: r.get::<_, Day>("trade_date")?.0,
        side: r.get::<_, Dir>("side")?.0,
        quantity: dec(r, "quantity")?,
        price: dec(r, "price")?,
        currency: r.get::<_, Cur>("currency")?.0,
        fx_rate: opt_dec(r, "rate")?,
        fees_eur: opt_dec(r, "fees_eur")?,
        net_eur: opt_dec(r, "net_eur")?,
        tax_withheld_eur: opt_dec(r, "tax_withheld_eur")?,
        reference: r.get("reference")?,
    })
}

// The inserts ignore the given id and return the new one.

pub(crate) fn insert_person(conn: &Connection, name: &str) -> Result<PersonId> {
    conn.execute("INSERT INTO person (name) VALUES (?1)", [name])?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn insert_account(conn: &Connection, account: &Account) -> Result<AccountId> {
    conn.execute(
        "INSERT INTO account (name, broker) VALUES (?1, ?2)",
        [&account.name, &account.broker],
    )?;
    let id = conn.last_insert_rowid();
    insert_owners(conn, id, &account.owners)?;
    Ok(id)
}

fn insert_owners(conn: &Connection, account: AccountId, owners: &[OwnerShare]) -> Result<()> {
    for owner in owners {
        conn.execute(
            "INSERT INTO account_owner (account_id, person_id, share) VALUES (?1, ?2, ?3)",
            params![account, owner.person_id, Dec(owner.share)],
        )?;
    }
    Ok(())
}

pub(crate) fn insert_instrument(conn: &Connection, i: &Instrument) -> Result<InstrumentId> {
    let close = i.close_2025.as_ref();
    conn.execute(
        "INSERT INTO instrument (isin, ticker, name, category, ter_pct, holds_bonds,
             close_price_eur, close_date, close_source, exchange_tax_pct)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            i.isin,
            i.ticker,
            i.name,
            i.category,
            i.ter_pct.map(Dec),
            i.holds_bonds,
            close.map(|c| Dec(c.price_eur)),
            close.map(|c| Day(c.date)),
            close.map(|c| c.source.as_str()),
            i.exchange_tax.map(Tob),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn insert_allocation(conn: &Connection, a: &Allocation) -> Result<()> {
    conn.execute(
        "INSERT INTO allocation (instrument_id, country, region, pct) VALUES (?1, ?2, ?3, ?4)",
        params![a.instrument_id, a.country, a.region, Dec(a.pct)],
    )?;
    Ok(())
}

pub(crate) fn insert_trade(conn: &Connection, t: &Trade) -> Result<TradeId> {
    conn.execute(
        "INSERT INTO trade (account_id, instrument_id, order_date, trade_date, side, quantity,
             price, currency, fx_rate, fees_eur, net_eur, tax_withheld_eur, reference)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            t.account_id,
            t.instrument_id,
            t.order_date.map(Day),
            Day(t.trade_date),
            Dir(t.side),
            Dec(t.quantity),
            Dec(t.price),
            Cur(t.currency),
            t.fx_rate.map(Dec),
            t.fees_eur.map(Dec),
            t.net_eur.map(Dec),
            t.tax_withheld_eur.map(Dec),
            t.reference,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub(crate) fn insert_opening(conn: &Connection, o: &OpeningPosition) -> Result<()> {
    conn.execute(
        "INSERT INTO opening_position (account_id, instrument_id, quantity, average_price_eur)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            o.account_id,
            o.instrument_id,
            Dec(o.quantity),
            o.average_price_eur.map(Dec),
        ],
    )?;
    Ok(())
}

pub(crate) fn insert_quote(conn: &Connection, q: &Quote) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO price (instrument_id, at, price_eur, source)
         VALUES (?1, ?2, ?3, ?4)",
        params![q.instrument_id, Stamp(q.at), Dec(q.price_eur), q.source],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
