//! 自包含的 HTML 報告:單一檔案、無外部資源、無 JavaScript;縮圖以 data URI 內嵌。
//! 版面含列印用 CSS,之後 PDF 直接由這份 HTML 轉出。

use std::fmt::Write;

use super::fields::{status_label, Cell};
use super::timefmt::{fmt_datetime, fmt_duration};
use super::{CellKind, Column, ReportData, Section};

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// 單元格的顯示文字 (HTML 與其他輸出格式共用)。
pub fn cell_text(cell: &Cell, col: &Column, utc_offset_min: i32) -> String {
    match cell {
        Cell::Empty | Cell::Image(_) => String::new(),
        Cell::Text(s) => s.clone(),
        Cell::Num(n) => format!("{:.*}", col.decimals as usize, n),
        Cell::Time(t) => fmt_datetime(*t, utc_offset_min),
        Cell::Duration(d) => fmt_duration(*d),
    }
}

const CSS: &str = "\
body{font:14px/1.5 'Segoe UI','Microsoft JhengHei',sans-serif;color:#1f2933;max-width:1100px;margin:2rem auto;padding:0 1rem}\
h1{margin:0 0 .25rem}h2{margin:2rem 0 .75rem;border-bottom:2px solid #e4e7eb;padding-bottom:.25rem}\
.meta{color:#52606d;margin-bottom:1rem}.notes{background:#f5f7fa;border-left:4px solid #7b8794;padding:.5rem 1rem;margin:1rem 0}\
.cards{display:flex;flex-wrap:wrap;gap:.75rem}.card{flex:1 1 150px;border:1px solid #e4e7eb;border-radius:8px;padding:.6rem .9rem}\
.card b{display:block;font-size:1.5rem}.card span{color:#52606d;font-size:.85rem}\
table{border-collapse:collapse;width:100%}th,td{border:1px solid #e4e7eb;padding:.3rem .5rem;text-align:left;vertical-align:top}\
th{background:#f5f7fa}tr:nth-child(even) td{background:#fafbfc}td.num,td.dur{text-align:right;white-space:nowrap}td.time{white-space:nowrap}\
.bar{display:flex;align-items:center;gap:.5rem;margin:.2rem 0}.bar i{display:block;height:14px;background:#3e7cb1;border-radius:3px}\
.bar.completed i{background:#2f9e44}.bar.cancelled i{background:#e8590c}.bar.error i,.bar.klippy_shutdown i,.bar.interrupted i{background:#c92a2a}\
td.img{width:60px;padding:2px;text-align:center}td.img img{width:56px;height:auto;display:block;margin:0 auto}\
table.mat{width:auto;min-width:420px}table.mat tfoot td{font-weight:700;background:#f5f7fa}.foot{color:#52606d;font-size:.8rem;margin:.3rem 0 0}h3{margin:1.5rem 0 .5rem}\
@media print{body{margin:0;max-width:none}h2,h3{break-after:avoid}tr{break-inside:avoid}thead{display:table-header-group}}";

/// 時間範圍的顯示文字。內部的 `to` 是「不含」的上界,顯示時減 1 秒,
/// 讓使用者選到 6/30 的報告顯示為 `… ～ 2026-06-30 23:59` 而不是 7/1。
pub fn range_text(d: &ReportData) -> String {
    let off = d.utc_offset_minutes;
    match (d.from, d.to) {
        (None, None) => "全部期間".to_string(),
        (f, t) => format!(
            "{} ～ {}",
            f.map_or("最早".into(), |x| fmt_datetime(x, off)),
            t.map_or("最新".into(), |x| fmt_datetime(x - 1.0, off))
        ),
    }
}

