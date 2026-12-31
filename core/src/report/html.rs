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

const CSS: &str = r#"
:root{--ink:#1b2430;--mute:#5f6b7a;--line:#e3e8ef;--soft:#f5f7fb;--acc:#3a55d8;--acc2:#1e2a5a;--ok:#2b9a5b;--warn:#d9730d;--bad:#d1393b;--info:#2f7bd8}
*{box-sizing:border-box}
html{-webkit-print-color-adjust:exact;print-color-adjust:exact}
body{margin:0;background:#eef1f6;color:var(--ink);font:14px/1.55 'Segoe UI','Microsoft JhengHei UI','Microsoft JhengHei','PingFang TC','Noto Sans TC',sans-serif}
.page{max-width:1120px;margin:28px auto;background:#fff;border-radius:14px;box-shadow:0 6px 28px rgba(27,36,48,.12);overflow:hidden}
.hero{background:linear-gradient(135deg,var(--acc2),var(--acc));color:#fff;padding:30px 36px 26px}
.eyebrow{font-size:12px;letter-spacing:.16em;opacity:.75}
h1{margin:6px 0 20px;font-size:28px;line-height:1.25;font-weight:700;letter-spacing:.01em}
.meta{display:grid;grid-template-columns:repeat(auto-fit,minmax(210px,1fr));gap:14px 28px;margin:0}
.meta div{border-left:2px solid rgba(255,255,255,.35);padding-left:12px}
.meta dt{font-size:11.5px;opacity:.72;margin:0}
.meta dd{margin:2px 0 0;font-weight:600;font-size:14px}
main{padding:6px 36px 30px}
.notes{margin:22px 0 0;background:var(--soft);border:1px solid var(--line);border-left:4px solid var(--acc);border-radius:8px;padding:12px 16px;color:#2c3744}
section{margin-top:30px}
h2{display:flex;align-items:center;gap:10px;font-size:18px;margin:0 0 14px;font-weight:700}
h2::before{content:"";width:5px;height:20px;border-radius:3px;background:var(--acc)}
.empty{color:var(--mute)}
.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:14px}
.card{position:relative;border:1px solid var(--line);border-radius:12px;padding:14px 16px 13px 20px;background:linear-gradient(#fff,var(--soft));break-inside:avoid}
.card::before{content:"";position:absolute;left:0;top:14px;bottom:14px;width:4px;border-radius:0 3px 3px 0;background:var(--acc)}
.card.ok::before{background:var(--ok)}.card.warn::before{background:var(--warn)}
.card span{display:block;color:var(--mute);font-size:12.5px}
.card b{display:block;font-size:27px;line-height:1.25;font-variant-numeric:tabular-nums;letter-spacing:.01em}
.card small{display:block;color:var(--mute);font-size:12px;margin-top:1px}
.bars{border:1px solid var(--line);border-radius:12px;padding:10px 16px;break-inside:avoid}
.bar{display:grid;grid-template-columns:7.5em 1fr 3.2em 4em;align-items:center;gap:12px;padding:6px 0}
.bar+.bar{border-top:1px solid #eef1f5}
.bar .track{height:12px;border-radius:6px;background:#edf0f5;overflow:hidden}
.bar .track i{display:block;height:100%;border-radius:6px;background:var(--info)}
.bar.rnd i{background:#7c5cd6}.bar.completed i{background:var(--ok)}.bar.cancelled i{background:var(--warn)}
.bar.error i,.bar.klippy_shutdown i,.bar.klippy_disconnect i,.bar.interrupted i{background:var(--bad)}
.bar .n{text-align:right;font-weight:700;font-variant-numeric:tabular-nums}
.bar .pct{text-align:right;color:var(--mute);font-variant-numeric:tabular-nums}
.tw{border:1px solid var(--line);border-radius:12px;overflow:hidden}
table{border-collapse:collapse;width:100%}
th{background:#243047;color:#fff;font-weight:600;font-size:12.5px;text-align:left;padding:9px 10px;white-space:nowrap}
td{padding:7px 10px;border-top:1px solid #eef1f5;vertical-align:middle}
tbody tr:nth-child(even) td{background:#f8f9fc}
td.num,td.dur,th.num,th.dur{text-align:right;white-space:nowrap;font-variant-numeric:tabular-nums}
td.time{white-space:nowrap;color:#2c3744}
td.img{width:64px;padding:4px 6px;text-align:center}
td.img img{width:56px;height:auto;display:block;margin:0 auto;border-radius:6px;border:1px solid var(--line);background:#fff}
.pill{display:inline-block;padding:1px 10px;border-radius:999px;font-size:12px;font-weight:600;white-space:nowrap}
.pill.ok{background:#e3f5ea;color:#1d7a45}.pill.warn{background:#fdecd9;color:#a8570a}.pill.bad{background:#fbe3e3;color:#a82a2c}.pill.info{background:#e3eefb;color:#1f5fae}.pill.rnd{background:#ece6fb;color:#5a3fb0}
table.mat{width:100%}.tw.keep{break-inside:avoid}tfoot{display:table-row-group}
table.mat td.share{width:26%}
.sh{display:flex;align-items:center;gap:8px}
.sh i{display:block;height:8px;border-radius:4px;background:var(--acc);min-width:2px}
.sh span{color:var(--mute);font-size:12px;font-variant-numeric:tabular-nums;white-space:nowrap}
table.mat tfoot td{font-weight:700;background:#eaeefc;border-top:2px solid var(--acc)}
.foot{color:var(--mute);font-size:12px;margin:8px 2px 0}
footer{padding:14px 36px;border-top:1px solid var(--line);color:var(--mute);font-size:12px;display:flex;justify-content:space-between;gap:12px;background:var(--soft)}
@media print{body{background:#fff}.page{margin:0;border-radius:0;box-shadow:none;max-width:none}main{padding:6px 18px 18px}.hero{padding:22px 24px 20px}footer{padding:10px 24px}section{margin-top:22px}h2{break-after:avoid}tr{break-inside:avoid}thead{display:table-header-group}.tw{border-radius:0}}
"#;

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
        "@page{size:A4 landscape;margin:8mm}@media print{table{font-size:11px}th,td{padding:5px 7px}.card b{font-size:22px}}"
    } else {
        "@page{size:A4;margin:10mm}"
    };
    let _ = write!(
        h,
        "<!DOCTYPE html>\n<html lang=\"zh-Hant\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{t}</title><style>{CSS}{page}</style></head><body>\n<div class=\"page\">\n\
         <header class=\"hero\"><div class=\"eyebrow\">列印紀錄報告</div><h1>{t}</h1>\n",
        t = escape(&d.title)
    );

    let range = range_text(d);
    let devices = if d.devices.is_empty() { "無".to_string() } else { d.devices.join("、") };
    let _ = write!(
        h,
        "<dl class=\"meta\"><div><dt>資料來源設備</dt><dd>{}</dd></div><div><dt>時間範圍</dt><dd>{}</dd></div><div><dt>產生時間</dt><dd>{}</dd></div></dl></header>\n<main>\n",
        escape(&devices),
        escape(&range),
        fmt_datetime(d.generated_at, off)
    );

    if !d.notes.trim().is_empty() {
        let _ = write!(h, "<div class=\"notes\">{}</div>\n", escape(d.notes.trim()).replace('\n', "<br>"));
    }

    for s in &d.sections {
        // 縮圖已改為明細表的一欄 (build_report 會把舊的章節轉成欄位)
        if *s == Section::Thumbnails {
            continue;
        }
        h.push_str("<section>\n");
        match s {
            Section::Summary => summary(&mut h, d),
            Section::StatusBreakdown => status_breakdown(&mut h, d),
            Section::Materials => materials(&mut h, d),
            Section::JobsTable => jobs_table(&mut h, d),
            Section::Thumbnails => {}
        }
        h.push_str("</section>\n");
    }
    let _ = write!(
        h,
        "</main>\n<footer><span>TOSEY Print Report Generator</span><span>{}</span></footer>\n</div>\n</body></html>\n",
        fmt_datetime(d.generated_at, off)
    );
    h
}

fn summary(h: &mut String, d: &ReportData) {
    let s = &d.summary;
    let rate = s.success_rate.map_or("—".to_string(), |r| format!("{:.1}%", r * 100.0));
    let card = |cls: &str, label: &str, v: String, sub: String| {
        let sub = if sub.is_empty() { String::new() } else { format!("<small>{}</small>", escape(&sub)) };
        format!("<div class=\"card {cls}\"><span>{label}</span><b>{}</b>{sub}</div>", escape(&v))
    };
    h.push_str("<h2>摘要</h2>\n<div class=\"cards\">");
    h.push_str(&card("", "列印工作數", s.jobs.to_string(), String::new()));
    let sub = if d.unfinished_as_rnd { "未完成結果已歸類為測試研發".to_string() } else { format!("完成 {} ÷ 已結束 {}", s.completed, s.finished) };
    h.push_str(&card("ok", "成功率", rate, sub));
    h.push_str(&card("", "總列印時間", fmt_duration(s.total_print_secs), String::new()));
    h.push_str(&card("warn", "總耗材用量", format!("{:.1} m", s.total_filament_m), String::new()));
    h.push_str("</div>\n");
}

fn status_breakdown(h: &mut String, d: &ReportData) {
    h.push_str("<h2>狀態分布</h2>\n");
    if d.summary.by_status.is_empty() {
        h.push_str("<p class=\"empty\">沒有符合條件的紀錄。</p>\n");
        return;
    }
    let total: u64 = d.summary.by_status.iter().map(|(_, n)| *n as u64).sum::<u64>().max(1);
    h.push_str("<div class=\"bars\">");
    for (status, n) in &d.summary.by_status {
        let pct = *n as f64 / total as f64 * 100.0;
        let _ = write!(
            h,
            "<div class=\"bar {c}\"><span>{s}</span><div class=\"track\"><i style=\"width:{w:.1}%\"></i></div><span class=\"n\">{n}</span><span class=\"pct\">{pct:.0}%</span></div>\n",
            c = escape(status).replace(' ', "_"),
            s = escape(status_label(status)),
            w = pct.max(1.0),
        );
    }
    h.push_str("</div>\n");
}

/// 狀態欄的色標 (依顯示文字判斷,對應 `status_label`)。
fn status_pill(label: &str) -> &'static str {
    match label {
        "完成" => "ok",
        "取消" => "warn",
        "測試研發" => "rnd",
        "進行中" => "info",
        "" => "",
        _ => "bad",
    }
}

fn jobs_table(h: &mut String, d: &ReportData) {
    h.push_str("<h2>列印明細</h2>\n");
    if d.rows.is_empty() {
        h.push_str("<p class=\"empty\">沒有符合條件的紀錄。</p>\n");
        return;
    }
    h.push_str("<div class=\"tw\"><table><thead><tr>");
    for c in &d.columns {
        let class = match c.kind {
            CellKind::Number => "num",
            CellKind::Duration => "dur",
            _ => "",
        };
        let _ = write!(h, "<th class=\"{class}\">{}</th>", escape(c.label));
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
            let text = escape(&cell_text(cell, col, d.utc_offset_minutes));
            if col.key == "status" && !text.is_empty() {
                let _ = write!(h, "<td><span class=\"pill {}\">{text}</span></td>", status_pill(&text));
            } else {
                let _ = write!(h, "<td class=\"{class}\">{text}</td>");
            }
        }
        h.push_str("</tr>\n");
    }
    h.push_str("</tbody></table></div>\n");
}

/// 「材料消耗統計」章節:依材料種類加總長度與重量,並以長條顯示重量占比。
fn materials(h: &mut String, d: &ReportData) {
    h.push_str("<h2>材料消耗統計</h2>\n");
    if d.materials.is_empty() {
        h.push_str("<p class=\"empty\">沒有符合條件的紀錄。</p>\n");
        return;
    }
    let t = super::MaterialTotal::sum(&d.materials);
    h.push_str("<div class=\"tw keep\"><table class=\"mat\"><thead><tr><th>材料</th><th class=\"num\">工作數</th><th class=\"num\">用量 (m)</th><th class=\"num\">重量 (g)</th><th>占比 (依重量)</th></tr></thead><tbody>\n");
    for m in &d.materials {
        let share = if t.weight_g > 0.0 { m.weight_g / t.weight_g * 100.0 } else { 0.0 };
        let _ = write!(
            h,
            "<tr><td><b>{}</b></td><td class=\"num\">{}</td><td class=\"num\">{:.1}</td><td class=\"num\">{:.1}</td><td class=\"share\"><div class=\"sh\"><i style=\"width:{:.0}%\"></i><span>{:.0}%</span></div></td></tr>\n",
            escape(&m.name), m.jobs, m.length_m, m.weight_g, share.max(1.0) * 0.8, share
        );
    }
    let _ = write!(
        h,
        "</tbody><tfoot><tr><td>總計</td><td class=\"num\">{}</td><td class=\"num\">{:.1}</td><td class=\"num\">{:.1}</td><td></td></tr></tfoot></table></div>\n\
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
            unfinished_as_rnd: false,
            title: "月報 <script>alert(1)</script>".into(),
            notes: "第一行 & 第二行\n<b>粗體</b>".into(),
            generated_at: 1_700_000_000.0,
            utc_offset_minutes: 480,
            from: None,
            to: None,
            devices: vec!["客戶A".into()],
            sections: vec![Section::Summary, Section::StatusBreakdown, Section::Materials, Section::JobsTable],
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
        let tr = html.rsplit("<tbody>").next().unwrap().split("</tr>").next().unwrap();
        assert!(tr.contains("<td class=\"img\"><img"));
        // 材料消耗統計:各材料 + 總計 (17.5 / 45.5 的加總)
        assert!(html.contains("材料消耗統計"));
        assert!(html.contains(">15.0<") && html.contains(">45.5<") && html.contains(">3<"));
        assert!(html.contains("100.0%"));
        assert!(html.contains("<dt>資料來源設備</dt><dd>客戶A</dd>"));
    }
}
