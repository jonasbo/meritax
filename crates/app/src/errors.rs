//! Errors in Dutch, naming the transaction or account involved.

use meritax_core::{EngineError, Portfolio, TradeId};
use meritax_store::{PriceError, PriceFailure, StoreError};

use crate::format;
use crate::view;

/// "de verkoop van 03/02/2026 (Demo World)", or "deze transactie" for one not stored yet.
fn trade(portfolio: &Portfolio, id: TradeId) -> String {
    portfolio.trades.iter().find(|t| t.id == id).map_or_else(
        || "deze transactie".into(),
        |t| {
            let kind = match t.side {
                meritax_core::Side::Buy => "aankoop",
                meritax_core::Side::Sell => "verkoop",
            };
            format!(
                "de {kind} van {} ({})",
                format::date(t.trade_date),
                view::instrument_name(portfolio, t.instrument_id)
            )
        },
    )
}

pub fn engine(error: &EngineError, portfolio: &Portfolio) -> String {
    match error {
        EngineError::Oversold(id) => format!(
            "Te weinig stuks: {} verkoopt meer dan de rekening op die datum bezit.",
            trade(portfolio, *id)
        ),
        EngineError::MissingRate(id) => format!(
            "Wisselkoers ontbreekt voor {}. Vul de wisselkoers (USD per EUR) in.",
            trade(portfolio, *id)
        ),
        EngineError::MissingClose2025(name) => format!(
            "De slotkoers van 31/12/2025 ontbreekt voor {name}; die is nodig voor stuks van vóór 2026."
        ),
        EngineError::OwnerShares(account) => {
            format!("De eigendomsdelen van rekening {account} tellen niet op tot 100 %.")
        }
        EngineError::Invalid(detail) => {
            invalid(detail, portfolio).unwrap_or_else(|| format!("Ongeldige gegevens ({detail})."))
        }
    }
}

/// Dutch for the engine's details that a user can run into.
fn invalid(detail: &str, portfolio: &Portfolio) -> Option<String> {
    if detail == "a what-if sale must be dated 2026 or later" {
        return Some("Een gesimuleerde verkoop moet in 2026 of later vallen.".into());
    }
    if detail == "a plan must be dated 2026 or later" {
        return Some("De datum moet in 2026 of later vallen.".into());
    }
    if detail == "a plan cannot be dated before the latest trade" {
        return Some("De datum mag niet voor je laatste transactie vallen.".into());
    }
    if let Some(year) = detail
        .strip_prefix("tax year ")
        .and_then(|d| d.strip_suffix(" has impossible values"))
    {
        return Some(format!(
            "Onmogelijke waarden voor belastingjaar {year}: het tarief moet tussen 0 en 100 % \
             liggen en de bedragen mogen niet negatief of reusachtig zijn."
        ));
    }
    if detail.starts_with("a split leaves an impossible quantity") {
        return Some("Door deze splitsing wordt een aantal onmogelijk klein of groot.".into());
    }
    if detail.starts_with("impossible split ratio") {
        return Some(
            "Onmogelijke verhouding: typ twee aantallen van 1 tot 10.000, bijvoorbeeld 4 voor 1."
                .into(),
        );
    }
    if let Some((id, problem)) = detail
        .strip_prefix("trade ")
        .and_then(|d| d.split_once(' '))
        && let Ok(id) = id.parse()
    {
        let which = trade(portfolio, id);
        return match problem {
            "has an impossible exchange rate" => {
                Some(format!("De wisselkoers van {which} is onmogelijk."))
            }
            "has too large an amount" => Some(format!("Een bedrag van {which} is te groot.")),
            "has an impossible value" => Some(format!(
                "De waarde (aantal × prijs) van {which} is te klein of te groot."
            )),
            _ => None,
        };
    }
    let (what, value) = detail.strip_suffix(" is out of range")?.rsplit_once(' ')?;
    let label = match what {
        "quantity" => "Aantal",
        "price" => "Prijs",
        "closing price" => "Slotkoers",
        "average price" => "Gemiddelde aankoopprijs",
        _ => return None,
    };
    Some(format!(
        "{label} {} moet groter dan 0 en hoogstens 1.000.000.000.000 zijn.",
        value.replace('.', ",")
    ))
}

