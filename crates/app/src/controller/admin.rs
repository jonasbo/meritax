//! The Beheer screen, and starting with an empty database.

use std::rc::Rc;

use chrono::{Datelike, Utc};
use meritax_core::*;
use meritax_store::{Result as StoreResult, Store};
use rust_decimal::Decimal;
use slint::{ComponentHandle, Model, SharedString};

use super::{Controller, convert, today};
use crate::admin::{self, AccountInput, EtfInput, YearInput, percent_field};
use crate::view::{self, admin as lists, instrument_name, mix, splits};
use crate::{
    AccountForm, AdminData, AppData, EtfForm, MainWindow, PersonForm, PriceForm, SplitField,
    SplitForm, SplitQuestion, StartData, YearForm, errors, format,
};

/// The screen's number in the top bar.
const ADMIN_SCREEN: i32 = 4;

/// What the open forms are editing; `None` while adding.
#[derive(Default)]
pub(super) struct Editing {
    person: Option<PersonId>,
    account: Option<AccountId>,
    instrument: Option<InstrumentId>,
    split: Option<i64>,
}

/// The item of a choice list whose first entry means none.
fn chosen<T>(items: &[T], index: i32) -> Option<&T> {
    usize::try_from(index - 1).ok().and_then(|i| items.get(i))
}

fn choice_of(mut ids: impl Iterator<Item = i64>, id: Option<i64>) -> i32 {
    ids.position(|i| Some(i) == id).map_or(0, |i| i as i32 + 1)
}

fn choices(none: &str, names: impl Iterator<Item = String>) -> Vec<String> {
    [none.to_string()].into_iter().chain(names).collect()
}

/// Sets a list only when it differs, because a new list can move the selection.
fn changed(old: &slint::ModelRc<SharedString>, new: &[String]) -> bool {
    !old.iter().map(String::from).eq(new.iter().cloned())
}

impl Controller {
    pub(super) fn show_admin(&self, ui: &MainWindow) {
        let state = self.state();
        let data = &state.data;
        let view = ui.global::<AdminData>();
        let none = Default::default();
        let table = |table: view::Table, old| convert::table(&table, None, &none, &old);
        view.set_persons(table(
            lists::person_table(&data.portfolio),
            view.get_persons(),
        ));
        view.set_accounts(table(
            lists::account_table(&data.portfolio),
            view.get_accounts(),
        ));
        view.set_etfs(table(lists::etf_table(&data.portfolio), view.get_etfs()));
        view.set_quotes(table(
            lists::quote_table(&data.portfolio, &data.quotes),
            view.get_quotes(),
        ));
        view.set_years(table(lists::year_table(&data.portfolio), view.get_years()));

        view.set_splits(table(
            splits::table(&data.portfolio, &data.splits),
            view.get_splits(),
        ));

        let people = || data.portfolio.persons.iter().map(|p| p.name.clone());
        let account = ui.global::<AccountForm>();
        let first = choices("Kies…", people());
        if changed(&account.get_first_choices(), &first) {
            let (one, two) = (account.get_first(), account.get_second());
            account.set_first_choices(convert::strings(first));
            account.set_second_choices(convert::strings(choices("Geen", people())));
            account.set_first(one);
            account.set_second(two);
        }

        let price = ui.global::<PriceForm>();
        let etfs = choices(
            "Kies een ETF…",
            data.portfolio
                .instruments
                .iter()
                .map(|i| format!("{} — {}", i.name, i.isin)),
        );
        if changed(&price.get_choices(), &etfs) {
            let etf = price.get_etf();
            let split = ui.global::<SplitForm>();
            let chosen = split.get_etf();
            split.set_choices(convert::strings(etfs.clone()));
            split.set_etf(chosen);
            price.set_choices(convert::strings(etfs));
            price.set_etf(etf);
        }
        if price.get_date().is_empty() {
            price.set_date(format::date(today()).into());
        }
    }

    /// Writes to the store, then redraws. The message is for under the form.
    fn store_change<T>(
        &self,
        change: impl FnOnce(&mut Store) -> StoreResult<T>,
    ) -> Result<T, String> {
        let result = {
            let state = &mut *self.state();
            change(&mut state.store).map_err(|e| errors::store(&e, &state.data.portfolio))
        };
        if result.is_ok() {
            self.reload();
        }
        result
    }

