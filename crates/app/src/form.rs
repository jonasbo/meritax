//! The transaction form: text fields in, a [`Trade`] or a readable message out.

use meritax_core::*;
use rust_decimal::{Decimal, RoundingStrategy};

use crate::format;

/// The form's fields as typed. Empty means not filled in.
#[derive(Debug, Clone)]
pub struct Input {
    pub account_id: Option<AccountId>,
    pub instrument_id: Option<InstrumentId>,
    pub side: Side,
    pub trade_date: String,
    pub order_date: String,
    pub quantity: String,
    pub price: String,
    pub currency: Currency,
    pub rate: String,
    pub fees: String,
    pub net: String,
    pub withheld: String,
    pub reference: String,
}

/// What the form currently adds up to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Amounts {
    pub gross: Option<Decimal>,
    pub fees: Option<Decimal>,
    pub fees_estimated: bool,
    pub net: Option<Decimal>,
}

fn cents(amount: Decimal) -> Decimal {
    amount.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

/// The tax recorded for this ETF, or the likely one.
pub fn exchange_tax(portfolio: &Portfolio, id: InstrumentId) -> ExchangeTax {
    portfolio
        .instruments
        .iter()
        .find(|i| i.id == id)
        .map_or(ExchangeTax::Low, |i| i.exchange_tax_or_guess().0)
}

/// What the broker itself charged on the account's latest EUR order: the fees minus the tax.
/// `None` without such an order, or if its fees don't fit the pattern.
pub fn broker_fee(portfolio: &Portfolio, account_id: AccountId) -> Option<Decimal> {
    let last = portfolio
        .trades
        .iter()
        .filter(|t| t.account_id == account_id && t.currency == Currency::Eur)
        .filter(|t| t.fees_eur.is_some())
        .max_by_key(|t| (t.trade_date, t.id))?;
    let gross = last.quantity.checked_mul(last.price)?;
    let fee = last.fees_eur? - exchange_tax(portfolio, last.instrument_id).on(gross);
    (fee >= Decimal::ZERO).then_some(fee)
}

/// What an order is likely to cost.
#[derive(Debug, Clone, Copy)]
pub struct FeeGuess {
    pub broker_eur: Decimal,
    pub exchange_tax: ExchangeTax,
}

/// Estimated fees of an EUR order: the broker's own fee plus the stock exchange tax.
pub fn fee_estimate(
    guess: Option<FeeGuess>,
    currency: Currency,
    gross: Decimal,
) -> Option<Decimal> {
    let guess = guess.filter(|_| currency == Currency::Eur && gross > Decimal::ZERO)?;
    guess
        .exchange_tax
        .on(gross)
        .checked_add(guess.broker_eur)
        .map(cents)
}

fn optional(label: &str, text: &str) -> Result<Option<Decimal>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let value = format::parse_decimal(text).map_err(|e| format!("{label}: {e}."))?;
    if value < Decimal::ZERO {
        return Err(format!("{label} mag niet negatief zijn."));
    }
    Ok(Some(value))
}

fn positive(label: &str, text: &str) -> Result<Decimal, String> {
    match optional(label, text)? {
        Some(value) if value > Decimal::ZERO => Ok(value),
        _ => Err(format!("{label} moet groter dan 0 zijn.")),
    }
}

/// `estimate` is off when editing, so that an unknown fee stays unknown.
pub fn amounts(input: &Input, fee_guess: Option<FeeGuess>, estimate: bool) -> Amounts {
    let number = |text: &str| optional("", text).ok().flatten();
    let gross = number(&input.quantity)
        .zip(number(&input.price))
        .and_then(|(q, p)| q.checked_mul(p));
    let typed = number(&input.fees);
    let guess = gross
        .filter(|_| estimate && input.fees.trim().is_empty())
        .and_then(|g| fee_estimate(fee_guess, input.currency, g));
    let fees = typed.or(guess);
    // only EUR trades have a net amount that follows from the price
    let net = number(&input.net).or_else(|| {
        let gross =
            gross.filter(|_| input.currency == Currency::Eur && input.net.trim().is_empty())?;
        let fees = fees.unwrap_or_default();
        Some(match input.side {
            Side::Buy => gross + fees,
            Side::Sell => gross - fees,
        })
    });
    Amounts {
        gross,
        fees,
        fees_estimated: guess.is_some(),
        net,
    }
}

