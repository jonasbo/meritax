//! Adding, editing and deleting transactions, and binding all callbacks.

use std::rc::Rc;

use meritax_core::{Currency, Portfolio, Side, Trade, TradeId};
use slint::ComponentHandle;

use super::{Controller, State, convert, today};
use crate::form::{self, FeeGuess, Input};
use crate::view::{self, instrument_name};
use crate::{
    AppData, FormData, GrowthData, MainWindow, PlanData, PortfolioData, SimData, TaxData, TxData,
    Ui, errors, format,
};

/// The index of `id` in a choice list, or -1 for none.
fn index_of(mut ids: impl Iterator<Item = i64>, id: Option<i64>) -> i32 {
    ids.position(|i| Some(i) == id).map_or(-1, |i| i as i32)
}

fn chosen<T>(items: &[T], index: i32) -> Option<&T> {
    usize::try_from(index).ok().and_then(|i| items.get(i))
}

fn read_input(form: &FormData, state: &State) -> Input {
    let portfolio = &state.data.portfolio;
    Input {
        account_id: chosen(&portfolio.accounts, form.get_account()).map(|a| a.id),
        instrument_id: chosen(&portfolio.instruments, form.get_instrument()).map(|i| i.id),
        side: if form.get_side() == 1 {
            Side::Sell
        } else {
            Side::Buy
        },
        trade_date: form.get_trade_date().into(),
        order_date: form.get_order_date().into(),
        quantity: form.get_quantity().into(),
        price: form.get_price().into(),
        currency: if form.get_currency() == 1 {
            Currency::Usd
        } else {
            Currency::Eur
        },
        rate: form.get_rate().into(),
        fees: form.get_fees().into(),
        net: form.get_net().into(),
        withheld: form.get_withheld().into(),
        reference: form.get_reference().into(),
    }
}

/// The account and ETF lists of the form.
fn write_choices(form: &FormData, portfolio: &Portfolio) {
    form.set_accounts(convert::strings(
        portfolio.accounts.iter().map(|a| a.name.clone()),
    ));
    form.set_instruments(convert::strings(
        portfolio
            .instruments
            .iter()
            .map(|i| format!("{} — {}", i.name, i.isin)),
    ));
}

fn write_input(form: &FormData, state: &State, input: &Input) {
    let portfolio = &state.data.portfolio;
    write_choices(form, portfolio);
    form.set_account(index_of(
        portfolio.accounts.iter().map(|a| a.id),
        input.account_id,
    ));
    form.set_instrument(index_of(
        portfolio.instruments.iter().map(|i| i.id),
        input.instrument_id,
    ));
    form.set_side(i32::from(input.side == Side::Sell));
    form.set_trade_date(input.trade_date.as_str().into());
    form.set_order_date(input.order_date.as_str().into());
    form.set_quantity(input.quantity.as_str().into());
    form.set_price(input.price.as_str().into());
    form.set_currency(i32::from(input.currency == Currency::Usd));
    form.set_rate(input.rate.as_str().into());
    form.set_fees(input.fees.as_str().into());
    form.set_net(input.net.as_str().into());
    form.set_withheld(input.withheld.as_str().into());
    form.set_reference(input.reference.as_str().into());
}

fn blank_input(state: &State) -> Input {
    let accounts = &state.data.portfolio.accounts;
    Input {
        account_id: accounts
            .first()
            .filter(|_| accounts.len() == 1)
            .map(|a| a.id),
        instrument_id: None,
        side: Side::Buy,
        trade_date: format::date(today()),
        order_date: String::new(),
        quantity: String::new(),
        price: String::new(),
        currency: Currency::Eur,
        rate: String::new(),
        fees: String::new(),
        net: String::new(),
        withheld: String::new(),
        reference: String::new(),
    }
}

fn fee_guess(state: &State, input: &Input) -> Option<FeeGuess> {
    let portfolio = &state.data.portfolio;
    Some(FeeGuess {
        broker_eur: form::broker_fee(portfolio, input.account_id?)?,
        exchange_tax: form::exchange_tax(portfolio, input.instrument_id?),
    })
}

impl Controller {
    /// An open form gets the accounts and ETFs added meanwhile. Both are listed by id,
    /// so new ones come last and the selection stays.
    pub(super) fn refresh_choices(&self, ui: &MainWindow) {
        let form = ui.global::<FormData>();
        if !form.get_open() {
            return;
        }
        let (account, instrument) = (form.get_account(), form.get_instrument());
        write_choices(&form, &self.state().data.portfolio);
        form.set_account(account);
        form.set_instrument(instrument);
    }

