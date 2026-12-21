//! The EUR value of a trade, fees excluded.

use rust_decimal::Decimal;

use crate::engine::{EngineError, invalid};
use crate::validate::MAX_VALUE;
use crate::{Currency, Side, Trade};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Valuation {
    pub eur: Decimal,
    /// Derived from the net amount because the exchange rate is missing.
    pub estimated: bool,
}

pub(crate) fn value(trade: &Trade) -> Result<Valuation, EngineError> {
    let (eur, estimated) = match (trade.currency, trade.fx_rate) {
        (Currency::Eur, _) => (gross(trade), false),
        (Currency::Usd, Some(rate)) => (gross(trade).and_then(|g| g.checked_div(rate)), false),
        (Currency::Usd, None) => (Some(from_net(trade)?), true),
    };
    match eur {
        Some(eur) if eur > Decimal::ZERO && eur <= MAX_VALUE => Ok(Valuation { eur, estimated }),
        _ => Err(invalid(format!(
            "trade {} has an impossible value",
            trade.id
        ))),
    }
}

fn gross(trade: &Trade) -> Option<Decimal> {
    trade.quantity.checked_mul(trade.price)
}

/// Fees were added to what a buyer paid and taken from what a seller received.
fn from_net(trade: &Trade) -> Result<Decimal, EngineError> {
    let net = trade.net_eur.ok_or(EngineError::MissingRate(trade.id))?;
    let fees = trade.fees_eur.unwrap_or_default();
    Ok(match trade.side {
        Side::Buy => net - fees,
        Side::Sell => net + fees,
    })
}
