//! Turns the rows of a file into trades, and decides which can go in without a second look.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Datelike, NaiveDate};
use meritax_core::*;
use rust_decimal::{Decimal, RoundingStrategy};
use rust_decimal_macros::dec;

use super::mapping::{Mapping, Part, Pick};
use super::sheet::{Field, Line, Sheet};
use super::values::{self, DateOrder};
use crate::errors;
use crate::format;
use crate::view::{account_name, instrument_name};

/// USD per EUR has stayed above this since 2003, so a lower rate is EUR per USD.
const LOWEST_USD_RATE: Decimal = dec!(0.95);

/// What to do with a security that is not in the portfolio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Choice {
    #[default]
    Skip,
    /// Needs an ISIN.
    Add,
    Existing(InstrumentId),
}

/// What the user decided, besides the columns.
#[derive(Debug, Clone, Default)]
pub struct Decisions {
    pub account: Option<AccountId>,
    /// By [`Unknown::key`].
    pub securities: HashMap<String, Choice>,
    /// Rows switched on or off by hand, by line number.
    pub rows: HashMap<usize, bool>,
}

/// A security in the file that no ETF in the portfolio matches.
#[derive(Debug, Clone, PartialEq)]
pub struct Unknown {
    pub key: String,
    pub isin: Option<String>,
    pub name: String,
    pub rows: usize,
    pub choice: Choice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    New,
    /// Probably already recorded.
    Known,
    /// Readable, but something is odd.
    Doubtful,
    /// Waits for a choice about its security, or that choice is to skip it.
    Unmatched,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub line: usize,
    /// `None` when unreadable. The instrument is 0 while unmatched.
    pub trade: Option<Trade>,
    pub security: String,
    pub status: Status,
    pub note: String,
    pub included: bool,
}

impl Row {
    /// Whether the user may switch this row on or off.
    pub fn selectable(&self) -> bool {
        !matches!(self.status, Status::Unmatched | Status::Unreadable)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Review {
    pub rows: Vec<Row>,
    pub unknown: Vec<Unknown>,
    /// What the rows that are no purchase or sale say instead, and how many there are.
    pub other: Vec<(String, usize)>,
    /// ETFs to add. Their ids are negative, and `trades` refer to them.
    pub instruments: Vec<Instrument>,
    /// What an import would store, oldest first.
    pub trades: Vec<Trade>,
    /// Why nothing can be imported yet.
    pub problem: Option<String>,
}

/// The official rate in USD per EUR of a day, if it is known.
pub type Rates<'a> = &'a dyn Fn(NaiveDate) -> Option<Decimal>;

/// How the whole file writes its values.
struct Reader<'a> {
    rates: Rates<'a>,
    mapping: &'a Mapping,
    decimal: Option<char>,
    dates: Option<DateOrder>,
    signs: Signs,
    today: NaiveDate,
}

/// Which column shows by its sign whether a row is a sale.
#[derive(Clone, Copy, PartialEq)]
enum Signs {
    Quantity,
    Net,
    None,
}

const NUMBERS: [Part; 7] = [
    Part::Quantity,
    Part::Price,
    Part::Rate,
    Part::Fees,
    Part::Tax,
    Part::Net,
    Part::Withheld,
];

fn cents(amount: Decimal) -> Decimal {
    amount.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

/// One row as read, before it is compared with the portfolio.
struct Read {
    trade: Trade,
    isin: Option<String>,
    name: String,
    /// Oddities, and what was changed on the way in.
    doubts: Vec<String>,
    remarks: Vec<String>,
}

enum Outcome {
    Trade(Box<Read>),
    /// Not a purchase or sale.
    Other(String),
}

impl<'a> Reader<'a> {
    fn new(sheet: &Sheet, mapping: &'a Mapping, rates: Rates<'a>, today: NaiveDate) -> Self {
        let columns = |parts: &[Part]| -> Vec<usize> {
            parts.iter().filter_map(|p| mapping.column(*p)).collect()
        };
        let numbers = columns(&NUMBERS);
        let fields = sheet
            .lines
            .iter()
            .flat_map(|l| numbers.iter().filter_map(|c| l.fields.get(*c)));
        let decimal = mapping
            .decimal_separator()
            .or_else(|| values::decimal_separator(fields));
        let dates = columns(&[Part::TradeDate, Part::OrderDate]);
        let texts = sheet
            .lines
            .iter()
            .flat_map(|l| dates.iter().map(|c| l.get(*c)));
        let dates = mapping.date_order().or_else(|| values::date_order(texts));
        let negative = |part| {
            mapping.column(part).is_some_and(|c| {
                let mut fields = sheet.lines.iter().filter_map(|l| l.fields.get(c));
                fields.any(values::is_negative)
            })
        };
        let signs = if negative(Part::Quantity) {
            Signs::Quantity
        } else if negative(Part::Net) {
            Signs::Net
        } else {
            Signs::None
        };
        Reader {
            rates,
            mapping,
            decimal,
            dates,
            signs,
            today,
        }
    }

    fn field<'l>(&self, line: &'l Line, part: Part) -> Option<&'l Field> {
        self.mapping.column(part).and_then(|c| line.fields.get(c))
    }

