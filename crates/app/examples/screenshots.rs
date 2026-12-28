//! Development tool: fills a temporary database with the demo data and saves a PNG of
//! every screen, light and dark. It also walks from an empty database to a portfolio with
//! a value through the window's own callbacks, and fails when that does not work.
//!
//! With a path in `MERITAX_SHARED` it shows the phone app instead: the desktop app shares its
//! portfolio to that file, and the phone app links to it. `SLINT_SCALE_FACTOR=2` makes these
//! sharper; the width and height count pixels.
//!
//! `cargo run -p meritax-app --example screenshots -- <output-dir> [width] [height]`

use std::cell::Cell;
use std::error::Error;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::{Datelike, NaiveDate, Utc};
use meritax_app::controller::App;
use meritax_app::*;
use meritax_core::{Close2025, Currency, Instrument, Side, Split, Trade};
use meritax_store::{Close, PriceRefresh, Quote, Store};
use rust_decimal::Decimal;
use slint::{ComponentHandle, Model, PhysicalSize, Timer, TimerMode};

type Step = Box<dyn Fn(&App)>;

fn step(action: impl Fn(&MainWindow) + 'static) -> Step {
    Box::new(move |app| action(&app.window))
}

/// An invented sale of 4 Demo World units, a 2 for 1 split of Demo Europa, a dollar rate for
/// every day, and a year of prices for every ETF.
fn add_demo_sale(path: &Path) -> Result<(), Box<dyn Error>> {
    let mut store = Store::open(path)?;
    let portfolio = store.portfolio()?;
    let first = portfolio
        .trades
        .iter()
        .find(|t| t.reference.as_deref() == Some("DEMO-1"))
        .ok_or("demo trade missing")?;
    let day = NaiveDate::from_ymd_opt(2026, 9, 15).ok_or("date")?;
    store.add_trade(&Trade {
        id: 0,
        account_id: first.account_id,
        instrument_id: first.instrument_id,
        order_date: Some(day),
        trade_date: day,
        side: Side::Sell,
        quantity: Decimal::from(4),
        price: Decimal::new(11250, 2),
        currency: Currency::Eur,
        fx_rate: None,
        fees_eur: Some(Decimal::new(254, 2)),
        net_eur: Some(Decimal::new(44746, 2)),
        tax_withheld_eur: Some(Decimal::new(490, 2)),
        reference: Some("DEMO-SALE".into()),
    })?;
    let imported = store.quotes()?;
    let day = |month, day| NaiveDate::from_ymd_opt(2026, month, day).ok_or("date");
    let mut refresh = PriceRefresh {
        rates: day(1, 1)?
            .iter_days()
            .take_while(|d| *d <= Utc::now().date_naive())
            .map(|d| (d, Decimal::new(10842, 4)))
            .collect(),
        ..PriceRefresh::default()
    };
    for quote in imported {
        let instrument = portfolio
            .instruments
            .iter()
            .find(|i| i.id == quote.instrument_id);
        // the ETF without a 2025 close starts at its purchase, and misses two months
        let bought = Close2025 {
            price_eur: Decimal::new(4265, 2),
            date: NaiveDate::from_ymd_opt(2026, 3, 10).ok_or("date")?,
            source: String::new(),
        };
        let known = instrument.and_then(|i| i.close_2025.as_ref());
        let first = known.unwrap_or(&bought);
        let split = instrument.is_some_and(|i| i.isin == "XX0000000004");
        let parts = Decimal::from(if split { 2 } else { 1 });
        if split {
            refresh.splits.push(Split {
                instrument_id: quote.instrument_id,
                date: day(6, 1)?,
                new_units: parts,
                old_units: Decimal::ONE,
            });
        }
        let first = Close2025 {
            price_eur: first.price_eur / parts,
            ..first.clone()
        };
        let price_eur = quote.price_eur / parts;
        let mut closes = demo_closes(quote.instrument_id, &first, price_eur);
        closes.retain(|c| known.is_some() || !(4..=5).contains(&c.date.month()));
        refresh.closes.extend(closes);
        refresh.quotes.push(Quote {
            price_eur,
            at: Utc::now(),
            source: "yahoo".into(),
            ..quote
        });
    }
    store.save_refresh(&refresh)?;
    Ok(())
}