pub fn store(error: &StoreError, portfolio: &Portfolio) -> String {
    match error {
        StoreError::Engine(e) => engine(e, portfolio),
        StoreError::Db(e) => format!("Fout in de database ({e})."),
        StoreError::Io(e) => format!("Bestandsfout ({e})."),
        StoreError::Json(e) => {
            format!("Kon transacties.json niet lezen; is dit het bestand van de oude pagina? ({e})")
        }
        StoreError::Http(e) => format!("Fout bij de koersdienst ({e})."),
        StoreError::Blank => "Vul alle verplichte velden in.".into(),
        StoreError::DuplicateIsin(isin) => format!("Er bestaat al een ETF met ISIN {isin}."),
        StoreError::DuplicateSplit(date) => format!(
            "Er is al een splitsing van deze ETF op {}.",
            format::date(*date)
        ),
        StoreError::NotFound(..) => format!("Dit gegeven bestaat niet meer ({error})."),
        StoreError::TaxYearOutOfRange(_) => "Belastingjaren beginnen in 2026.".into(),
        StoreError::NotEmpty => "Dit kan enkel zolang de database leeg is.".into(),
        StoreError::ImportMismatch(isins) => {
            format!("De transacties tellen niet op tot het aantal in bezit voor {isins}.")
        }
        StoreError::NewerSchema(version) => format!(
            "Deze database is van een nieuwere versie van meritax (schema {version}). \
             Installeer de nieuwste versie."
        ),
        StoreError::ShareCode => "De code past niet bij dit bestand, of het bestand is nog niet \
             volledig aangekomen. Kijk de code na op je pc."
            .into(),
        StoreError::NotShared => {
            "Dit is geen gedeeld bestand van meritax. Kies het bestand dat je op je pc hebt gemaakt."
                .into()
        }
        StoreError::Invalid(e) => format!("Dat lukt niet ({e})."),
    }
}

/// One line for the official exchange rates that could not be fetched.
pub fn rates(error: &PriceError) -> String {
    let reason = match error {
        PriceError::Download(e) => {
            format!("niet opgehaald; kijk je internetverbinding na ({e})")
        }
        other => format!("geen bruikbaar antwoord ({other})"),
    };
    format!("Wisselkoersen (ECB): {reason}")
}

/// One line for a price that could not be fetched.
pub fn price(failure: &PriceFailure) -> String {
    format!("{}: {}", failure.ticker, price_reason(&failure.error))
}

fn price_reason(error: &PriceError) -> String {
    match error {
        PriceError::Download(e) => {
            format!("niet opgehaald; kijk de ticker en je internetverbinding na ({e})")
        }
        PriceError::Unreadable(_)
        | PriceError::NoData
        | PriceError::NoPrice
        | PriceError::NoTime
        | PriceError::NoCurrency => format!("geen bruikbare koers ontvangen ({error})"),
        PriceError::Currency(currency) => {
            format!("munt {currency} wordt niet ondersteund (enkel EUR, USD en GBP)")
        }
        PriceError::Rate(currency, e) => {
            format!("geen wisselkoers {currency}/EUR: {}", price_reason(e))
        }
        PriceError::OutOfRange => "de koers valt buiten het bereik".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;

    #[test]
    fn names_the_transaction() {
        let (portfolio, _) = fixtures::data();
        let message = engine(&EngineError::Oversold(2), &portfolio);
        assert!(message.contains("de verkoop van 01/06/2026 (Demo World)"));
        let message = engine(&EngineError::MissingRate(99), &portfolio);
        assert!(message.contains("deze transactie"));
    }
}