    fn text<'l>(&self, line: &'l Line, part: Part) -> &'l str {
        self.field(line, part).map_or("", |f| f.text.trim())
    }

    /// The amount without its sign, which only says who pays.
    fn number(&self, line: &Line, part: Part) -> Result<Option<Decimal>, String> {
        match self.field(line, part) {
            Some(field) => values::number(field, self.decimal)
                .map(|n| n.map(|n| n.abs()))
                .map_err(|e| format!("{}: {e}.", part.label())),
            None => Ok(None),
        }
    }

    fn positive(&self, line: &Line, part: Part) -> Result<Decimal, String> {
        self.number(line, part)?
            .filter(|n| !n.is_zero())
            .ok_or_else(|| format!("{} ontbreekt of is 0.", part.label()))
    }

    fn side(&self, line: &Line) -> Result<Option<Side>, String> {
        if let Pick::Column(_) = self.mapping.pick(Part::Side) {
            return values::side(self.text(line, Part::Side)).map_err(|e| format!("{e}."));
        }
        if self.text(line, Part::Quantity).is_empty() {
            return Ok(None);
        }
        if self.mapping.pick(Part::Side) == Pick::Fixed(1) {
            return Ok(Some(Side::Buy));
        }
        let negative = |part| self.field(line, part).is_some_and(values::is_negative);
        let sale = match self.signs {
            Signs::Quantity => negative(Part::Quantity),
            // money going out is a purchase
            Signs::Net => !negative(Part::Net),
            Signs::None => {
                return Err(
                    "Koop of verkoop is niet af te leiden: kies hierboven een kolom.".into(),
                );
            }
        };
        Ok(Some(if sale { Side::Sell } else { Side::Buy }))
    }

    fn currency(&self, line: &Line) -> Result<Currency, String> {
        let named = |part| values::currency(self.text(line, part)).map_err(|e| format!("{e}."));
        if self.mapping.column(Part::Currency).is_some() {
            return named(Part::Currency)?.ok_or_else(|| "Munt ontbreekt.".into());
        }
        // "USD 50,00" as a price beats the assumption for the whole file
        Ok(named(Part::Price)?.unwrap_or(self.mapping.fixed_currency()))
    }

    fn read(&self, line: &Line) -> Result<Outcome, String> {
        let Some(side) = self.side(line)? else {
            let what = self.text(line, Part::Side);
            let what = if what.is_empty() { "zonder type" } else { what };
            return Ok(Outcome::Other(what.to_owned()));
        };
        let date = |part: Part| {
            values::date(self.text(line, part), self.dates)
                .map_err(|e| format!("{}: {e}.", part.label()))
        };
        let trade_date = date(Part::TradeDate)?;
        let order_date = match self.text(line, Part::OrderDate) {
            "" => None,
            _ => Some(date(Part::OrderDate)?),
        };
        let quantity = self.positive(line, Part::Quantity)?;
        let price = self.positive(line, Part::Price)?;
        let currency = self.currency(line)?;
        let gross = quantity
            .checked_mul(price)
            .ok_or("Aantal × prijs is te groot.")?;

        let mut doubts = Vec::new();
        let mut remarks = Vec::new();
        let rate = match currency {
            Currency::Eur => None,
            Currency::Usd => self.number(line, Part::Rate)?.filter(|r| !r.is_zero()),
        };
        let fx_rate = match rate {
            Some(rate) if rate < LOWEST_USD_RATE => {
                let turned = Decimal::ONE
                    .checked_div(rate)
                    .ok_or("Wisselkoers is onmogelijk.")?
                    .round_dp(6);
                remarks.push(format!(
                    "wisselkoers omgekeerd tot {} USD per EUR",
                    format::plain(turned)
                ));
                Some(turned)
            }
            rate => rate,
        };

        let fee = self.number(line, Part::Fees)?;
        let tax = self.number(line, Part::Tax)?;
        let withheld = match side {
            Side::Buy => None,
            Side::Sell => self.number(line, Part::Withheld)?,
        };
        let net = self.number(line, Part::Net)?.filter(|n| !n.is_zero());
        let fees = match (fee, tax) {
            (None, None) => None,
            _ => Some(fee.unwrap_or_default() + tax.unwrap_or_default()),
        };
        let amounts = Amounts {
            side,
            currency,
            gross,
            fees,
            net,
            withheld: withheld.unwrap_or_default(),
        };
        let gross_eur = match (currency, fx_rate) {
            (Currency::Eur, _) => Some(gross),
            (Currency::Usd, Some(rate)) => gross.checked_div(rate),
            (Currency::Usd, None) => None,
        };
        if let (Some(net), Some(expected)) = (net, gross_eur)
            && (net - expected).abs() > expected * dec!(0.05) + dec!(25)
        {
            doubts.push(format!(
                "aantal × prijs is {}, maar het bedrag in het bestand is {}",
                format::eur(expected),
                format::eur(net)
            ));
        }
        if currency == Currency::Usd && fx_rate.is_none() {
            if net == Some(cents(gross)) {
                doubts.push("het nettobedrag lijkt in USD te staan".into());
            } else {
                remarks.push(match (self.rates)(trade_date) {
                    Some(rate) => format!("wisselkoers van de ECB: {}", format::plain(rate)),
                    None => "zonder wisselkoers".into(),
                });
            }
        }
        if trade_date > self.today {
            doubts.push("datum in de toekomst; klopt de volgorde van dag en maand?".into());
        }
        let (fees_eur, net_eur) = amounts.settle();
        let security = self.text(line, Part::Isin);
        let name = self.text(line, Part::Name);
        let isin = values::find_isin(security).or_else(|| values::find_isin(name));
        if isin.is_none() && security.is_empty() && name.is_empty() {
            return Err("ISIN en naam ontbreken.".into());
        }
        if isin.is_none() && !security.is_empty() {
            return Err(format!("\"{security}\" is geen geldige ISIN."));
        }
        let reference = self.text(line, Part::Reference);
        Ok(Outcome::Trade(Box::new(Read {
            trade: Trade {
                id: 0,
                account_id: 0,
                instrument_id: 0,
                order_date,
                trade_date,
                side,
                quantity,
                price,
                currency,
                fx_rate,
                fees_eur,
                net_eur,
                tax_withheld_eur: withheld,
                reference: (!reference.is_empty()).then(|| reference.to_owned()),
            },
            isin,
            name: name.to_owned(),
            doubts,
            remarks,
        })))
    }
}