/// A gold and a silver ETC as the form in Beheer stores them: without a region split.
fn add_demo_metals(path: &Path) -> Result<(), Box<dyn Error>> {
    let mut store = Store::open(path)?;
    let account_id = store.portfolio()?.accounts.first().ok_or("account")?.id;
    let day = NaiveDate::from_ymd_opt(2026, 5, 4).ok_or("date")?;
    for (isin, name, price, quantity) in [
        ("XX0000000021", "Demo Physical Gold ETC", 6120, 22),
        ("XX0000000022", "Demo Physical Silver ETC", 3540, 14),
    ] {
        let price = Decimal::new(price, 2);
        let instrument_id = store.add_instrument(&Instrument {
            id: 0,
            isin: isin.into(),
            ticker: None,
            name: name.into(),
            category: String::new(),
            ter_pct: Some(Decimal::new(12, 2)),
            holds_bonds: false,
            exchange_tax: None,
            close_2025: None,
        })?;
        store.add_trade(&Trade {
            id: 0,
            account_id,
            instrument_id,
            order_date: None,
            trade_date: day,
            side: Side::Buy,
            quantity: Decimal::from(quantity),
            price,
            currency: Currency::Eur,
            fx_rate: None,
            fees_eur: None,
            net_eur: None,
            tax_withheld_eur: None,
            reference: None,
        })?;
        store.save_quotes(&[Quote {
            instrument_id,
            price_eur: price * Decimal::new(108, 2),
            at: Utc::now(),
            source: "manual".into(),
        }])?;
    }
    Ok(())
}

/// Sets the target per line of the Doelmix screen and saves it.
fn save_targets(w: &MainWindow, targets: &[&str]) {
    let mix = w.global::<MixData>();
    let fields = mix.get_targets();
    for (i, target) in targets.iter().enumerate() {
        fields.set_row_data(i, (*target).into());
    }
    mix.invoke_target_edited();
    mix.invoke_save();
}

/// Invented closes that wander from the 2025 close to `target` on every weekday until today.
fn demo_closes(instrument_id: i64, from: &Close2025, target: Decimal) -> Vec<Close> {
    let today = Utc::now().date_naive();
    let span = (today - from.date).num_days().max(1);
    let mut seed = instrument_id as u32 * 7919 + 17;
    let mut drift = 0;
    let mut closes = Vec::new();
    for (n, date) in from
        .date
        .iter_days()
        .take_while(|d| *d <= today)
        .enumerate()
    {
        let left = span - n as i64;
        if left > 0 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            drift += i64::from((seed >> 16) % 221) - 110;
            // back to the target on the last day
            drift -= drift / left.max(12);
        } else {
            drift = 0;
        }
        if date.weekday().number_from_monday() < 6 {
            let trend =
                from.price_eur + (target - from.price_eur) * Decimal::from(n) / Decimal::from(span);
            closes.push(Close {
                instrument_id,
                date,
                price_eur: trend * (Decimal::ONE + Decimal::new(drift, 4)),
            });
        }
    }
    closes
}

fn resize(window: &MainWindow, height: u32) {
    let width = window.window().size().width;
    window.window().set_size(PhysicalSize::new(width, height));
}

/// The Beheer screen is long.
fn tall(window: &MainWindow) {
    resize(window, 2100);
}

static FAILED: AtomicBool = AtomicBool::new(false);

fn check(what: &str, ok: bool) {
    if !ok {
        eprintln!("flow failed: {what}");
        FAILED.store(true, Ordering::Relaxed);
    }
}

