//! The forms of the Beheer screen: text fields in, data or a readable message out.

use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Utc};
use meritax_core::*;
use meritax_store::Quote;
use rust_decimal::Decimal;

use crate::format;

/// The source of a price or closing price typed in here.
pub const MANUAL: &str = "manual";

fn required(label: &str, text: &str) -> Result<String, String> {
    match text.trim() {
        "" => Err(format!("{label} is verplicht.")),
        text => Ok(text.to_string()),
    }
}

fn number(label: &str, text: &str) -> Result<Decimal, String> {
    if text.trim().is_empty() {
        return Err(format!("{label} is verplicht."));
    }
    format::parse_decimal(text).map_err(|e| format!("{label}: {e}."))
}

fn positive(label: &str, text: &str) -> Result<Decimal, String> {
    let value = number(label, text)?;
    if value > Decimal::ZERO {
        Ok(value)
    } else {
        Err(format!("{label} moet groter dan 0 zijn."))
    }
}

fn not_negative(label: &str, text: &str) -> Result<Decimal, String> {
    let value = number(label, text)?;
    if value >= Decimal::ZERO {
        Ok(value)
    } else {
        Err(format!("{label} mag niet negatief zijn."))
    }
}

/// A percentage from 0 to 100.
fn percentage(label: &str, text: &str) -> Result<Decimal, String> {
    let value = not_negative(label, text)?;
    if value <= Decimal::ONE_HUNDRED {
        Ok(value)
    } else {
        Err(format!("{label} kan niet meer dan 100 % zijn."))
    }
}

fn date(label: &str, text: &str) -> Result<NaiveDate, String> {
    format::parse_date(text).map_err(|e| format!("{label}: {e}."))
}

/// A share in percent as the field shows it.
pub fn percent_field(share: Decimal) -> String {
    format::plain(share * Decimal::ONE_HUNDRED)
}

/// What is left of 100 % for the other owner, if `text` leaves something.
pub fn remainder(text: &str) -> Option<String> {
    let value = format::parse_decimal(text).ok()?;
    (value > Decimal::ZERO && value < Decimal::ONE_HUNDRED)
        .then(|| format::plain(Decimal::ONE_HUNDRED - value))
}

/// The account form. An owner is a person and a percentage.
#[derive(Debug, Clone, Default)]
pub struct AccountInput {
    pub name: String,
    pub broker: String,
    pub first: Option<PersonId>,
    pub first_percent: String,
    pub second: Option<PersonId>,
    pub second_percent: String,
}

pub fn account(input: &AccountInput, id: AccountId) -> Result<Account, String> {
    let name = required("Naam van de rekening", &input.name)?;
    let broker = required("Bank of broker", &input.broker)?;
    let first = input.first.ok_or("Kies een eigenaar.")?;
    let owner = |person_id, label: &str, text: &str| {
        let percent = positive(label, text)?;
        percentage(label, text)?;
        Ok::<_, String>(OwnerShare {
            person_id,
            share: (percent / Decimal::ONE_HUNDRED).normalize(),
        })
    };
    let mut owners = vec![owner(first, "Aandeel eigenaar 1", &input.first_percent)?];
    if let Some(second) = input.second {
        if second == first {
            return Err("Kies twee verschillende eigenaars.".into());
        }
        owners.push(owner(second, "Aandeel eigenaar 2", &input.second_percent)?);
    }
    let total: Decimal = owners.iter().map(|o| o.share).sum();
    if total != Decimal::ONE {
        return Err(format!(
            "De aandelen moeten samen 100 % zijn, niet {} %.",
            percent_field(total)
        ));
    }
    Ok(Account {
        id,
        name,
        broker,
        owners,
    })
}

/// Two letters, nine letters or digits and a final digit, in capitals.
pub fn isin(text: &str) -> Result<String, String> {
    let isin = text.trim().to_ascii_uppercase();
    let bytes = isin.as_bytes();
    let ok = bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..11].iter().all(u8::is_ascii_alphanumeric)
        && bytes[11].is_ascii_digit();
    if ok {
        Ok(isin)
    } else {
        Err("ISIN: 2 letters, dan 9 letters of cijfers, dan 1 cijfer (12 tekens).".into())
    }
}

