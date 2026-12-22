//! Importing a bank's export: choosing the file, matching its columns, and storing the rows.

use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use chrono::NaiveDate;
use meritax_core::{AccountId, Currency, Portfolio};
use slint::{ComponentHandle, Model, SharedString};

use super::{Controller, convert, today};
use crate::bank::mapping::{Mapping, PARTS};
use crate::bank::review::{Choice, Decisions, Review, Unknown, review};
use crate::bank::sheet::{self, Sheet};
use crate::view::bank as view;
use crate::{BankChoice, BankChoices, BankData, MainWindow, errors};

/// The file being imported.
pub(super) struct Import {
    sheet: Sheet,
    mapping: Mapping,
    decisions: Decisions,
    review: Review,
}

impl Import {
    /// The days of dollar rows without a rate that are switched on.
    pub(super) fn rate_days(&self) -> impl Iterator<Item = NaiveDate> {
        self.review
            .trades
            .iter()
            .filter(|t| t.currency == Currency::Usd && t.fx_rate.is_none())
            .map(|t| t.trade_date)
    }
}

/// The two choices about the whole file come after the columns.
const DECIMAL: usize = PARTS.len();
const DATES: usize = PARTS.len() + 1;

/// Where the columns chosen for this kind of file are remembered.
fn format_key(sheet: &Sheet) -> String {
    format!("bank-columns:{}", sheet.signature())
}

fn choices(sheet: &Sheet, mapping: &Mapping) -> Vec<BankChoice> {
    let columns = sheet.column_labels();
    let choice = |label: &str, choices: Vec<String>, index: usize| BankChoice {
        label: label.into(),
        choices: convert::strings(choices),
        index: index as i32,
    };
    let fixed = |items: [&str; 3]| items.map(String::from).to_vec();
    let mut all: Vec<BankChoice> = PARTS
        .iter()
        .map(|part| {
            let first = part.fixed().iter().map(|f| f.to_string());
            let list = first.chain(columns.iter().cloned()).collect();
            choice(part.label(), list, mapping.index(*part))
        })
        .collect();
    all.push(choice(
        "Decimaalteken",
        fixed(["Automatisch", "Komma (1.234,56)", "Punt (1,234.56)"]),
        mapping.decimal,
    ));
    all.push(choice(
        "Datumvolgorde",
        fixed(["Automatisch", "Dag eerst (31/12)", "Maand eerst (12/31)"]),
        mapping.dates,
    ));
    all
}

/// The choices for one unknown security, in the order of the list.
fn security_choices(unknown: &Unknown, portfolio: &Portfolio) -> Vec<(Choice, String)> {
    let mut list = vec![(Choice::Skip, "Overslaan".to_string())];
    if unknown.isin.is_some() {
        list.push((Choice::Add, "Toevoegen als nieuwe ETF".into()));
    }
    list.extend(portfolio.instruments.iter().map(|i| {
        (
            Choice::Existing(i.id),
            format!("Is hetzelfde als {}", i.name),
        )
    }));
    list
}

fn securities(review: &Review, portfolio: &Portfolio) -> Vec<BankChoice> {
    review
        .unknown
        .iter()
        .map(|unknown| {
            let list = security_choices(unknown, portfolio);
            let index = list.iter().position(|(c, _)| *c == unknown.choice);
            BankChoice {
                label: view::security(unknown).into(),
                index: index.unwrap_or(0) as i32,
                choices: convert::strings(list.into_iter().map(|(_, text)| text)),
            }
        })
        .collect()
}

fn same_choices(old: &BankChoice, new: &BankChoice) -> bool {
    old.label == new.label && old.choices.iter().eq(new.choices.iter())
}

impl Controller {
    pub(super) fn pick_bank_file(&self) {
        let Some(ui) = self.window() else { return };
        let picked = rfd::FileDialog::new()
            .set_title("Kies het bestand van je bank of broker")
            .add_filter(
                "CSV of Excel",
                &["csv", "txt", "tsv", "xlsx", "xls", "xlsm", "xlsb", "ods"],
            )
            .set_parent(&ui.window().window_handle())
            .pick_file();
        if let Some(path) = picked {
            self.open_bank_file(&path);
        }
    }