/// Start empty, add an ETF, buy it, type a price.
fn start_and_add_etf(w: &MainWindow) {
    let start = w.global::<StartData>();
    start.set_person("An Voorbeeld".into());
    start.set_account("Effectenrekening".into());
    start.set_broker("Voorbeeldbank".into());
    start.invoke_save();
    check("start", start.get_error().is_empty());
    check("goes to Beheer", w.global::<AppData>().get_screen() == 4);

    w.global::<AdminData>().invoke_add_etf();
    let etf = w.global::<EtfForm>();
    etf.set_isin("xx0000000017".into());
    etf.set_ticker("DEMO.AS".into());
    etf.set_name("Demo Wereld".into());
    etf.set_category("Aandelen".into());
    etf.set_ter("0,2".into());
    etf.invoke_save();
    check("add ETF", !etf.get_open());
}

fn buy_and_price(w: &MainWindow) {
    show(w, 1);
    w.global::<TxData>().invoke_add();
    let form = w.global::<FormData>();
    form.set_account(0);
    check(
        "new ETF is offered",
        form.get_instruments().row_count() == 1,
    );
    form.set_instrument(0);
    form.invoke_instrument_changed();
    form.set_quantity("4".into());
    form.set_price("110".into());
    form.invoke_changed();
    form.invoke_save();
    check("add purchase", !form.get_open());

    show(w, 4);
    let price = w.global::<PriceForm>();
    price.set_etf(1);
    price.set_price("120".into());
    price.invoke_save();
    check("manual price", price.get_error().is_empty());

    show(w, 0);
    let value = w.global::<PortfolioData>().get_kpis().row_data(0);
    check(
        "portfolio value",
        value.is_some_and(|k| k.value == "€ 480,00"),
    );
}

/// Converts the units, after a look at what Beheer says about the split.
fn answer_split(w: &MainWindow) {
    let applied = || {
        let row = w.global::<AdminData>().get_splits().rows.row_data(0);
        let cell = row.and_then(|r| r.cells.row_data(4));
        cell.map_or_else(String::new, |c| c.text.into())
    };
    let question = w.global::<SplitQuestion>();
    check("the split is a question", question.get_open());
    check("not applied yet", applied() == "nog te kiezen");
    question.invoke_answer(question.get_split(), true);
    check("the question is gone", !question.get_open());
    check("the split applies", applied() == "ja");
}

/// A large purchase, so that the planner has a gain to propose.
fn plan_year_end(w: &MainWindow) {
    show(w, 1);
    w.global::<TxData>().invoke_add();
    let form = w.global::<FormData>();
    form.set_account(0);
    form.set_instrument(0);
    form.invoke_instrument_changed();
    form.set_quantity("1500".into());
    form.set_price("110".into());
    form.set_fees("200".into());
    form.invoke_changed();
    form.invoke_save();
    check("add large purchase", !form.get_open());

    show(w, 8);
    let plan = w.global::<PlanData>();
    check("plan has an order", plan.get_orders().rows.row_count() == 1);
}

/// A second person and an account they share, split half and half by the form itself.
fn add_joint_account(w: &MainWindow) {
    let admin = w.global::<AdminData>();
    admin.invoke_add_person();
    let person = w.global::<PersonForm>();
    person.set_name("Bart Voorbeeld".into());
    person.invoke_save();
    check("add person", !person.get_open());

    admin.invoke_add_account();
    let account = w.global::<AccountForm>();
    account.set_name("Samen".into());
    account.set_broker("Demobank".into());
    account.set_first(1);
    account.set_second(2);
    account.invoke_second_chosen();
    check("half each", account.get_second_percent() == "50");
    account.set_first_percent("70".into());
    account.invoke_first_percent_edited();
    check("remainder", account.get_second_percent() == "30");
    account.invoke_save();
    check("add joint account", !account.get_open());
}

fn show(window: &MainWindow, screen: i32) {
    window.global::<AppData>().set_screen(screen);
}

fn is_closed(table: &TableData) -> bool {
    table.rows.row_data(0).is_some_and(|r| !r.expanded)
}

/// The id of the newest editable transaction.
fn newest_trade(window: &MainWindow) -> i32 {
    let rows = window.global::<TxData>().get_table().rows;
    rows.iter().find(|r| r.editable).map_or(0, |r| r.id)
}