    pub(super) fn open_person(&self, id: Option<PersonId>) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<PersonForm>();
        let name = {
            let state = self.state();
            let persons = &state.data.portfolio.persons;
            persons
                .iter()
                .find(|p| Some(p.id) == id)
                .map(|p| p.name.clone())
        };
        let (title, save) = match id {
            Some(_) => ("Persoon bewerken", "Opslaan"),
            None => ("Nieuwe persoon", "Toevoegen"),
        };
        self.state().forms.person = id;
        form.set_title(title.into());
        form.set_save_label(save.into());
        form.set_name(name.unwrap_or_default().into());
        form.set_error("".into());
        form.set_open(true);
    }

    pub(super) fn save_person(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<PersonForm>();
        let name = form.get_name().trim().to_string();
        let id = self.state().forms.person;
        let result = if name.is_empty() {
            Err("Naam is verplicht.".to_string())
        } else {
            self.store_change(|store| match id {
                Some(id) => store.rename_person(id, &name),
                None => store.add_person(&name).map(drop),
            })
        };
        match result {
            Ok(()) => form.set_open(false),
            Err(message) => form.set_error(message.into()),
        }
    }

    pub(super) fn open_account(&self, id: Option<AccountId>) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<AccountForm>();
        let (account, persons) = {
            let state = self.state();
            let portfolio = &state.data.portfolio;
            let persons: Vec<PersonId> = portfolio.persons.iter().map(|p| p.id).collect();
            (
                id.and_then(|id| view::account(portfolio, id)).cloned(),
                persons,
            )
        };
        let owners = account.as_ref().map_or(&[][..], |a| &a.owners);
        if owners.len() > 2 {
            // saving would silently drop an owner
            ui.global::<AppData>().set_error(
                "Een rekening met meer dan twee eigenaars kan je hier niet bewerken.".into(),
            );
            return;
        }
        let (title, save) = match id {
            Some(_) => ("Rekening bewerken", "Opslaan"),
            None => ("Nieuwe rekening", "Toevoegen"),
        };
        self.state().forms.account = id;
        form.set_title(title.into());
        form.set_save_label(save.into());
        let text = |get: fn(&Account) -> &String| account.as_ref().map(get).cloned();
        form.set_name(text(|a| &a.name).unwrap_or_default().into());
        form.set_broker(text(|a| &a.broker).unwrap_or_default().into());
        // a new account of the only person is simply theirs
        let only = persons.first().filter(|_| persons.len() == 1).copied();
        let first = owners.first().map(|o| o.person_id).or(only);
        let second = owners.get(1).map(|o| o.person_id);
        form.set_first(choice_of(persons.iter().copied(), first));
        form.set_second(choice_of(persons.iter().copied(), second));
        let percent = |i: usize| owners.get(i).map(|o| percent_field(o.share));
        form.set_first_percent(percent(0).unwrap_or_else(|| "100".into()).into());
        form.set_second_percent(percent(1).unwrap_or_default().into());
        form.set_error("".into());
        form.set_open(true);
    }

    /// Splits half and half when a second owner appears, and back when they go.
    pub(super) fn second_owner_chosen(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<AccountForm>();
        if form.get_second() == 0 {
            form.set_first_percent("100".into());
            form.set_second_percent("".into());
        } else if form.get_second_percent().is_empty() {
            form.set_first_percent("50".into());
            form.set_second_percent("50".into());
        }
    }

    /// Fills the other owner's share with what is left.
    pub(super) fn percent_edited(&self, first: bool) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<AccountForm>();
        if form.get_second() == 0 {
            return;
        }
        let typed = if first {
            form.get_first_percent()
        } else {
            form.get_second_percent()
        };
        let Some(rest) = admin::remainder(&typed) else {
            return;
        };
        if first {
            form.set_second_percent(rest.into());
        } else {
            form.set_first_percent(rest.into());
        }
    }

    pub(super) fn save_account(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<AccountForm>();
        let id = self.state().forms.account;
        let account = {
            let state = self.state();
            let persons = &state.data.portfolio.persons;
            let input = AccountInput {
                name: form.get_name().into(),
                broker: form.get_broker().into(),
                first: chosen(persons, form.get_first()).map(|p| p.id),
                first_percent: form.get_first_percent().into(),
                second: chosen(persons, form.get_second()).map(|p| p.id),
                second_percent: form.get_second_percent().into(),
            };
            admin::account(&input, id.unwrap_or_default())
        };
        let result = account.and_then(|account| {
            self.store_change(|store| match id {
                Some(_) => store.update_account(&account),
                None => store.add_account(&account).map(drop),
            })
        });
        match result {
            Ok(()) => form.set_open(false),
            Err(message) => form.set_error(message.into()),
        }
    }

    pub(super) fn open_etf(&self, id: Option<InstrumentId>) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<EtfForm>();
        let old = id.and_then(|id| view::instrument(&self.state().data.portfolio, id).cloned());
        let (title, save) = match id {
            Some(_) => ("ETF bewerken", "Opslaan"),
            None => ("Nieuwe ETF", "Toevoegen"),
        };
        self.state().forms.instrument = id;
        form.set_title(title.into());
        form.set_save_label(save.into());
        let split = mix::split_fields(&self.state().data.allocations, id);
        form.set_split(convert::model(split.iter().map(|part| SplitField {
            name: part.region.as_str().into(),
            percent: mix::field(part.pct).into(),
        })));
        let old = old.as_ref();
        let close = old.and_then(|i| i.close_2025.as_ref());
        let text = |value: Option<String>| SharedString::from(value.unwrap_or_default());
        form.set_isin(text(old.map(|i| i.isin.clone())));
        form.set_ticker(text(old.and_then(|i| i.ticker.clone())));
        form.set_name(text(old.map(|i| i.name.clone())));
        form.set_category(text(old.map(|i| i.category.clone())));
        form.set_ter(text(old.and_then(|i| i.ter_pct).map(format::plain)));
        form.set_holds_bonds(old.is_some_and(|i| i.holds_bonds));
        // index 0 is "not known", which is guessed where it is needed
        form.set_taxes(convert::strings(
            ["Onbekend (schatten)".to_string()]
                .into_iter()
                .chain(ExchangeTax::ALL.map(view::exchange_tax_label)),
        ));
        form.set_tax(old.and_then(|i| i.exchange_tax).map_or(0, |tax| {
            ExchangeTax::ALL
                .iter()
                .position(|t| *t == tax)
                .map_or(0, |i| i as i32 + 1)
        }));
        form.set_close(text(close.map(|c| format::plain(c.price_eur))));
        form.set_close_date(
            close
                .map_or_else(|| "31/12/2025".into(), |c| format::date(c.date))
                .into(),
        );
        form.set_error("".into());
        form.set_open(true);
    }

    pub(super) fn save_etf(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<EtfForm>();
        let id = self.state().forms.instrument;
        let input = EtfInput {
            isin: form.get_isin().into(),
            ticker: form.get_ticker().into(),
            name: form.get_name().into(),
            category: form.get_category().into(),
            ter: form.get_ter().into(),
            holds_bonds: form.get_holds_bonds(),
            exchange_tax: usize::try_from(form.get_tax() - 1)
                .ok()
                .and_then(|i| ExchangeTax::ALL.get(i).copied()),
            close: form.get_close().into(),
            close_date: form.get_close_date().into(),
        };
        let instrument = {
            let state = self.state();
            let old = id.and_then(|id| view::instrument(&state.data.portfolio, id));
            admin::instrument(&input, old)
        };
        let fields: Vec<(String, String)> = form
            .get_split()
            .iter()
            .map(|part| (part.name.into(), part.percent.into()))
            .collect();
        let old_split = mix::split_fields(&self.state().data.allocations, id);
        let result = instrument.and_then(|instrument| {
            let split = mix::changed_split(&fields, &old_split)?;
            self.store_change(|store| {
                let id = match id {
                    Some(id) => store.update_instrument(&instrument).map(|()| id),
                    None => store.add_instrument(&instrument),
                }?;
                split.map_or(Ok(()), |split| store.set_split(id, &split))
            })
        });
        match result {
            Ok(()) => form.set_open(false),
            Err(message) => form.set_error(message.into()),
        }
    }

    pub(super) fn save_price(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<PriceForm>();
        form.set_error("".into());
        form.set_status("".into());
        let quote = {
            let state = self.state();
            let instruments = &state.data.portfolio.instruments;
            admin::quote(
                chosen(instruments, form.get_etf()).map(|i| i.id),
                &form.get_price(),
                &form.get_date(),
                today(),
                Utc::now(),
            )
        };
        let result = quote.and_then(|quote| {
            self.store_change(|store| store.save_quotes(std::slice::from_ref(&quote)))?;
            Ok(quote)
        });
        match result {
            Ok(quote) => {
                let state = self.state();
                let name = instrument_name(&state.data.portfolio, quote.instrument_id);
                let newer = state
                    .data
                    .quotes
                    .iter()
                    .find(|q| q.instrument_id == quote.instrument_id && q.at > quote.at);
                let status = match newer {
                    Some(newer) => format!(
                        "Opgeslagen voor {name}. De recentere koers van {} blijft gelden.",
                        format::date_time(newer.at)
                    ),
                    None => format!(
                        "Opgeslagen: {name} aan {}.",
                        format::unit_price("€", quote.price_eur, 4)
                    ),
                };
                form.set_status(status.into());
                form.set_price("".into());
            }
            Err(message) => form.set_error(message.into()),
        }
    }

    pub(super) fn open_split(&self, id: Option<i64>) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<SplitForm>();
        let mut state = self.state();
        let old = state.data.splits.iter().find(|s| Some(s.id) == id).cloned();
        let (title, save) = match &old {
            Some(_) => ("Splitsing bewerken", "Opslaan"),
            None => ("Nieuwe splitsing", "Toevoegen"),
        };
        state.forms.split = old.as_ref().map(|s| s.id);
        form.set_title(title.into());
        form.set_save_label(save.into());
        form.set_editing(old.is_some());
        form.set_reported(old.as_ref().is_some_and(|s| s.source != admin::MANUAL));
        form.set_applied(old.as_ref().is_none_or(|s| s.applied));
        let split = old.as_ref().map(|s| &s.split);
        form.set_etf(choice_of(
            state.data.portfolio.instruments.iter().map(|i| i.id),
            split.map(|s| s.instrument_id),
        ));
        let text = |value: Option<String>| SharedString::from(value.unwrap_or_default());
        form.set_date(text(split.map(|s| format::date(s.date))));
        form.set_new_units(text(split.map(|s| format::plain(s.new_units))));
        form.set_old_units(text(Some(
            split.map_or_else(|| "1".into(), |s| format::plain(s.old_units)),
        )));
        form.set_error("".into());
        form.set_open(true);
    }

    pub(super) fn save_split(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<SplitForm>();
        let (id, split) = {
            let state = self.state();
            let instruments = &state.data.portfolio.instruments;
            let split = admin::split(
                chosen(instruments, form.get_etf()).map(|i| i.id),
                &form.get_date(),
                &form.get_new_units(),
                &form.get_old_units(),
                today(),
            );
            (state.forms.split, split)
        };
        let applied = form.get_applied();
        let result = split.and_then(|split| {
            self.store_change(|store| match id {
                Some(id) => store.update_split(id, &split, applied),
                None => store.add_split(&split),
            })
        });
        match result {
            Ok(()) => form.set_open(false),
            Err(message) => form.set_error(message.into()),
        }
    }

    /// Shows the question about a reported split, whatever brought that split.
    pub(super) fn show_split_question(&self, ui: &MainWindow) {
        let question = {
            let state = self.state();
            splits::question(&state.data.portfolio, &state.data.splits)
        };
        let view = ui.global::<SplitQuestion>();
        view.set_error("".into());
        view.set_open(question.is_some());
        if let Some(question) = question {
            view.set_split(question.id as i32);
            view.set_text(question.text.into());
            view.set_now(question.now.into());
            view.set_converted(question.converted.into());
        }
    }

    pub(super) fn answer_split(&self, id: i64, applied: bool) {
        let Some(ui) = self.window() else { return };
        let stored = {
            let state = self.state();
            state.data.splits.iter().find(|s| s.id == id).cloned()
        };
        let Some(stored) = stored else { return };
        let result = self.store_change(|store| store.update_split(id, &stored.split, applied));
        if let Err(message) = result {
            ui.global::<SplitQuestion>().set_error(message.into());
        }
    }

    pub(super) fn remove_split(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<SplitForm>();
        let Some(id) = self.state().forms.split else {
            return;
        };
        match self.store_change(|store| store.delete_split(id)) {
            Ok(()) => form.set_open(false),
            Err(message) => form.set_error(message.into()),
        }
    }

    /// A new year starts from the amounts of the latest one.
    pub(super) fn open_year(&self, year: Option<i32>) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<YearForm>();
        let (shown, amounts) = {
            let state = self.state();
            let years = &state.data.portfolio.tax_years;
            let latest = years.iter().max_by_key(|y| y.year);
            match year {
                Some(year) => (year, years.iter().find(|y| y.year == year).cloned()),
                None => (
                    latest.map_or_else(|| today().year().max(2026), |y| y.year + 1),
                    latest.cloned(),
                ),
            }
        };
        form.set_adding(year.is_none());
        form.set_title(match year {
            Some(year) => format!("Belastingjaar {year} bewerken").into(),
            None => "Nieuw belastingjaar".into(),
        });
        form.set_save_label(
            if year.is_some() {
                "Opslaan"
            } else {
                "Toevoegen"
            }
            .into(),
        );
        form.set_year(shown.to_string().into());
        let field = |get: fn(&TaxYear) -> Decimal| {
            SharedString::from(
                amounts
                    .as_ref()
                    .map(|y| format::plain(get(y)))
                    .unwrap_or_default(),
            )
        };
        form.set_rate(field(|y| y.rate * Decimal::ONE_HUNDRED));
        form.set_exemption(field(|y| y.exemption));
        form.set_carry_slice(field(|y| y.carry_slice));
        form.set_carry_cap(field(|y| y.carry_cap));
        form.set_error("".into());
        form.set_open(true);
    }

    pub(super) fn save_year(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<YearForm>();
        let input = YearInput {
            year: form.get_year().into(),
            rate: form.get_rate().into(),
            exemption: form.get_exemption().into(),
            carry_slice: form.get_carry_slice().into(),
            carry_cap: form.get_carry_cap().into(),
        };
        let result = admin::tax_year(&input).and_then(|year| {
            let tax_years = &self.state().data.portfolio.tax_years;
            if form.get_adding() && tax_years.iter().any(|y| y.year == year.year) {
                return Err(format!("{} bestaat al; kies Bewerk.", year.year));
            }
            Ok(year)
        });
        let result = result.and_then(|year| self.store_change(|store| store.set_tax_year(&year)));
        match result {
            Ok(()) => form.set_open(false),
            Err(message) => form.set_error(message.into()),
        }
    }

    pub(super) fn start_empty(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<StartData>();
        let person = form.get_person().trim().to_string();
        let account = form.get_account().trim().to_string();
        let broker = form.get_broker().trim().to_string();
        let result = if person.is_empty() || account.is_empty() || broker.is_empty() {
            Err("Vul je naam, de rekening en de bank in.".to_string())
        } else {
            self.store_change(|store| store.start_empty(&person, &account, &broker))
        };
        match result {
            Ok(()) => {
                form.set_open(false);
                form.set_error("".into());
                // the next thing to do is adding an ETF
                self.navigate(ADMIN_SCREEN);
            }
            Err(message) => form.set_error(message.into()),
        }
    }

    pub(super) fn bind_admin(self: &Rc<Self>, ui: &MainWindow) {
        macro_rules! bind {
            ($global:ty, $on:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {{
                let $c = self.clone();
                ui.global::<$global>().$on(move |$($arg),*| $body);
            }};
        }
        bind!(AdminData, on_add_person, |c| c.open_person(None));
        bind!(AdminData, on_edit_person, |c, id| c
            .open_person(Some(id.into())));
        bind!(AdminData, on_add_account, |c| c.open_account(None));
        bind!(AdminData, on_edit_account, |c, id| c
            .open_account(Some(id.into())));
        bind!(AdminData, on_add_etf, |c| c.open_etf(None));
        bind!(AdminData, on_edit_etf, |c, id| c.open_etf(Some(id.into())));
        bind!(AdminData, on_add_year, |c| c.open_year(None));
        bind!(AdminData, on_edit_year, |c, year| c.open_year(Some(year)));

        bind!(PersonForm, on_save, |c| c.save_person());
        bind!(PersonForm, on_cancel, |c| c
            .close(|ui| ui.global::<PersonForm>().set_open(false)));
        bind!(AccountForm, on_second_chosen, |c| c.second_owner_chosen());
        bind!(AccountForm, on_first_percent_edited, |c| c
            .percent_edited(true));
        bind!(AccountForm, on_second_percent_edited, |c| c
            .percent_edited(false));
        bind!(AccountForm, on_save, |c| c.save_account());
        bind!(AccountForm, on_cancel, |c| c
            .close(|ui| ui.global::<AccountForm>().set_open(false)));
        bind!(EtfForm, on_save, |c| c.save_etf());
        bind!(EtfForm, on_cancel, |c| c
            .close(|ui| ui.global::<EtfForm>().set_open(false)));
        bind!(PriceForm, on_save, |c| c.save_price());
        bind!(AdminData, on_add_split, |c| c.open_split(None));
        bind!(AdminData, on_edit_split, |c, id| c
            .open_split(Some(id.into())));
        bind!(SplitQuestion, on_answer, |c, id, applied| c
            .answer_split(id.into(), applied));
        bind!(SplitForm, on_save, |c| c.save_split());
        bind!(SplitForm, on_remove, |c| c.remove_split());
        bind!(SplitForm, on_cancel, |c| c
            .close(|ui| ui.global::<SplitForm>().set_open(false)));
        bind!(YearForm, on_save, |c| c.save_year());
        bind!(YearForm, on_cancel, |c| c
            .close(|ui| ui.global::<YearForm>().set_open(false)));
        bind!(StartData, on_save, |c| c.start_empty());
    }

    fn close(&self, form: impl FnOnce(&MainWindow)) {
        if let Some(ui) = self.window() {
            form(&ui);
        }
    }
}