    pub(super) fn open_bank_file(&self, path: &Path) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<BankData>();
        let sheet = match sheet::read(path) {
            Ok(sheet) => sheet,
            Err(message) => {
                view.set_status_error(true);
                view.set_status(message.into());
                return;
            }
        };
        let only = {
            let state = &mut *self.state();
            // a format that cannot be read back only costs the user some clicks
            let saved = state.store.setting(&format_key(&sheet)).ok().flatten();
            let mapping = saved
                .and_then(|text| Mapping::decode(&text, sheet.headers.len()))
                .unwrap_or_else(|| Mapping::guess(&sheet));
            let columns: Vec<BankChoices> = choices(&sheet, &mapping)
                .chunks(view.get_per_row() as usize)
                .map(|row| BankChoices {
                    items: convert::model(row.iter().cloned()),
                })
                .collect();
            view.set_columns(convert::model(columns));
            let accounts = &state.data.portfolio.accounts;
            let only: Option<AccountId> = accounts
                .first()
                .filter(|_| accounts.len() == 1)
                .map(|a| a.id);
            state.import = Some(Import {
                sheet,
                mapping,
                decisions: Decisions {
                    account: only,
                    ..Decisions::default()
                },
                review: Review::default(),
            });
            only
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        view.set_file(name.as_ref().into());
        view.set_accounts(Default::default());
        view.set_account(i32::from(only.is_some()));
        view.set_securities(Default::default());
        view.set_status("".into());
        view.set_status_error(false);
        self.show_bank(&ui);
        view.set_open(true);
        view.set_opened(view.get_opened() + 1);
        self.fetch_missing_rates();
    }

    /// Reads the file's rows again and shows what an import would do.
    pub(super) fn show_bank(&self, ui: &MainWindow) {
        let mut state = self.state();
        let state = &mut *state;
        let (portfolio, store) = (&state.data.portfolio, &state.store);
        let Some(import) = &mut state.import else {
            return;
        };
        import.review = review(
            &import.sheet,
            &import.mapping,
            &import.decisions,
            portfolio,
            &|date| store.fx_rate(Currency::Usd, date).ok().flatten(),
            today(),
        );
        let review = &import.review;
        let view = ui.global::<BankData>();

        // new lists would close an open choice or lose the selection, so keep equal ones
        let accounts: Vec<SharedString> = ["Kies…".to_string()]
            .into_iter()
            .chain(portfolio.accounts.iter().map(|a| a.name.clone()))
            .map(SharedString::from)
            .collect();
        if !view.get_accounts().iter().eq(accounts.iter().cloned()) {
            let chosen = view.get_account();
            view.set_accounts(convert::model(accounts));
            view.set_account(chosen);
        }
        let list = securities(review, portfolio);
        let old = view.get_securities();
        let same = old.row_count() == list.len()
            && old
                .iter()
                .zip(&list)
                .all(|(old, new)| same_choices(&old, new));
        if same {
            // the lists read their selection from here when the screen is opened again
            for (i, security) in list.into_iter().enumerate() {
                let choices = old.row_data(i).map(|o| o.choices).unwrap_or_default();
                old.set_row_data(
                    i,
                    BankChoice {
                        choices,
                        ..security
                    },
                );
            }
        } else {
            view.set_securities(convert::model(list));
        }

        let none = HashSet::new();
        let old = view.get_preview();
        let mut table = convert::table(&view::table(review), None, &none, &old);
        if old.rows.row_count() == table.rows.row_count() {
            // in place, so that the button just pressed keeps the keyboard focus
            for (i, row) in table.rows.iter().enumerate() {
                old.rows.set_row_data(i, row);
            }
            table.rows = old.rows;
        }
        view.set_preview(table);
        let ready = !review.rows.is_empty() || !review.other.is_empty();
        let text = |text: String| SharedString::from(if ready { text } else { String::new() });
        view.set_summary(text(view::summary(review)));
        view.set_other(text(view::other(review)));
        view.set_problem(review.problem.clone().unwrap_or_default().into());
        view.set_can_import(review.problem.is_none() && !review.trades.is_empty());
        let label = format!("Importeer {}", view::transactions(review.trades.len()));
        view.set_import_label(label.into());
    }

    /// Changes the open import and shows the result.
    fn change_import(&self, change: impl FnOnce(&mut Import, &Portfolio)) {
        let Some(ui) = self.window() else { return };
        {
            let state = &mut *self.state();
            let Some(import) = &mut state.import else {
                return;
            };
            change(import, &state.data.portfolio);
        }
        self.show_bank(&ui);
        self.fetch_missing_rates();
    }

