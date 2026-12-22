//! Reading dates, amounts and words as banks write them. How a file writes its numbers and
//! dates is settled once for the whole file, because `1.234` and `03/02/2026` mean different
//! things in different files.

use chrono::NaiveDate;
use meritax_core::{Currency, Side};
use rust_decimal::Decimal;

use super::sheet::Field;

/// Larger than any real order, and small enough to rule out overflow.
const MAX_VALUE: i64 = 1_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    DayFirst,
    MonthFirst,
}

/// Digits, separators and a sign, without currency names, spaces and Swiss apostrophes.
fn clean(text: &str) -> Option<(bool, String)> {
    let mut body: String = text
        .replace("EUR", "")
        .replace("USD", "")
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '€' | '$' | '\'' | '’' | '+'))
        .collect();
    let mut negative = false;
    for minus in ['-', '−'] {
        // some banks put the minus behind the number
        if let Some(rest) = body
            .strip_prefix(minus)
            .or_else(|| body.strip_suffix(minus))
        {
            negative = true;
            body = rest.to_string();
        }
    }
    let ok = body.chars().any(|c| c.is_ascii_digit())
        && body
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',');
    ok.then_some((negative, body))
}

pub fn is_negative(field: &Field) -> bool {
    match field.number {
        Some(number) => number < Decimal::ZERO,
        None => clean(&field.text).is_some_and(|(negative, _)| negative),
    }
}

/// The decimal separator this one number gives away, if any.
fn evidence(body: &str) -> Option<char> {
    let last = body.rfind(['.', ','])?;
    let separator = if body[last..].starts_with(',') {
        ','
    } else {
        '.'
    };
    let other = if separator == ',' { '.' } else { ',' };
    if body.contains(other) {
        return Some(separator);
    }
    if body.matches(separator).count() > 1 {
        return Some(other); // 1.234.567 groups thousands
    }
    let groups = body.len() - last == 4 && (1..=3).contains(&last) && !body.starts_with('0');
    (!groups).then_some(separator)
}

/// The decimal separator of a file. `None` if nothing shows it, or if numbers disagree.
pub fn decimal_separator<'a>(fields: impl Iterator<Item = &'a Field>) -> Option<char> {
    let mut found = None;
    for field in fields.filter(|f| f.number.is_none()) {
        let Some(seen) = clean(&field.text).and_then(|(_, body)| evidence(&body)) else {
            continue;
        };
        if found.is_some_and(|f| f != seen) {
            return None;
        }
        found = Some(seen);
    }
    found
}

/// The message is Dutch, and `None` stands for an empty field.
pub fn number(field: &Field, decimal: Option<char>) -> Result<Option<Decimal>, String> {
    let text = field.text.trim();
    if text.is_empty() || text == "-" {
        return Ok(None);
    }
    let invalid = || format!("\"{text}\" is geen geldig getal");
    let value = match field.number {
        Some(number) => number,
        None => {
            let (negative, body) = clean(text).ok_or_else(invalid)?;
            let plain = if body.contains(['.', ',']) {
                let decimal = decimal.ok_or_else(|| {
                    format!("\"{text}\" is dubbelzinnig: kies hierboven het decimaalteken")
                })?;
                let (whole, fraction) = body.split_once(decimal).unwrap_or((&body, ""));
                if fraction.contains(['.', ',']) {
                    return Err(invalid());
                }
                let mut groups = whole.split(['.', ',']);
                let first = groups.next().unwrap_or_default();
                let mut rest = groups.peekable();
                if rest.peek().is_some()
                    && !((1..=3).contains(&first.len()) && rest.all(|g| g.len() == 3))
                {
                    return Err(invalid());
                }
                let whole = whole.replace(['.', ','], "");
                if fraction.is_empty() {
                    whole
                } else {
                    format!("{whole}.{fraction}")
                }
            } else {
                body
            };
            let value = Decimal::from_str_exact(&plain).map_err(|_| invalid())?;
            if negative { -value } else { value }
        }
    };
    if value.abs() > Decimal::from(MAX_VALUE) {
        return Err(format!("\"{text}\" is te groot"));
    }
    Ok(Some(value.round_dp(10).normalize()))
}

