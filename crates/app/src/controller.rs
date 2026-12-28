//! State and callbacks: reads the store, calls the view functions and fills the window.

mod admin;
mod automatic;
mod background;
mod bank;
mod charts;
mod convert;
mod lock;
mod mix;
mod outlook;
mod plan;
mod prices;
mod screens;
mod share;
mod trades;
mod update;
pub mod widget;

use std::cell::{RefCell, RefMut};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use chrono::{Datelike, Local, NaiveDate};
use meritax_core::{
    DayValue, InstrumentId, Portfolio, PositionDays, Report, TradeId, calculate, growth,
    position_growth,
};
use meritax_store::{Allocation, PriceRefresh, Quote, Store, StoredSplit, Target, default_path};
use slint::ComponentHandle;

use crate::update::Update;
use crate::view::{Sort, mix::add_metals};
use crate::{AboutData, AppData, BankData, ErrorWindow, MainWindow, Tray, errors, platform};

/// Everything read from the store, and what the engine makes of it.
#[derive(Default)]
struct Data {
    portfolio: Portfolio,
    report: Report,
    quotes: Vec<Quote>,
    /// Including gold and silver recognised by name.
    allocations: Vec<Allocation>,
    splits: Vec<StoredSplit>,
    targets: Vec<Target>,
    /// ETFs not to suggest for a deposit.
    skipped: Vec<InstrumentId>,
    /// The value per day until today.
    days: Vec<DayValue>,
    /// The same per position.
    position_days: PositionDays,
    empty: bool,
}

struct State {
    store: Store,
    data: Data,
    /// Tells whether the widget wrote to the store since it was read.
    version: i64,
    position_sort: Sort,
    transaction_sort: Sort,
    /// Keys of the position and sale rows as shown, and which of them are open.
    position_keys: Vec<(i64, i64)>,
    sale_keys: Vec<(i64, i64)>,
    open_positions: HashSet<(i64, i64)>,
    open_sales: HashSet<(i64, i64)>,
    /// The stored trade being edited; `None` while adding one.
    editing: Option<meritax_core::Trade>,
    deleting: Option<TradeId>,
    prices: Option<Receiver<PriceRefresh>>,
    /// Off in tests, so that nothing is looked up by itself.
    online: bool,
    /// Days whose rate was looked up since the start, to ask only once.
    asked_rates: HashSet<NaiveDate>,
    /// The update check or download that is running, and the update that was found.
    update_task: Option<Receiver<update::Outcome>>,
    update: Option<Update>,
    forms: admin::Editing,
    import: Option<bank::Import>,
    schedule: background::Schedule,
    lock: lock::Lock,
    /// The shared file being fetched, on the phone.
    receiving: Option<Receiver<share::Received>>,
}

pub struct Controller {
    ui: slint::Weak<MainWindow>,
    state: RefCell<State>,
    /// Empty until the tray icon is there.
    tray: RefCell<slint::Weak<Tray>>,
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// The last income year to report: this year, or later if trades are dated ahead.
fn until_year(portfolio: &Portfolio) -> i32 {
    let last_trade = portfolio.trades.iter().map(|t| t.trade_date.year()).max();
    today().year().max(last_trade.unwrap_or_default()).max(2026)
}

impl Controller {
    fn window(&self) -> Option<MainWindow> {
        self.ui.upgrade()
    }

    fn state(&self) -> RefMut<'_, State> {
        self.state.borrow_mut()
    }

    /// Reads the store again and redraws every screen.
    fn reload(&self) {
        let Some(ui) = self.window() else { return };
        let error = self.state().read().err();
        ui.global::<AppData>()
            .set_error(error.unwrap_or_default().into());
        self.show_split_question(&ui);
        self.show_portfolio(&ui);
        self.show_transactions(&ui);
        self.show_tax(&ui);
        self.show_simulation(&ui);
        self.show_mix(&ui);
        self.show_outlook(&ui);
        self.show_plan(&ui);
        self.show_admin(&ui);
        self.refresh_choices(&ui);
        self.show_bank(&ui);
        self.show_tray();
        platform::update_widget();
        self.publish();
        self.fetch_missing_rates();
    }

    fn navigate(&self, screen: i32) {
        if let Some(ui) = self.window() {
            ui.global::<AppData>().set_screen(screen);
            // the outcome of an import has been read by now
            ui.global::<BankData>().set_status("".into());
            self.show_startup(&ui);
        }
    }

    fn backup(&self) {
        let Some(ui) = self.window() else { return };
        let result = self.state().store.backup();
        let about = ui.global::<AboutData>();
        about.set_status_error(result.is_err());
        let status = match result {
            Ok(Some(path)) => format!("Back-up gemaakt: {}", path.display()),
            Ok(None) => "Deze database staat enkel in het geheugen.".into(),
            Err(e) => errors::store(&e, &self.state().data.portfolio),
        };
        about.set_status(status.into());
    }
}

