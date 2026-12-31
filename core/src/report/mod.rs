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

/// 縮圖池最多收錄幾張不同的圖,避免報告檔過大 (超過的工作該欄留空)。
pub const MAX_THUMBNAILS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Summary,
    StatusBreakdown,
    /// 材料消耗統計 (依材料種類加總長度與重量)。
    Materials,
    /// 舊版範本相容:縮圖已改為明細表的「縮圖」欄,載入時自動轉成欄位。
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
    /// 把所有「未完成」的列印結果 (取消、錯誤、中斷、斷線…,不含進行中) 歸類為「測試研發」:
    /// 狀態欄、狀態分布一律顯示為測試研發,且不再計算成功率。
    pub unfinished_as_rnd: bool,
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
            unfinished_as_rnd: false,
            columns: DEFAULT_COLUMNS.iter().map(|s| s.to_string()).collect(),
            sections: vec![Section::Summary, Section::StatusBreakdown, Section::Materials, Section::JobsTable],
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

/// 依材料種類加總的消耗量。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MaterialTotal {
    pub name: String,
    pub jobs: usize,
    /// 實際進料長度 (公尺)。
    pub length_m: f64,
    /// 切片軟體估算的重量 (公克)。
    pub weight_g: f64,
}

impl MaterialTotal {
    pub fn sum(list: &[MaterialTotal]) -> MaterialTotal {
        list.iter().fold(MaterialTotal { name: "總計".into(), ..Default::default() }, |mut a, m| {
            a.jobs += m.jobs;
            a.length_m += m.length_m;
            a.weight_g += m.weight_g;
            a
        })
    }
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
    /// 是否已把未完成結果歸類為測試研發 (報告上會註明,成功率不計算)。
    pub unfinished_as_rnd: bool,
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
    /// 縮圖池:明細表的 [`Cell::Image`] 以索引參照,相同檔案只存一份。
    pub thumbnails: Vec<Thumb>,
    /// 各材料種類的總消耗量 (長度多到少)。
    pub materials: Vec<MaterialTotal>,
}