pub fn to_trade(
    input: &Input,
    id: TradeId,
    fee_guess: Option<FeeGuess>,
    estimate: bool,
) -> Result<Trade, String> {
    let account_id = input.account_id.ok_or("Kies een rekening.")?;
    let instrument_id = input.instrument_id.ok_or("Kies een ETF.")?;
    let date =
        |label: &str, text: &str| format::parse_date(text).map_err(|e| format!("{label}: {e}."));
    let trade_date = date("Uitvoeringsdatum", &input.trade_date)?;
    let order_date = match input.order_date.trim() {
        "" => None,
        text => Some(date("Orderdatum", text)?),
    };
    let quantity = positive("Aantal", &input.quantity)?;
    let price = positive("Prijs", &input.price)?;
    let fx_rate = match input.currency {
        Currency::Eur => None,
        Currency::Usd => match optional("Wisselkoers", &input.rate)? {
            Some(rate) if rate.is_zero() => {
                return Err("Wisselkoers moet groter dan 0 zijn.".into());
            }
            rate => rate,
        },
    };
    // report a mistyped amount before anything is derived from it
    optional("Kosten", &input.fees)?;
    optional("Netto", &input.net)?;
    let tax_withheld_eur = match input.side {
        Side::Buy => None,
        Side::Sell => optional("Ingehouden belasting", &input.withheld)?,
    };
    let amounts = amounts(input, fee_guess, estimate);
    let reference = input.reference.trim();
    Ok(Trade {
        id,
        account_id,
        instrument_id,
        order_date,
        trade_date,
        side: input.side,
        quantity,
        price,
        currency: input.currency,
        fx_rate,
        fees_eur: amounts.fees,
        net_eur: amounts.net,
        tax_withheld_eur,
        reference: (!reference.is_empty()).then(|| reference.to_string()),
    })
}

