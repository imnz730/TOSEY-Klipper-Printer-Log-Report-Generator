//! 背景同步:在獨立執行緒上依序處理每台設備 (一次一台、一次一個請求),
//! 進度以 `sync-event` 事件推送給前端。可隨時取消。

use std::sync::atomic::Ordering;
use std::time::Duration;

use extractor_core::{
    sync_device, sync_files, BlobStore, ClientOptions, FileFilter, FileStage, FileSyncEvent,
    FileSyncOptions, MoonrakerClient, Store, SyncEvent, SyncOptions,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::{AppState, R};

#[derive(Debug, Clone, Deserialize)]
pub struct SyncRequest {
    pub device_ids: Vec<i64>,
    pub history: bool,
    pub files: bool,
    pub thumbnails: bool,
    /// 連同 G-code 本體一起下載 (預設由前端關閉)。
    pub gcode: bool,
    pub file_paths: Vec<String>,
    pub contains: Option<String>,
    pub force: bool,
    pub interval_ms: u64,
    pub max_kib_per_sec: u64,
}

#[derive(Serialize, Clone)]
struct Evt {
    /// log:追加一行 / progress:更新目前進度列 / error / done / cancelled
    kind: &'static str,
    text: String,
    fraction: Option<f64>,
}

type Emit<'a> = &'a dyn Fn(&'static str, String, Option<f64>);

pub fn start(app: AppHandle, st: &AppState, req: SyncRequest) -> R<()> {
    if !req.history && !req.files {
        return Err("請至少勾選一項要同步的資料".into());
    }
    if req.device_ids.is_empty() {
        return Err("請選擇要同步的設備".into());
    }
    if st.syncing.swap(true, Ordering::SeqCst) {
        return Err("已有同步正在進行中".into());
    }
    let (data, syncing, cancel) = (st.data.clone(), st.syncing.clone(), st.cancel.clone());

    std::thread::spawn(move || {
        let emit = |kind: &'static str, text: String, fraction: Option<f64>| {
            let _ = app.emit("sync-event", Evt { kind, text, fraction });
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let outcome = rt.block_on(async {
            tokio::select! {
                r = run(&data, &req, &emit) => Some(r),
                _ = cancel.notified() => None,
            }
        });
        match outcome {
            Some(Ok(())) => emit("done", "同步完成".into(), Some(1.0)),
            Some(Err(e)) => emit("error", e, None),
            None => emit("cancelled", "已取消同步 (已完成的部分仍會保留)".into(), None),
        }
        syncing.store(false, Ordering::SeqCst);
    });
    Ok(())
}

async fn run(data: &extractor_core::DataDir, req: &SyncRequest, emit: Emit<'_>) -> Result<(), String> {
    let store = Store::open(&data.db_path()).map_err(|e| e.to_string())?;
    let blobs = BlobStore::new(data.blobs_dir());
    // 上次被中斷時留下的下載暫存檔 (程式自己建立的暫存目錄)
    let _ = std::fs::remove_dir_all(blobs.root().join("tmp"));

    let total = req.device_ids.len();
    let mut failed = 0usize;
    for (i, id) in req.device_ids.iter().enumerate() {
        let device = store.get_device(*id).map_err(|e| e.to_string())?;
        let base = i as f64 / total as f64;
        let span = 1.0 / total as f64;
        emit(
            "log",
            format!("[{}/{}] {} ({}:{})", i + 1, total, device.name, device.host, device.moonraker_port),
            Some(base),
        );

        let client = MoonrakerClient::for_device(
            &device,
            ClientOptions {
                api_key: None,
                min_interval: Duration::from_millis(req.interval_ms),
                max_bytes_per_sec: (req.max_kib_per_sec > 0).then(|| req.max_kib_per_sec * 1024),
            },
        )
        .map_err(|e| e.to_string())?;

        if req.history {
            let r = sync_device(&store, &device, &client, SyncOptions::default(), &mut |ev| match ev {
                SyncEvent::Started { since, .. } => emit(
                    "log",
                    format!("  歷史紀錄:{}", if since.is_none() { "首次全量同步" } else { "增量同步" }),
                    None,
                ),
                SyncEvent::Fetched { fetched, total: t } => {
                    let (txt, f) = match t {
                        Some(t) if t > 0 => (
                            format!("歷史紀錄:已取得 {fetched} / {t} 筆"),
                            Some(base + span * 0.5 * (fetched as f64 / t as f64).min(1.0)),
                        ),
                        _ => (format!("歷史紀錄:已取得 {fetched} 筆"), None),
                    };
                    emit("progress", txt, f);
                }
                SyncEvent::Saving { jobs } => emit("progress", format!("寫入本機資料庫 ({jobs} 筆) …"), None),
                SyncEvent::Finished(r) => emit(
                    "log",
                    format!(
                        "  歷史紀錄完成:新增 {} / 更新 {} / 未變 {}",
                        r.counts.inserted, r.counts.updated, r.counts.unchanged
                    ),
                    None,
                ),
            })
            .await;
            if let Err(e) = r {
                failed += 1;
                emit("log", format!("  ✗ 歷史紀錄失敗: {e}"), None);
                continue; // 連線有問題就不必再試檔案
            }
        }

        if req.files {
            let opts = FileSyncOptions {
                force: req.force,
                thumbnails: req.thumbnails,
                gcode: req.gcode,
                filter: FileFilter {
                    paths: req.file_paths.clone(),
                    contains: req.contains.clone().filter(|c| !c.trim().is_empty()),
                },
            };
            let files_base = if req.history { base + span * 0.5 } else { base };
            let files_span = if req.history { span * 0.5 } else { span };
            let (mut idx, mut n) = (0usize, 1usize);
            let r = sync_files(&store, &device, &client, &blobs, &opts, &mut |ev| match ev {
                FileSyncEvent::Started { .. } => emit(
                    "log",
                    format!(
                        "  檔案:檢查印表機狀態並取得清單 (縮圖:{} / G-code 本體:{})",
                        if opts.thumbnails { "是" } else { "否" },
                        if opts.gcode { "是" } else { "否" }
                    ),
                    None,
                ),
                FileSyncEvent::Listed { total, selected, to_process } => emit(
                    "log",
                    format!("  設備上共 {total} 個 G-code,勾選 {selected} 個,需處理 {to_process} 個"),
                    None,
                ),
                FileSyncEvent::Working { index, total, path, stage } => {
                    (idx, n) = (index, total.max(1));
                    let what = match stage {
                        FileStage::Metadata => "讀取中繼資料",
                        FileStage::Thumbnail => "下載縮圖",
                        FileStage::Gcode => "下載 G-code",
                    };
                    emit(
                        "progress",
                        format!("[{index}/{total}] {what}: {path}"),
                        Some(files_base + files_span * ((index - 1) as f64 / n as f64)),
                    );
                }
                FileSyncEvent::Bytes { path, done, total } => {
                    let mb = |b: u64| b as f64 / 1_048_576.0;
                    let within = total.filter(|t| *t > 0).map_or(0.0, |t| done as f64 / t as f64);
                    emit(
                        "progress",
                        format!(
                            "[{idx}/{n}] 下載 G-code: {path} ({:.1}/{} MB)",
                            mb(done),
                            total.map_or("?".into(), |t| format!("{:.1}", mb(t)))
                        ),
                        Some(files_base + files_span * ((idx.max(1) - 1) as f64 + within) / n as f64),
                    );
                }
                FileSyncEvent::Failed { path, error } => emit("log", format!("  ✗ {path}: {error}"), None),
                FileSyncEvent::Finished(r) => emit(
                    "log",
                    format!(
                        "  檔案完成:中繼資料 {} / 縮圖 {} / G-code {} / 失敗 {}",
                        r.synced, r.thumbnails, r.gcodes, r.failed
                    ),
                    None,
                ),
            })
            .await;
            if let Err(e) = r {
                failed += 1;
                emit("log", format!("  ✗ 檔案同步失敗: {e}"), None);
            }
        }
    }
    if failed > 0 {
        Err(format!("{failed}/{total} 台設備同步時發生錯誤,詳見記錄"))
    } else {
        Ok(())
    }
}
