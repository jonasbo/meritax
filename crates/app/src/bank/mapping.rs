//! Which column of the file holds what: guessed from the column names, then corrected by
//! the user.

use meritax_core::Currency;

use super::sheet::Sheet;
use super::values::DateOrder;

/// What a column can hold, in the order of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    TradeDate,
    Side,
    Isin,
    Name,
    Quantity,
    Price,
    Currency,
    Rate,
    Fees,
    Tax,
    Net,
    Withheld,
    OrderDate,
    Reference,
}

pub const PARTS: [Part; 14] = [
    Part::TradeDate,
    Part::Side,
    Part::Isin,
    Part::Name,
    Part::Quantity,
    Part::Price,
    Part::Currency,
    Part::Rate,
    Part::Fees,
    Part::Tax,
    Part::Net,
    Part::Withheld,
    Part::OrderDate,
    Part::Reference,
];

const NO_COLUMN: &[&str] = &["Geen kolom"];

impl Part {
    pub fn label(self) -> &'static str {
        match self {
            Part::TradeDate => "Uitvoeringsdatum",
            Part::Side => "Koop of verkoop",
            Part::Isin => "ISIN",
            Part::Name => "Naam of ticker",
            Part::Quantity => "Aantal",
            Part::Price => "Prijs per stuk",
            Part::Currency => "Munt",
            Part::Rate => "Wisselkoers (USD per EUR)",
            Part::Fees => "Kosten EUR",
            Part::Tax => "Beurstaks EUR",
            Part::Net => "Netto EUR",
            Part::Withheld => "Ingehouden belasting EUR",
            Part::OrderDate => "Orderdatum",
            Part::Reference => "Referentie",
        }
    }

    /// The choices that are not a column; they come first in the list.
    pub fn fixed(self) -> &'static [&'static str] {
        match self {
            Part::Side => &["Volgt uit + en − in het bestand", "Alles is aankoop"],
            Part::Currency => &["Alles in EUR", "Alles in USD"],
            _ => NO_COLUMN,
        }
    }

    /// Usual column names in Dutch, English, French and German, the likeliest first.
    fn names(self) -> &'static [&'static str] {
        match self {
            Part::TradeDate => &[
                "uitvoeringsdatum",
                "datumuitvoering",
                "transactiedatum",
                "handelsdatum",
                "tradedate",
                "executiondate",
                "transactiondate",
                "datedexecution",
                "datum",
                "date",
                "datetime",
                "tijdstip",
            ],
            Part::Side => &[
                "koopverkoop",
                "aankoopverkoop",
                "avk",
                "kv",
                "transactietype",
                "typetransactie",
                "ordertype",
                "transactiontype",
                "buysell",
                "side",
                "richting",
                "sens",
                "type",
                "soort",
                "verrichting",
                "transactie",
                "action",
                "actie",
                "opération",
                "operation",
            ],
            Part::Isin => &["isin", "isincode", "codeisin"],
            Part::Name => &[
                "effect",
                "naameffect",
                "effectnaam",
                "instrument",
                "naam",
                "fonds",
                "product",
                "security",
                "securityname",
                "name",
                "titre",
                "wertpapier",
                "ticker",
                "symbool",
                "symbol",
                "omschrijving",
                "description",
            ],
            Part::Quantity => &[
                "aantal",
                "aantalstuks",
                "hoeveelheid",
                "stuks",
                "quantity",
                "qty",
                "shares",
                "noofshares",
                "units",
                "quantité",
                "nombre",
                "anzahl",
                "stück",
            ],
            Part::Price => &[
                "prijsperstuk",
                "uitvoeringskoers",
                "uitvoeringsprijs",
                "eenheidsprijs",
                "koers",
                "prijs",
                "pricepershare",
                "priceshare",
                "unitprice",
                "executionprice",
                "price",
                "cours",
                "prix",
                "prixunitaire",
                "kurs",
            ],
            Part::Currency => &[
                "munt", "valuta", "currency", "devise", "währung", "muntcode",
            ],
            Part::Rate => &[
                "wisselkoers",
                "exchangerate",
                "fxrate",
                "tauxdechange",
                "wechselkurs",
            ],
            Part::Fees => &[
                "makelaarsloon",
                "transactiekosten",
                "transactievergoeding",
                "kosten",
                "kostenentaksen",
                "commissie",
                "commission",
                "fees",
                "fee",
                "brokerage",
                "courtage",
                "frais",
                "gebühren",
            ],
            Part::Tax => &[
                "beurstaks",
                "tob",
                "taksopbeursverrichtingen",
                "taxeboursière",
                "stampduty",
                "taks",
                "taksen",
            ],
            Part::Net => &[
                "nettobedrag",
                "netto",
                "netamount",
                "montantnet",
                "nettobetrag",
                "totaalbedrag",
                "totaal",
                "total",
                "totalamount",
                "bedrag",
                "amount",
                "montant",
            ],
            Part::Withheld => &[
                "meerwaardebelasting",
                "ingehoudenbelasting",
                "ingehoudenmeerwaardebelasting",
            ],
            Part::OrderDate => &["orderdatum", "besteldatum", "orderdate", "datumorder"],
            Part::Reference => &[
                "referentie",
                "orderreferentie",
                "ordernummer",
                "ordernr",
                "orderid",
                "transactienummer",
                "transactieid",
                "borderelnummer",
                "reference",
                "référence",
                "transactionid",
                "id",
            ],
        }
    }

    /// How well a normalised column name fits; lower is better.
    fn fit(self, header: &str) -> Option<usize> {
        self.names().iter().position(|n| *n == header)
    }
}

