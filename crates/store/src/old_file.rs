//! The layout of the old page's `transacties.json`. Unknown fields are ignored.

use serde::Deserialize;

use crate::num::Num;

#[derive(Deserialize)]
pub(crate) struct File {
    pub etfs: Vec<Etf>,
    pub portefeuille: Portefeuille,
}

#[derive(Deserialize)]
pub(crate) struct Etf {
    pub isin: String,
    pub ticker: Option<String>,
    pub naam: Option<String>,
    pub justetf_naam: Option<String>,
    pub categorie: Option<String>,
    pub ter_pct: Option<Num>,
    pub koers_eur: Option<Num>,
    pub koers_tijd: Option<String>,
    pub slotkoers_2025: Option<Slotkoers>,
    pub landen: Option<Vec<Land>>,
}

#[derive(Deserialize)]
pub(crate) struct Slotkoers {
    pub koers_eur: Option<Num>,
    pub datum: Option<String>,
    pub bron: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Land {
    pub land: String,
    pub regio: Option<String>,
    pub pct: Num,
}

#[derive(Deserialize)]
pub(crate) struct Portefeuille {
    pub stand_op: Option<String>,
    pub posities: Vec<Positie>,
}

#[derive(Deserialize)]
pub(crate) struct Positie {
    pub isin: String,
    pub broker: String,
    pub aantal: Num,
    pub koers_munt: Option<String>,
    pub fiscale_aanschafwaarde_eur: Option<Num>,
    pub transacties: Vec<Transactie>,
}

#[derive(Deserialize)]
pub(crate) struct Transactie {
    pub orderdatum: Option<String>,
    pub uitvoeringsdatum: String,
    #[serde(rename = "type")]
    pub soort: Option<String>,
    pub synthetisch: Option<bool>,
    pub aantal: Num,
    pub prijs_per_stuk: Option<Num>,
    pub prijs_munt: Option<String>,
    pub netto_bedrag_eur: Option<Num>,
    pub kosten_eur: Option<Num>,
    pub referentie: Option<String>,
    pub gemiddelde_aankoopkoers: Option<Num>,
    pub aankoopwaarde_eur: Option<Num>,
}