fn screens() -> Vec<(&'static str, Vec<Step>)> {
    vec![
        (
            "portefeuille",
            vec![step(|w| {
                w.global::<PortfolioData>().set_imported(false);
                show(w, 0);
            })],
        ),
        (
            "portefeuille-rendement",
            vec![step(|w| {
                let growth = w.global::<GrowthData>();
                growth.set_period(2);
                growth.set_returns(true);
                growth.invoke_changed();
                check(
                    "half a year",
                    (180..=185).contains(&growth.get_chart().points.row_count()),
                );
                growth.set_hovered(90);
            })],
        ),
        (
            "portefeuille-open",
            vec![step(|w| {
                let growth = w.global::<GrowthData>();
                growth.set_period(5);
                growth.set_returns(false);
                growth.invoke_changed();
                let data = w.global::<PortfolioData>();
                data.set_region_detail(true);
                if is_closed(&data.get_positions()) {
                    data.invoke_toggle(0);
                }
            })],
        ),
        (
            "posities-dag",
            vec![step(|w| {
                let data = w.global::<PortfolioData>();
                data.set_region_detail(false);
                let growth = w.global::<GrowthData>();
                growth.set_period(0);
                growth.invoke_changed();
                data.invoke_choose_period(1);
                let gain = data.get_positions().totals.row_data(9);
                check(
                    "the positions add up to the growth of the month",
                    gain.is_some_and(|gain| gain.text == growth.get_chart().gain),
                );
                growth.set_period(5);
                growth.invoke_changed();
                data.invoke_choose_period(0);
            })],
        ),
        (
            "transacties",
            vec![step(|w| {
                w.global::<PortfolioData>().invoke_choose_period(6);
                show(w, 1);
            })],
        ),
        (
            "transactie-formulier",
            vec![step(|w| {
                let id = newest_trade(w);
                w.global::<TxData>().invoke_edit(id);
            })],
        ),
        (
            "transactie-fout",
            vec![step(|w| {
                let form = w.global::<FormData>();
                form.invoke_cancel();
                w.global::<TxData>().invoke_add();
                form.set_instrument(0);
                form.invoke_instrument_changed();
                form.set_side(1);
                form.set_quantity("1000".into());
                form.set_price("112,50".into());
                form.invoke_changed();
                form.invoke_save();
            })],
        ),
        (
            "verwijderen",
            vec![step(|w| {
                w.global::<FormData>().invoke_cancel();
                let id = newest_trade(w);
                w.global::<TxData>().invoke_remove(id);
            })],
        ),
        (
            "belasting",
            vec![step(|w| {
                w.global::<AppData>().invoke_cancel_delete();
                show(w, 2);
                let tax = w.global::<TaxData>();
                if is_closed(&tax.get_sales()) {
                    tax.invoke_toggle_sale(0);
                }
            })],
        ),
        (
            "simulatie",
            vec![
                step(|w| {
                    show(w, 3);
                    let sim = w.global::<SimData>();
                    sim.set_position(0);
                    sim.invoke_position_changed();
                    sim.set_quantity("5".into());
                    sim.invoke_calculate();
                    sim.set_price("123".into());
                    sim.invoke_calculate();
                    check("simulation", sim.get_has_result());
                    // as an automatic price update does
                }),
                Box::new(|app| {
                    app.reload();
                    let sim = app.window.global::<SimData>();
                    check(
                        "an update keeps the simulation",
                        sim.get_has_result() && sim.get_price() == "123",
                    );
                }),
            ],
        ),
        (
            "jaareinde",
            vec![step(|w| {
                show(w, 8);
                let plan = w.global::<PlanData>();
                plan.set_fee("1".into());
                plan.invoke_calculate();
                check("plan", plan.get_has_result() && plan.get_error().is_empty());
            })],
        ),
        (
            "beheer",
            vec![step(|w| {
                show(w, 4);
                tall(w);
                let settings = w.global::<SettingsData>();
                check("15 minutes at first", settings.get_interval() == "15");
                settings.set_interval("14".into());
                settings.invoke_refresh_edited();
                check("not below 15", !settings.get_error().is_empty());
                settings.set_interval("15".into());
                settings.invoke_refresh_edited();
                check("15 is fine", settings.get_error().is_empty());
                settings.set_tray(true);
            })],
        ),
        (
            "beheer-formulieren",
            vec![step(|w| {
                let admin = w.global::<AdminData>();
                let accounts = admin.get_accounts().rows;
                admin.invoke_edit_account(accounts.row_data(0).map_or(0, |r| r.id));
                let account = w.global::<AccountForm>();
                account.set_second(0);
                account.invoke_second_chosen();
                admin.invoke_add_etf();
                let etf = w.global::<EtfForm>();
                etf.set_isin("XX12".into());
                etf.set_name("Demo Nieuw".into());
                etf.invoke_save();
                admin.invoke_add_split();
                let split = w.global::<SplitForm>();
                split.set_etf(1);
                split.set_date("01/09/2026".into());
                split.set_new_units("3".into());
                split.invoke_save();
                check("add split", !split.get_open());
                let rows = admin.get_splits().rows;
                check("two splits", rows.row_count() == 2);
                admin.invoke_edit_split(rows.row_data(0).map_or(0, |r| r.id));
                check(
                    "can be removed",
                    split.get_editing() && !split.get_reported(),
                );
                split.invoke_remove();
                check("remove split", admin.get_splits().rows.row_count() == 1);
                admin.invoke_edit_split(rows.row_data(1).map_or(0, |r| r.id));
                admin.invoke_add_year();
                let price = w.global::<PriceForm>();
                price.set_price("12,5".into());
                price.invoke_save();
            })],
        ),
        (
            "beheer-persoon",
            vec![step(|w| {
                w.global::<AccountForm>().invoke_cancel();
                w.global::<EtfForm>().invoke_cancel();
                w.global::<YearForm>().invoke_cancel();
                w.global::<AdminData>().invoke_add_split();
                w.global::<PriceForm>().set_etf(1);
                w.global::<PriceForm>().set_price("113,20".into());
                w.global::<PriceForm>().invoke_save();
                w.global::<AdminData>().invoke_add_person();
            })],
        ),
        (
            "beheer-verdeling",
            vec![step(|w| {
                w.global::<PersonForm>().invoke_cancel();
                w.global::<SplitForm>().invoke_cancel();
                let admin = w.global::<AdminData>();
                let gold = admin.get_etfs().rows.iter().find(|r| {
                    let name = r.cells.row_data(0).unwrap_or_default().text;
                    name.contains("Gold")
                });
                admin.invoke_edit_etf(gold.map_or(0, |r| r.id));
                let split = w.global::<EtfForm>().get_split();
                check(
                    "gold is recognised",
                    split.iter().any(|p| p.name == "Goud" && p.percent == "100"),
                );
            })],
        ),
        (
            "doelmix-fout",
            vec![step(|w| {
                w.global::<EtfForm>().invoke_cancel();
                show(w, 6);
                save_targets(w, &["50", "20", "15", "5", "7", "2"]);
                let mix = w.global::<MixData>();
                check("99 % is refused", !mix.get_error().is_empty());
            })],
        ),
        (
            "doelmix",
            vec![step(|w| {
                save_targets(w, &["50", "20", "15", "5", "7", "3"]);
                let mix = w.global::<MixData>();
                check("target saved", !mix.get_dirty() && mix.get_has_target());
                mix.set_deposit("1500".into());
                mix.invoke_deposit_edited();
                check("deposit advice", mix.get_has_advice());
            })],
        ),
        (
            "toekomst",
            vec![step(|w| {
                show(w, 7);
                let plan = w.global::<OutlookData>();
                plan.set_monthly("500".into());
                plan.invoke_edited();
                check("projection", plan.get_has_result());
                plan.set_hovered(12);
            })],
        ),
        ("over", vec![step(|w| show(w, 5))]),
        (
            "over-update",
            vec![step(|w| {
                let update = w.global::<UpdateData>();
                update.set_installed(true);
                update.set_version("9.9.9".into());
            })],
        ),
        (
            "update-melding",
            vec![step(|w| {
                show(w, 0);
            })],
        ),
    ]
}

