use crate::blobs::BlobStore;
use crate::db::{FileRecord, Store, UpsertCounts};
use crate::device::Device;
use crate::error::{Error, Result};
use crate::moonraker::{fetch_history, FileSource, HistorySource, RemoteFile};

/// 同步過程的進度事件。CLI 與日後的 GUI 都訂閱同一組事件來顯示「正在做什麼」。
#[derive(Debug, Clone)]
pub enum SyncEvent {
    /// 決定好同步範圍。`since` 為 `None` 代表首次全量同步。
    Started { device: String, since: Option<f64> },
    /// 已從印表機取得的筆數;`total` 為印表機資料庫總筆數 (僅供參考)。
    Fetched { fetched: usize, total: Option<u64> },
    /// 正在寫入本機資料庫。
    Saving { jobs: usize },
    Finished(SyncReport),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncReport {
    pub fetched: usize,
    pub counts: UpsertCounts,
}

#[derive(Debug, Clone, Copy)]
pub struct SyncOptions {
    pub page_size: u32,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            page_size: crate::moonraker::DEFAULT_PAGE_SIZE,
        }
    }
}

/// 增量同步單一設備的 history。請求限速由 `source` (MoonrakerClient) 負責。
///
/// 注意:回傳的 future 持有 `&Store` (rusqlite 連線非 `Sync`),
/// 因此不能直接丟給 `tokio::spawn`;在 `block_on` 或 `LocalSet` 中執行即可。
pub async fn sync_device<S: HistorySource>(
    store: &Store,
    device: &Device,
    source: &S,
    opts: SyncOptions,
    on_event: &mut dyn FnMut(SyncEvent),
) -> Result<SyncReport> {
    let since = store.sync_cursor(device.id)?;
    on_event(SyncEvent::Started {
        device: device.name.clone(),
        since,
    });

    // 總筆數只在首次全量同步時有參考價值;取不到就不顯示分母,不影響同步。
    let total = if since.is_none() {
        source.history_total().await.ok().flatten()
    } else {
        None
    };
    let jobs = fetch_history(source, since, opts.page_size, &mut |fetched| {
        on_event(SyncEvent::Fetched { fetched, total })
    })
    .await?;

    on_event(SyncEvent::Saving { jobs: jobs.len() });
    let counts = store.upsert_jobs(device.id, &jobs)?;

    let report = SyncReport {
        fetched: jobs.len(),
        counts,
    };
    on_event(SyncEvent::Finished(report));
    Ok(report)
}

// ───────────────── 檔案 (中繼資料 + 縮圖 + 選用的 G-code 本體) ─────────────────

/// 縮圖大小上限,避免異常檔案吃掉頻寬。
const MAX_THUMB_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStage {
    Metadata,
    Thumbnail,
    Gcode,
}