/// Year, then the two other parts as written, or all in order for a date that starts with
/// the year.
fn date_parts(text: &str) -> Option<(i32, u32, u32, bool)> {
    // drops a time behind the date
    let date = text.trim().split([' ', 'T']).next()?;
    if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) {
        let number: u32 = date.parse().ok()?;
        return Some((
            (number / 10_000) as i32,
            number / 100 % 100,
            number % 100,
            true,
        ));
    }
    let parts: Vec<&str> = date.split(['/', '-', '.']).collect();
    let [a, b, c] = parts[..] else { return None };
    let all_digits = |t: &&str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if ![a, b, c].iter().all(all_digits) {
        return None;
    }
    match (a.len(), c.len()) {
        (4, _) => Some((a.parse().ok()?, b.parse().ok()?, c.parse().ok()?, true)),
        (_, 4) => Some((c.parse().ok()?, a.parse().ok()?, b.parse().ok()?, false)),
        (1..=2, 2) => Some((
            2000 + c.parse::<i32>().ok()?,
            a.parse().ok()?,
            b.parse().ok()?,
            false,
        )),
        _ => None,
    }
}

/// Day first, as in Belgium, unless a date in the file only works the other way.
/// `None` if the dates disagree.
pub fn date_order<'a>(texts: impl Iterator<Item = &'a str>) -> Option<DateOrder> {
    let (mut day_first, mut month_first) = (false, false);
    for (_, a, b, _) in texts.filter_map(date_parts).filter(|p| !p.3) {
        day_first |= a > 12;
        month_first |= b > 12;
    }
    match (day_first, month_first) {
        (true, true) => None,
        (false, true) => Some(DateOrder::MonthFirst),
        _ => Some(DateOrder::DayFirst),
    }
}

pub fn date(text: &str, order: Option<DateOrder>) -> Result<NaiveDate, String> {
    let invalid = || format!("\"{text}\" is geen geldige datum");
    let (year, a, b, year_first) = date_parts(text).ok_or_else(invalid)?;
    let (month, day) = match (year_first, order) {
        (true, _) | (false, Some(DateOrder::MonthFirst)) => (a, b),
        (false, Some(DateOrder::DayFirst)) => (b, a),
        (false, None) => {
            return Err(format!(
                "\"{text}\" is dubbelzinnig: kies hierboven de volgorde van de datum"
            ));
        }
    };
    NaiveDate::from_ymd_opt(year, month, day)
        .filter(|_| (1990..=2100).contains(&year))
        .ok_or_else(invalid)
}

/// A date or an amount, which a row of column names never holds.
pub fn looks_like_value(text: &str) -> bool {
    date_parts(text).is_some() || clean(text).is_some()
}

const SELL: [&str; 12] = [
    "verkoop",
    "verkocht",
    "verkooporder",
    "verkopen",
    "sell",
    "sold",
    "sale",
    "vente",
    "vendu",
    "verkauf",
    "verkooptransactie",
    "vendre",
];
const BUY: [&str; 14] = [
    "koop",
    "aankoop",
    "gekocht",
    "aangekocht",
    "aankooporder",
    "kooporder",
    "kopen",
    "aankopen",
    "buy",
    "bought",
    "purchase",
    "achat",
    "acheté",
    "kauf",
];

/// Buy or sell, from a word anywhere in the text or a one-letter code. `Ok(None)` for
/// anything else, such as a dividend.
pub fn side(text: &str) -> Result<Option<Side>, String> {
    let text = text.trim();
    match text.to_uppercase().as_str() {
        "B" | "A" | "K" => return Ok(Some(Side::Buy)),
        "S" | "V" => return Ok(Some(Side::Sell)),
        _ => {}
    }
    let lower = text.to_lowercase();
    let has = |list: &[&str]| {
        lower
            .split(|c: char| !c.is_alphabetic())
            .any(|word| list.contains(&word))
    };
    match (has(&BUY), has(&SELL)) {
        (true, true) => Err(format!("\"{text}\" noemt zowel koop als verkoop")),
        (true, false) => Ok(Some(Side::Buy)),
        (false, true) => Ok(Some(Side::Sell)),
        (false, false) => Ok(None),
    }
}

/// The currency named in the text. `Err` for one the app does not support.
pub fn currency(text: &str) -> Result<Option<Currency>, String> {
    let upper = text.to_uppercase();
    let codes: Vec<&str> = upper
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| w.len() == 3)
        .collect();
    if codes.contains(&"USD") || upper.contains('$') {
        Ok(Some(Currency::Usd))
    } else if codes.contains(&"EUR") || upper.contains('€') {
        Ok(Some(Currency::Eur))
    } else if let Some(code) = codes.first() {
        Err(format!(
            "munt {code} wordt niet ondersteund (enkel EUR en USD)"
        ))
    } else {
        Ok(None)
    }
}