#[derive(Debug, Clone, Default)]
pub struct EtfInput {
    pub isin: String,
    pub ticker: String,
    pub name: String,
    pub category: String,
    pub ter: String,
    pub holds_bonds: bool,
    pub exchange_tax: Option<ExchangeTax>,
    pub close: String,
    pub close_date: String,
}

/// `old` is the ETF being edited: an unchanged closing price keeps its source.
pub fn instrument(input: &EtfInput, old: Option<&Instrument>) -> Result<Instrument, String> {
    let isin = isin(&input.isin)?;
    let name = required("Naam", &input.name)?;
    let ticker = input.ticker.trim();
    let ter_pct = match input.ter.trim() {
        "" => None,
        text => Some(percentage("TER", text)?),
    };
    let close_2025 = match input.close.trim() {
        "" => None,
        text => {
            let price_eur = positive("Slotkoers 2025", text)?;
            let date = date("Datum slotkoers", &input.close_date)?;
            if date.year() != 2025 {
                return Err("Datum slotkoers moet in 2025 vallen.".into());
            }
            let source = old
                .and_then(|i| i.close_2025.as_ref())
                .filter(|c| c.price_eur == price_eur && c.date == date)
                .map_or_else(|| MANUAL.to_string(), |c| c.source.clone());
            Some(Close2025 {
                price_eur,
                date,
                source,
            })
        }
    };
    Ok(Instrument {
        id: old.map_or(0, |i| i.id),
        isin,
        ticker: (!ticker.is_empty()).then(|| ticker.to_string()),
        name,
        category: input.category.trim().to_string(),
        ter_pct,
        holds_bonds: input.holds_bonds,
        exchange_tax: input.exchange_tax,
        close_2025,
    })
}

/// A price of `date`: now when that is `today`, else the end of that day in UTC, so that
/// today's price is newer than one fetched earlier today.
pub fn quote(
    instrument_id: Option<InstrumentId>,
    price: &str,
    day: &str,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> Result<Quote, String> {
    let instrument_id = instrument_id.ok_or("Kies een ETF.")?;
    let price_eur = positive("Prijs", price)?;
    let day = date("Datum", day)?;
    if day > today {
        return Err("De datum mag niet in de toekomst liggen.".into());
    }
    let at = if day == today {
        now
    } else {
        let end = NaiveTime::from_hms_opt(23, 59, 59).unwrap_or_default();
        day.and_time(end).and_utc()
    };
    Ok(Quote {
        instrument_id,
        price_eur,
        at,
        source: MANUAL.into(),
    })
}

/// The split form: `new` units for every `old` ones.
pub fn split(
    instrument_id: Option<InstrumentId>,
    day: &str,
    new: &str,
    old: &str,
    today: NaiveDate,
) -> Result<Split, String> {
    let instrument_id = instrument_id.ok_or("Kies een ETF.")?;
    let date = date("Datum", day)?;
    if date > today {
        return Err("De datum mag niet in de toekomst liggen.".into());
    }
    let new_units = positive("Nieuwe stuks", new)?;
    let old_units = positive("Oude stuks", old)?;
    if new_units == old_units {
        return Err("Evenveel nieuwe als oude stuks is geen splitsing.".into());
    }
    Ok(Split {
        instrument_id,
        date,
        new_units,
        old_units,
    })
}

#[derive(Debug, Clone, Default)]
pub struct YearInput {
    pub year: String,
    pub rate: String,
    pub exemption: String,
    pub carry_slice: String,
    pub carry_cap: String,
}

pub fn tax_year(input: &YearInput) -> Result<TaxYear, String> {
    let year = input
        .year
        .trim()
        .parse()
        .ok()
        .filter(|y| (2026..=9999).contains(y))
        .ok_or("Jaar: typ een jaartal vanaf 2026.")?;
    Ok(TaxYear {
        year,
        rate: (percentage("Tarief", &input.rate)? / Decimal::ONE_HUNDRED).normalize(),
        exemption: not_negative("Vrijstelling", &input.exemption)?,
        carry_slice: not_negative("Extra vrijstelling per jaar", &input.carry_slice)?,
        carry_cap: not_negative("Maximum extra vrijstelling", &input.carry_cap)?,
    })
}

#[cfg(test)]
#[path = "admin_tests.rs"]
mod tests;
