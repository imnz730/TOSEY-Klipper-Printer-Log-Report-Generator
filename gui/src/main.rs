#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! TOSEY Print Report Generator — 桌面介面 (Tauri)。
//! 這裡只是薄薄一層:所有邏輯都在 `extractor-core`,與 CLI 共用。

mod sync_task;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use extractor_core::report::fields::{CellKind, DEFAULT_COLUMNS, FIELDS};
use extractor_core::{
    build_report, html_to_pdf, render_html, render_xlsx, BlobStore, ClientOptions, DataDir, Device,
    DevicePatch, FileMeta, FileSource, MoonrakerClient, NewDevice, ReportSpec, Store,
};
use serde::Serialize;
use tauri::{AppHandle, State};
use tokio::sync::Notify;

type R<T> = Result<T, String>;

fn err<E: ToString>(e: E) -> String {
    e.to_string()
}

pub struct AppState {
    pub data: DataDir,
    pub syncing: Arc<AtomicBool>,
    pub cancel: Arc<Notify>,
}

fn store(st: &AppState) -> R<Store> {
    Store::open(&st.data.db_path()).map_err(err)
}

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// ───────────────────────── 基本資訊 ─────────────────────────

#[derive(Serialize)]
struct Info {
    data_dir: String,
    browser: Option<String>,
    version: &'static str,
}

#[tauri::command]
fn get_info(st: State<AppState>) -> Info {
    Info {
        data_dir: st.data.root().display().to_string(),
        browser: extractor_core::report::pdf::find_browser().map(|p| p.display().to_string()),
        version: env!("CARGO_PKG_VERSION"),
    }
}

// ───────────────────────── 設備 ─────────────────────────

#[tauri::command]
fn list_devices(st: State<AppState>) -> R<Vec<Device>> {
    store(&st)?.list_devices().map_err(err)
}

#[tauri::command]
fn add_device(st: State<AppState>, device: NewDevice) -> R<Device> {
    store(&st)?.add_device(device).map_err(err)
}

#[tauri::command]
fn update_device(st: State<AppState>, id: i64, device: NewDevice) -> R<Device> {
    store(&st)?
        .update_device(
            id,
            DevicePatch {
                name: Some(device.name),
                host: Some(device.host),
                moonraker_port: Some(device.moonraker_port),
                ssh_port: Some(device.ssh_port),
                ssh_user: Some(device.ssh_user),
                note: Some(device.note),
            },
        )
        .map_err(err)
}

#[tauri::command]
fn remove_device(st: State<AppState>, id: i64) -> R<()> {
    store(&st)?.remove_device(id).map_err(err)
}

/// 測試連線 (唯讀)。
#[tauri::command]
async fn ping_device(st: State<'_, AppState>, id: i64) -> R<String> {
    let device = store(&st)?.get_device(id).map_err(err)?;
    let client = MoonrakerClient::for_device(&device, ClientOptions::default()).map_err(err)?;
    let info = client.server_info().await.map_err(err)?;
    Ok(format!(
        "連線成功:Moonraker {},Klippy {}",
        info.moonraker_version.as_deref().unwrap_or("?"),
        info.klippy_state.as_deref().unwrap_or("?")
    ))
}

#[derive(Serialize)]
struct DeviceStatus {
    online: bool,
    klippy: Option<String>,
    print_state: Option<String>,
    version: Option<String>,
    error: Option<String>,
}

/// 設備即時狀態 (唯讀,兩個小查詢:`/server/info` 與 `print_stats`)。連不上不算錯誤,回報 online=false。
#[tauri::command]
async fn device_status(st: State<'_, AppState>, id: i64) -> R<DeviceStatus> {
    let device = store(&st)?.get_device(id).map_err(err)?;
    let client = MoonrakerClient::for_device(&device, ClientOptions::default()).map_err(err)?;
    Ok(match client.server_info().await {
        Ok(info) => DeviceStatus {
            online: true,
            klippy: info.klippy_state,
            print_state: client.print_state().await.ok().filter(|s| !s.is_empty()),
            version: info.moonraker_version,
            error: None,
        },
        Err(e) => DeviceStatus { online: false, klippy: None, print_state: None, version: None, error: Some(e.to_string()) },
    })
}