    /// Updates the amounts under the form.
    pub(super) fn form_changed(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<FormData>();
        let state = self.state();
        let input = read_input(&form, &state);
        let guess = fee_guess(&state, &input);
        let amounts = form::amounts(&input, guess, state.editing.is_none());
        let symbol = view::transactions::symbol(input.currency);
        let gross = amounts.gross.map_or_else(
            || format::DASH.into(),
            |g| format!("{symbol} {}", format::number(g, 2, 2)),
        );
        let mark = match guess.filter(|_| amounts.fees_estimated) {
            Some(guess) => format!(
                " (geschat: kosten van je vorige order + {} TOB)",
                view::exchange_tax_label(guess.exchange_tax)
            ),
            None => String::new(),
        };
        form.set_gross(gross.into());
        form.set_fees_summary(format!("{}{mark}", format::eur_or_dash(amounts.fees)).into());
        form.set_net_summary(format::eur_or_dash(amounts.net).into());
        form.set_fees_placeholder(
            amounts
                .fees
                .filter(|_| amounts.fees_estimated)
                .map_or_else(
                    || "optioneel".into(),
                    |f| format!("geschat {}", format::eur(f)),
                )
                .into(),
        );
        let official = format::parse_date(&input.trade_date)
            .ok()
            .and_then(|date| state.store.fx_rate(input.currency, date).ok().flatten());
        form.set_rate_placeholder(
            match (input.currency, official) {
                (Currency::Eur, _) => "niet nodig".into(),
                (Currency::Usd, Some(rate)) => format!("automatisch {}", format::plain(rate)),
                (Currency::Usd, None) => "bv. 1,1650".into(),
            }
            .into(),
        );
        form.set_net_placeholder(
            match (input.currency, amounts.net) {
                (Currency::Eur, Some(net)) => format::eur(net),
                (Currency::Eur, None) => "automatisch".into(),
                (Currency::Usd, _) => "bedrag van de bank".into(),
            }
            .into(),
        );
        drop(state);
        self.fetch_missing_rates();
    }

    /// Defaults the currency and account to how this ETF was traded before.
    pub(super) fn instrument_chosen(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<FormData>();
        {
            let state = self.state();
            let portfolio = &state.data.portfolio;
            let Some(instrument) = chosen(&portfolio.instruments, form.get_instrument()) else {
                return;
            };
            let last = portfolio
                .trades
                .iter()
                .filter(|t| t.instrument_id == instrument.id)
                .max_by_key(|t| (t.trade_date, t.id));
            if state.editing.is_none()
                && let Some(last) = last
            {
                form.set_currency(i32::from(last.currency == Currency::Usd));
                form.set_account(index_of(
                    portfolio.accounts.iter().map(|a| a.id),
                    Some(last.account_id),
                ));
            }
        }
        self.form_changed();
    }

