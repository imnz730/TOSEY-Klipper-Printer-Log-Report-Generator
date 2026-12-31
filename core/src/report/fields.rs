use serde_json::Value;

use crate::db::JobFull;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Text,
    Number,
    /// Unix 秒
    Time,
    /// 秒
    Duration,
    /// 縮圖 (內容為 [`Cell::Image`] 指向報告的縮圖池)
    Image,
}

/// 報告可選的欄位。`key` 是穩定識別字 (存在 ReportSpec 裡),`label` 是顯示名稱。
#[derive(Debug, Clone, Copy)]
pub struct FieldDef {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: CellKind,
    /// 數字欄位的小數位數。
    pub decimals: u8,
}

const fn f(key: &'static str, label: &'static str, kind: CellKind, decimals: u8) -> FieldDef {
    FieldDef { key, label, kind, decimals }
}

use CellKind::*;

/// 欄位目錄。新增欄位只要在這裡加一筆並在 [`extract`] 補一個分支,不需改資料表。
pub const FIELDS: &[FieldDef] = &[
    f("thumbnail", "縮圖", Image, 0),
    f("device", "設備", Text, 0),
    f("filename", "檔名", Text, 0),
    f("status", "狀態", Text, 0),
    f("start_time", "開始時間", Time, 0),
    f("end_time", "結束時間", Time, 0),
    f("print_duration", "列印時間", Duration, 0),
    f("total_duration", "總時間", Duration, 0),
    f("estimated_time", "預估時間", Duration, 0),
    f("filament_used_m", "耗材用量 (m)", Number, 1),
    f("filament_weight_g", "耗材重量 (g)", Number, 1),
    f("slicer", "切片軟體", Text, 0),
    f("slicer_version", "切片版本", Text, 0),
    f("filament_type", "耗材種類", Text, 0),
    f("filament_name", "耗材名稱", Text, 0),
    f("layer_height", "層高 (mm)", Number, 2),
    f("nozzle_diameter", "噴嘴 (mm)", Number, 2),
    f("first_layer_extr_temp", "首層噴頭溫度 (°C)", Number, 0),
    f("first_layer_bed_temp", "首層熱床溫度 (°C)", Number, 0),
    f("object_height", "物件高度 (mm)", Number, 1),
    f("layer_count", "層數", Number, 0),
];

pub const DEFAULT_COLUMNS: &[&str] = &[
    "thumbnail",
    "device",
    "filename",
    "status",
    "filament_used_m",
    "total_duration",
    "filament_weight_g",
    "filament_type",
];

/// 加總有意義的欄位 (時間長度、用量)。層高、溫度這類屬性加總沒有意義,不放合計。
pub fn is_summable(key: &str) -> bool {
    matches!(
        key,
        "print_duration" | "total_duration" | "estimated_time" | "filament_used_m" | "filament_weight_g"
    )
}

pub fn field(key: &str) -> Option<&'static FieldDef> {
    FIELDS.iter().find(|f| f.key == key)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Num(f64),
    Time(f64),
    Duration(f64),
    /// 縮圖池 (`ReportData::thumbnails`) 的索引
    Image(usize),
}

/// 取出某工作在某欄位的值;缺資料回 `Cell::Empty`。
pub fn extract(key: &str, job: &JobFull) -> Cell {
    let meta = &job.raw["metadata"];
    let text = |v: &Value| v.as_str().map_or(Cell::Empty, |s| Cell::Text(s.to_string()));
    let num = |v: &Value| v.as_f64().map_or(Cell::Empty, Cell::Num);
    let opt = |v: Option<f64>, mk: fn(f64) -> Cell| v.map_or(Cell::Empty, mk);
    match key {
        "device" => Cell::Text(job.device_name.clone()),
        "filename" => Cell::Text(job.filename.clone()),
        "status" => Cell::Text(status_label(&job.status).to_string()),
        "start_time" => opt(job.start_time, Cell::Time),
        "end_time" => opt(job.end_time, Cell::Time),
        "print_duration" => opt(job.print_duration, Cell::Duration),
        "total_duration" => opt(job.total_duration, Cell::Duration),
        "estimated_time" => meta["estimated_time"].as_f64().map_or(Cell::Empty, Cell::Duration),
        "filament_used_m" => opt(job.filament_used.map(|mm| mm / 1000.0), Cell::Num),
        "filament_weight_g" => num(&meta["filament_weight_total"]),
        "slicer" => text(&meta["slicer"]),
        "slicer_version" => text(&meta["slicer_version"]),
        "filament_type" => text(&meta["filament_type"]),
        "filament_name" => text(&meta["filament_name"]),
        "layer_height" => num(&meta["layer_height"]),
        "nozzle_diameter" => num(&meta["nozzle_diameter"]),
        "first_layer_extr_temp" => num(&meta["first_layer_extr_temp"]),
        "first_layer_bed_temp" => num(&meta["first_layer_bed_temp"]),
        "object_height" => num(&meta["object_height"]),
        "layer_count" => num(&meta["layer_count"]),
        _ => Cell::Empty,
    }
}

/// 列印結果的顯示名稱;資料庫與篩選仍用 Moonraker 的原值,只有報告輸出時才翻成中文。
/// 「未完成歸類為測試研發」選項啟用時,報告中取代原狀態的內部值。
pub const RND_STATUS: &str = "rnd";

pub fn status_label(status: &str) -> &str {
    match status {
        RND_STATUS => "測試研發",
        "completed" => "完成",
        "cancelled" => "取消",
        "error" => "錯誤",
        "in_progress" => "進行中",
        "interrupted" => "中斷",
        "klippy_shutdown" => "異常關機",
        "klippy_disconnect" => "斷線",
        other => other,
    }
}
