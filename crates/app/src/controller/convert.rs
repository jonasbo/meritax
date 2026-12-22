//! From the view's plain structs to Slint's.

use std::collections::HashSet;

use slint::{Model, ModelRc, SharedString, VecModel};

use crate::format;
use crate::view::charts::{Allowance, Growth, Month, Tick, ring};
use crate::view::mix::{Choice, Line};
use crate::view::portfolio::{Kpi, Region};
use crate::view::{Cell, Column, Row, Sort, Table, Tone};
use crate::{
    AllowanceData, CellData, ChartPoint, ChartTick, ColumnData, DetailRow, GrowthChart, KpiData,
    MixEtf, MixLine, MonthBar, RegionBar, TableData, TableRow,
};
use rust_decimal::Decimal;

pub fn model<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from_iter(items))
}

pub fn strings(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    model(items.into_iter().map(SharedString::from))
}

fn tone(tone: Tone) -> i32 {
    match tone {
        Tone::Normal => 0,
        Tone::Positive => 1,
        Tone::Negative => 2,
        Tone::Muted => 3,
        Tone::Accent => 4,
    }
}

fn cell(cell: &Cell) -> CellData {
    CellData {
        text: cell.text.as_str().into(),
        sub: cell.sub.as_str().into(),
        tone: tone(cell.tone),
        sub_tone: tone(cell.sub_tone),
        chip: cell.chip,
    }
}

fn cells(cells: &[Cell]) -> ModelRc<CellData> {
    model(cells.iter().map(cell))
}

fn column(column: &Column) -> ColumnData {
    ColumnData {
        title: column.title.into(),
        width: column.width,
        right: column.right,
        sortable: column.sortable,
    }
}

fn row(index: usize, row: &Row, expanded: bool) -> TableRow {
    TableRow {
        // trade ids are small; a row without one is never edited
        id: i32::try_from(row.key.0).unwrap_or(index as i32),
        cells: cells(&row.cells),
        details: model(row.details.iter().map(|d| DetailRow { cells: cells(d) })),
        detail_note: row.detail_note.as_str().into(),
        expanded,
        editable: row.editable,
        action: row.action.into(),
    }
}

/// Columns already on screen are kept, so that a focused header survives sorting.
fn columns(new: &[Column], old: &ModelRc<ColumnData>) -> ModelRc<ColumnData> {
    let new: Vec<ColumnData> = new.iter().map(column).collect();
    if old.iter().eq(new.iter().cloned()) {
        old.clone()
    } else {
        model(new)
    }
}

pub fn table(
    table: &Table,
    sort: Option<Sort>,
    open: &HashSet<(i64, i64)>,
    old: &TableData,
) -> TableData {
    let width = |columns: &[Column]| columns.iter().map(|c| c.width).sum();
    TableData {
        columns: columns(&table.columns, &old.columns),
        rows: model(
            table
                .rows
                .iter()
                .enumerate()
                .map(|(i, r)| row(i, r, open.contains(&r.key))),
        ),
        totals: cells(&table.totals),
        detail_columns: columns(&table.detail_columns, &old.detail_columns),
        columns_width: width(&table.columns),
        detail_width: width(&table.detail_columns),
        sort_column: sort.map_or(-1, |s| s.column as i32),
        ascending: sort.is_some_and(|s| s.ascending),
    }
}

pub fn kpis(kpis: &[Kpi]) -> ModelRc<KpiData> {
    model(kpis.iter().map(|k| KpiData {
        label: k.label.into(),
        value: k.value.as_str().into(),
        sub: k.sub.as_str().into(),
        tone: tone(k.tone),
    }))
}

fn ticks(ticks: &[Tick]) -> ModelRc<ChartTick> {
    model(ticks.iter().map(|t| ChartTick {
        at: t.at,
        label: t.label.as_str().into(),
    }))
}

pub fn growth(chart: &Growth) -> GrowthChart {
    GrowthChart {
        points: model(chart.points.iter().map(|p| ChartPoint {
            y: p.y,
            title: p.title.as_str().into(),
            value: p.value.as_str().into(),
            invested: p.invested.as_str().into(),
            gain: p.gain.as_str().into(),
            tone: tone(p.tone),
        })),
        line: chart.line.as_str().into(),
        estimated: chart.estimated.as_str().into(),
        area: chart.area.as_str().into(),
        invested: chart.invested.as_str().into(),
        y_ticks: ticks(&chart.y_ticks),
        x_ticks: ticks(&chart.x_ticks),
        gain: chart.gain.as_str().into(),
        percent: chart.percent.as_str().into(),
        tone: tone(chart.tone),
        since: chart.since.as_str().into(),
    }
}

pub fn months(months: &[Month]) -> ModelRc<MonthBar> {
    model(months.iter().map(|m| MonthBar {
        label: m.label.as_str().into(),
        title: m.title.as_str().into(),
        value: m.value.as_str().into(),
        height: m.height,
        tone: tone(m.tone),
        estimated: m.estimated,
    }))
}

/// Regions or countries, each with its slice of a ring.
pub fn regions(regions: &[Region]) -> ModelRc<RegionBar> {
    model(
        regions
            .iter()
            .zip(ring(regions))
            .map(|(r, slice)| RegionBar {
                name: r.name.as_str().into(),
                fraction: f32::try_from(r.pct / Decimal::ONE_HUNDRED).unwrap_or_default(),
                percent: format::percent(r.pct, 1).into(),
                value: format!("€ {}", format::number(r.value, 0, 0)).into(),
                slice: slice.path.into(),
                from: slice.from,
                to: slice.to,
            }),
    )
}

pub fn allowances(allowances: &[Allowance]) -> ModelRc<AllowanceData> {
    model(allowances.iter().map(|a| AllowanceData {
        name: a.name.as_str().into(),
        used: a.used,
        room: a.room.as_str().into(),
        note: a.note.as_str().into(),
        tone: tone(a.tone),
    }))
}

pub fn mix_lines(lines: &[Line]) -> ModelRc<MixLine> {
    model(lines.iter().map(|l| MixLine {
        name: l.name.as_str().into(),
        value: l.value.as_str().into(),
        now: l.now.as_str().into(),
        bar: l.bar,
        target_at: l.target_at,
        difference: l.difference.as_str().into(),
        tone: tone(l.tone),
        after: l.after.as_str().into(),
    }))
}

pub fn mix_etfs(choices: &[Choice]) -> ModelRc<MixEtf> {
    model(choices.iter().map(|c| MixEtf {
        id: i32::try_from(c.id).unwrap_or_default(),
        name: c.name.as_str().into(),
        split: c.split.as_str().into(),
        used: c.used,
    }))
}

/// Opens or closes a row in place and remembers it.
pub fn toggle(data: &TableData, index: usize, keys: &[(i64, i64)], open: &mut HashSet<(i64, i64)>) {
    let (Some(key), Some(mut row)) = (keys.get(index), data.rows.row_data(index)) else {
        return;
    };
    row.expanded = !row.expanded;
    if row.expanded {
        open.insert(*key);
    } else {
        open.remove(key);
    }
    data.rows.set_row_data(index, row);
}
