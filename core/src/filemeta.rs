//! 從 Moonraker 的檔案中繼資料 (`/server/files/metadata`) 取出清單要顯示的欄位。
//! 缺的欄位就是 None;整份中繼資料都認不得時回傳 None (前端顯示「—」)。

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FileMeta {
    /// 「切片軟體 版本」
    pub slicer: Option<String>,
    /// 預估列印時間 (秒)
    pub estimated_time: Option<f64>,
    pub layer_height: Option<f64>,
    pub first_layer_height: Option<f64>,
    pub nozzle_diameter: Option<f64>,
    pub filament_type: Option<String>,
    pub filament_name: Option<String>,
    /// 預估耗材長度 (公尺)
    pub filament_length_m: Option<f64>,
    /// 預估耗材重量 (公克,整份檔案)
    pub filament_weight_g: Option<f64>,
    pub layer_count: Option<u64>,
    pub object_height: Option<f64>,
    pub bed_temp: Option<f64>,
    pub extruder_temp: Option<f64>,
}

fn num(m: &Value, key: &str) -> Option<f64> {
    m[key].as_f64().filter(|v| v.is_finite())
}

fn text(m: &Value, key: &str) -> Option<String> {
    let s = m[key].as_str()?.trim();
    (!s.is_empty()).then(|| s.to_string())
}

impl FileMeta {
    pub fn from_json(m: &Value) -> Option<Self> {
        let slicer = match (text(m, "slicer"), text(m, "slicer_version")) {
            (Some(s), Some(v)) => Some(format!("{s} {v}")),
            (s, _) => s,
        };
        let meta = FileMeta {
            slicer,
            estimated_time: num(m, "estimated_time"),
            layer_height: num(m, "layer_height"),
            first_layer_height: num(m, "first_layer_height"),
            nozzle_diameter: num(m, "nozzle_diameter"),
            filament_type: text(m, "filament_type"),
            filament_name: text(m, "filament_name"),
            filament_length_m: num(m, "filament_total").map(|mm| mm / 1000.0),
            filament_weight_g: num(m, "filament_weight_total"),
            layer_count: m["layer_count"].as_u64(),
            object_height: num(m, "object_height"),
            bed_temp: num(m, "first_layer_bed_temp"),
            extruder_temp: num(m, "first_layer_extr_temp"),
        };
        (meta != FileMeta::default()).then_some(meta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_known_fields() {
        let m = FileMeta::from_json(&json!({
            "slicer": "OrcaSlicer", "slicer_version": "2.3.0", "estimated_time": 3600.5,
            "layer_height": 0.2, "filament_total": 12345.0, "filament_weight_total": 36.5,
            "filament_type": "PLA-CF", "filament_name": " ", "layer_count": 120,
            "first_layer_bed_temp": 60, "first_layer_extr_temp": 230.0
        }))
        .unwrap();
        assert_eq!(m.slicer.as_deref(), Some("OrcaSlicer 2.3.0"));
        assert_eq!(m.estimated_time, Some(3600.5));
        assert_eq!(m.filament_length_m, Some(12.345));
        assert_eq!(m.filament_weight_g, Some(36.5));
        assert_eq!(m.filament_type.as_deref(), Some("PLA-CF"));
        assert_eq!(m.filament_name, None); // 空白視為沒有
        assert_eq!(m.layer_count, Some(120));
        assert_eq!(m.bed_temp, Some(60.0)); // 整數也要吃
        assert_eq!(m.nozzle_diameter, None);
    }

    #[test]
    fn unrecognised_metadata_is_none() {
        assert!(FileMeta::from_json(&Value::Null).is_none());
        assert!(FileMeta::from_json(&json!({})).is_none());
        assert!(FileMeta::from_json(&json!({"size": 1, "modified": 2.0})).is_none());
    }
}