/// A bank file goes in with one new ETF; the rows that look wrong stay out.
fn choose_new_etf(w: &MainWindow) {
    let bank = w.global::<BankData>();
    bank.set_account(1);
    bank.invoke_account_chosen();
    check("one unknown ETF", bank.get_securities().row_count() == 1);
    check(
        "three rows ready",
        bank.get_import_label() == "Importeer 3 transacties",
    );
    bank.invoke_security_chosen(0, 1);
    let chosen = bank.get_securities().row_data(0);
    check("choice is kept", chosen.is_some_and(|s| s.index == 1));
    check(
        "new ETF counts",
        bank.get_import_label() == "Importeer 4 transacties",
    );
}

fn import_bank_file(w: &MainWindow) {
    let bank = w.global::<BankData>();
    // day first, the last choice of the form
    bank.invoke_column_chosen(15, 1);
    bank.invoke_save();
    check("bank import", !bank.get_open() && !bank.get_status_error());
    check(
        "import status",
        bank.get_status().starts_with("4 transacties"),
    );
}

fn save_png(window: &MainWindow, path: &Path) -> Result<(), Box<dyn Error>> {
    let shot = window.window().take_snapshot()?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        shot.width(),
        shot.height(),
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(shot.as_bytes())?;
    Ok(())
}