    fn bank_account_chosen(&self) {
        let Some(ui) = self.window() else { return };
        let index = ui.global::<BankData>().get_account();
        self.change_import(|import, portfolio| {
            let chosen = usize::try_from(index - 1).ok();
            let account = chosen.and_then(|i| portfolio.accounts.get(i));
            import.decisions.account = account.map(|a| a.id);
            import.decisions.rows.clear();
        });
    }

    fn bank_column_chosen(&self, field: usize, index: usize) {
        if let Some(ui) = self.window() {
            let view = ui.global::<BankData>();
            let per_row = view.get_per_row() as usize;
            let row = view.get_columns().row_data(field / per_row);
            if let Some(items) = row.map(|r| r.items)
                && let Some(mut item) = items.row_data(field % per_row)
            {
                // the list reads its selection from here when the screen is opened again
                item.index = index as i32;
                items.set_row_data(field % per_row, item);
            }
        }
        self.change_import(|import, _| {
            match field {
                DECIMAL => import.mapping.decimal = index,
                DATES => import.mapping.dates = index,
                _ => {
                    if let Some(part) = PARTS.get(field) {
                        import.mapping.set(*part, index);
                    }
                }
            }
            // the rows now mean something else
            import.decisions.rows.clear();
        });
    }

    fn bank_security_chosen(&self, security: usize, index: usize) {
        self.change_import(|import, portfolio| {
            let Some(unknown) = import.review.unknown.get(security) else {
                return;
            };
            let list = security_choices(unknown, portfolio);
            if let Some((choice, _)) = list.get(index) {
                let key = unknown.key.clone();
                import.decisions.securities.insert(key, *choice);
            }
        });
    }

    fn toggle_bank_row(&self, line: usize) {
        self.change_import(|import, _| {
            let row = import.review.rows.iter().find(|r| r.line == line);
            if let Some(row) = row {
                import.decisions.rows.insert(line, !row.included);
            }
        });
    }

    /// Backs up, then stores everything that is switched on, or nothing.
    fn save_bank(&self) {
        let Some(ui) = self.window() else { return };
        let view = ui.global::<BankData>();
        let result = {
            let state = &mut *self.state();
            let Some(import) = &state.import else { return };
            let review = &import.review;
            if review.problem.is_some() || review.trades.is_empty() {
                return;
            }
            let store = &mut state.store;
            store
                .backup()
                .and_then(|backup| {
                    store.import_trades(&review.instruments, &review.trades)?;
                    Ok(backup)
                })
                .map(|backup| {
                    // the transactions are in; a forgotten format only costs some clicks
                    let _ = store
                        .save_setting(&format_key(&import.sheet), &import.mapping.encode());
                    let mut status =
                        format!("{} geïmporteerd.", view::transactions(review.trades.len()));
                    if !review.instruments.is_empty() {
                        status += " Vul bij Beheer de ticker en de verdeling per regio van de nieuwe ETF's in, \
                                   dan tellen ze overal mee.";
                    }
                    if let Some(path) = backup {
                        status += &format!(" Back-up van ervoor: {}", path.display());
                    }
                    status
                })
                .map_err(|e| errors::store(&e, &state.data.portfolio))
        };
        match result {
            Ok(status) => {
                self.close_bank();
                view.set_status(status.into());
                self.reload();
            }
            Err(message) => view.set_problem(format!("Niets geïmporteerd. {message}").into()),
        }
    }

    fn close_bank(&self) {
        self.state().import = None;
        if let Some(ui) = self.window() {
            ui.global::<BankData>().set_open(false);
        }
    }

    pub(super) fn bind_bank(self: &Rc<Self>, ui: &MainWindow) {
        macro_rules! bind {
            ($on:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {{
                let $c = self.clone();
                ui.global::<BankData>().$on(move |$($arg),*| $body);
            }};
        }
        let index = |i: i32| usize::try_from(i).unwrap_or_default();
        bind!(on_pick, |c| c.pick_bank_file());
        bind!(on_account_chosen, |c| c.bank_account_chosen());
        bind!(on_column_chosen, |c, field, i| c
            .bank_column_chosen(index(field), index(i)));
        bind!(on_security_chosen, |c, security, i| c
            .bank_security_chosen(index(security), index(i)));
        bind!(on_toggle, |c, line| c.toggle_bank_row(index(line)));
        bind!(on_save, |c| c.save_bank());
        bind!(on_cancel, |c| c.close_bank());
    }
}
