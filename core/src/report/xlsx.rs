//! Excel (.xlsx) 輸出,LibreOffice Calc 與 Excel 皆可開啟編輯。
//!
//! 資料以「真正的型別」寫入 (數字、日期時間、時間長度),不是文字,
//! 所以使用者可直接排序、篩選、套公式、畫圖。明細表附自動篩選、凍結標題列,
//! 以及用 SUBTOTAL 的合計列 (篩選後會跟著變)。

use rust_xlsxwriter::{Chart, ChartType, Format, FormatAlign, FormatBorder, Formula, Image, Workbook, Worksheet};

const ACCENT: u32 = 0x3A55D8;
const INK: u32 = 0x1B2430;
const MUTE: u32 = 0x5F6B7A;
const HEAD_BG: u32 = 0x243047;
const ZEBRA: u32 = 0xF8F9FC;
const RULE: u32 = 0xE3E8EF;

const THUMB_PX: f64 = 52.0;

use super::fields::{status_label, Cell};
use super::html::cell_text;
use super::timefmt::fmt_datetime;
use super::{CellKind, MaterialTotal, ReportData, Section};
use crate::error::Result;

const SUMMARY_SHEET: &str = "摘要";
const TABLE_SHEET: &str = "明細";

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

    let title_fmt = Format::new().set_bold().set_font_size(20).set_font_color(0x1E2A5A);
    let sec_fmt = Format::new().set_bold().set_font_size(13).set_font_color(ACCENT).set_border_bottom(FormatBorder::Medium).set_border_bottom_color(ACCENT);
    let bold = Format::new().set_bold().set_font_color(MUTE);
    let wrap = Format::new().set_text_wrap();

    // ── 摘要 ──
    {
        let ws = wb.add_worksheet();
        ws.set_name(SUMMARY_SHEET)?;
        ws.set_column_width(0, 26)?;
        ws.set_column_width(1, 34)?;
        ws.set_column_width(2, 14)?;
        ws.set_column_width(3, 14)?;
        ws.set_screen_gridlines(false);
        ws.set_tab_color(ACCENT);
        ws.set_print_fit_to_pages(1, 0);
        ws.set_row_height(0, 32)?;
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
            ws.write_string_with_format(row, 0, "摘要", &sec_fmt)?;
            ws.write_blank(row, 1, &sec_fmt)?;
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
            ws.write_string_with_format(row, 0, "狀態分布", &sec_fmt)?;
            ws.write_blank(row, 1, &sec_fmt)?;
            row += 1;
            ws.write_string_with_format(row, 0, "狀態", &bold)?;
            ws.write_string_with_format(row, 1, "筆數", &bold)?;
            let first = row + 1;
            for (i, (status, n)) in d.summary.by_status.iter().enumerate() {
                ws.write_string(first + i as u32, 0, status_label(status))?;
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
            ws.insert_chart(first - 1, 5, &chart)?;
            row = last + 3;
        }

        if d.sections.contains(&Section::Materials) && !d.materials.is_empty() {
            ws.write_string_with_format(row, 0, "材料消耗統計", &sec_fmt)?;
            write_materials(ws, row + 1, 0, &d.materials)?;
        }
    }

    // ── 明細 ──
    if d.sections.contains(&Section::JobsTable) {
        let ws = wb.add_worksheet();
        ws.set_name(TABLE_SHEET)?;
        write_table(ws, d)?;
    }

    Ok(wb.save_to_buffer()?)
}