struct Shot {
    file: String,
    app: Rc<App>,
    steps: Vec<Step>,
}

/// Runs one step per tick; a snapshot is taken a tick after its step, once laid out.
fn run(shots: Vec<Shot>) -> Result<(), Box<dyn Error>> {
    let timer = Timer::default();
    let next = Cell::new(0);
    timer.start(TimerMode::Repeated, Duration::from_millis(400), move || {
        let tick = next.replace(next.get() + 1);
        let Some(shot) = shots.get(tick / 2) else {
            let _ = slint::quit_event_loop();
            return;
        };
        if tick.is_multiple_of(2) {
            shot.steps.iter().for_each(|s| s(&shot.app));
        } else if let Err(e) = save_png(&shot.app.window, Path::new(&shot.file)) {
            eprintln!("{}: {e}", shot.file);
            FAILED.store(true, Ordering::Relaxed);
        }
    });
    slint::run_event_loop()?;
    Ok(())
}

/// The phone screens: name, screen number and what to do there first.
fn phone_screens() -> Vec<(&'static str, i32, Step)> {
    let nothing = || step(|_| {});
    vec![
        ("overzicht", 0, nothing()),
        ("posities", 10, nothing()),
        (
            "posities-dag",
            10,
            step(|w| w.global::<PortfolioData>().invoke_choose_period(0)),
        ),
        (
            "posities-1m",
            10,
            step(|w| w.global::<PortfolioData>().invoke_choose_period(1)),
        ),
        ("transacties", 1, nothing()),
        ("belasting", 2, nothing()),
        ("meer", 11, nothing()),
        (
            "simulatie",
            3,
            step(|w| {
                let sim = w.global::<SimData>();
                sim.set_quantity("5".into());
                sim.invoke_calculate();
                check("simulation", sim.get_has_result());
            }),
        ),
        (
            "jaareinde",
            8,
            step(|w| {
                let plan = w.global::<PlanData>();
                plan.set_fee("1".into());
                plan.invoke_calculate();
                check("plan", plan.get_has_result());
            }),
        ),
        (
            "doelmix",
            6,
            step(|w| {
                let mix = w.global::<MixData>();
                check("the target came along", mix.get_has_target());
                mix.set_deposit("1500".into());
                mix.invoke_deposit_edited();
                check("deposit advice", mix.get_has_advice());
            }),
        ),
        (
            "toekomst",
            7,
            step(|w| {
                let plan = w.global::<OutlookData>();
                plan.set_monthly("500".into());
                plan.invoke_edited();
                check("projection", plan.get_has_result());
            }),
        ),
        ("instellingen", 12, nothing()),
        ("over", 5, nothing()),
    ]
}

