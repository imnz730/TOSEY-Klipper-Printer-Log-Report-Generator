use serde_json::Value;

use crate::error::{Error, Result};

/// Moonraker `/server/history/list` 的單筆列印工作。
/// 常用欄位另外拆出方便查詢;完整原始 JSON 存在 `raw`,日後可重新解析。
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryJob {
    pub job_id: String,
    pub filename: String,
    pub status: String,
    pub start_time: Option<f64>,
    pub end_time: Option<f64>,
    pub print_duration: Option<f64>,
    pub total_duration: Option<f64>,
    pub filament_used: Option<f64>,
    pub raw: Value,
}

impl HistoryJob {
    pub fn from_value(raw: Value) -> Result<Self> {
        let obj = raw
            .as_object()
            .ok_or_else(|| Error::Moonraker("history 項目不是 JSON 物件".into()))?;
        let job_id = obj
            .get("job_id")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Moonraker("history 項目缺少 job_id".into()))?
            .to_string();
        let text = |k: &str, default: &str| {
            obj.get(k)
                .and_then(Value::as_str)
                .unwrap_or(default)
                .to_string()
        };
        let num = |k: &str| obj.get(k).and_then(Value::as_f64);

        let filename = text("filename", "");
        let status = text("status", "unknown");
        let (start_time, end_time) = (num("start_time"), num("end_time"));
        let (print_duration, total_duration) = (num("print_duration"), num("total_duration"));
        let filament_used = num("filament_used");

        Ok(Self {
            job_id,
            filename,
            status,
            start_time,
            end_time,
            print_duration,
            total_duration,
            filament_used,
            raw,
        })
    }
}

/// 一頁 history 結果。
#[derive(Debug, Clone, Default)]
pub struct HistoryPage {
    pub jobs: Vec<HistoryJob>,
}

impl HistoryPage {
    /// 解析 `result` 內容 (`{"count": N, "jobs": [...]}`)。
    pub fn from_result(result: &Value) -> Result<Self> {
        let jobs = result
            .get("jobs")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Moonraker("history 回應缺少 jobs 陣列".into()))?
            .iter()
            .cloned()
            .map(HistoryJob::from_value)
            .collect::<Result<Vec<_>>>()?;
        // 注意:回應裡的 `count` 只是「這一頁」的筆數 (真機實測),不是總數。
        Ok(Self { jobs })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_completed_and_in_progress_jobs() {
        let result = json!({
            "count": 2,
            "jobs": [
                {"job_id": "000001", "filename": "cube.gcode", "status": "completed",
                 "start_time": 1700000000.5, "end_time": 1700000600.0,
                 "print_duration": 590.0, "total_duration": 600.0, "filament_used": 1234.5,
                 "metadata": {"slicer": "PrusaSlicer"}, "exists": true},
                {"job_id": "000002", "filename": "b.gcode", "status": "in_progress",
                 "start_time": 1700001000.0, "end_time": null,
                 "print_duration": 10.0, "total_duration": 12.0, "filament_used": 0.0}
            ]
        });
        let page = HistoryPage::from_result(&result).unwrap();
        assert_eq!(page.jobs.len(), 2);
        assert_eq!(page.jobs[0].job_id, "000001");
        assert_eq!(page.jobs[0].filament_used, Some(1234.5));
        assert_eq!(page.jobs[0].raw["metadata"]["slicer"], "PrusaSlicer");
        assert_eq!(page.jobs[1].end_time, None);
        assert_eq!(page.jobs[1].status, "in_progress");
    }

    #[test]
    fn rejects_malformed() {
        assert!(HistoryPage::from_result(&json!({})).is_err());
        assert!(HistoryJob::from_value(json!({"filename": "x"})).is_err());
        assert!(HistoryJob::from_value(json!("str")).is_err());
    }
}
