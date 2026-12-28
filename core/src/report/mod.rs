//! 報告:使用者以 [`ReportSpec`] 選擇設備、時間區間、檔案與欄位,
//! 先組成與格式無關的 [`ReportData`],再交給各輸出器 (目前:HTML)。

pub mod fields;
pub mod html;
pub mod pdf;
pub mod timefmt;
pub mod xlsx;

use serde::{Deserialize, Serialize};

use crate::blobs::BlobStore;
use crate::db::{JobFull, JobQuery, Store};
use crate::error::{Error, Result};
pub use fields::{Cell, CellKind, FieldDef, DEFAULT_COLUMNS, FIELDS};

/// 縮圖章節最多收錄幾張,避免報告檔過大。
pub const MAX_THUMBNAILS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Summary,
    StatusBreakdown,
    Thumbnails,
    JobsTable,
}

/// 使用者可存成範本、反覆使用的報告設定 (JSON)。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportSpec {
    pub title: String,
    /// 使用者自行撰寫的說明文字,會原樣放進報告。
    pub notes: String,
    /// 空 = 所有設備。
    pub device_ids: Vec<i64>,
    /// 時間區間 (Unix 秒),`from` 含、`to` 不含。
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// 空 = 所有狀態。
    pub statuses: Vec<String>,
    /// 精確檔名 (勾選),與 `filename_contains` 為「或」。全空 = 所有檔案。
    pub filenames: Vec<String>,
    pub filename_contains: Option<String>,
    /// 欄位 key,順序即顯示順序 (見 [`FIELDS`])。
    pub columns: Vec<String>,
    /// 章節與順序。
    pub sections: Vec<Section>,
    /// 顯示時間用的 UTC 位移 (分鐘),如台灣 +480。
    pub utc_offset_minutes: i32,
}