/// The desktop app shares its portfolio, the phone app links to it and shows it.
fn phone_shots(
    out: &Path,
    scratch: &Path,
    sample: &Path,
    shared: &Path,
    size: (u32, u32),
) -> Result<Vec<Shot>, Box<dyn Error>> {
    let database = scratch.join("pc.db");
    let pc = Rc::new(App::open(&database)?);
    pc.import(sample);
    add_demo_sale(&database)?;
    add_demo_metals(&database)?;
    pc.reload();
    answer_split(&pc.window);
    save_targets(&pc.window, &["50", "20", "15", "5", "7", "3"]);
    pc.share_to(shared);
    let code = pc.window.global::<ShareData>().get_code();
    check("the PC shares", !code.is_empty() && shared.exists());

    let phone = open(&scratch.join("phone.db"), size)?;
    phone.window.set_phone(true);
    // only now it may be this narrow
    phone
        .window
        .window()
        .set_size(PhysicalSize::new(size.0, size.1));
    let share = |step: Vec<Step>, name: String| Shot {
        file: out.join(name).display().to_string(),
        app: phone.clone(),
        steps: step,
    };
    let scheme = |dark: bool| step(move |w| w.invoke_set_scheme(dark));
    let mut shots = vec![
        share(vec![scheme(true)], "koppelen-donker.png".into()),
        share(
            vec![step(|w| {
                let share = w.global::<ShareData>();
                share.set_code("123412341234123412341234".into());
                share.invoke_link();
            })],
            "koppelen-fout-donker.png".into(),
        ),
        share(
            vec![step(move |w| {
                let share = w.global::<ShareData>();
                check("a wrong code is refused", share.get_status_error());
                share.set_code(code.replace(' ', "").into());
                share.invoke_link();
            })],
            "gekoppeld-donker.png".into(),
        ),
    ];
    for (dark, label) in [(true, "donker"), (false, "licht")] {
        for (name, screen, action) in phone_screens() {
            let steps = vec![
                scheme(dark),
                step(move |w| {
                    check("linked", !w.global::<PortfolioData>().get_empty());
                    w.global::<AppData>().invoke_show(screen);
                }),
                action,
            ];
            shots.push(share(steps, format!("{name}-{label}.png")));
        }
    }
    // a change on the PC arrives with the refresh button
    let count = Rc::new(Cell::new(0));
    let before = count.clone();
    let delete: Step = Box::new(move |phone| {
        before.set(phone.window.global::<TxData>().get_table().rows.row_count());
        let id = newest_trade(&pc.window);
        pc.window.global::<TxData>().invoke_remove(id);
        pc.window.global::<AppData>().invoke_confirm_delete();
        let error = pc.window.global::<AppData>().get_error();
        check("deleted on the PC", error.is_empty());
        phone.window.global::<AppData>().invoke_refresh_prices();
    });
    shots.push(share(vec![delete], "gewijzigd-licht.png".into()));
    shots.push(share(
        vec![step(move |w| {
            let now = w.global::<TxData>().get_table().rows.row_count();
            check("the change arrived", now + 1 == count.get());
        })],
        "gewijzigd-licht.png".into(),
    ));
    Ok(shots)
}

fn open(database: &Path, (width, height): (u32, u32)) -> Result<Rc<App>, Box<dyn Error>> {
    let app = App::open(database)?;
    app.window
        .window()
        .set_size(PhysicalSize::new(width, height));
    app.window.show()?;
    Ok(Rc::new(app))
}