struct Amounts {
    side: Side,
    currency: Currency,
    gross: Decimal,
    fees: Option<Decimal>,
    net: Option<Decimal>,
    withheld: Decimal,
}

impl Amounts {
    /// The fees and the net amount, each filled in from the other where that is certain.
    fn settle(&self) -> (Option<Decimal>, Option<Decimal>) {
        if self.currency == Currency::Usd {
            return (self.fees, self.net);
        }
        let with = |fees: Decimal| match self.side {
            Side::Buy => self.gross + fees,
            Side::Sell => self.gross - fees,
        };
        // without costs in it, the column holds the gross amount
        let net = self.net.filter(|n| *n != cents(self.gross));
        match (self.fees, net) {
            (Some(fees), net) => (Some(fees), Some(net.unwrap_or_else(|| with(fees)))),
            (None, None) => (None, Some(self.gross)),
            (None, Some(net)) => {
                let fees = match self.side {
                    Side::Buy => net - self.gross,
                    Side::Sell => self.gross - net - self.withheld,
                };
                (Some(cents(fees)).filter(|f| *f > Decimal::ZERO), Some(net))
            }
        }
    }
}

fn missing(mapping: &Mapping, account: Option<AccountId>) -> Option<String> {
    let mut parts: Vec<&str> = [Part::TradeDate, Part::Quantity, Part::Price]
        .into_iter()
        .filter(|p| mapping.column(*p).is_none())
        .map(Part::label)
        .collect();
    if mapping.column(Part::Isin).is_none() && mapping.column(Part::Name).is_none() {
        parts.push("ISIN (of naam)");
    }
    if !parts.is_empty() {
        return Some(format!("Kies nog de kolom voor: {}.", parts.join(", ")));
    }
    account
        .is_none()
        .then(|| "Kies de rekening waar deze transacties bij horen.".into())
}