/// An ISIN anywhere in the text.
pub fn find_isin(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|word| crate::admin::isin(word).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn separator(texts: &[&str]) -> Option<char> {
        let fields: Vec<Field> = texts.iter().map(|t| Field::text(*t)).collect();
        decimal_separator(fields.iter())
    }

    #[test]
    fn the_whole_file_decides_the_decimal_separator() {
        assert_eq!(separator(&["1.234", "104,50"]), Some(','));
        assert_eq!(separator(&["1,234", "104.50"]), Some('.'));
        assert_eq!(separator(&["1.234.567"]), Some(','));
        assert_eq!(separator(&["1.234,5"]), Some(','));
        assert_eq!(separator(&["0.125"]), Some('.'));
        assert_eq!(separator(&["1234.567"]), Some('.'));
        // nothing to go by, and a contradiction
        assert_eq!(separator(&["1.234", "5"]), None);
        assert_eq!(separator(&["1,5", "1.5"]), None);
    }

    #[test]
    fn reads_numbers_with_a_known_separator() {
        let read = |text: &str, decimal| number(&Field::text(text), decimal);
        for (text, decimal, value) in [
            ("1.234", Some(','), dec!(1234)),
            ("1.234", Some('.'), dec!(1.234)),
            ("€ -1.234,50", Some(','), dec!(-1234.5)),
            ("1 234,50 EUR", Some(','), dec!(1234.5)),
            ("1'234.50", Some('.'), dec!(1234.5)),
            ("100,00-", Some(','), dec!(-100)),
            ("−5", None, dec!(-5)),
            ("+5", None, dec!(5)),
        ] {
            assert_eq!(read(text, decimal), Ok(Some(value)), "{text}");
        }
        assert_eq!(read(" ", None), Ok(None));
        assert!(read("1.234", None).unwrap_err().contains("dubbelzinnig"));
        // never read 104.50 as 10450
        for text in ["104.50", "1,2,3", "abc", "5 stuks", "9999999999999"] {
            assert!(read(text, Some(',')).is_err(), "{text}");
        }
    }

    #[test]
    fn the_whole_file_decides_the_date_order() {
        assert_eq!(
            date_order(["03/02/2026"].into_iter()),
            Some(DateOrder::DayFirst)
        );
        let american = date_order(["03/02/2026", "03/15/2026"].into_iter());
        assert_eq!(american, Some(DateOrder::MonthFirst));
        assert_eq!(date_order(["15/02/2026", "03/15/2026"].into_iter()), None);
        let expected = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
        assert_eq!(date("03/02/2026", american), Ok(expected));
        for text in ["2026-03-02 14:30:11", "2026-03-02T14:30:11Z", "20260302"] {
            assert_eq!(date(text, None), Ok(expected), "{text}");
        }
        for text in ["2/3/26", "02-03-2026 14:30", "2.3.2026"] {
            assert_eq!(date(text, Some(DateOrder::DayFirst)), Ok(expected));
        }
        for text in ["31/02/2026", "gisteren", "1/2", "12345678", ""] {
            assert!(date(text, Some(DateOrder::DayFirst)).is_err(), "{text}");
        }
    }

    #[test]
    fn recognises_buying_and_selling() {
        for text in ["Koop", "AANKOOP", "Buy", "b", "Koop 5 @ 104", "Achat"] {
            assert_eq!(side(text), Ok(Some(Side::Buy)), "{text}");
        }
        for text in ["Verkoop", "SELL", "Verkauf", "v", "Vente au marché"] {
            assert_eq!(side(text), Ok(Some(Side::Sell)), "{text}");
        }
        for text in ["Dividend", "", "Koopsom", "Bewaarloon"] {
            assert_eq!(side(text), Ok(None), "{text}");
        }
        assert!(side("koop/verkoop").is_err());
    }

    #[test]
    fn recognises_currencies_and_isins() {
        assert_eq!(currency("usd"), Ok(Some(Currency::Usd)));
        assert_eq!(currency("€ 5"), Ok(Some(Currency::Eur)));
        assert_eq!(currency("5"), Ok(None));
        assert!(currency("GBP").unwrap_err().contains("GBP"));
        assert_eq!(
            find_isin("Demo World (XX0000000001)").as_deref(),
            Some("XX0000000001")
        );
        assert_eq!(find_isin("Demo World"), None);
    }
}
