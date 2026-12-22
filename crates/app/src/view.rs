//! Pure functions from the data to plain table rows. Nothing here touches Slint or the store.

pub mod admin;
pub mod bank;
pub mod charts;
pub mod import;
pub mod mix;
pub mod outlook;
pub mod plan;
pub mod portfolio;
pub mod simulate;
pub mod splits;
pub mod tax;
pub mod transactions;

use std::cmp::Ordering;

use meritax_core::{Account, AccountId, ExchangeTax, Instrument, InstrumentId, Portfolio};
use rust_decimal::Decimal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Normal,
    Positive,
    Negative,
    Muted,
    Accent,
}

impl Tone {
    pub fn of(value: Decimal) -> Self {
        match value.cmp(&Decimal::ZERO) {
            Ordering::Greater => Tone::Positive,
            Ordering::Less => Tone::Negative,
            Ordering::Equal => Tone::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    pub title: &'static str,
    pub width: f32,
    pub right: bool,
    pub sortable: bool,
}

/// A left-aligned column.
pub const fn text_column(title: &'static str, width: f32) -> Column {
    Column {
        title,
        width,
        right: false,
        sortable: false,
    }
}

/// A right-aligned column.
pub const fn number_column(title: &'static str, width: f32) -> Column {
    Column {
        right: true,
        ..text_column(title, width)
    }
}

impl Column {
    pub const fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    /// A second, smaller line.
    pub sub: String,
    pub tone: Tone,
    pub sub_tone: Tone,
    pub chip: bool,
}

impl Cell {
    pub fn new(text: impl Into<String>) -> Self {
        Cell {
            text: text.into(),
            ..Cell::default()
        }
    }

    pub fn muted(text: impl Into<String>) -> Self {
        Cell::new(text).tone(Tone::Muted)
    }

    pub fn chip(text: impl Into<String>, tone: Tone) -> Self {
        Cell {
            chip: true,
            ..Cell::new(text).tone(tone)
        }
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub fn note(mut self, sub: impl Into<String>) -> Self {
        self.sub = sub.into();
        self.sub_tone = Tone::Muted;
        self
    }

    pub fn note_toned(mut self, sub: impl Into<String>, tone: Tone) -> Self {
        self.sub = sub.into();
        self.sub_tone = tone;
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    /// Identifies the row across redraws.
    pub key: (i64, i64),
    pub cells: Vec<Cell>,
    pub details: Vec<Vec<Cell>>,
    pub detail_note: String,
    pub editable: bool,
    /// The label of the edit button, when it does something else.
    pub action: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    pub totals: Vec<Cell>,
    pub detail_columns: Vec<Column>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub column: usize,
    pub ascending: bool,
}

impl Sort {
    /// A click on a header: flip the direction, or start on a new column.
    pub fn click(&mut self, column: usize, ascending_first: bool) {
        if self.column == column {
            self.ascending = !self.ascending;
        } else {
            *self = Sort {
                column,
                ascending: ascending_first,
            };
        }
    }
}

/// A value to sort on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Text(String),
    Number(Decimal),
}

/// Sorts by `key`; items without one go last in both directions.
pub fn sort_by_key<T>(items: &mut [T], ascending: bool, key: impl Fn(&T) -> Option<Key>) {
    items.sort_by(|a, b| match (key(a), key(b)) {
        (Some(a), Some(b)) if ascending => a.cmp(&b),
        (Some(a), Some(b)) => b.cmp(&a),
        (a, b) => b.is_some().cmp(&a.is_some()),
    });
}

pub fn account(portfolio: &Portfolio, id: AccountId) -> Option<&Account> {
    portfolio.accounts.iter().find(|a| a.id == id)
}

pub fn instrument(portfolio: &Portfolio, id: InstrumentId) -> Option<&Instrument> {
    portfolio.instruments.iter().find(|i| i.id == id)
}

pub fn account_name(portfolio: &Portfolio, id: AccountId) -> String {
    account(portfolio, id).map_or_else(|| format!("rekening {id}"), |a| a.name.clone())
}

pub fn instrument_name(portfolio: &Portfolio, id: InstrumentId) -> String {
    instrument(portfolio, id).map_or_else(|| format!("ETF {id}"), |i| i.name.clone())
}

/// `0,12 %`
pub fn exchange_tax_label(tax: ExchangeTax) -> String {
    crate::format::percent(tax.rate() * Decimal::ONE_HUNDRED, 2)
}

pub fn exchange_tax_cell(instrument: &Instrument) -> Cell {
    let (tax, guessed) = instrument.exchange_tax_or_guess();
    let cell = Cell::new(exchange_tax_label(tax));
    if guessed {
        cell.note_toned("geschat", Tone::Accent)
    } else {
        cell
    }
}

#[cfg(test)]
pub mod fixtures;

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn missing_values_sort_last_both_ways() {
        let mut items = [Some(dec!(2)), None, Some(dec!(1))];
        sort_by_key(&mut items, true, |v| v.map(Key::Number));
        assert_eq!(items, [Some(dec!(1)), Some(dec!(2)), None]);
        sort_by_key(&mut items, false, |v| v.map(Key::Number));
        assert_eq!(items, [Some(dec!(2)), Some(dec!(1)), None]);
    }

    #[test]
    fn a_second_click_flips_the_direction() {
        let mut sort = Sort {
            column: 0,
            ascending: true,
        };
        sort.click(2, false);
        assert_eq!((sort.column, sort.ascending), (2, false));
        sort.click(2, false);
        assert!(sort.ascending);
    }
}
