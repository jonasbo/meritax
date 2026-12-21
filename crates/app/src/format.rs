//! Belgian formatting and input parsing.
//!
//! Input accepts a comma or a point as decimal separator, and grouped thousands when that
//! reading is certain (`1.234,56`, `1,234.56`, `1.234.567`, `1 234,5`). A comma on its own
//! is always the decimal separator, as usual in Belgium (`1,234` is 1.234). A single point
//! that could also group thousands (`1.234`, `12.500`) is refused instead of guessed.

use chrono::{DateTime, Local, NaiveDate, Utc};
use rust_decimal::{Decimal, RoundingStrategy};

pub const DASH: &str = "–";

/// Anything larger is a typing error, and keeping input small rules out overflow.
const MAX_INPUT: i64 = 1_000_000_000_000;
const MAX_DECIMALS: u32 = 10;

fn round(value: Decimal, decimals: u32) -> Decimal {
    value.round_dp_with_strategy(decimals, RoundingStrategy::MidpointAwayFromZero)
}

/// `value` with thousands points and a decimal comma, showing `min` to `max` decimals.
pub fn number(value: Decimal, min: u32, max: u32) -> String {
    let mut rounded = round(value, max).normalize();
    if rounded.is_zero() {
        rounded = Decimal::ZERO; // no "-0,00"
    }
    let text = rounded.abs().to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    if rounded.is_sign_negative() {
        out.push('-');
    }
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(digit);
    }
    let width = fraction.len().max(min as usize);
    if width > 0 {
        out.push(',');
        out.push_str(&format!("{fraction:0<width$}"));
    }
    out
}

/// `€ 1.234,56`
pub fn eur(value: Decimal) -> String {
    format!("€ {}", number(value, 2, 2))
}

/// An amount per unit, with up to `max` decimals when they matter.
pub fn unit_price(symbol: &str, value: Decimal, max: u32) -> String {
    format!("{symbol} {}", number(value, 2, max))
}

pub fn eur_or_dash(value: Option<Decimal>) -> String {
    value.map_or_else(|| DASH.into(), eur)
}

/// `12,5 %`
pub fn percent(value: Decimal, decimals: u32) -> String {
    format!("{} %", number(value, decimals, decimals))
}

pub fn quantity(value: Decimal) -> String {
    number(value, 0, 6)
}

/// `dd/mm/jjjj`
pub fn date(value: NaiveDate) -> String {
    value.format("%d/%m/%Y").to_string()
}

pub fn date_time(value: DateTime<Utc>) -> String {
    value
        .with_timezone(&Local)
        .format("%d/%m/%Y %H:%M")
        .to_string()
}

/// A number as it is typed into a field or a CSV cell: decimal comma, no grouping.
pub fn plain(value: Decimal) -> String {
    value.normalize().to_string().replace('.', ",")
}

/// `true` if `text` is digits grouped in threes by `separator`.
fn is_grouped(text: &str, separator: char) -> bool {
    let mut groups = text.split(separator);
    let first = groups.next().unwrap_or_default();
    (1..=3).contains(&first.len()) && !first.starts_with('0') && groups.all(|g| g.len() == 3)
}

/// Turns user input into `1234.56` form. The message is Dutch and meant for the user.
fn normalise(text: &str) -> Result<String, String> {
    let invalid = || format!("\"{text}\" is geen geldig getal");
    let compact: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '€' | '$'))
        .collect();
    let (sign, body) = match compact.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", compact.as_str()),
    };
    if body.is_empty()
        || !body
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
        || !body.chars().any(|c| c.is_ascii_digit())
    {
        return Err(invalid());
    }
    let commas = body.matches(',').count();
    let points = body.matches('.').count();
    let (whole, fraction) = match (commas, points) {
        (0, 0) => (body.to_string(), ""),
        (1, 0) => body
            .split_once(',')
            .map(|(w, f)| (w.into(), f))
            .ok_or_else(invalid)?,
        (0, 1) => {
            let (w, f) = body.split_once('.').ok_or_else(invalid)?;
            if f.len() == 3 && is_grouped(body, '.') {
                return Err(format!(
                    "\"{text}\" is dubbelzinnig: typ {w}{f} voor duizendtallen of {w},{f} voor decimalen"
                ));
            }
            (w.into(), f)
        }
        (0, _) if is_grouped(body, '.') => (body.replace('.', ""), ""),
        _ => {
            // both separators: the last one is the decimal separator
            let last = body.rfind(['.', ',']).ok_or_else(invalid)?;
            let (w, f) = (&body[..last], &body[last + 1..]);
            let decimal = if body[last..].starts_with(',') {
                ','
            } else {
                '.'
            };
            let grouping = if decimal == ',' { '.' } else { ',' };
            if w.contains(decimal) || !is_grouped(w, grouping) {
                return Err(invalid());
            }
            (w.replace(grouping, ""), f)
        }
    };
    Ok(format!("{sign}{whole}.{fraction}"))
}