fn finish(scratch: &Path) -> Result<(), Box<dyn Error>> {
    std::fs::remove_dir_all(scratch)?;
    if FAILED.load(Ordering::Relaxed) {
        return Err("the screenshot run had failures".into());
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(std::env::args_os().nth(1).ok_or("output directory?")?);
    let number = |n, default| std::env::args().nth(n).map_or(Ok(default), |v| v.parse());
    let size = (number(2, 1400)?, number(3, 1100)?);
    std::fs::create_dir_all(&out)?;
    let scratch = std::env::temp_dir().join(format!("meritax-shots-{}", std::process::id()));
    std::fs::create_dir_all(&scratch)?;
    let database = scratch.join("demo.db");
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/demo.json");

    if let Some(shared) = std::env::var_os("MERITAX_SHARED") {
        run(phone_shots(
            &out,
            &scratch,
            &sample,
            Path::new(&shared),
            size,
        )?)?;
        return finish(&scratch);
    }

    let app = open(&database, size)?;
    let empty = open(&scratch.join("empty.db"), size)?;

    let mut shots: Vec<Shot> = Vec::new();
    let mut add = |app: &Rc<App>, name: &str, scheme: &str, steps: Vec<Step>| {
        let file = out.join(format!("{name}-{scheme}.png"));
        shots.push(Shot {
            file: file.display().to_string(),
            app: app.clone(),
            steps,
        });
    };
    let scheme = |dark: bool| step(move |w| w.invoke_set_scheme(dark));
    add(&app, "eerste-start", "licht", vec![scheme(false)]);
    add(&app, "eerste-start", "donker", vec![scheme(true)]);
    let open_start = || step(|w| w.global::<StartData>().set_open(true));
    add(
        &empty,
        "leeg-beginnen",
        "donker",
        vec![scheme(true), open_start()],
    );
    add(&empty, "leeg-beginnen", "licht", vec![scheme(false)]);
    add(
        &empty,
        "leeg-etf",
        "licht",
        vec![step(start_and_add_etf), step(add_joint_account)],
    );
    add(
        &empty,
        "leeg-portefeuille",
        "licht",
        vec![step(buy_and_price)],
    );
    add(&empty, "leeg-jaareinde", "licht", vec![step(plan_year_end)]);
    let import: Step = Box::new(move |app| app.import(&sample));
    add(&app, "import", "donker", vec![import]);
    add(&app, "import", "licht", vec![scheme(false)]);
    // the sale goes in through the store, as another program would write it
    let db = database.clone();
    let sale: Step = Box::new(move |app| {
        if let Err(e) = add_demo_sale(&db).and_then(|()| add_demo_metals(&db)) {
            eprintln!("demo sale: {e}");
            FAILED.store(true, Ordering::Relaxed);
        }
        app.reload();
    });
    // the reported split waits for its answer first
    let dark: Vec<Step> = vec![sale, scheme(true), step(|w| show(w, 0))];
    add(&app, "splitsing-vraag", "donker", dark);
    add(&app, "splitsing-vraag", "licht", vec![scheme(false)]);
    let mut first = Some(step(answer_split));
    for (dark, label) in [(false, "licht"), (true, "donker")] {
        for (name, mut steps) in screens() {
            steps.insert(0, scheme(dark));
            if !name.starts_with("beheer") {
                steps.insert(0, step(move |w| resize(w, size.1)));
            }
            if let Some(answer) = first.take() {
                steps.insert(0, answer);
            }
            add(&app, name, label, steps);
        }
    }
    let bank_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/bank-demo.csv");
    let open_file = move |app: &App| {
        show(&app.window, 1);
        resize(&app.window, size.1.max(1300));
        app.open_bank_file(&bank_file);
    };
    let light: Vec<Step> = vec![scheme(false), Box::new(open_file.clone())];
    add(&app, "bankbestand", "licht", light);
    let chosen = || step(choose_new_etf);
    add(&app, "bankbestand-etf", "licht", vec![chosen()]);
    let dark: Vec<Step> = vec![scheme(true), Box::new(open_file.clone()), chosen()];
    add(&app, "bankbestand-etf", "donker", dark);
    let done = || step(import_bank_file);
    add(&app, "bankbestand-klaar", "donker", vec![done()]);
    // the same file again has nothing new
    let again: Vec<Step> = vec![
        scheme(false),
        Box::new(open_file),
        step(|w| {
            let bank = w.global::<BankData>();
            bank.set_account(1);
            bank.invoke_account_chosen();
            let dates = bank.get_columns().row_data(3);
            let dates = dates.and_then(|row| row.items.row_data(3));
            check("columns remembered", dates.is_some_and(|d| d.index == 1));
            check("nothing twice", !bank.get_can_import());
        }),
    ];
    add(&app, "bankbestand-opnieuw", "licht", again);
    run(shots)?;
    finish(&scratch)
}
