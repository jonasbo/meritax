//! CSV export for Excel in Belgium: semicolons, decimal commas and a UTF-8 BOM.

use meritax_core::{Portfolio, Report};
use rust_decimal::Decimal;

use crate::format;
use crate::view::{self, tax};

/// Quotes a text field, and stops a spreadsheet from reading it as a formula.
fn text(value: &str) -> String {
    let safe = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if safe.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

fn amount(value: Decimal) -> String {
    format::plain(value.round_dp(2))
}

fn yes_no(value: bool) -> String {
    if value { "ja" } else { "nee" }.into()
}

fn line(out: &mut String, fields: &[String]) {
    out.push_str(&fields.join(";"));
    out.push_str("\r\n");
}

fn headers(out: &mut String, names: &[&str]) {
    let fields: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    line(out, &fields);
}

fn sales(out: &mut String, portfolio: &Portfolio, report: &Report) {
    headers(
        out,
        &[
            "Verkoopdatum",
            "Rekening",
            "ISIN",
            "ETF",
            "Aantal",
            "Aangekocht",
            "Opbrengst EUR",
            "Kostprijs EUR",
            "Waardering",
            "Meerwaarde EUR",
            "Geschat",
        ],
    );
    for sale in &report.sales {
        let isin = view::instrument(portfolio, sale.instrument_id).map(|i| i.isin.as_str());
        for lot in &sale.matches {
            line(
                out,
                &[
                    format::date(sale.date),
                    text(&view::account_name(portfolio, sale.account_id)),
                    text(isin.unwrap_or_default()),
                    text(&view::instrument_name(portfolio, sale.instrument_id)),
                    format::plain(lot.quantity),
                    lot.acquired
                        .map_or_else(|| "beginpositie".into(), format::date),
                    amount(lot.proceeds_eur),
                    amount(lot.cost_eur),
                    tax::basis_label(lot.basis).into(),
                    // empty for funds holding bonds: their gain is not calculated
                    sale.gain_eur
                        .map_or_else(String::new, |_| amount(lot.gain_eur)),
                    yes_no(sale.estimated),
                ],
            );
        }
    }
}

fn years(out: &mut String, portfolio: &Portfolio, report: &Report) {
    headers(
        out,
        &[
            "Persoon",
            "Jaar",
            "Meerwaarden",
            "Minderwaarden",
            "Overgedragen vrijstelling beschikbaar",
            "Overgedragen vrijstelling gebruikt",
            "Vrijstelling gebruikt",
            "Belastbaar",
            "Belasting",
            "Ingehouden",
            "Saldo",
            "Voorlopig",
            "Onvolledig",
        ],
    );
    for y in &report.years {
        line(
            out,
            &[
                text(&tax::person_name(portfolio, y.person_id)),
                y.year.to_string(),
                amount(y.gains_eur),
                amount(y.losses_eur),
                amount(y.carry_available),
                amount(y.carry_used),
                amount(y.exemption_used),
                amount(y.taxable_eur),
                amount(y.tax_eur),
                amount(y.withheld_eur),
                amount(y.balance_eur),
                yes_no(y.provisional),
                yes_no(y.incomplete),
            ],
        );
    }
}

/// The lots of every sale, a blank line, then the result per person and year.
pub fn export(portfolio: &Portfolio, report: &Report) -> String {
    let mut out = String::from('\u{feff}');
    sales(&mut out, portfolio, report);
    out.push_str("\r\n");
    years(&mut out, portfolio, report);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::fixtures;
    use rust_decimal_macros::dec;

    #[test]
    fn neutralises_formulas_and_escapes() {
        for start in ["=1+1", "+x", "-x", "@x"] {
            assert_eq!(text(start), format!("'{start}"));
        }
        assert_eq!(text("a;b"), "\"a;b\"");
        assert_eq!(text("a \"b\""), "\"a \"\"b\"\"\"");
        assert_eq!(text("=a;b"), "\"'=a;b\"");
        assert_eq!(text("gewoon"), "gewoon");
    }

    #[test]
    fn exports_lots_and_years() {
        let (mut portfolio, mut report) = fixtures::data();
        portfolio.accounts[0].name = "=HYPERLINK(1)".into();
        report.sales[0].matches[0].gain_eur = dec!(-12.5);
        let csv = export(&portfolio, &report);
        assert!(csv.starts_with('\u{feff}'));
        assert!(csv.contains(
            "01/06/2026;'=HYPERLINK(1);XX0000000001;Demo World;4;beginpositie;440;400;slotkoers 2025;-12,5;nee\r\n"
        ));
        assert!(csv.contains("An;2027;12000;500;1000;1000;10000;500;50;80;-30;ja;ja\r\n"));
    }
}