impl Default for ReportSpec {
    fn default() -> Self {
        Self {
            title: "列印報告".into(),
            notes: String::new(),
            device_ids: vec![],
            from: None,
            to: None,
            statuses: vec![],
            filenames: vec![],
            filename_contains: None,
            columns: DEFAULT_COLUMNS.iter().map(|s| s.to_string()).collect(),
            sections: vec![Section::Summary, Section::StatusBreakdown, Section::JobsTable],
            utc_offset_minutes: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Column {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: CellKind,
    pub decimals: u8,
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub jobs: usize,
    pub completed: usize,
    /// 已結束 (非進行中) 的工作數。
    pub finished: usize,
    /// completed / finished;沒有已結束工作時為 `None`。
    pub success_rate: Option<f64>,
    pub total_print_secs: f64,
    pub total_filament_m: f64,
    /// (狀態, 筆數),筆數多到少。
    pub by_status: Vec<(String, usize)>,
    pub first_start: Option<f64>,
    pub last_start: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Thumb {
    pub label: String,
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// 與輸出格式無關的報告內容。
#[derive(Debug, Clone)]
pub struct ReportData {
    pub title: String,
    pub notes: String,
    pub generated_at: f64,
    pub utc_offset_minutes: i32,
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// 實際出現在報告中的設備名稱 (標示資料來源)。
    pub devices: Vec<String>,
    pub sections: Vec<Section>,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    pub summary: Summary,
    pub thumbnails: Vec<Thumb>,
}

/// 依規格查詢並組成報告資料。`now` 為產生時間 (Unix 秒)。
pub fn build_report(
    store: &Store,
    blobs: &BlobStore,
    spec: &ReportSpec,
    now: f64,
) -> Result<ReportData> {
    let columns = spec
        .columns
        .iter()
        .map(|k| {
            let f = fields::field(k)
                .ok_or_else(|| Error::Invalid(format!("未知的欄位: {k} (可用 `report --list-fields` 查看)")))?;
            Ok(Column { key: f.key, label: f.label, kind: f.kind, decimals: f.decimals })
        })
        .collect::<Result<Vec<_>>>()?;
    if columns.is_empty() && spec.sections.contains(&Section::JobsTable) {
        return Err(Error::Invalid("明細表至少需要一個欄位".into()));
    }

    let jobs = store.query_jobs(&JobQuery {
        device_ids: spec.device_ids.clone(),
        from: spec.from,
        to: spec.to,
        statuses: spec.statuses.clone(),
        filenames: spec.filenames.clone(),
        filename_contains: spec.filename_contains.clone(),
    })?;

    let rows = jobs
        .iter()
        .map(|j| columns.iter().map(|c| fields::extract(c.key, j)).collect())
        .collect();

    let mut devices: Vec<String> = jobs.iter().map(|j| j.device_name.clone()).collect();
    devices.sort();
    devices.dedup();

    let thumbnails = if spec.sections.contains(&Section::Thumbnails) {
        collect_thumbnails(store, blobs, &jobs)?
    } else {
        vec![]
    };

    Ok(ReportData {
        title: spec.title.clone(),
        notes: spec.notes.clone(),
        generated_at: now,
        utc_offset_minutes: spec.utc_offset_minutes,
        from: spec.from,
        to: spec.to,
        devices,
        sections: spec.sections.clone(),
        columns,
        rows,
        summary: summarize(&jobs),
        thumbnails,
    })
}

fn summarize(jobs: &[JobFull]) -> Summary {
    let mut s = Summary { jobs: jobs.len(), ..Default::default() };
    let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
    for j in jobs {
        *counts.entry(&j.status).or_default() += 1;
        if j.status == "completed" {
            s.completed += 1;
        }
        if j.status != "in_progress" {
            s.finished += 1;
        }
        s.total_print_secs += j.print_duration.unwrap_or(0.0);
        s.total_filament_m += j.filament_used.unwrap_or(0.0) / 1000.0;
        if let Some(t) = j.start_time {
            s.first_start = Some(s.first_start.map_or(t, |x: f64| x.min(t)));
            s.last_start = Some(s.last_start.map_or(t, |x: f64| x.max(t)));
        }
    }
    s.success_rate = (s.finished > 0).then(|| s.completed as f64 / s.finished as f64);
    let mut by: Vec<_> = counts.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    by.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    s.by_status = by;
    s
}

fn collect_thumbnails(store: &Store, blobs: &BlobStore, jobs: &[JobFull]) -> Result<Vec<Thumb>> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for j in jobs {
        if out.len() >= MAX_THUMBNAILS || !seen.insert((j.device_id, j.filename.clone())) {
            continue;
        }
        let Some(rel) = store.thumb_path_for(j.device_id, &j.filename)? else { continue };
        // 縮圖檔遺失 (被使用者手動刪除等) 不應讓整份報告失敗
        let Ok(bytes) = std::fs::read(blobs.path_of(&rel)) else { continue };
        let mime = if rel.ends_with(".jpg") || rel.ends_with(".jpeg") { "image/jpeg" } else { "image/png" };
        out.push(Thumb { label: format!("{} · {}", j.device_name, j.filename), mime, bytes });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::FileRecord;
    use crate::device::NewDevice;
    use crate::history::HistoryJob;
    use serde_json::json;

    fn job(id: &str, name: &str, start: f64, status: &str, slicer: &str) -> HistoryJob {
        HistoryJob::from_value(json!({
            "job_id": id, "filename": name, "status": status, "start_time": start,
            "end_time": start + 100.0, "print_duration": 3600.0, "total_duration": 3700.0,
            "filament_used": 5000.0,
            "metadata": {"slicer": slicer, "layer_height": 0.2, "estimated_time": 3500}
        }))
        .unwrap()
    }

    struct Fx {
        store: Store,
        blobs: BlobStore,
        a: i64,
        b: i64,
        _dir: tempfile::TempDir,
    }

    fn fixture() -> Fx {
        let store = Store::open_in_memory().unwrap();
        let a = store.add_device(NewDevice::new("客戶A", "h1")).unwrap().id;
        let b = store.add_device(NewDevice::new("客戶B", "h2")).unwrap().id;
        store
            .upsert_jobs(a, &[
                job("1", "cube.gcode", 1000.0, "completed", "Orca"),
                job("2", "bracket.gcode", 2000.0, "cancelled", "Prusa"),
                job("3", "cube.gcode", 3000.0, "in_progress", "Orca"),
            ])
            .unwrap();
        store.upsert_jobs(b, &[job("1", "gear.gcode", 2500.0, "completed", "Orca")]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let blobs = BlobStore::new(dir.path());
        let thumb = blobs.put(b"\x89PNGfake", "png").unwrap();
        store
            .upsert_file(a, &FileRecord {
                path: "cube.gcode".into(), size: 1, modified: 1.0, metadata: json!({}),
                thumb_path: Some(thumb), gcode_path: None,
            })
            .unwrap();
        Fx { store, blobs, a, b, _dir: dir }
    }

    #[test]
    fn filters_and_summary() {
        let fx = fixture();
        let all = build_report(&fx.store, &fx.blobs, &ReportSpec::default(), 0.0).unwrap();
        assert_eq!(all.rows.len(), 4);
        assert_eq!(all.devices, ["客戶A", "客戶B"]);
        assert_eq!((all.summary.completed, all.summary.finished), (2, 3)); // in_progress 不算已結束
        assert!((all.summary.success_rate.unwrap() - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(all.summary.total_filament_m, 20.0);
        assert_eq!(all.summary.by_status[0], ("completed".into(), 2));

        // 設備 + 時間區間 (from 含 / to 不含) + 狀態
        let spec = ReportSpec { device_ids: vec![fx.a], from: Some(1000.0), to: Some(3000.0), ..Default::default() };
        assert_eq!(build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap().rows.len(), 2);
        let spec = ReportSpec { statuses: vec!["completed".into()], ..Default::default() };
        assert_eq!(build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap().rows.len(), 2);

        // 檔名勾選與文字篩選為「或」
        let spec = ReportSpec {
            filenames: vec!["gear.gcode".into()],
            filename_contains: Some("BRACKET".into()),
            ..Default::default()
        };
        assert_eq!(build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap().rows.len(), 2);
        let _ = fx.b;
    }

    #[test]
    fn columns_extract_metadata_in_order() {
        let fx = fixture();
        let spec = ReportSpec {
            columns: vec!["slicer".into(), "device".into(), "estimated_time".into(), "layer_height".into(), "filament_used_m".into()],
            filename_contains: Some("gear".into()),
            ..Default::default()
        };
        let r = build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap();
        assert_eq!(
            r.rows[0],
            vec![
                Cell::Text("Orca".into()), Cell::Text("客戶B".into()),
                Cell::Duration(3500.0), Cell::Num(0.2), Cell::Num(5.0)
            ]
        );
    }

    #[test]
    fn unknown_column_and_empty_table_rejected() {
        let fx = fixture();
        let bad = ReportSpec { columns: vec!["nope".into()], ..Default::default() };
        assert!(matches!(build_report(&fx.store, &fx.blobs, &bad, 0.0), Err(Error::Invalid(_))));
        let empty = ReportSpec { columns: vec![], ..Default::default() };
        assert!(build_report(&fx.store, &fx.blobs, &empty, 0.0).is_err());
    }

    #[test]
    fn thumbnails_deduped_and_spec_roundtrips_json() {
        let fx = fixture();
        let spec = ReportSpec { sections: vec![Section::Thumbnails], ..Default::default() };
        let r = build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap();
        assert_eq!(r.thumbnails.len(), 1); // cube.gcode 出現兩次,只收一張
        assert!(r.thumbnails[0].label.contains("客戶A"));

        let json = serde_json::to_string(&spec).unwrap();
        let back: ReportSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sections, spec.sections);
        // 缺欄位的舊範本檔仍可載入 (serde default)
        let partial: ReportSpec = serde_json::from_str(r#"{"title":"T"}"#).unwrap();
        assert_eq!(partial.title, "T");
        assert!(!partial.columns.is_empty());
    }
}