/// 依規格查詢並組成報告資料。`now` 為產生時間 (Unix 秒)。
pub fn build_report(
    store: &Store,
    blobs: &BlobStore,
    spec: &ReportSpec,
    now: f64,
) -> Result<ReportData> {
    // 舊範本的「縮圖」章節 → 明細表的「縮圖」欄
    let mut keys = spec.columns.clone();
    let mut sections = spec.sections.clone();
    if sections.contains(&Section::Thumbnails) {
        sections.retain(|s| *s != Section::Thumbnails);
        if !keys.iter().any(|k| k == "thumbnail") {
            keys.insert(0, "thumbnail".into());
        }
    }
    let columns = keys
        .iter()
        .map(|k| {
            let f = fields::field(k)
                .ok_or_else(|| Error::Invalid(format!("未知的欄位: {k} (可用 `report --list-fields` 查看)")))?;
            Ok(Column { key: f.key, label: f.label, kind: f.kind, decimals: f.decimals })
        })
        .collect::<Result<Vec<_>>>()?;
    if columns.is_empty() && sections.contains(&Section::JobsTable) {
        return Err(Error::Invalid("明細表至少需要一個欄位".into()));
    }

    let mut jobs = store.query_jobs(&JobQuery {
        device_ids: spec.device_ids.clone(),
        from: spec.from,
        to: spec.to,
        statuses: spec.statuses.clone(),
        filenames: spec.filenames.clone(),
        filename_contains: spec.filename_contains.clone(),
    })?;

    // 篩選用原始狀態;歸類只影響報告的呈現與統計
    if spec.unfinished_as_rnd {
        for j in jobs.iter_mut().filter(|j| j.status != "completed" && j.status != "in_progress") {
            j.status = fields::RND_STATUS.to_string();
        }
    }

    // 縮圖跟著明細走:有「縮圖」欄才載入;相同 (設備, 檔名) 共用池裡同一張
    let (thumbnails, thumb_of) = if columns.iter().any(|c| c.key == "thumbnail") {
        collect_thumbnails(store, blobs, &jobs)?
    } else {
        (vec![], Default::default())
    };
    let rows = jobs
        .iter()
        .map(|j| {
            columns
                .iter()
                .map(|c| {
                    if c.key == "thumbnail" {
                        thumb_of
                            .get(&(j.device_id, j.filename.clone()))
                            .map_or(Cell::Empty, |i| Cell::Image(*i))
                    } else {
                        fields::extract(c.key, j)
                    }
                })
                .collect()
        })
        .collect();

    let mut devices: Vec<String> = jobs.iter().map(|j| j.device_name.clone()).collect();
    devices.sort();
    devices.dedup();

    Ok(ReportData {
        unfinished_as_rnd: spec.unfinished_as_rnd,
        title: spec.title.clone(),
        notes: spec.notes.clone(),
        generated_at: now,
        utc_offset_minutes: spec.utc_offset_minutes,
        from: spec.from,
        to: spec.to,
        devices,
        sections,
        columns,
        rows,
        summary: {
            let mut s = summarize(&jobs);
            if spec.unfinished_as_rnd {
                s.success_rate = None; // 未完成都算測試研發,成功率沒有意義
            }
            s
        },
        thumbnails,
        materials: material_totals(&jobs),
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

type ThumbIndex = std::collections::HashMap<(i64, String), usize>;

/// 讀取縮圖。回傳 (縮圖池, (設備, 檔名) → 池索引);沒有縮圖或檔案遺失的工作不在索引內。
fn collect_thumbnails(store: &Store, blobs: &BlobStore, jobs: &[JobFull]) -> Result<(Vec<Thumb>, ThumbIndex)> {
    let mut pool = Vec::new();
    let mut index = ThumbIndex::new();
    let mut tried = std::collections::HashSet::new();
    for j in jobs {
        let key = (j.device_id, j.filename.clone());
        if pool.len() >= MAX_THUMBNAILS || !tried.insert(key.clone()) {
            continue;
        }
        let Some(rel) = store.thumb_path_for(j.device_id, &j.filename)? else { continue };
        // 縮圖檔遺失 (被使用者手動刪除等) 不應讓整份報告失敗
        let Ok(bytes) = std::fs::read(blobs.path_of(&rel)) else { continue };
        let mime = if rel.ends_with(".jpg") || rel.ends_with(".jpeg") { "image/jpeg" } else { "image/png" };
        index.insert(key, pool.len());
        pool.push(Thumb { label: format!("{} · {}", j.device_name, j.filename), mime, bytes });
    }
    Ok((pool, index))
}

/// 依材料種類 (`filament_type`) 加總長度與重量;未標示的歸為「(未標示)」。
fn material_totals(jobs: &[JobFull]) -> Vec<MaterialTotal> {
    let mut by: std::collections::BTreeMap<String, MaterialTotal> = Default::default();
    for j in jobs {
        let name = j.raw["metadata"]["filament_type"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("(未標示)")
            .to_string();
        let e = by.entry(name.clone()).or_insert_with(|| MaterialTotal { name, ..Default::default() });
        e.jobs += 1;
        e.length_m += j.filament_used.unwrap_or(0.0) / 1000.0;
        e.weight_g += j.raw["metadata"]["filament_weight_total"].as_f64().unwrap_or(0.0);
    }
    let mut v: Vec<_> = by.into_values().collect();
    v.sort_by(|a, b| b.length_m.total_cmp(&a.length_m).then_with(|| a.name.cmp(&b.name)));
    v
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
    fn unfinished_results_can_be_grouped_as_rnd() {
        let fx = fixture();
        let spec = ReportSpec { unfinished_as_rnd: true, ..Default::default() };
        let r = build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap();
        let by: std::collections::HashMap<_, _> = r.summary.by_status.iter().cloned().collect();
        assert_eq!(by.get("completed"), Some(&2));
        assert_eq!(by.get("rnd"), Some(&1)); // 取消 → 測試研發
        assert_eq!(by.get("in_progress"), Some(&1)); // 進行中不受影響
        assert!(!by.contains_key("cancelled"));
        assert!(r.summary.success_rate.is_none());
        let col = r.columns.iter().position(|c| c.key == "status").unwrap();
        assert!(r.rows.iter().any(|row| row[col] == Cell::Text("測試研發".into())));
        // 篩選仍用原始狀態:只選「取消」照樣找得到,再歸類
        let spec = ReportSpec { unfinished_as_rnd: true, statuses: vec!["cancelled".into()], ..Default::default() };
        assert_eq!(build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap().rows.len(), 1);
        // 預設關閉
        assert!(!ReportSpec::default().unfinished_as_rnd);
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
    fn material_totals_group_by_type() {
        let mk = |id: &str, ty: Option<&str>, used: f64, w: f64| {
            let mut v = serde_json::json!({"job_id": id, "filename": "f", "status": "completed",
                "start_time": 1.0, "filament_used": used, "metadata": {"filament_weight_total": w}});
            if let Some(t) = ty { v["metadata"]["filament_type"] = serde_json::json!(t); }
            HistoryJob::from_value(v).unwrap()
        };
        let store = Store::open_in_memory().unwrap();
        let a = store.add_device(NewDevice::new("A", "h")).unwrap().id;
        store.upsert_jobs(a, &[mk("1", Some("PLA"), 2000.0, 6.0), mk("2", Some("PLA"), 3000.0, 9.5),
            mk("3", Some("PETG"), 10000.0, 30.0), mk("4", None, 500.0, 1.0)]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let r = build_report(&store, &BlobStore::new(dir.path()), &ReportSpec::default(), 0.0).unwrap();
        let names: Vec<_> = r.materials.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["PETG", "PLA", "(未標示)"]); // 長度多到少
        let pla = r.materials.iter().find(|m| m.name == "PLA").unwrap();
        assert_eq!((pla.jobs, pla.length_m, pla.weight_g), (2, 5.0, 15.5));
        let t = MaterialTotal::sum(&r.materials);
        assert_eq!((t.jobs, t.length_m, t.weight_g), (4, 15.5, 46.5));
    }

    #[test]
    fn thumbnails_deduped_and_spec_roundtrips_json() {
        let fx = fixture();
        // 縮圖是明細表的一欄:cube.gcode 出現兩次,池裡只存一張,兩列都指向它
        let spec = ReportSpec { columns: vec!["thumbnail".into(), "filename".into()], ..Default::default() };
        let r = build_report(&fx.store, &fx.blobs, &spec, 0.0).unwrap();
        assert_eq!(r.thumbnails.len(), 1);
        assert!(r.thumbnails[0].label.contains("客戶A"));
        let imgs: Vec<_> = r.rows.iter().filter(|row| matches!(row[0], Cell::Image(0))).collect();
        assert_eq!(imgs.len(), 2);
        assert!(r.rows.iter().any(|row| row[0] == Cell::Empty)); // 沒有縮圖的檔案該格留空
        // 沒選縮圖欄就不載入圖片
        let no = build_report(&fx.store, &fx.blobs, &ReportSpec { columns: vec!["filename".into()], ..Default::default() }, 0.0).unwrap();
        assert!(no.thumbnails.is_empty());
        // 舊範本的縮圖章節自動轉成縮圖欄
        let old = ReportSpec { columns: vec!["filename".into()], sections: vec![Section::Thumbnails, Section::JobsTable], ..Default::default() };
        let r = build_report(&fx.store, &fx.blobs, &old, 0.0).unwrap();
        assert_eq!(r.columns[0].key, "thumbnail");
        assert!(!r.sections.contains(&Section::Thumbnails));

        let json = serde_json::to_string(&spec).unwrap();
        let back: ReportSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sections, spec.sections);
        // 缺欄位的舊範本檔仍可載入 (serde default)
        let partial: ReportSpec = serde_json::from_str(r#"{"title":"T"}"#).unwrap();
        assert_eq!(partial.title, "T");
        assert!(!partial.columns.is_empty());
    }
}