pub fn render_html(d: &ReportData) -> String {
    let off = d.utc_offset_minutes;
    let mut h = String::new();
    // 欄位多的明細表用橫向 A4 列印,比較不會被擠壓
    let page = if d.columns.len() > 6 && d.sections.contains(&Section::JobsTable) {
        "@page{size:A4 landscape;margin:10mm}@media print{table{font-size:11px}}"
    } else {
        "@page{size:A4;margin:12mm}"
    };
    let _ = write!(
        h,
        "<!DOCTYPE html>\n<html lang=\"zh-Hant\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{t}</title><style>{CSS}{page}</style></head><body>\n<h1>{t}</h1>\n",
        t = escape(&d.title)
    );

    let range = range_text(d);
    let devices = if d.devices.is_empty() { "無".to_string() } else { d.devices.join("、") };
    let _ = write!(
        h,
        "<div class=\"meta\">資料來源設備:{} ｜ 時間範圍:{} ｜ 產生時間:{}</div>\n",
        escape(&devices),
        escape(&range),
        fmt_datetime(d.generated_at, off)
    );

    if !d.notes.trim().is_empty() {
        let _ = write!(h, "<div class=\"notes\">{}</div>\n", escape(d.notes.trim()).replace('\n', "<br>"));
    }

    for s in &d.sections {
        match s {
            Section::Summary => summary(&mut h, d),
            Section::StatusBreakdown => status_breakdown(&mut h, d),
            // 縮圖已改為明細表的一欄 (build_report 會把舊的章節轉成欄位)
            Section::Thumbnails => {}
            Section::JobsTable => jobs_table(&mut h, d),
        }
    }
    h.push_str("</body></html>\n");
    h
}

fn summary(h: &mut String, d: &ReportData) {
    let s = &d.summary;
    let rate = s.success_rate.map_or("—".to_string(), |r| format!("{:.1}%", r * 100.0));
    let card = |v: String, label: &str| format!("<div class=\"card\"><b>{}</b><span>{}</span></div>", escape(&v), label);
    h.push_str("<h2>摘要</h2>\n<div class=\"cards\">");
    h.push_str(&card(s.jobs.to_string(), "列印工作數"));
    h.push_str(&card(rate, "成功率 (完成 ÷ 已結束)"));
    h.push_str(&card(fmt_duration(s.total_print_secs), "總列印時間"));
    h.push_str(&card(format!("{:.1} m", s.total_filament_m), "總耗材用量"));
    h.push_str("</div>\n");
}

fn status_breakdown(h: &mut String, d: &ReportData) {
    h.push_str("<h2>狀態分布</h2>\n");
    let max = d.summary.by_status.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1);
    for (status, n) in &d.summary.by_status {
        let w = (*n as f64 / max as f64 * 300.0).round().max(2.0);
        let _ = write!(
            h,
            "<div class=\"bar {c}\"><span style=\"width:9em\">{s}</span><i style=\"width:{w}px\"></i><span>{n}</span></div>\n",
            c = escape(status).replace(' ', "_"),
            s = escape(status_label(status)),
        );
    }
    if d.summary.by_status.is_empty() {
        h.push_str("<p>沒有符合條件的紀錄。</p>\n");
    }
}

fn jobs_table(h: &mut String, d: &ReportData) {
    h.push_str("<h2>列印明細</h2>\n");
    if d.rows.is_empty() {
        h.push_str("<p>沒有符合條件的紀錄。</p>\n");
        return;
    }
    h.push_str("<table><thead><tr>");
    for c in &d.columns {
        let _ = write!(h, "<th>{}</th>", escape(c.label));
    }
    h.push_str("</tr></thead><tbody>\n");
    for row in &d.rows {
        h.push_str("<tr>");
        for (cell, col) in row.iter().zip(&d.columns) {
            let class = match col.kind {
                CellKind::Number => "num",
                CellKind::Duration => "dur",
                CellKind::Time => "time",
                CellKind::Text => "",
                CellKind::Image => "img",
            };
            if let Cell::Image(i) = cell {
                if let Some(t) = d.thumbnails.get(*i) {
                    let _ = write!(h, "<td class=\"img\"><img alt=\"\" src=\"data:{};base64,{}\"></td>", t.mime, base64(&t.bytes));
                    continue;
                }
            }
            let _ = write!(
                h,
                "<td class=\"{class}\">{}</td>",
                escape(&cell_text(cell, col, d.utc_offset_minutes))
            );
        }
        h.push_str("</tr>\n");
    }
    h.push_str("</tbody></table>\n");
    materials(h, d);
}