/// 每台設備已同步的資料量與最近同步時間 (只讀本機資料庫)。
#[tauri::command]
fn device_overview(st: State<AppState>) -> R<Vec<extractor_core::DeviceOverview>> {
    store(&st)?.device_overview().map_err(err)
}

// ───────────────────────── 報告 ─────────────────────────

#[derive(Serialize)]
struct FieldDto {
    key: &'static str,
    label: &'static str,
    kind: &'static str,
}

#[derive(Serialize)]
struct Catalog {
    fields: Vec<FieldDto>,
    default_columns: Vec<&'static str>,
    sections: Vec<(&'static str, &'static str)>,
}

#[tauri::command]
fn catalog() -> Catalog {
    Catalog {
        fields: FIELDS
            .iter()
            .map(|f| FieldDto {
                key: f.key,
                label: f.label,
                kind: match f.kind {
                    CellKind::Text => "text",
                    CellKind::Number => "number",
                    CellKind::Time => "time",
                    CellKind::Duration => "duration",
                    CellKind::Image => "image",
                },
            })
            .collect(),
        default_columns: DEFAULT_COLUMNS.to_vec(),
        sections: vec![
            ("summary", "摘要"),
            ("status_breakdown", "狀態分布"),
            ("materials", "材料消耗統計"),
            ("jobs_table", "列印明細"),
        ],
    }
}

#[derive(Serialize)]
struct ReportOptions {
    filenames: Vec<String>,
    statuses: Vec<String>,
}

#[tauri::command]
fn report_options(st: State<AppState>, ids: Vec<i64>) -> R<ReportOptions> {
    let s = store(&st)?;
    Ok(ReportOptions {
        filenames: s.list_job_filenames(&ids).map_err(err)?,
        statuses: s.list_job_statuses().map_err(err)?,
    })
}

#[derive(Serialize)]
struct Preview {
    html: String,
    jobs: usize,
    devices: Vec<String>,
}

#[tauri::command]
fn preview_report(st: State<AppState>, spec: ReportSpec) -> R<Preview> {
    let s = store(&st)?;
    let blobs = BlobStore::new(st.data.blobs_dir());
    let r = build_report(&s, &blobs, &spec, now_secs()).map_err(err)?;
    Ok(Preview {
        html: render_html(&r),
        jobs: r.rows.len(),
        devices: r.devices.clone(),
    })
}