pub fn parse_decimal(text: &str) -> Result<Decimal, String> {
    let normal = normalise(text)?;
    let trimmed = normal.strip_suffix('.').unwrap_or(&normal);
    let value =
        Decimal::from_str_exact(trimmed).map_err(|_| format!("\"{text}\" is geen geldig getal"))?;
    if value.abs() > Decimal::from(MAX_INPUT) || value.normalize().scale() > MAX_DECIMALS {
        return Err(format!("\"{text}\" is te groot of heeft te veel decimalen"));
    }
    Ok(value)
}

/// `dd/mm/jjjj`, also with `-` or `.`, or `jjjj-mm-dd`.
pub fn parse_date(text: &str) -> Result<NaiveDate, String> {
    let invalid = || format!("\"{text}\" is geen geldige datum (dd/mm/jjjj)");
    let parts: Vec<&str> = text.trim().split(['/', '-', '.']).collect();
    let [a, b, c] = parts[..] else {
        return Err(invalid());
    };
    let (day, month, year) = if a.len() == 4 { (c, b, a) } else { (a, b, c) };
    if year.len() != 4 {
        return Err(invalid());
    }
    match (year.parse(), month.parse(), day.parse()) {
        (Ok(y), Ok(m), Ok(d)) => NaiveDate::from_ymd_opt(y, m, d).ok_or_else(invalid),
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn formats_belgian() {
        assert_eq!(eur(dec!(1234.56)), "€ 1.234,56");
        assert_eq!(eur(dec!(-1234567.005)), "€ -1.234.567,01");
        assert_eq!(eur(dec!(-0.001)), "€ 0,00");
        assert_eq!(eur(dec!(5)), "€ 5,00");
        assert_eq!(percent(dec!(12.5), 1), "12,5 %");
        assert_eq!(unit_price("€", dec!(7.123), 4), "€ 7,123");
        assert_eq!(unit_price("$", dec!(50), 4), "$ 50,00");
        assert_eq!(quantity(dec!(1000.50)), "1.000,5");
        assert_eq!(quantity(dec!(15)), "15");
        assert_eq!(
            date(NaiveDate::from_ymd_opt(2026, 2, 3).unwrap()),
            "03/02/2026"
        );
        assert_eq!(plain(dec!(1234.50)), "1234,5");
    }

    #[test]
    fn parses_comma_or_point() {
        for (text, value) in [
            ("1234,56", dec!(1234.56)),
            ("1234.56", dec!(1234.56)),
            ("1.234,56", dec!(1234.56)),
            ("1,234.56", dec!(1234.56)),
            ("1.234.567", dec!(1234567)),
            ("1 234,5", dec!(1234.5)),
            ("€ 12", dec!(12)),
            ("1,234", dec!(1.234)),
            ("0.125", dec!(0.125)),
            ("12345.678", dec!(12345.678)),
            ("-3,5", dec!(-3.5)),
            (",5", dec!(0.5)),
            ("5,", dec!(5)),
        ] {
            assert_eq!(parse_decimal(text), Ok(value), "{text}");
        }
    }

    #[test]
    fn refuses_ambiguous_and_nonsense() {
        assert!(parse_decimal("1.234").unwrap_err().contains("dubbelzinnig"));
        assert!(
            parse_decimal("12.500")
                .unwrap_err()
                .contains("dubbelzinnig")
        );
        for text in [
            "",
            "abc",
            "1,2,3",
            "1.23.456",
            "1,23.4",
            "--1",
            ".",
            "1e5",
            "99999999999999999999",
        ] {
            assert!(parse_decimal(text).is_err(), "{text}");
        }
    }

    #[test]
    fn parses_dates() {
        let expected = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
        for text in ["09/03/2026", "9-3-2026", "9.3.2026", "2026-03-09"] {
            assert_eq!(parse_date(text), Ok(expected), "{text}");
        }
        for text in ["31/02/2026", "9/3/26", "morgen", "1/2"] {
            assert!(parse_date(text).is_err(), "{text}");
        }
    }
}