#[derive(Debug, Clone)]
pub enum FileSyncEvent {
    Started { device: String },
    /// 設備上共 `total` 個 G-code,符合勾選條件 `selected` 個,其中 `to_process` 個需要處理。
    Listed { total: usize, selected: usize, to_process: usize },
    /// 正在處理第 `index`/`total` 個 (只計需要處理的)。
    Working { index: usize, total: usize, path: String, stage: FileStage },
    /// G-code 下載中的位元組進度。
    Bytes { path: String, done: u64, total: Option<u64> },
    /// 單一步驟失敗不會中斷整體流程。
    Failed { path: String, error: String },
    Finished(FileSyncReport),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileSyncReport {
    pub total: usize,
    pub selected: usize,
    pub to_process: usize,
    /// 重新讀取中繼資料的檔案數。
    pub synced: usize,
    pub thumbnails: usize,
    pub gcodes: usize,
    pub failed: usize,
}

/// 使用者勾選的檔案範圍。全空代表全部。
#[derive(Debug, Clone, Default)]
pub struct FileFilter {
    /// 精確路徑 (GUI 勾選)。
    pub paths: Vec<String>,
    /// 路徑包含的文字,不分大小寫 (CLI 方便用)。
    pub contains: Option<String>,
}

impl FileFilter {
    pub fn allows(&self, path: &str) -> bool {
        if self.paths.is_empty() && self.contains.is_none() {
            return true;
        }
        self.paths.iter().any(|p| p == path)
            || self
                .contains
                .as_ref()
                .is_some_and(|c| path.to_lowercase().contains(&c.to_lowercase()))
    }
}

#[derive(Debug, Clone)]
pub struct FileSyncOptions {
    /// 即使正在列印也照常同步。
    pub force: bool,
    /// 下載縮圖 (預設開)。
    pub thumbnails: bool,
    /// 連同 G-code 本體一起下載 (**預設關**,使用者需明確勾選)。
    pub gcode: bool,
    pub filter: FileFilter,
}

impl Default for FileSyncOptions {
    fn default() -> Self {
        Self {
            force: false,
            thumbnails: true,
            gcode: false,
            filter: FileFilter::default(),
        }
    }
}

/// 同步 G-code 清單、中繼資料與縮圖;勾選 `gcode` 時再連同本體下載。
/// 一次處理一個檔案、一個請求;只處理新增、變動、或「剛勾選但尚未取得」的項目。
/// 預設在列印中直接中止,因為 Moonraker 首次解析中繼資料與讀取大檔都會增加主機負擔。
pub async fn sync_files<S: FileSource>(
    store: &Store,
    device: &Device,
    source: &S,
    blobs: &BlobStore,
    opts: &FileSyncOptions,
    on_event: &mut dyn FnMut(FileSyncEvent),
) -> Result<FileSyncReport> {
    on_event(FileSyncEvent::Started {
        device: device.name.clone(),
    });
    if !opts.force && source.is_printing().await? {
        return Err(Error::PrinterBusy);
    }

    let files = source.list_files().await?;
    let selected: Vec<_> = files.iter().filter(|f| opts.filter.allows(&f.path)).collect();

    struct Todo<'a> {
        file: &'a RemoteFile,
        state: Option<FileRecord>,
        changed: bool,
        need_thumb: bool,
        need_gcode: bool,
    }
    let mut todo = Vec::new();
    for f in &selected {
        let state = store.file_state(device.id, &f.path)?;
        let changed = state
            .as_ref()
            .map_or(true, |s| (s.size, s.modified) != (f.size, f.modified));
        let need_thumb = opts.thumbnails
            && (changed
                || state
                    .as_ref()
                    .is_some_and(|s| s.thumb_path.is_none() && largest_thumbnail(&s.metadata).is_some()));
        let need_gcode = opts.gcode
            && (changed || state.as_ref().is_some_and(|s| s.gcode_path.is_none()));
        if changed || need_thumb || need_gcode {
            todo.push(Todo { file: f, state, changed, need_thumb, need_gcode });
        }
    }

    let mut report = FileSyncReport {
        total: files.len(),
        selected: selected.len(),
        to_process: todo.len(),
        ..Default::default()
    };
    on_event(FileSyncEvent::Listed {
        total: report.total,
        selected: report.selected,
        to_process: report.to_process,
    });