fn same_text(a: &str, b: &str) -> bool {
    !a.trim().is_empty() && a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The ETF in the portfolio: by ISIN, or by name or ticker when the file has no ISIN.
fn find_instrument<'p>(portfolio: &'p Portfolio, read: &Read) -> Option<&'p Instrument> {
    portfolio.instruments.iter().find(|i| match &read.isin {
        Some(isin) => i.isin.eq_ignore_ascii_case(isin),
        None => {
            let ticker = i.ticker.as_deref().unwrap_or_default();
            let short = ticker.split('.').next().unwrap_or_default();
            [i.name.as_str(), ticker, short]
                .iter()
                .any(|t| same_text(t, &read.name))
        }
    })
}

/// Existing trades that a row of the file can still be the same as.
struct Recorded<'p> {
    portfolio: &'p Portfolio,
    /// Each one stands for a single row, so that two equal orders on a day both count.
    used: HashSet<TradeId>,
}

impl Recorded<'_> {
    fn check(&mut self, trade: &Trade) -> Option<(Status, String)> {
        let same_reference = |t: &Trade| match (&t.reference, &trade.reference) {
            (Some(a), Some(b)) => same_text(a, b),
            _ => false,
        };
        let same_order = |t: &Trade| {
            t.instrument_id == trade.instrument_id
                && t.side == trade.side
                && t.quantity == trade.quantity
        };
        let days = |t: &Trade| [Some(t.trade_date), t.order_date];
        let same_day = |t: &Trade| {
            let own = days(trade);
            days(t).iter().any(|d| d.is_some() && own.contains(d))
        };
        let free = || {
            let used = &self.used;
            let trades = self.portfolio.trades.iter();
            trades.filter(move |t| !used.contains(&t.id))
        };
        // the best match first: in this account, then in another one
        let found = free()
            .filter(|t| same_order(t) && (same_reference(t) || same_day(t)))
            .min_by_key(|t| (t.account_id != trade.account_id, !same_reference(t)));
        if let Some(found) = found {
            let (id, account) = (found.id, found.account_id);
            let at = format::date(found.trade_date);
            self.used.insert(id);
            return Some(if account == trade.account_id {
                (Status::Known, format!("staat er al op {at}"))
            } else {
                let name = account_name(self.portfolio, account);
                (Status::Doubtful, format!("staat al op rekening {name}"))
            });
        }
        let clash = free().find(|t| same_reference(t) && t.instrument_id == trade.instrument_id)?;
        Some((
            Status::Doubtful,
            format!(
                "deze referentie bestaat al, met {} stuks",
                format::quantity(clash.quantity)
            ),
        ))
    }
}

/// Why units bought before 2026 could be counted twice.
fn in_opening(portfolio: &Portfolio, trade: &Trade) -> bool {
    trade.trade_date.year() < 2026
        && portfolio
            .openings
            .iter()
            .any(|o| o.account_id == trade.account_id && o.instrument_id == trade.instrument_id)
}

/// The ETFs that were chosen to be added, by key.
fn added(unknown: &BTreeMap<String, Unknown>) -> HashMap<String, Instrument> {
    unknown
        .values()
        .filter(|u| u.choice == Choice::Add)
        .filter_map(|u| Some((u, u.isin.clone()?)))
        .zip(1i64..)
        .map(|((u, isin), n)| {
            let instrument = Instrument {
                id: -n,
                name: if u.name.is_empty() {
                    isin.clone()
                } else {
                    u.name.clone()
                },
                isin,
                ticker: None,
                category: String::new(),
                ter_pct: None,
                exchange_tax: None,
                holds_bonds: false,
                close_2025: None,
            };
            (u.key.clone(), instrument)
        })
        .collect()
}