/// 依副檔名輸出 .html / .xlsx / .pdf。PDF 轉換要數秒,放到背景執行緒。
#[tauri::command]
async fn export_report(st: State<'_, AppState>, spec: ReportSpec, path: String) -> R<String> {
    let data = st.data.clone();
    tauri::async_runtime::spawn_blocking(move || -> R<String> {
        let s = Store::open(&data.db_path()).map_err(err)?;
        let blobs = BlobStore::new(data.blobs_dir());
        let report = build_report(&s, &blobs, &spec, now_secs()).map_err(err)?;
        let ext = std::path::Path::new(&path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "xlsx" => std::fs::write(&path, render_xlsx(&report).map_err(err)?).map_err(err)?,
            "pdf" => html_to_pdf(&render_html(&report), std::path::Path::new(&path)).map_err(err)?,
            "html" | "htm" => std::fs::write(&path, render_html(&report)).map_err(err)?,
            _ => return Err(format!("不支援的格式: .{ext} (支援 .html .xlsx .pdf)")),
        }
        Ok(format!("已輸出 {} 筆工作 → {path}", report.rows.len()))
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn save_spec(spec: ReportSpec, path: String) -> R<()> {
    std::fs::write(path, serde_json::to_string_pretty(&spec).map_err(err)?).map_err(err)
}

#[tauri::command]
fn load_spec(path: String) -> R<ReportSpec> {
    let text = std::fs::read_to_string(&path).map_err(err)?;
    serde_json::from_str(&text).map_err(|e| format!("不是有效的報告設定檔: {e}"))
}

// ───────────────────────── 檔案清單 / 同步 ─────────────────────────

#[derive(Serialize)]
struct FileDto {
    path: String,
    size: u64,
    has_thumb: bool,
    has_gcode: bool,
}

/// 已同步的 G-code 清單,供「連同下載 G-code」時逐檔勾選。
#[tauri::command]
fn list_device_files(st: State<AppState>, id: i64) -> R<Vec<FileDto>> {
    Ok(store(&st)?
        .list_files(Some(id), 100_000)
        .map_err(err)?
        .into_iter()
        .map(|f| FileDto {
            path: f.path,
            size: f.size,
            has_thumb: f.thumb_path.is_some(),
            has_gcode: f.gcode_path.is_some(),
        })
        .collect())
}

#[derive(Serialize)]
struct RemoteFileDto {
    path: String,
    size: u64,
    modified: f64,
    /// new = 本機沒有;changed = 設備上已變動;synced = 已同步且未變
    state: &'static str,
    has_gcode: bool,
    /// 切片中繼資料 (已同步且未變動才有;其餘由 `file_details` 即時補上)
    meta: Option<FileMeta>,
    /// 列印歷史統計 (來自已同步的歷史紀錄)
    prints: u32,
    completed: u32,
    last_print: Option<f64>,
    last_status: Option<String>,
}

/// 直接向設備取得 G-code 清單 (唯讀,只發一次 `/server/files/list`,不下載任何檔案),
/// 並與本機已同步的狀態比對。
#[tauri::command]
async fn fetch_device_files(st: State<'_, AppState>, id: i64) -> R<Vec<RemoteFileDto>> {
    // Store 不是 Send,要在 await 之前釋放
    let (device, local, metas, stats) = {
        let s = store(&st)?;
        let device = s.get_device(id).map_err(err)?;
        let local: std::collections::HashMap<String, extractor_core::db::FileRow> = s
            .list_files(Some(id), 1_000_000)
            .map_err(err)?
            .into_iter()
            .map(|f| (f.path.clone(), f))
            .collect();
        (device, local, s.file_metadata_map(id).map_err(err)?, s.job_stats_by_filename(id).map_err(err)?)
    };
    let client = MoonrakerClient::for_device(&device, ClientOptions::default()).map_err(err)?;
    let mut files = client.list_files().await.map_err(err)?;
    files.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
    Ok(files
        .into_iter()
        .map(|f| {
            let l = local.get(&f.path);
            let state = match l {
                None => "new",
                Some(l) if l.size != f.size || (l.modified - f.modified).abs() > 0.001 => "changed",
                Some(_) => "synced",
            };
            // 檔名在列印歷史裡是完整相對路徑,與清單路徑一致
            let stat = stats.get(&f.path);
            RemoteFileDto {
                state,
                has_gcode: l.is_some_and(|l| l.gcode_path.is_some()),
                meta: if state == "synced" { metas.get(&f.path).and_then(FileMeta::from_json) } else { None },
                prints: stat.map_or(0, |s| s.count),
                completed: stat.map_or(0, |s| s.completed),
                last_print: stat.and_then(|s| s.last_start),
                last_status: stat.and_then(|s| s.last_status.clone()),
                path: f.path,
                size: f.size,
                modified: f.modified,
            }
        })
        .collect())
}

fn image_data_url(ext: &str, bytes: &[u8]) -> String {
    let mime = match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        _ => "image/png",
    };
    format!("data:{mime};base64,{}", extractor_core::report::html::base64(bytes))
}

#[derive(Serialize)]
struct FileDetails {
    /// 縮圖 (data URL)
    thumb: Option<String>,
    /// 切片中繼資料欄位 (已同步檔案由清單帶入,這裡只在即時向設備取得時才有)
    meta: Option<FileMeta>,
}

/// 清單用的詳細資料:縮圖 + 中繼資料欄位。已同步且未變動的檔案直接讀本機縮圖;
/// 否則向設備唯讀取得 (一次 metadata + 一張小縮圖,不寫入任何資料)。取得失敗回傳空值,不報錯。
#[tauri::command]
async fn file_details(st: State<'_, AppState>, id: i64, path: String, state: String) -> R<FileDetails> {
    let (device, local) = {
        let s = store(&st)?;
        let device = s.get_device(id).map_err(err)?;
        let local = if state == "synced" { s.thumb_path_for(id, &path).map_err(err)? } else { None };
        (device, local)
    };
    if let Some(rel) = local {
        let full = BlobStore::new(st.data.blobs_dir()).path_of(&rel);
        if let Ok(bytes) = std::fs::read(&full) {
            let ext = rel.rsplit_once('.').map_or("png", |(_, e)| e);
            return Ok(FileDetails { thumb: Some(image_data_url(ext, &bytes)), meta: None });
        }
    }
    let empty = FileDetails { thumb: None, meta: None };
    let Ok(client) = MoonrakerClient::for_device(&device, ClientOptions::default()) else {
        return Ok(empty);
    };
    let Ok(raw) = client.file_metadata(&path).await else {
        return Ok(empty);
    };
    let meta = FileMeta::from_json(&raw);
    let thumb = match extractor_core::preview_thumbnail(&path, &raw, 100) {
        Some((rel, ext)) => client.download(&rel, 1024 * 1024).await.ok().map(|b| image_data_url(&ext, &b)),
        None => None,
    };
    Ok(FileDetails { thumb, meta })
}

#[derive(Serialize)]
struct BusyDto {
    id: i64,
    name: String,
}

/// 開始同步前檢查哪些設備正在列印 (唯讀,每台一次 `print_stats` 查詢);連不上的視為「未知」不列入,
/// 之後同步時會給出明確的連線錯誤。
#[tauri::command]
async fn check_busy(st: State<'_, AppState>, ids: Vec<i64>) -> R<Vec<BusyDto>> {
    let devices = {
        let s = store(&st)?;
        ids.iter()
            .map(|i| s.get_device(*i))
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?
    };
    let mut busy = Vec::new();
    for d in devices {
        let client = MoonrakerClient::for_device(&d, ClientOptions::default()).map_err(err)?;
        if let Ok(true) = client.is_printing().await {
            busy.push(BusyDto { id: d.id, name: d.name });
        }
    }
    Ok(busy)
}

#[tauri::command]
fn start_sync(app: AppHandle, st: State<AppState>, req: sync_task::SyncRequest) -> R<()> {
    sync_task::start(app, &st, req)
}

#[tauri::command]
fn cancel_sync(st: State<AppState>) {
    if st.syncing.load(Ordering::SeqCst) {
        st.cancel.notify_waiters();
    }
}

#[tauri::command]
fn is_syncing(st: State<AppState>) -> bool {
    st.syncing.load(Ordering::SeqCst)
}

fn main() {
    let data = DataDir::resolve(None).expect("無法建立資料目錄");
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            data,
            syncing: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(Notify::new()),
        })
        .invoke_handler(tauri::generate_handler![
            get_info,
            list_devices,
            add_device,
            update_device,
            remove_device,
            ping_device,
            device_status,
            device_overview,
            catalog,
            report_options,
            preview_report,
            export_report,
            save_spec,
            load_spec,
            list_device_files,
            fetch_device_files,
            file_details,
            check_busy,
            start_sync,
            cancel_sync,
            is_syncing,
        ])
        .run(tauri::generate_context!())
        .expect("啟動失敗");
}