impl State {
    /// Reads the store again.
    fn read(&mut self) -> Result<(), String> {
        self.version = self.store.data_version().unwrap_or_default();
        self.data.read(&self.store)
    }
}

impl Data {
    /// Loads and calculates. On an error, what could be read is kept and the report is empty.
    fn read(&mut self, store: &Store) -> Result<(), String> {
        *self = Data::default();
        let message = |e| errors::store(&e, &Portfolio::default());
        self.empty = store.is_empty().map_err(message)?;
        self.portfolio = store.portfolio().map_err(message)?;
        self.quotes = store.quotes().map_err(message)?;
        self.allocations = store.allocations().map_err(message)?;
        self.splits = store.splits().map_err(message)?;
        add_metals(&self.portfolio, &mut self.allocations);
        self.targets = store.targets().map_err(message)?;
        self.skipped = store.skipped().map_err(message)?;
        let portfolio = &self.portfolio;
        self.report = calculate(portfolio, until_year(portfolio))
            .map_err(|e| errors::engine(&e, portfolio))?;
        let prices = store.prices().map_err(message)?;
        self.days =
            growth(portfolio, &prices, today()).map_err(|e| errors::engine(&e, portfolio))?;
        self.position_days = position_growth(portfolio, &prices, today())
            .map_err(|e| errors::engine(&e, portfolio))?;
        Ok(())
    }
}

/// The window and its controller.
pub struct App {
    pub window: MainWindow,
    controller: Rc<Controller>,
}

impl App {
    /// Opens the database and fills the window. The message is meant for the user.
    pub fn open(path: &Path) -> Result<Self, String> {
        let store = Store::open(path).map_err(|e| {
            format!(
                "{}\n{}",
                path.display(),
                errors::store(&e, &Portfolio::default())
            )
        })?;
        let window = MainWindow::new().map_err(|e| e.to_string())?;
        window.set_phone(platform::PHONE);
        let about = window.global::<AboutData>();
        about.set_version(env!("CARGO_PKG_VERSION").into());
        about.set_database(path.display().to_string().into());

        let sort = |column, ascending| Sort { column, ascending };
        let controller = Rc::new(Controller {
            ui: window.as_weak(),
            state: RefCell::new(State {
                store,
                data: Data::default(),
                version: 0,
                position_sort: sort(7, false),
                transaction_sort: sort(0, false),
                position_keys: Vec::new(),
                sale_keys: Vec::new(),
                open_positions: HashSet::new(),
                open_sales: HashSet::new(),
                editing: None,
                deleting: None,
                prices: None,
                update_task: None,
                update: None,
                online: false,
                asked_rates: HashSet::new(),
                forms: Default::default(),
                import: None,
                schedule: Default::default(),
                lock: Default::default(),
                receiving: None,
            }),
            tray: Default::default(),
        });
        controller.bind(&window);
        controller.restore_deposit(&window);
        controller.restore_outlook(&window);
        controller.restore_gain_period(&window);
        controller.restore_settings(&window);
        controller.show_share(&window);
        controller.reload();
        controller.restore_lock(&window);
        Ok(App { window, controller })
    }

    /// Reads the database again.
    pub fn reload(&self) {
        self.controller.reload();
    }

    /// The import behind the first-run button, without its file picker.
    pub fn import(&self, path: &Path) {
        self.controller.import(path);
    }

    /// Starts sharing to a file, without the file picker.
    pub fn share_to(&self, path: &Path) {
        self.controller.share_to(path);
    }

    /// Opens a bank's export for review, without the file picker.
    pub fn open_bank_file(&self, path: &Path) {
        self.controller.open_bank_file(path);
    }
}

/// `MERITAX_DB`, or the default location.
fn database_path() -> Result<PathBuf, String> {
    match std::env::var_os("MERITAX_DB") {
        Some(path) if !path.is_empty() => Ok(path.into()),
        _ => default_path().map_err(|e| errors::store(&e, &Portfolio::default())),
    }
}

pub fn show_error(message: String) -> Result<(), slint::PlatformError> {
    let window = ErrorWindow::new()?;
    window.set_message(message.into());
    window.run()
}

/// Runs until the user quits. With `hidden` only the tray icon shows at first.
pub fn run(hidden: bool) -> Result<(), slint::PlatformError> {
    let path = match database_path() {
        Ok(path) => path,
        Err(message) => return show_error(message),
    };
    run_at(&path, hidden)
}

pub fn run_at(path: &Path, hidden: bool) -> Result<(), slint::PlatformError> {
    // before the database is opened, so that two copies never write to it
    let Some(instance) = platform::only_instance(path, hidden) else {
        return Ok(());
    };
    match App::open(path) {
        Ok(app) => {
            let _background = app.start(instance, hidden)?;
            slint::run_event_loop_until_quit()
        }
        Err(message) => show_error(message),
    }
}