    fn open_form(&self, editing: Option<Trade>) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<FormData>();
        {
            let mut state = self.state();
            let (title, save, input) = match &editing {
                Some(trade) => {
                    let official = state.store.fx_rate(trade.currency, trade.trade_date);
                    let input = form::from_trade(trade, official.ok().flatten());
                    ("Transactie bewerken", "Opslaan", input)
                }
                None => ("Nieuwe transactie", "Toevoegen", blank_input(&state)),
            };
            state.editing = editing;
            form.set_title(title.into());
            form.set_save_label(save.into());
            form.set_error("".into());
            write_input(&form, &state, &input);
        }
        form.set_open(true);
        form.set_opened(form.get_opened() + 1);
        self.form_changed();
    }

    pub(super) fn add_trade(&self) {
        self.open_form(None);
    }

    pub(super) fn edit_trade(&self, id: TradeId) {
        let trade = self
            .state()
            .data
            .portfolio
            .trades
            .iter()
            .find(|t| t.id == id)
            .cloned();
        if trade.is_some() {
            self.open_form(trade);
        }
    }

    pub(super) fn close_form(&self) {
        if let Some(ui) = self.window() {
            self.state().editing = None;
            ui.global::<FormData>().set_open(false);
        }
    }

    /// Stores the form; the store validates it with the engine first.
    pub(super) fn save_trade(&self) {
        let Some(ui) = self.window() else { return };
        let form = ui.global::<FormData>();
        let result = {
            let state = &mut *self.state();
            let input = read_input(&form, state);
            let id = state.editing.as_ref().map(|t| t.id);
            let new = id.is_none();
            form::to_trade(
                &input,
                id.unwrap_or_default(),
                fee_guess(state, &input),
                new,
            )
            .and_then(|trade| {
                let stored = if new {
                    state.store.add_trade(&trade).map(|_| ())
                } else {
                    state.store.update_trade(&trade)
                };
                stored.map_err(|e| errors::store(&e, &state.data.portfolio))
            })
        };
        match result {
            Ok(()) => {
                self.close_form();
                self.reload();
            }
            Err(message) => form.set_error(message.into()),
        }
    }

    pub(super) fn ask_delete(&self, id: TradeId) {
        let Some(ui) = self.window() else { return };
        let text = {
            let mut state = self.state();
            let portfolio = &state.data.portfolio;
            let Some(trade) = portfolio.trades.iter().find(|t| t.id == id) else {
                return;
            };
            let kind = match trade.side {
                Side::Buy => "aankoop",
                Side::Sell => "verkoop",
            };
            let text = format!(
                "De {kind} van {} × {} op {} wordt definitief verwijderd.",
                format::quantity(trade.quantity),
                instrument_name(portfolio, trade.instrument_id),
                format::date(trade.trade_date),
            );
            state.deleting = Some(id);
            text
        };
        ui.global::<Ui>().set_modal(true);
        ui.global::<AppData>().set_confirm_text(text.into());
    }

    fn close_dialog(&self, ui: &MainWindow) -> Option<TradeId> {
        ui.global::<Ui>().set_modal(false);
        ui.global::<AppData>().set_confirm_text("".into());
        self.state().deleting.take()
    }

    pub(super) fn cancel_delete(&self) {
        if let Some(ui) = self.window() {
            self.close_dialog(&ui);
        }
    }

    pub(super) fn confirm_delete(&self) {
        let Some(ui) = self.window() else { return };
        let Some(id) = self.close_dialog(&ui) else {
            return;
        };
        let result = {
            let state = &mut *self.state();
            state
                .store
                .delete_trade(id)
                .map_err(|e| errors::store(&e, &state.data.portfolio))
        };
        // the form may show the trade that is now gone
        if self.state().editing.as_ref().is_some_and(|t| t.id == id) {
            self.close_form();
        }
        self.reload();
        if let Err(message) = result {
            let message = format!("Niet verwijderd. {message}");
            ui.global::<AppData>().set_error(message.into());
        }
    }

    pub(super) fn bind(self: &Rc<Self>, ui: &MainWindow) {
        // Connects a callback to a method, with its argument converted.
        macro_rules! bind {
            ($global:ty, $on:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {{
                let $c = self.clone();
                ui.global::<$global>().$on(move |$($arg),*| $body);
            }};
        }
        let index = |i: i32| usize::try_from(i).unwrap_or_default();

        bind!(AppData, on_show, |c, screen| c.navigate(screen));
        bind!(AppData, on_refresh_prices, |c| c.refresh());
        bind!(AppData, on_prices_ready, |c| c.prices_ready());
        bind!(AppData, on_resumed, |c| c.resumed());
        bind!(AppData, on_confirm_delete, |c| c.confirm_delete());
        bind!(AppData, on_cancel_delete, |c| c.cancel_delete());

        bind!(PortfolioData, on_sort, |c, i| c.sort_positions(index(i)));
        bind!(PortfolioData, on_toggle, |c, i| c.toggle_position(index(i)));
        bind!(PortfolioData, on_choose_period, |c, i| c
            .choose_gain_period(index(i)));
        bind!(GrowthData, on_changed, |c| c.growth_changed());
        self.bind_mix(ui);
        self.bind_outlook(ui);
        bind!(PortfolioData, on_import_file, |c| c.import_file());
        bind!(PortfolioData, on_close_import, |c| c.close_import());

        bind!(TxData, on_filter_changed, |c| c.filter_changed());
        bind!(TxData, on_sort, |c, i| c.sort_transactions(index(i)));
        bind!(TxData, on_add, |c| c.add_trade());
        bind!(TxData, on_edit, |c, id| c.edit_trade(id.into()));
        bind!(TxData, on_remove, |c, id| c.ask_delete(id.into()));

        bind!(FormData, on_changed, |c| c.form_changed());
        bind!(FormData, on_instrument_changed, |c| c.instrument_chosen());
        bind!(FormData, on_save, |c| c.save_trade());
        bind!(FormData, on_cancel, |c| c.close_form());

        bind!(TaxData, on_toggle_sale, |c, i| c.toggle_sale(index(i)));
        bind!(TaxData, on_export_csv, |c| c.export_csv());

        bind!(SimData, on_position_changed, |c| c.position_chosen());
        bind!(SimData, on_calculate, |c| c.simulate());

        bind!(PlanData, on_calculate, |c| c.plan());

        bind!(crate::AboutData, on_backup, |c| c.backup());
        bind!(crate::UpdateData, on_check, |c| c.check_updates());
        bind!(crate::UpdateData, on_install, |c| c.install_update());
        bind!(crate::UpdateData, on_task_ready, |c| c.update_task_ready());
        self.bind_admin(ui);
        self.bind_bank(ui);
        self.bind_settings(ui);
        self.bind_share(ui);
        self.bind_lock(ui);
    }
}
