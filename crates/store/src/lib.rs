//! SQLite storage for meritax, plus the JSON import and price refresh around it.

mod exchanges;
mod import;
mod num;
mod old_file;
mod prices;
mod rates;
mod schema;
mod share;
mod sql;
mod store;

pub use exchanges::next_change;
pub use import::{ImportReport, PositionCheck, import_transacties};
pub use prices::{Close, PriceError, PriceFailure, PriceRefresh, fetch_prices};
pub use share::{Shared, fingerprint, new_share_code, read_share_code};
pub use store::*;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not read transacties.json: {0}")]
    Json(String),
    #[error("price service error: {0}")]
    Http(String),
    #[error(transparent)]
    Engine(#[from] meritax_core::EngineError),
    #[error("a name, broker or ISIN is empty")]
    Blank,
    #[error("there is already an ETF with ISIN {0}")]
    DuplicateIsin(String),
    #[error("there already is a split of this ETF on {0}")]
    DuplicateSplit(chrono::NaiveDate),
    #[error("there is no {0} {1}")]
    NotFound(&'static str, i64),
    #[error("tax parameters start in 2026, not {0}")]
    TaxYearOutOfRange(i32),
    #[error("this needs an empty database; this one already has data")]
    NotEmpty,
    #[error("nothing imported: the transactions do not add up to the quantity held for {0}")]
    ImportMismatch(String),
    #[error("the database has schema version {0}, newer than this app understands")]
    NewerSchema(usize),
    #[error("the code does not fit the shared file, or the file is incomplete")]
    ShareCode,
    #[error("this is not a file shared by Meritax")]
    NotShared,
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;
