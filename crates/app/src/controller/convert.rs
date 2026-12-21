//! From the view's plain structs to Slint's.

use std::collections::HashSet;

use slint::{Model, ModelRc, SharedString, VecModel};

use crate::view::{Cell, Column, Row, Sort, Table, Tone, portfolio::Kpi};
use crate::{CellData, ColumnData, DetailRow, KpiData, TableData, TableRow};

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
        stretch: column.stretch,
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