/// The fields that show `trade`. A net amount that follows from the rest is left empty,
/// so that it follows along when the price changes. The same goes for the official rate of
/// that day.
pub fn from_trade(trade: &Trade, official_rate: Option<Decimal>) -> Input {
    let plain = |v: Option<Decimal>| v.map(format::plain).unwrap_or_default();
    let mut input = Input {
        account_id: Some(trade.account_id),
        instrument_id: Some(trade.instrument_id),
        side: trade.side,
        trade_date: format::date(trade.trade_date),
        order_date: trade.order_date.map(format::date).unwrap_or_default(),
        quantity: format::plain(trade.quantity),
        price: format::plain(trade.price),
        currency: trade.currency,
        rate: plain(trade.fx_rate.filter(|_| trade.fx_rate != official_rate)),
        fees: plain(trade.fees_eur),
        net: String::new(),
        withheld: plain(trade.tax_withheld_eur),
        reference: trade.reference.clone().unwrap_or_default(),
    };
    if amounts(&input, None, false).net != trade.net_eur {
        input.net = plain(trade.net_eur);
    }
    input
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn input() -> Input {
        Input {
            account_id: Some(1),
            instrument_id: Some(1),
            side: Side::Buy,
            trade_date: "03/02/2026".into(),
            order_date: String::new(),
            quantity: "5".into(),
            price: "104".into(),
            currency: Currency::Eur,
            rate: String::new(),
            fees: String::new(),
            net: String::new(),
            withheld: String::new(),
            reference: " DEMO-1 ".into(),
        }
    }

    const FEE: Option<FeeGuess> = Some(FeeGuess {
        broker_eur: dec!(2),
        exchange_tax: ExchangeTax::Low,
    });

    #[test]
    fn learns_the_broker_fee_from_the_latest_order() {
        let order = |id, account_id, date: &str, fees: &str| {
            let input = Input {
                account_id: Some(account_id),
                trade_date: date.into(),
                fees: fees.into(),
                ..input()
            };
            to_trade(&input, id, None, false).unwrap()
        };
        let trades = vec![
            order(1, 1, "03/03/2026", "2,62"),
            order(2, 1, "03/02/2026", "9"),
            order(3, 2, "03/04/2026", "0,10"),
            order(4, 1, "03/05/2026", ""),
        ];
        let mut portfolio = Portfolio {
            trades,
            ..crate::view::fixtures::data().0
        };
        assert_eq!(broker_fee(&portfolio, 1), Some(dec!(2.00)));
        assert_eq!(broker_fee(&portfolio, 2), None);
        assert_eq!(broker_fee(&portfolio, 3), None);
        // at 0.35% the tax alone is 1.82
        portfolio.instruments[0].exchange_tax = Some(ExchangeTax::Middle);
        assert_eq!(broker_fee(&portfolio, 1), Some(dec!(0.80)));
    }

    #[test]
    fn estimates_fees_for_eur_only() {
        assert_eq!(
            fee_estimate(FEE, Currency::Eur, dec!(520)),
            Some(dec!(2.62))
        );
        assert_eq!(fee_estimate(None, Currency::Eur, dec!(520)), None);
        assert_eq!(fee_estimate(FEE, Currency::Usd, dec!(520)), None);
        let trade = to_trade(&input(), 0, FEE, true).unwrap();
        assert_eq!(trade.fees_eur, Some(dec!(2.62)));
        assert_eq!(trade.net_eur, Some(dec!(522.62)));
        assert_eq!(trade.reference.as_deref(), Some("DEMO-1"));
    }

    #[test]
    fn a_sale_takes_fees_off_and_keeps_withheld_tax() {
        let sale = Input {
            side: Side::Sell,
            fees: "3".into(),
            withheld: "1,5".into(),
            ..input()
        };
        let trade = to_trade(&sale, 0, FEE, true).unwrap();
        assert_eq!(trade.net_eur, Some(dec!(517)));
        assert_eq!(trade.tax_withheld_eur, Some(dec!(1.5)));
    }

    #[test]
    fn usd_has_no_derived_net() {
        let usd = Input {
            currency: Currency::Usd,
            rate: "1,25".into(),
            ..input()
        };
        let trade = to_trade(&usd, 0, FEE, true).unwrap();
        assert_eq!(
            (trade.fx_rate, trade.net_eur, trade.fees_eur),
            (Some(dec!(1.25)), None, None)
        );
    }

    #[test]
    fn the_official_rate_is_left_to_the_app() {
        let usd = Input {
            currency: Currency::Usd,
            rate: "1,25".into(),
            ..input()
        };
        let trade = to_trade(&usd, 0, None, false).unwrap();
        assert_eq!(from_trade(&trade, Some(dec!(1.25))).rate, "");
        assert_eq!(from_trade(&trade, Some(dec!(1.2))).rate, "1,25");
        assert_eq!(from_trade(&trade, None).rate, "1,25");
    }

    #[test]
    fn explains_bad_input() {
        let message = |input: Input| to_trade(&input, 0, FEE, true).unwrap_err();
        assert!(
            message(Input {
                account_id: None,
                ..input()
            })
            .contains("rekening")
        );
        assert!(
            message(Input {
                quantity: "0".into(),
                ..input()
            })
            .contains("groter dan 0")
        );
        assert!(
            message(Input {
                price: "1.234".into(),
                ..input()
            })
            .contains("dubbelzinnig")
        );
        assert!(
            message(Input {
                fees: "-1".into(),
                ..input()
            })
            .contains("negatief")
        );
        assert!(
            message(Input {
                net: "x".into(),
                ..input()
            })
            .starts_with("Netto")
        );
        assert!(
            message(Input {
                trade_date: "".into(),
                ..input()
            })
            .starts_with("Uitvoeringsdatum")
        );
    }

    #[test]
    fn editing_keeps_the_stored_values() {
        let stored = to_trade(&input(), 7, FEE, true).unwrap();
        let fields = from_trade(&stored, None);
        assert_eq!(fields.net, "");
        assert_eq!(to_trade(&fields, 7, FEE, false), Ok(stored.clone()));

        let unknown_fees = Trade {
            fees_eur: None,
            net_eur: Some(dec!(523)),
            ..stored
        };
        let fields = from_trade(&unknown_fees, None);
        assert_eq!(fields.net, "523");
        assert_eq!(to_trade(&fields, 7, FEE, false), Ok(unknown_fees));
    }
}