fn write_table(ws: &mut Worksheet, d: &ReportData) -> Result<()> {
    let off = d.utc_offset_minutes;
    let hdr = Format::new()
        .set_bold()
        .set_font_color(0xFFFFFF)
        .set_background_color(HEAD_BG)
        .set_align(FormatAlign::VerticalCenter)
        .set_border_bottom(FormatBorder::Medium)
        .set_border_bottom_color(ACCENT);

    // 內文格式 (垂直置中、淡分隔線);偶數列另有斑馬紋底色
    let body = |f: Format, zebra: bool| {
        let f = f
            .set_align(FormatAlign::VerticalCenter)
            .set_font_color(INK)
            .set_border_bottom(FormatBorder::Thin)
            .set_border_bottom_color(RULE);
        if zebra { f.set_background_color(ZEBRA) } else { f }
    };
    let base_fmt = |c: &super::Column| match c.kind {
        CellKind::Text | CellKind::Image => Format::new(),
        CellKind::Number => Format::new().set_num_format(num_format(c.decimals)),
        CellKind::Time => Format::new().set_num_format("yyyy-mm-dd hh:mm"),
        CellKind::Duration => Format::new().set_num_format("[h]:mm"),
    };
    let col_fmts: Vec<Format> = d.columns.iter().map(|c| body(base_fmt(c), false)).collect();
    let col_fmts_z: Vec<Format> = d.columns.iter().map(|c| body(base_fmt(c), true)).collect();

    let mut widths: Vec<usize> = d.columns.iter().map(|c| display_width(c.label) + 2).collect();
    // 第一個非縮圖欄放「合計」標籤
    let label_col = d.columns.iter().position(|c| c.kind != CellKind::Image).unwrap_or(0);
    ws.set_row_height(0, 26)?;
    ws.set_tab_color(ACCENT);
    ws.set_landscape();
    ws.set_paper_size(9);
    ws.set_print_fit_to_pages(1, 0);
    ws.set_repeat_rows(0, 0)?;
    for (ci, c) in d.columns.iter().enumerate() {
        ws.write_string_with_format(0, ci as u16, c.label, &hdr)?;
    }

    // 合計列用的累計 (與 SUBTOTAL 公式的快取值一致)
    let mut sums = vec![0.0f64; d.columns.len()];
    for (ri, row) in d.rows.iter().enumerate() {
        let r = ri as u32 + 1;
        let fmts = if ri % 2 == 1 { &col_fmts_z } else { &col_fmts };
        for (ci, (cell, col)) in row.iter().zip(&d.columns).enumerate() {
            let c = ci as u16;
            match cell {
                Cell::Empty => {
                    ws.write_blank(r, c, &fmts[ci])?;
                }
                Cell::Text(s) => {
                    ws.write_string_with_format(r, c, s, &fmts[ci])?;
                }
                Cell::Num(n) => {
                    ws.write_number_with_format(r, c, *n, &fmts[ci])?;
                    sums[ci] += n;
                }
                Cell::Time(t) => {
                    ws.write_number_with_format(r, c, excel_datetime(*t, off), &fmts[ci])?;
                }
                Cell::Duration(s) => {
                    ws.write_number_with_format(r, c, s / 86_400.0, &fmts[ci])?;
                    sums[ci] += s / 86_400.0;
                }
                Cell::Image(i) => {
                    ws.write_blank(r, c, &fmts[ci])?;
                    // 圖檔毀損時略過該張,不讓整份報告失敗
                    if let Some(img) = d.thumbnails.get(*i).and_then(|t| Image::new_from_buffer(&t.bytes).ok()) {
                        let scale = (THUMB_PX / img.height().max(1.0)).min(1.0);
                        let img = img.set_scale_width(scale).set_scale_height(scale);
                        ws.set_row_height_pixels(r, (THUMB_PX + 4.0) as u32)?;
                        ws.insert_image_with_offset(r, c, &img, 2, 2)?;
                    }
                }
            }
            widths[ci] = widths[ci].max(display_width(&cell_text(cell, col, off)) + 2);
        }
    }

    for (ci, w) in widths.iter().enumerate() {
        let w = if d.columns[ci].kind == CellKind::Image { 9.0 } else { (*w).clamp(8, 60) as f64 };
        ws.set_column_width(ci as u16, w)?;
    }

    let n = d.rows.len() as u32;
    if n > 0 {
        ws.autofilter(0, 0, n, d.columns.len() as u16 - 1)?;
        // 合計列:SUBTOTAL(109) 會略過被篩選掉的列
        let total_row = n + 2;
        let total_fmt = Format::new().set_bold().set_background_color(0xEAEEFC).set_border_top(FormatBorder::Medium).set_border_top_color(ACCENT);
        ws.write_string_with_format(total_row, label_col as u16, "合計 (依篩選結果)", &total_fmt)?;
        for (ci, col) in d.columns.iter().enumerate() {
            if ci != label_col && super::fields::is_summable(col.key) {
                let letter = col_letter(ci);
                let f = Formula::new(format!("=SUBTOTAL(109,{letter}2:{letter}{})", n + 1))
                    .set_result(sums[ci].to_string());
                let fmt = base_fmt(col).set_bold().set_background_color(0xEAEEFC).set_border_top(FormatBorder::Medium).set_border_top_color(ACCENT);
                ws.write_formula_with_format(total_row, ci as u16, f, &fmt)?;
            }
        }
    }
    ws.set_freeze_panes(1, 0)?;

    // 材料消耗統計放在表格右側 (與表格篩選互不影響;數值為整份結果的加總)
    if d.sections.contains(&Section::Materials) && !d.materials.is_empty() {
        let col = d.columns.len() as u16 + 1;
        ws.write_string_with_format(0, col, "材料消耗統計", &Format::new().set_bold().set_font_size(13).set_font_color(ACCENT))?;
        write_materials(ws, 1, col, &d.materials)?;
        ws.set_column_width(col, 14)?;
        for i in 1..4 {
            ws.set_column_width(col + i, 11)?;
        }
    }
    Ok(())
}

/// 材料消耗統計表 (材料 / 工作數 / 用量 m / 重量 g) 加總計列;從 (row, col) 開始寫。
fn write_materials(ws: &mut Worksheet, row: u32, col: u16, list: &[MaterialTotal]) -> Result<()> {
    let hdr = Format::new().set_bold().set_font_color(0xFFFFFF).set_background_color(HEAD_BG).set_align(FormatAlign::VerticalCenter);
    let line = Format::new().set_border_bottom(FormatBorder::Thin).set_border_bottom_color(RULE);
    let m1 = line.clone().set_num_format("0.0");
    for (i, h) in ["材料", "工作數", "用量 (m)", "重量 (g)"].iter().enumerate() {
        ws.write_string_with_format(row, col + i as u16, *h, &hdr)?;
    }
    let mut r = row + 1;
    for m in list {
        ws.write_string_with_format(r, col, &m.name, &line.clone().set_bold())?;
        ws.write_number_with_format(r, col + 1, m.jobs as f64, &line)?;
        ws.write_number_with_format(r, col + 2, m.length_m, &m1)?;
        ws.write_number_with_format(r, col + 3, m.weight_g, &m1)?;
        r += 1;
    }
    let t = MaterialTotal::sum(list);
    let top = Format::new().set_bold().set_background_color(0xEAEEFC).set_border_top(FormatBorder::Medium).set_border_top_color(ACCENT);
    let topn = top.clone().set_num_format("0.0");
    ws.write_string_with_format(r, col, "總計", &top)?;
    ws.write_number_with_format(r, col + 1, t.jobs as f64, &top)?;
    ws.write_number_with_format(r, col + 2, t.length_m, &topn)?;
    ws.write_number_with_format(r, col + 3, t.weight_g, &topn)?;
    ws.write_string_with_format(r + 1, col, "重量為切片軟體估算值 (整份檔案),取消/失敗的工作可能高估", &Format::new().set_italic().set_font_color(MUTE))?;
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
