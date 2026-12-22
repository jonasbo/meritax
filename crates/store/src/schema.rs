//! Schema versions, tracked in `PRAGMA user_version`.

use rusqlite::{Connection, TransactionBehavior};

use crate::{Result, StoreError};

/// Entry `n` upgrades version `n` to `n + 1`. Never edit a released entry.
pub(crate) const MIGRATIONS: &[&str] = &[V1, V2, V3, V4, V5, V6];

const V1: &str = "
CREATE TABLE person (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL
) STRICT;
CREATE TABLE account (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    broker TEXT NOT NULL
) STRICT;
CREATE TABLE account_owner (
    account_id INTEGER NOT NULL REFERENCES account(id) ON DELETE CASCADE,
    person_id INTEGER NOT NULL REFERENCES person(id),
    share TEXT NOT NULL,
    PRIMARY KEY (account_id, person_id)
) STRICT;
CREATE INDEX account_owner_person ON account_owner(person_id);
CREATE TABLE instrument (
    id INTEGER PRIMARY KEY,
    isin TEXT NOT NULL UNIQUE,
    ticker TEXT,
    name TEXT NOT NULL,
    category TEXT NOT NULL,
    ter_pct TEXT,
    holds_bonds INTEGER NOT NULL CHECK (holds_bonds IN (0, 1)),
    close_price_eur TEXT,
    close_date TEXT,
    close_source TEXT,
    CHECK ((close_price_eur IS NULL) = (close_date IS NULL)
       AND (close_price_eur IS NULL) = (close_source IS NULL))
) STRICT;
CREATE TABLE allocation (
    instrument_id INTEGER NOT NULL REFERENCES instrument(id) ON DELETE CASCADE,
    country TEXT NOT NULL,
    region TEXT NOT NULL,
    pct TEXT NOT NULL
) STRICT;
CREATE INDEX allocation_instrument ON allocation(instrument_id);
CREATE TABLE trade (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES account(id),
    instrument_id INTEGER NOT NULL REFERENCES instrument(id),
    order_date TEXT,
    trade_date TEXT NOT NULL,
    side TEXT NOT NULL CHECK (side IN ('buy', 'sell')),
    quantity TEXT NOT NULL,
    price TEXT NOT NULL,
    currency TEXT NOT NULL CHECK (currency IN ('EUR', 'USD')),
    fx_rate TEXT,
    fees_eur TEXT,
    net_eur TEXT,
    tax_withheld_eur TEXT,
    reference TEXT
) STRICT;
CREATE INDEX trade_position ON trade(account_id, instrument_id, trade_date);
CREATE INDEX trade_instrument ON trade(instrument_id);
CREATE TABLE opening_position (
    id INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES account(id),
    instrument_id INTEGER NOT NULL REFERENCES instrument(id),
    quantity TEXT NOT NULL,
    average_price_eur TEXT
) STRICT;
CREATE INDEX opening_position_position ON opening_position(account_id, instrument_id);
CREATE INDEX opening_position_instrument ON opening_position(instrument_id);
CREATE TABLE price (
    instrument_id INTEGER NOT NULL REFERENCES instrument(id) ON DELETE CASCADE,
    at TEXT NOT NULL,
    price_eur TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('yahoo', 'import', 'manual')),
    PRIMARY KEY (instrument_id, at)
) STRICT;
CREATE TABLE fx_rate (
    currency TEXT NOT NULL CHECK (currency IN ('EUR', 'USD')),
    date TEXT NOT NULL,
    rate TEXT NOT NULL,
    source TEXT NOT NULL,
    PRIMARY KEY (currency, date)
) STRICT;
CREATE TABLE tax_year (
    year INTEGER PRIMARY KEY,
    rate TEXT NOT NULL,
    exemption TEXT NOT NULL,
    carry_slice TEXT NOT NULL,
    carry_cap TEXT NOT NULL
) STRICT;
INSERT INTO tax_year VALUES (2026, '0.1', '10000', '1000', '5000');
";

/// Daily closing prices, for the growth chart. `price` keeps the quotes as they were fetched.
const V2: &str = "
CREATE TABLE price_history (
    instrument_id INTEGER NOT NULL REFERENCES instrument(id) ON DELETE CASCADE,
    date TEXT NOT NULL,
    close_eur TEXT NOT NULL,
    PRIMARY KEY (instrument_id, date)
) STRICT, WITHOUT ROWID;
";

/// The stock exchange tax per ETF, in percent.
const V3: &str = "
ALTER TABLE instrument ADD COLUMN exchange_tax_pct TEXT
    CHECK (exchange_tax_pct IN ('0.12', '0.35', '1.32'));
";

/// The target mix, and what was last typed on the planning screens.
const V4: &str = "
CREATE TABLE mix_target (
    region TEXT PRIMARY KEY,
    pct TEXT NOT NULL
) STRICT;
CREATE TABLE mix_skip (
    instrument_id INTEGER PRIMARY KEY REFERENCES instrument(id) ON DELETE CASCADE
) STRICT;
CREATE TABLE setting (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;
";

/// Share splits. One that is not `applied` leaves the recorded units as they are.
const V5: &str = "
CREATE TABLE share_split (
    id INTEGER PRIMARY KEY,
    instrument_id INTEGER NOT NULL REFERENCES instrument(id) ON DELETE CASCADE,
    date TEXT NOT NULL,
    new_units TEXT NOT NULL,
    old_units TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('yahoo', 'manual')),
    applied INTEGER NOT NULL CHECK (applied IN (0, 1)),
    UNIQUE (instrument_id, date)
) STRICT;
";

/// Whether the user has said if a reported split applies. Until then it does not.
const V6: &str = "
ALTER TABLE share_split
    ADD COLUMN answered INTEGER NOT NULL DEFAULT 1 CHECK (answered IN (0, 1));
";

/// What a database needs before it can be used.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum State {
    Current,
    New,
    Outdated,
}

pub(crate) fn state(conn: &Connection, migrations: &[&str]) -> Result<State> {
    let version = version(conn)?;
    if version > migrations.len() {
        return Err(StoreError::NewerSchema(version));
    }
    if version == migrations.len() {
        return Ok(State::Current);
    }
    let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
    Ok(if version == 0 && tables == 0 {
        State::New
    } else {
        State::Outdated
    })
}

pub(crate) fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Read again inside the transaction: another process may have upgraded meanwhile.
    for sql in migrations.iter().skip(version(&tx)?) {
        tx.execute_batch(sql)?;
    }
    // Never lower the version a newer app may have just written.
    if version(&tx)? < migrations.len() {
        tx.pragma_update(None, "user_version", migrations.len() as i64)?;
    }
    tx.commit()?;
    Ok(())
}

fn version(conn: &Connection) -> Result<usize> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    usize::try_from(version)
        .map_err(|_| StoreError::Invalid(format!("unknown schema version {version}")))
}