/// A column name without capitals, spaces, punctuation and a trailing currency.
pub fn normal(header: &str) -> String {
    let name: String = header
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    ["ineur", "eur"]
        .iter()
        .find_map(|end| name.strip_suffix(end).filter(|n| !n.is_empty()))
        .map_or(name.clone(), str::to_owned)
}

/// How many different parts the names of a row stand for.
pub fn recognised<'a>(names: impl Iterator<Item = &'a str>) -> usize {
    let names: Vec<String> = names.map(normal).collect();
    PARTS
        .iter()
        .filter(|p| names.iter().any(|n| p.fit(n).is_some()))
        .count()
}

/// Where a part comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// An entry of [`Part::fixed`].
    Fixed(usize),
    Column(usize),
}

/// The choices of the form, as indices in their lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    picks: [usize; PARTS.len()],
    /// 0 automatic, 1 comma, 2 point.
    pub decimal: usize,
    /// 0 automatic, 1 day first, 2 month first.
    pub dates: usize,
}

impl Mapping {
    pub fn guess(sheet: &Sheet) -> Self {
        let names: Vec<String> = sheet.headers.iter().map(|h| normal(h)).collect();
        let mut picks = [0; PARTS.len()];
        let mut taken = Vec::new();
        for (pick, part) in picks.iter_mut().zip(PARTS) {
            let best = names
                .iter()
                .enumerate()
                .filter(|(i, _)| !taken.contains(i))
                .filter_map(|(i, n)| Some((part.fit(n)?, i)))
                .min();
            if let Some((_, column)) = best {
                taken.push(column);
                *pick = part.fixed().len() + column;
            }
        }
        Mapping {
            picks,
            decimal: 0,
            dates: 0,
        }
    }

    pub fn index(&self, part: Part) -> usize {
        self.picks[part as usize]
    }

    pub fn set(&mut self, part: Part, index: usize) {
        self.picks[part as usize] = index;
    }

    pub fn pick(&self, part: Part) -> Pick {
        let index = self.index(part);
        match index.checked_sub(part.fixed().len()) {
            Some(column) => Pick::Column(column),
            None => Pick::Fixed(index),
        }
    }

    pub fn column(&self, part: Part) -> Option<usize> {
        match self.pick(part) {
            Pick::Column(column) => Some(column),
            Pick::Fixed(_) => None,
        }
    }

    /// The currency of every row, when no column names it.
    pub fn fixed_currency(&self) -> Currency {
        match self.pick(Part::Currency) {
            Pick::Fixed(1) => Currency::Usd,
            _ => Currency::Eur,
        }
    }

    pub fn decimal_separator(&self) -> Option<char> {
        [None, Some(','), Some('.')]
            .get(self.decimal)
            .copied()
            .flatten()
    }

    pub fn date_order(&self) -> Option<DateOrder> {
        [None, Some(DateOrder::DayFirst), Some(DateOrder::MonthFirst)]
            .get(self.dates)
            .copied()
            .flatten()
    }

    /// For the database, read back by [`Mapping::decode`].
    pub fn encode(&self) -> String {
        let all = self.picks.iter().chain([&self.decimal, &self.dates]);
        all.map(usize::to_string).collect::<Vec<_>>().join(",")
    }

    /// `None` if the text does not fit a file with this many columns.
    pub fn decode(text: &str, columns: usize) -> Option<Self> {
        let numbers: Vec<usize> = text
            .split(',')
            .map(|n| n.parse().ok())
            .collect::<Option<_>>()?;
        let (picks, [decimal, dates]) = numbers.split_first_chunk::<{ PARTS.len() }>()? else {
            return None;
        };
        let fits = PARTS
            .iter()
            .zip(picks)
            .all(|(part, pick)| *pick < part.fixed().len() + columns);
        (fits && *decimal < 3 && *dates < 3).then_some(Mapping {
            picks: *picks,
            decimal: *decimal,
            dates: *dates,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(headers: &[&str]) -> Sheet {
        Sheet {
            headers: headers.iter().map(|h| h.to_string()).collect(),
            lines: Vec::new(),
        }
    }

    #[test]
    fn parts_are_listed_in_the_order_of_the_enum() {
        for (i, part) in PARTS.iter().enumerate() {
            assert_eq!(*part as usize, i);
        }
    }

    #[test]
    fn guesses_dutch_and_english_names() {
        let mapping = Mapping::guess(&sheet(&[
            "Valutadatum",
            "Datum",
            "Type",
            "ISIN-code",
            "Aantal",
            "Koers (EUR)",
            "Wisselkoers",
            "Bedrag",
            "Netto bedrag",
        ]));
        for (part, column) in [
            (Part::TradeDate, Some(1)),
            (Part::Side, Some(2)),
            (Part::Isin, Some(3)),
            (Part::Quantity, Some(4)),
            (Part::Price, Some(5)),
            (Part::Rate, Some(6)),
            (Part::Net, Some(8)),
            (Part::Fees, None),
        ] {
            assert_eq!(mapping.column(part), column, "{part:?}");
        }
        assert_eq!(mapping.fixed_currency(), Currency::Eur);
        let english = Mapping::guess(&sheet(&["Trade Date", "Side", "Symbol", "Qty", "Price"]));
        assert_eq!(english.column(Part::TradeDate), Some(0));
        assert_eq!(english.column(Part::Name), Some(2));
    }

    #[test]
    fn is_remembered_only_for_a_file_it_fits() {
        let mut mapping = Mapping::guess(&sheet(&["Datum", "ISIN", "Aantal"]));
        mapping.set(Part::Side, 1);
        mapping.dates = 2;
        let text = mapping.encode();
        assert_eq!(Mapping::decode(&text, 3), Some(mapping));
        assert_eq!(Mapping::decode(&text, 2), None);
        assert_eq!(Mapping::decode("1,2,x", 3), None);
        assert_eq!(Mapping::decode("", 3), None);
    }
}