    let n = todo.len();
    for (i, t) in todo.into_iter().enumerate() {
        let f = t.file;
        let working = |stage| FileSyncEvent::Working {
            index: i + 1,
            total: n,
            path: f.path.clone(),
            stage,
        };
        let fail = |on_event: &mut dyn FnMut(FileSyncEvent), report: &mut FileSyncReport, error: String| {
            report.failed += 1;
            on_event(FileSyncEvent::Failed { path: f.path.clone(), error });
        };

        // 沒變動就沿用已存的資料;有變動則舊的縮圖與 G-code 都視為過期。
        let (mut metadata, mut thumb_path, mut gcode_path) = match (&t.state, t.changed) {
            (Some(s), false) => (s.metadata.clone(), s.thumb_path.clone(), s.gcode_path.clone()),
            _ => (serde_json::Value::Null, None, None),
        };

        if t.changed {
            on_event(working(FileStage::Metadata));
            match source.file_metadata(&f.path).await {
                Ok(m) => {
                    metadata = m;
                    report.synced += 1;
                }
                Err(e) => {
                    fail(on_event, &mut report, e.to_string());
                    continue;
                }
            }
        }

        if t.need_thumb {
            if let Some(rel) = largest_thumbnail(&metadata) {
                on_event(working(FileStage::Thumbnail));
                match source.download(&join_dir(&f.path, &rel), MAX_THUMB_BYTES).await {
                    Ok(bytes) => match blobs.put(&bytes, ext_of(&rel)) {
                        Ok(p) => {
                            thumb_path = Some(p);
                            report.thumbnails += 1;
                        }
                        Err(e) => fail(on_event, &mut report, e.to_string()),
                    },
                    Err(e) => fail(on_event, &mut report, e.to_string()),
                }
            }
        }

        if t.need_gcode {
            on_event(working(FileStage::Gcode));
            let tmp = blobs.temp_path()?;
            let res = source
                .download_to(&f.path, &tmp, &mut |done, total| {
                    on_event(FileSyncEvent::Bytes { path: f.path.clone(), done, total })
                })
                .await;
            match res {
                Ok(info) if info.size == f.size => {
                    match blobs.commit_file(&tmp, &info.sha256, ext_of(&f.path)) {
                        Ok(p) => {
                            gcode_path = Some(p);
                            report.gcodes += 1;
                        }
                        Err(e) => fail(on_event, &mut report, e.to_string()),
                    }
                }
                Ok(info) => {
                    let _ = std::fs::remove_file(&tmp);
                    fail(
                        on_event,
                        &mut report,
                        format!("大小不符 (收到 {} bytes,預期 {};檔案可能在同步期間被修改)", info.size, f.size),
                    );
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    fail(on_event, &mut report, e.to_string());
                }
            }
        }

        store.upsert_file(
            device.id,
            &FileRecord {
                path: f.path.clone(),
                size: f.size,
                modified: f.modified,
                metadata,
                thumb_path,
                gcode_path,
            },
        )?;
    }

    on_event(FileSyncEvent::Finished(report));
    Ok(report)
}

/// 從 metadata 的 `thumbnails` 挑解析度最大的,回傳相對於 G-code 所在目錄的路徑。
fn largest_thumbnail(metadata: &serde_json::Value) -> Option<String> {
    metadata["thumbnails"]
        .as_array()?
        .iter()
        .filter_map(|t| {
            let rel = t["relative_path"].as_str()?;
            let area = t["width"].as_u64().unwrap_or(0) * t["height"].as_u64().unwrap_or(0);
            Some((area, rel))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, rel)| rel.to_string())
}

/// 清單預覽用的縮圖:挑「寬度 ≥ `min_width` 的最小一張」(省下 Pi 的傳輸量),都不夠大就用最大的。
/// 回傳 (gcodes 根目錄下的完整相對路徑, 副檔名)。
pub fn preview_thumbnail(gcode_path: &str, metadata: &serde_json::Value, min_width: u64) -> Option<(String, String)> {
    let list = metadata["thumbnails"].as_array()?;
    let candidates = list.iter().filter_map(|t| {
        let rel = t["relative_path"].as_str()?;
        Some((t["width"].as_u64().unwrap_or(0), t["height"].as_u64().unwrap_or(0), rel))
    });
    let pick = candidates
        .clone()
        .filter(|(w, _, _)| *w >= min_width)
        .min_by_key(|(w, h, _)| w * h)
        .or_else(|| candidates.max_by_key(|(w, h, _)| w * h))?;
    Some((join_dir(gcode_path, pick.2), ext_of(pick.2).to_string()))
}

