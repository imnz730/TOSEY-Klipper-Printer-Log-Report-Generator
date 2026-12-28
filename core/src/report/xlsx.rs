//! Excel (.xlsx) 輸出,LibreOffice Calc 與 Excel 皆可開啟編輯。
//!
//! 資料以「真正的型別」寫入 (數字、日期時間、時間長度),不是文字,
//! 所以使用者可直接排序、篩選、套公式、畫圖。明細表附自動篩選、凍結標題列,
//! 以及用 SUBTOTAL 的合計列 (篩選後會跟著變)。

use rust_xlsxwriter::{Chart, ChartType, Format, FormatBorder, Formula, Image, Workbook, Worksheet};

use super::fields::Cell;
use super::html::cell_text;
use super::timefmt::fmt_datetime;
use super::{CellKind, ReportData, Section};
use crate::error::Result;

const SUMMARY_SHEET: &str = "摘要";
const TABLE_SHEET: &str = "明細";
const THUMB_SHEET: &str = "縮圖";

/// Excel 的日期序號 (1900 系統):Unix 秒 + 時區位移。
fn excel_datetime(unix: f64, offset_min: i32) -> f64 {
    unix / 86_400.0 + 25_569.0 + offset_min as f64 / 1_440.0
}

/// CJK 字元在試算表中約佔兩倍寬。
fn display_width(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

fn num_format(decimals: u8) -> String {
    match decimals {
        0 => "0".into(),
        n => format!("0.{}", "0".repeat(n as usize)),
    }
}

pub fn render_xlsx(d: &ReportData) -> Result<Vec<u8>> {
    let mut wb = Workbook::new();
    let off = d.utc_offset_minutes;

    let title_fmt = Format::new().set_bold().set_font_size(16);
    let bold = Format::new().set_bold();
    let wrap = Format::new().set_text_wrap();

    // ── 摘要 ──
    {
        let ws = wb.add_worksheet();
        ws.set_name(SUMMARY_SHEET)?;
        ws.set_column_width(0, 24)?;
        ws.set_column_width(1, 40)?;
        ws.write_string_with_format(0, 0, &d.title, &title_fmt)?;

        let range = super::html::range_text(d);
        let devices = if d.devices.is_empty() { "無".to_string() } else { d.devices.join("、") };
        let mut row = 2u32;
        for (k, v) in [
            ("資料來源設備", devices),
            ("時間範圍", range),
            ("產生時間", fmt_datetime(d.generated_at, off)),
        ] {
            ws.write_string_with_format(row, 0, k, &bold)?;
            ws.write_string(row, 1, &v)?;
            row += 1;
        }
        if !d.notes.trim().is_empty() {
            ws.write_string_with_format(row, 0, "說明", &bold)?;
            ws.write_string_with_format(row, 1, d.notes.trim(), &wrap)?;
            row += 1;
        }
        row += 1;

        if d.sections.contains(&Section::Summary) {
            let s = &d.summary;
            ws.write_string_with_format(row, 0, "摘要", &title_fmt)?;
            row += 1;
            let int = Format::new().set_num_format("0");
            let pct = Format::new().set_num_format("0.0%");
            let dur = Format::new().set_num_format("[h]:mm");
            let m1 = Format::new().set_num_format("0.0");
            ws.write_string(row, 0, "列印工作數")?;
            ws.write_number_with_format(row, 1, s.jobs as f64, &int)?;
            ws.write_string(row + 1, 0, "成功率 (完成 ÷ 已結束)")?;
            match s.success_rate {
                Some(r) => ws.write_number_with_format(row + 1, 1, r, &pct)?,
                None => ws.write_string(row + 1, 1, "—")?,
            };
            ws.write_string(row + 2, 0, "總列印時間 (時:分)")?;
            ws.write_number_with_format(row + 2, 1, s.total_print_secs / 86_400.0, &dur)?;
            ws.write_string(row + 3, 0, "總耗材用量 (m)")?;
            ws.write_number_with_format(row + 3, 1, s.total_filament_m, &m1)?;
            row += 5;
        }

        if d.sections.contains(&Section::StatusBreakdown) && !d.summary.by_status.is_empty() {
            ws.write_string_with_format(row, 0, "狀態分布", &title_fmt)?;
            row += 1;
            ws.write_string_with_format(row, 0, "狀態", &bold)?;
            ws.write_string_with_format(row, 1, "筆數", &bold)?;
            let first = row + 1;
            for (i, (status, n)) in d.summary.by_status.iter().enumerate() {
                ws.write_string(first + i as u32, 0, status)?;
                ws.write_number(first + i as u32, 1, *n as f64)?;
            }
            let last = first + d.summary.by_status.len() as u32 - 1;
            let mut chart = Chart::new(ChartType::Bar);
            chart
                .add_series()
                .set_categories((SUMMARY_SHEET, first, 0, last, 0))
                .set_values((SUMMARY_SHEET, first, 1, last, 1));
            chart.title().set_name("狀態分布");
            chart.legend().set_hidden();
            ws.insert_chart(first - 1, 3, &chart)?;
        }
    }

    // ── 明細 ──
    if d.sections.contains(&Section::JobsTable) {
        let ws = wb.add_worksheet();
        ws.set_name(TABLE_SHEET)?;
        write_table(ws, d)?;
    }

    // ── 縮圖 ──
    if d.sections.contains(&Section::Thumbnails) && !d.thumbnails.is_empty() {
        let ws = wb.add_worksheet();
        ws.set_name(THUMB_SHEET)?;
        ws.set_column_width(0, 48)?;
        ws.set_column_width(1, 24)?;
        let mut row = 0u32;
        for t in &d.thumbnails {
            // 圖檔毀損時略過該張,不讓整份報告失敗
            let Ok(img) = Image::new_from_buffer(&t.bytes) else { continue };
            let scale = (80.0 / img.height().max(1.0)).min(1.0);
            let img = img.set_scale_width(scale).set_scale_height(scale);
            ws.write_string_with_format(row, 0, &t.label, &wrap)?;
            ws.set_row_height_pixels(row, 84)?;
            ws.insert_image(row, 1, &img)?;
            row += 1;
        }
    }

    Ok(wb.save_to_buffer()?)
}

fn write_table(ws: &mut Worksheet, d: &ReportData) -> Result<()> {
    let off = d.utc_offset_minutes;
    let hdr = Format::new()
        .set_bold()
        .set_background_color(0xE4E7EB)
        .set_border(FormatBorder::Thin);

    let col_fmts: Vec<Format> = d
        .columns
        .iter()
        .map(|c| match c.kind {
            CellKind::Text => Format::new(),
            CellKind::Number => Format::new().set_num_format(num_format(c.decimals)),
            CellKind::Time => Format::new().set_num_format("yyyy-mm-dd hh:mm"),
            CellKind::Duration => Format::new().set_num_format("[h]:mm"),
        })
        .collect();

    let mut widths: Vec<usize> = d.columns.iter().map(|c| display_width(c.label) + 2).collect();
    for (ci, c) in d.columns.iter().enumerate() {
        ws.write_string_with_format(0, ci as u16, c.label, &hdr)?;
    }

    // 合計列用的累計 (與 SUBTOTAL 公式的快取值一致)
    let mut sums = vec![0.0f64; d.columns.len()];
    for (ri, row) in d.rows.iter().enumerate() {
        let r = ri as u32 + 1;
        for (ci, (cell, col)) in row.iter().zip(&d.columns).enumerate() {
            let c = ci as u16;
            match cell {
                Cell::Empty => {}
                Cell::Text(s) => {
                    ws.write_string(r, c, s)?;
                }
                Cell::Num(n) => {
                    ws.write_number_with_format(r, c, *n, &col_fmts[ci])?;
                    sums[ci] += n;
                }
                Cell::Time(t) => {
                    ws.write_number_with_format(r, c, excel_datetime(*t, off), &col_fmts[ci])?;
                }
                Cell::Duration(s) => {
                    ws.write_number_with_format(r, c, s / 86_400.0, &col_fmts[ci])?;
                    sums[ci] += s / 86_400.0;
                }
            }
            widths[ci] = widths[ci].max(display_width(&cell_text(cell, col, off)) + 2);
        }
    }

    for (ci, w) in widths.iter().enumerate() {
        ws.set_column_width(ci as u16, (*w).clamp(8, 60) as f64)?;
    }

    let n = d.rows.len() as u32;
    if n > 0 {
        ws.autofilter(0, 0, n, d.columns.len() as u16 - 1)?;
        // 合計列:SUBTOTAL(109) 會略過被篩選掉的列
        let total_row = n + 2;
        let total_fmt = Format::new().set_bold().set_border_top(FormatBorder::Thin);
        ws.write_string_with_format(total_row, 0, "合計 (依篩選結果)", &total_fmt)?;
        for (ci, col) in d.columns.iter().enumerate().skip(1) {
            if super::fields::is_summable(col.key) {
                let letter = col_letter(ci);
                let f = Formula::new(format!("=SUBTOTAL(109,{letter}2:{letter}{})", n + 1))
                    .set_result(sums[ci].to_string());
                let fmt = col_fmts[ci].clone().set_bold().set_border_top(FormatBorder::Thin);
                ws.write_formula_with_format(total_row, ci as u16, f, &fmt)?;
            }
        }
    }
    ws.set_freeze_panes(1, 0)?;
    Ok(())
}

/// 0 → A, 25 → Z, 26 → AA。
fn col_letter(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 {
            return s;
        }
        i = i / 26 - 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_letters_and_serials() {
        assert_eq!(col_letter(0), "A");
        assert_eq!(col_letter(25), "Z");
        assert_eq!(col_letter(26), "AA");
        assert_eq!(col_letter(701), "ZZ");
        assert_eq!(col_letter(702), "AAA");
        // 1970-01-01 00:00 UTC = 25569;台灣 +8h = +1/3 天
        assert_eq!(excel_datetime(0.0, 0), 25_569.0);
        assert!((excel_datetime(0.0, 480) - (25_569.0 + 1.0 / 3.0)).abs() < 1e-9);
        assert_eq!(display_width("ab中"), 4);
    }
}