pub fn review(
    sheet: &Sheet,
    mapping: &Mapping,
    decisions: &Decisions,
    portfolio: &Portfolio,
    rates: Rates,
    today: NaiveDate,
) -> Review {
    if let Some(problem) = missing(mapping, decisions.account) {
        return Review {
            problem: Some(problem),
            ..Review::default()
        };
    }
    let account_id = decisions.account.unwrap_or_default();
    let reader = Reader::new(sheet, mapping, rates, today);
    let mut other: Vec<(String, usize)> = Vec::new();
    let mut reads = Vec::new();
    let mut unknown: BTreeMap<String, Unknown> = BTreeMap::new();
    for line in &sheet.lines {
        match reader.read(line) {
            Ok(Outcome::Other(what)) => match other.iter_mut().find(|(w, _)| *w == what) {
                Some((_, count)) => *count += 1,
                None => other.push((what, 1)),
            },
            Ok(Outcome::Trade(read)) => {
                let known = find_instrument(portfolio, &read).map(|i| i.id);
                let key = read
                    .isin
                    .clone()
                    .unwrap_or_else(|| read.name.to_lowercase());
                if known.is_none() {
                    let entry = unknown.entry(key.clone()).or_insert_with(|| Unknown {
                        choice: decisions.securities.get(&key).copied().unwrap_or_default(),
                        key: key.clone(),
                        isin: read.isin.clone(),
                        name: String::new(),
                        rows: 0,
                    });
                    entry.rows += 1;
                    if entry.name.is_empty() {
                        entry.name.clone_from(&read.name);
                    }
                }
                reads.push((line.number, Ok((read, known, key))));
            }
            Err(note) => reads.push((line.number, Err(note))),
        }
    }
    let instruments = added(&unknown);
    let mut recorded = Recorded {
        portfolio,
        used: HashSet::new(),
    };
    let rows: Vec<Row> = reads
        .into_iter()
        .map(|(line, outcome)| {
            let (read, known, key) = match outcome {
                Ok(read) => read,
                Err(note) => {
                    return Row {
                        line,
                        trade: None,
                        security: String::new(),
                        status: Status::Unreadable,
                        note,
                        included: false,
                    };
                }
            };
            let id = known.or_else(|| match unknown.get(&key)?.choice {
                Choice::Skip => None,
                Choice::Add => instruments.get(&key).map(|i| i.id),
                Choice::Existing(id) => portfolio
                    .instruments
                    .iter()
                    .find(|i| i.id == id)
                    .map(|i| i.id),
            });
            let trade = Trade {
                account_id,
                instrument_id: id.unwrap_or_default(),
                ..read.trade
            };
            let security = match id {
                Some(id) if id > 0 => instrument_name(portfolio, id),
                _ if read.name.is_empty() => read.isin.unwrap_or_default(),
                _ => read.name,
            };
            let (status, mut notes) = if id.is_none() {
                (Status::Unmatched, vec!["ETF nog niet gekozen".to_string()])
            } else if let Some((status, note)) = recorded.check(&trade) {
                (status, vec![note])
            } else if in_opening(portfolio, &trade) {
                let note = "zit wellicht al in je beginpositie van vóór 2026";
                (Status::Doubtful, vec![note.into()])
            } else if !read.doubts.is_empty() {
                (Status::Doubtful, read.doubts)
            } else {
                (Status::New, Vec::new())
            };
            notes.extend(read.remarks);
            let mut row = Row {
                line,
                trade: Some(trade),
                security,
                status,
                note: notes.join("; "),
                included: false,
            };
            row.included = row.selectable()
                && *decisions
                    .rows
                    .get(&line)
                    .unwrap_or(&(status == Status::New));
            row
        })
        .collect();

    let mut trades: Vec<Trade> = rows
        .iter()
        .filter(|r| r.included)
        .filter_map(|r| r.trade.clone())
        .collect();
    trades.sort_by_key(|t| t.trade_date);
    let mut instruments: Vec<Instrument> = instruments
        .into_values()
        .filter(|i| trades.iter().any(|t| t.instrument_id == i.id))
        .collect();
    instruments.sort_by_key(|i| -i.id);
    let problem = rehearse(portfolio, &instruments, &trades, rates);
    Review {
        rows,
        unknown: unknown.into_values().collect(),
        other,
        instruments,
        trades,
        problem,
    }
}

/// Runs the tax engine as if the import had happened, and returns its objection.
fn rehearse(
    portfolio: &Portfolio,
    instruments: &[Instrument],
    trades: &[Trade],
    rates: Rates,
) -> Option<String> {
    if trades.is_empty() {
        return None;
    }
    let mut after = portfolio.clone();
    after.instruments.extend_from_slice(instruments);
    let last = after.trades.iter().map(|t| t.id).max().unwrap_or(0);
    let numbered = trades.iter().zip(last + 1..);
    after.trades.extend(numbered.map(|(t, id)| {
        // like the store, which looks the official rate up for a trade without one
        let official = || (t.currency == Currency::Usd).then(|| rates(t.trade_date));
        Trade {
            id,
            fx_rate: t.fx_rate.or_else(|| official().flatten()),
            ..t.clone()
        }
    }));
    let years = after.trades.iter().map(|t| t.trade_date.year());
    let until = years.fold(2026, i32::max);
    calculate(&after, until)
        .err()
        .map(|e| errors::engine(&e, &after))
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