/// 縮圖路徑是相對於 G-code 所在目錄,組成 gcodes 根目錄下的完整相對路徑。
fn join_dir(gcode_path: &str, rel: &str) -> String {
    match gcode_path.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{rel}"),
        None => rel.to_string(),
    }
}

fn ext_of(rel: &str) -> &str {
    rel.rsplit_once('.').map_or("png", |(_, e)| e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::NewDevice;
    use crate::moonraker::tests::{make_job, FakeSource};

    #[test]
    fn preview_thumbnail_prefers_smallest_adequate() {
        let m = json!({"thumbnails": [
            {"width": 32, "height": 32, "relative_path": ".thumbs/a-32x32.png"},
            {"width": 300, "height": 300, "relative_path": ".thumbs/a-300x300.png"},
            {"width": 128, "height": 128, "relative_path": ".thumbs/a-128x128.png"},
        ]});
        let (p, e) = preview_thumbnail("sub/a.gcode", &m, 100).unwrap();
        assert_eq!((p.as_str(), e.as_str()), ("sub/.thumbs/a-128x128.png", "png"));
        // 都不夠大 → 退而求其次用最大的
        let (p, _) = preview_thumbnail("a.gcode", &m, 1000).unwrap();
        assert_eq!(p, ".thumbs/a-300x300.png");
        assert!(preview_thumbnail("a.gcode", &json!({}), 100).is_none());
    }

    #[tokio::test]
    async fn first_then_incremental_sync() {
        let store = Store::open_in_memory().unwrap();
        let dev = store.add_device(NewDevice::new("A", "h")).unwrap();
        let mut src = FakeSource::with_count(120);

        let mut events = Vec::new();
        let r = sync_device(&store, &dev, &src, SyncOptions { page_size: 50 }, &mut |e| {
            events.push(e)
        })
        .await
        .unwrap();
        assert_eq!((r.fetched, r.counts.inserted), (120, 120));
        assert!(matches!(events.first(), Some(SyncEvent::Started { since: None, .. })));
        assert!(matches!(events.last(), Some(SyncEvent::Finished(_))));
        let fetched_events = events
            .iter()
            .filter(|e| matches!(e, SyncEvent::Fetched { .. }))
            .count();
        assert_eq!(fetched_events, 3); // 50 + 50 + 20

        // 第二次:只重抓游標之後 (最後一筆),其餘不重複
        src.jobs.push(make_job("fff", 1_700_000_000.0 + 120.0 * 100.0, "completed"));
        let r = sync_device(&store, &dev, &src, SyncOptions::default(), &mut |_| {})
            .await
            .unwrap();
        assert_eq!(r.fetched, 2); // 最後一筆舊資料 (緩衝內) + 新的一筆
        assert_eq!((r.counts.inserted, r.counts.unchanged), (1, 1));
        assert_eq!(store.list_jobs(None, 1000).unwrap().len(), 121);
    }


    // ── 檔案同步 ──

    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::cell::RefCell;

    use crate::moonraker::DownloadInfo;

    struct FakeFiles {
        printing: bool,
        files: RefCell<Vec<RemoteFile>>,
        calls: RefCell<Vec<String>>,
        /// 讓 G-code 下載回傳錯誤大小,模擬同步期間檔案被改動。
        wrong_size: bool,
    }

    impl FakeFiles {
        fn new(printing: bool) -> Self {
            let f = |p: &str, m: f64| RemoteFile { path: p.into(), size: 10, modified: m };
            Self {
                printing,
                files: RefCell::new(vec![f("a.gcode", 1.0), f("sub/b.gcode", 2.0), f("bad.gcode", 3.0)]),
                calls: RefCell::new(vec![]),
                wrong_size: false,
            }
        }
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl FileSource for FakeFiles {
        async fn is_printing(&self) -> Result<bool> {
            Ok(self.printing)
        }
        async fn list_files(&self) -> Result<Vec<RemoteFile>> {
            Ok(self.files.borrow().clone())
        }
        async fn file_metadata(&self, path: &str) -> Result<Value> {
            self.calls.borrow_mut().push(format!("meta {path}"));
            if path == "bad.gcode" {
                return Err(Error::Moonraker("boom".into()));
            }
            Ok(json!({"slicer": "X", "thumbnails": [
                {"width": 32, "height": 32, "relative_path": ".thumbs/small-32x32.png"},
                {"width": 300, "height": 300, "relative_path": ".thumbs/big-300x300.png"}]}))
        }
        async fn download(&self, path: &str, _max: u64) -> Result<Vec<u8>> {
            self.calls.borrow_mut().push(format!("dl {path}"));
            Ok(path.as_bytes().to_vec())
        }
        async fn download_to(
            &self,
            path: &str,
            dest: &std::path::Path,
            on_progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<DownloadInfo> {
            self.calls.borrow_mut().push(format!("gcode {path}"));
            let body = if self.wrong_size { vec![b'z'; 3] } else { vec![b'x'; 10] };
            std::fs::write(dest, &body)?;
            on_progress(body.len() as u64, Some(body.len() as u64));
            Ok(DownloadInfo {
                size: body.len() as u64,
                sha256: format!("{:x}", Sha256::digest(&body)),
            })
        }
    }

    struct Env {
        store: Store,
        dev: Device,
        blobs: BlobStore,
        _dir: tempfile::TempDir,
    }

    fn env() -> Env {
        let store = Store::open_in_memory().unwrap();
        let dev = store.add_device(NewDevice::new("A", "h")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        Env { store, dev, blobs: BlobStore::new(dir.path()), _dir: dir }
    }

    async fn run(e: &Env, src: &FakeFiles, opts: &FileSyncOptions) -> Result<FileSyncReport> {
        sync_files(&e.store, &e.dev, src, &e.blobs, opts, &mut |_| {}).await
    }

    #[tokio::test]
    async fn file_sync_is_incremental_and_tolerates_failures() {
        let e = env();
        let src = FakeFiles::new(false);
        let mut events = Vec::new();
        let r = sync_files(&e.store, &e.dev, &src, &e.blobs, &FileSyncOptions::default(), &mut |ev| {
            events.push(ev)
        })
        .await
        .unwrap();
        assert_eq!(
            r,
            FileSyncReport { total: 3, selected: 3, to_process: 3, synced: 2, thumbnails: 2, gcodes: 0, failed: 1 }
        );
        assert!(events.iter().any(|e| matches!(e, FileSyncEvent::Failed { path, .. } if path == "bad.gcode")));

        // 選最大的縮圖,且路徑相對於 G-code 所在目錄;預設完全不碰 G-code 本體
        let calls = src.calls();
        assert!(calls.contains(&"dl .thumbs/big-300x300.png".to_string()));
        assert!(calls.contains(&"dl sub/.thumbs/big-300x300.png".to_string()));
        assert!(!calls.iter().any(|c| c.contains("small") || c.starts_with("gcode")));
        let rows = e.store.list_files(None, 10).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.thumb_path.is_some() && r.gcode_path.is_none()));

        // 第二次:成功的不重抓,只重試失敗的那個
        src.calls.borrow_mut().clear();
        let r = run(&e, &src, &FileSyncOptions::default()).await.unwrap();
        assert_eq!((r.to_process, r.synced, r.failed), (1, 0, 1));
        assert_eq!(src.calls(), ["meta bad.gcode"]);

        // 檔案被修改 → 重抓該檔
        src.files.borrow_mut()[0].modified = 99.0;
        src.calls.borrow_mut().clear();
        let r = run(&e, &src, &FileSyncOptions::default()).await.unwrap();
        assert_eq!(r.to_process, 2);
        assert!(src.calls().contains(&"meta a.gcode".to_string()));
    }

    #[tokio::test]
    async fn gcode_download_is_opt_in_and_reuses_stored_metadata() {
        let e = env();
        let src = FakeFiles::new(false);
        run(&e, &src, &FileSyncOptions::default()).await.unwrap();
        src.calls.borrow_mut().clear();

        // 事後才勾選 G-code,且只勾 sub/b.gcode:不重抓中繼資料與縮圖,只下載該檔
        let opts = FileSyncOptions {
            gcode: true,
            filter: FileFilter { paths: vec!["sub/b.gcode".into()], contains: None },
            ..Default::default()
        };
        let r = run(&e, &src, &opts).await.unwrap();
        assert_eq!((r.selected, r.to_process, r.gcodes, r.synced), (1, 1, 1, 0));
        assert_eq!(src.calls(), ["gcode sub/b.gcode"]);
        let rows = e.store.list_files(None, 10).unwrap();
        let b = rows.iter().find(|r| r.path == "sub/b.gcode").unwrap();
        let rel = b.gcode_path.as_deref().unwrap();
        assert_eq!(std::fs::read(e.blobs.path_of(rel)).unwrap(), vec![b'x'; 10]);
        assert!(rows.iter().filter(|r| r.gcode_path.is_some()).count() == 1);
        assert!(b.thumb_path.is_some()); // 縮圖保留

        // 再跑一次:已下載的不重複下載
        src.calls.borrow_mut().clear();
        let r = run(&e, &src, &opts).await.unwrap();
        assert_eq!(r.to_process, 0);
        assert!(src.calls().is_empty());

        // 文字篩選 (不分大小寫):a.gcode 補下載,不會動到 sub/b.gcode
        let opts = FileSyncOptions {
            gcode: true,
            filter: FileFilter { paths: vec![], contains: Some("A.GCODE".into()) },
            ..Default::default()
        };
        let r = run(&e, &src, &opts).await.unwrap();
        assert_eq!(r.gcodes, 1);
        assert_eq!(src.calls(), ["gcode a.gcode"]);
    }

    #[tokio::test]
    async fn gcode_size_mismatch_is_rejected_and_cleaned_up() {
        let e = env();
        let mut src = FakeFiles::new(false);
        src.wrong_size = true;
        let opts = FileSyncOptions {
            gcode: true,
            thumbnails: false,
            filter: FileFilter { paths: vec!["a.gcode".into()], contains: None },
            ..Default::default()
        };
        let mut failures = Vec::new();
        let r = sync_files(&e.store, &e.dev, &src, &e.blobs, &opts, &mut |ev| {
            if let FileSyncEvent::Failed { error, .. } = ev {
                failures.push(error)
            }
        })
        .await
        .unwrap();
        assert_eq!((r.gcodes, r.failed), (0, 1));
        assert!(failures[0].contains("大小不符"));
        let row = &e.store.list_files(None, 10).unwrap()[0];
        assert!(row.gcode_path.is_none()); // 中繼資料仍保存,G-code 留待下次重試
        let leftovers = std::fs::read_dir(e.blobs.root().join("tmp")).map(|d| d.count()).unwrap_or(0);
        assert_eq!(leftovers, 0);
    }

    #[tokio::test]
    async fn file_sync_aborts_while_printing_unless_forced() {
        let e = env();
        let src = FakeFiles::new(true);
        let opts = FileSyncOptions { gcode: true, ..Default::default() };
        let err = run(&e, &src, &opts).await.unwrap_err();
        assert!(matches!(err, Error::PrinterBusy));
        assert!(src.calls().is_empty());

        let r = run(&e, &src, &FileSyncOptions { force: true, ..opts }).await.unwrap();
        assert_eq!((r.synced, r.gcodes), (2, 2));
    }
}