/// 明細下方的「材料消耗統計」:依材料種類加總長度與重量。
fn materials(h: &mut String, d: &ReportData) {
    if d.materials.is_empty() {
        return;
    }
    h.push_str("<h3>材料消耗統計</h3>\n<table class=\"mat\"><thead><tr><th>材料</th><th>工作數</th><th>用量 (m)</th><th>重量 (g)</th></tr></thead><tbody>\n");
    for m in &d.materials {
        let _ = write!(
            h,
            "<tr><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{:.1}</td><td class=\"num\">{:.1}</td></tr>\n",
            escape(&m.name), m.jobs, m.length_m, m.weight_g
        );
    }
    let t = super::MaterialTotal::sum(&d.materials);
    let _ = write!(
        h,
        "</tbody><tfoot><tr><td>總計</td><td class=\"num\">{}</td><td class=\"num\">{:.1}</td><td class=\"num\">{:.1}</td></tr></tfoot></table>\n\
         <p class=\"foot\">用量取自列印紀錄的實際進料長度;重量為切片軟體對整份檔案的估算值 (取消或失敗的工作可能高估),缺資料者以 0 計。</p>\n",
        t.jobs, t.length_m, t.weight_g
    );
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{MaterialTotal, Summary, Thumb};

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    fn data() -> ReportData {
        ReportData {
            title: "月報 <script>alert(1)</script>".into(),
            notes: "第一行 & 第二行\n<b>粗體</b>".into(),
            generated_at: 1_700_000_000.0,
            utc_offset_minutes: 480,
            from: None,
            to: None,
            devices: vec!["客戶A".into()],
            sections: vec![Section::Summary, Section::StatusBreakdown, Section::JobsTable],
            columns: vec![
                Column { key: "thumbnail", label: "縮圖", kind: CellKind::Image, decimals: 0 },
                Column { key: "filename", label: "檔名", kind: CellKind::Text, decimals: 0 },
                Column { key: "filament_used_m", label: "耗材用量 (m)", kind: CellKind::Number, decimals: 1 },
                Column { key: "start_time", label: "開始時間", kind: CellKind::Time, decimals: 0 },
            ],
            rows: vec![vec![Cell::Image(0), Cell::Text("<img onerror=x>.gcode".into()), Cell::Num(12.345), Cell::Time(1_700_000_000.0)]],
            summary: Summary {
                jobs: 1, completed: 1, finished: 1, success_rate: Some(1.0),
                by_status: vec![("completed".into(), 1)], ..Default::default()
            },
            thumbnails: vec![Thumb { label: "客戶A · x\"y".into(), mime: "image/png", bytes: b"foo".to_vec() }],
            materials: vec![
                MaterialTotal { name: "PLA <b>".into(), jobs: 2, length_m: 5.0, weight_g: 15.5 },
                MaterialTotal { name: "PETG".into(), jobs: 1, length_m: 10.0, weight_g: 30.0 },
            ],
        }
    }

    #[test]
    fn output_is_escaped_and_script_free() {
        let html = render_html(&data());
        assert!(!html.contains("<script"), "不應出現可執行的 script 標籤");
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("&lt;img onerror=x&gt;.gcode"));
        assert!(html.contains("第一行 &amp; 第二行<br>&lt;b&gt;粗體&lt;/b&gt;"));
        assert!(html.contains("PLA &lt;b&gt;")); // 材料名稱也要跳脫
    }

    #[test]
    fn range_shows_inclusive_end() {
        let mut d = data();
        assert_eq!(range_text(&d), "全部期間");
        // 本地 2026-06-01 ~ 06-30 (含):內部 to 為 07-01 00:00 (不含),顯示應是 06-30 23:59
        d.utc_offset_minutes = 0;
        d.from = Some(1_780_272_000.0); // 2026-06-01 00:00 UTC
        d.to = Some(1_782_864_000.0); // 2026-07-01 00:00 UTC
        assert_eq!(range_text(&d), "2026-06-01 00:00 ～ 2026-06-30 23:59");
    }

    #[test]
    fn contains_formatted_values_and_embedded_thumbnail() {
        let html = render_html(&data());
        assert!(html.contains(">12.3<")); // 1 位小數
        assert!(html.contains("2023-11-15 06:13")); // +480 分鐘
        assert!(html.contains("data:image/png;base64,Zm9v"));
        // 縮圖在明細列內 (同一個 <tr>),不是獨立圖庫
        let tr = html.split("<tbody>").nth(1).unwrap().split("</tr>").next().unwrap();
        assert!(tr.contains("<td class=\"img\"><img"));
        // 材料消耗統計:各材料 + 總計 (17.5 / 45.5 的加總)
        assert!(html.contains("材料消耗統計"));
        assert!(html.contains(">15.0<") && html.contains(">45.5<") && html.contains(">3<"));
        assert!(html.contains("100.0%"));
        assert!(html.contains("資料來源設備:客戶A"));
    }
}
