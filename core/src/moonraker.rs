use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::device::Device;
use crate::error::{Error, Result};
use crate::history::{HistoryJob, HistoryPage};

/// Pi 4B 效能有限:預設小分頁、每次請求間隔 250 ms。
pub const DEFAULT_PAGE_SIZE: u32 = 50;
pub const DEFAULT_MIN_INTERVAL: Duration = Duration::from_millis(250);

/// 歷史資料來源。真實實作是 [`MoonrakerClient`],測試可換成假資料。
#[allow(async_fn_in_trait)]
pub trait HistorySource {
    /// 依開始時間遞增排序,回傳 `since` 之後、從第 `start` 筆起最多 `limit` 筆。
    async fn history_page(&self, since: Option<f64>, start: u32, limit: u32)
        -> Result<HistoryPage>;

    /// 設備上 history 的總筆數,僅供進度顯示;取不到就回 `None`。
    async fn history_total(&self) -> Result<Option<u64>> {
        Ok(None)
    }
}

/// 設備上的 G-code 檔案 (來自 `/server/files/list`)。
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteFile {
    pub path: String,
    pub size: u64,
    pub modified: f64,
}

/// 檔案來源:列表、中繼資料、下載。真實實作是 [`MoonrakerClient`]。
#[allow(async_fn_in_trait)]
pub trait FileSource {
    async fn is_printing(&self) -> Result<bool>;
    async fn list_files(&self) -> Result<Vec<RemoteFile>>;
    async fn file_metadata(&self, path: &str) -> Result<Value>;
    /// 下載 gcodes 根目錄下的小檔 (縮圖) 到記憶體;超過 `max_bytes` 就放棄。
    async fn download(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>>;
    /// 串流下載大檔 (G-code) 到 `dest`,邊寫邊算 SHA-256,不整檔載入記憶體。
    /// `on_progress(已下載 bytes, 總 bytes)` 約每 100 ms 呼叫一次。
    async fn download_to(
        &self,
        path: &str,
        dest: &std::path::Path,
        on_progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<DownloadInfo>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadInfo {
    pub size: u64,
    pub sha256: String,
}

pub const DEFAULT_MAX_BYTES_PER_SEC: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub api_key: Option<String>,
    /// 相鄰兩次請求的最短間隔,用來限速以減輕印表機主機負擔。
    pub min_interval: Duration,
    /// 下載速率上限 (bytes/秒);`None` 為不限。
    pub max_bytes_per_sec: Option<u64>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            api_key: None,
            min_interval: DEFAULT_MIN_INTERVAL,
            max_bytes_per_sec: Some(DEFAULT_MAX_BYTES_PER_SEC),
        }
    }
}

/// 唯讀的 Moonraker HTTP client:只發 GET,不控制機器;
/// 請求一律依序進行 (呼叫端逐一 await),並強制最短間隔。
pub struct MoonrakerClient {
    http: reqwest::Client,
    base: String,
    opts: ClientOptions,
    last_request: Mutex<Option<Instant>>,
}

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub moonraker_version: Option<String>,
    pub klippy_state: Option<String>,
}

impl MoonrakerClient {
    pub fn new(host: &str, port: u16, opts: ClientOptions) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(1)
            .build()?;
        // IPv6 字面位址需加方括號
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        Ok(Self {
            http,
            base: format!("http://{host}:{port}"),
            opts,
            last_request: Mutex::new(None),
        })
    }

    pub fn for_device(device: &Device, opts: ClientOptions) -> Result<Self> {
        Self::new(&device.host, device.moonraker_port, opts)
    }

    /// 預約下一個請求時段,必要時等待,確保與前一個請求至少相隔 `min_interval`。
    async fn throttle(&self) {
        let wait = {
            let mut last = self.last_request.lock().unwrap();
            let now = Instant::now();
            let wait = last
                .map(|t| self.opts.min_interval.saturating_sub(now.duration_since(t)))
                .unwrap_or_default();
            *last = Some(now + wait);
            wait
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    fn request(&self, url: reqwest::Url) -> reqwest::RequestBuilder {
        let req = self.http.get(url);
        match &self.opts.api_key {
            Some(key) => req.header("X-Api-Key", key),
            None => req,
        }
    }

    /// 組出 `/server/files/gcodes/<path>`,各段自動做百分比編碼 (檔名可含空白、中文)。
    fn gcode_url(&self, path: &str) -> Result<reqwest::Url> {
        let mut url = reqwest::Url::parse(&self.base)
            .map_err(|e| Error::Moonraker(format!("無效的位址 {}: {e}", self.base)))?;
        url.path_segments_mut()
            .map_err(|_| Error::Moonraker("無效的位址".into()))?
            .extend(["server", "files", "gcodes"])
            .extend(path.split('/').filter(|s| !s.is_empty()));
        Ok(url)
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.throttle().await;
        let url = reqwest::Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| Error::Moonraker(format!("無效的位址: {e}")))?;
        let req = self.request(url).query(query);
        let mut body: Value = req.send().await?.error_for_status()?.json().await?;
        body.get_mut("result")
            .map(Value::take)
            .ok_or_else(|| Error::Moonraker(format!("{path} 回應缺少 result")))
    }

    /// 測試連線並取得版本資訊。
    /// 目前的列印狀態 (`print_stats.state`:standby / printing / paused / complete / cancelled / error),唯讀。
    pub async fn print_state(&self) -> Result<String> {
        let r = self
            .get("/printer/objects/query", &[("print_stats", String::new())])
            .await?;
        Ok(r["status"]["print_stats"]["state"].as_str().unwrap_or("").to_string())
    }

    pub async fn server_info(&self) -> Result<ServerInfo> {
        let r = self.get("/server/info", &[]).await?;
        let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
        Ok(ServerInfo {
            moonraker_version: s("moonraker_version"),
            klippy_state: s("klippy_state"),
        })
    }
}

impl HistorySource for MoonrakerClient {
    async fn history_page(
        &self,
        since: Option<f64>,
        start: u32,
        limit: u32,
    ) -> Result<HistoryPage> {
        let mut q = vec![
            ("limit", limit.to_string()),
            ("start", start.to_string()),
            ("order", "asc".to_string()),
        ];
        if let Some(t) = since {
            q.push(("since", t.to_string()));
        }
        let result = self.get("/server/history/list", &q).await?;
        HistoryPage::from_result(&result)
    }

    async fn history_total(&self) -> Result<Option<u64>> {
        let r = self.get("/server/history/totals", &[]).await?;
        // 真機回傳浮點數 (258.0)
        Ok(r["job_totals"]["total_jobs"].as_f64().map(|n| n as u64))
    }
}

impl FileSource for MoonrakerClient {
    async fn is_printing(&self) -> Result<bool> {
        Ok(matches!(self.print_state().await?.as_str(), "printing" | "paused"))
    }

    async fn list_files(&self) -> Result<Vec<RemoteFile>> {
        let r = self
            .get("/server/files/list", &[("root", "gcodes".to_string())])
            .await?;
        let items = r
            .as_array()
            .ok_or_else(|| Error::Moonraker("files/list 回應不是陣列".into()))?;
        let mut out = Vec::with_capacity(items.len());
        for it in items {
            let Some(path) = it["path"].as_str() else { continue };
            // 只收 G-code,略過縮圖等附屬檔案
            let lower = path.to_ascii_lowercase();
            let is_gcode = [".gcode", ".gco", ".g"].iter().any(|e| lower.ends_with(e));
            if !is_gcode || lower.split('/').any(|seg| seg.starts_with(".thumbs")) {
                continue;
            }
            out.push(RemoteFile {
                path: path.to_string(),
                size: it["size"].as_u64().unwrap_or(0),
                modified: it["modified"].as_f64().unwrap_or(0.0),
            });
        }
        Ok(out)
    }

    async fn file_metadata(&self, path: &str) -> Result<Value> {
        self.get("/server/files/metadata", &[("filename", path.to_string())])
            .await
    }

    async fn download(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>> {
        self.throttle().await;
        let mut resp = self
            .request(self.gcode_url(path)?)
            .send()
            .await?
            .error_for_status()?;
        if resp.content_length().is_some_and(|n| n > max_bytes) {
            return Err(Error::Moonraker(format!("{path} 超過大小上限 {max_bytes} bytes")));
        }
        let started = Instant::now();
        let mut buf = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            buf.extend_from_slice(&chunk);
            if buf.len() as u64 > max_bytes {
                return Err(Error::Moonraker(format!("{path} 超過大小上限 {max_bytes} bytes")));
            }
            self.pace(buf.len() as u64, started).await;
        }
        Ok(buf)
    }

    async fn download_to(
        &self,
        path: &str,
        dest: &std::path::Path,
        on_progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<DownloadInfo> {
        use sha2::{Digest, Sha256};
        use std::io::Write;

        self.throttle().await;
        let mut resp = self
            .request(self.gcode_url(path)?)
            .send()
            .await?
            .error_for_status()?;
        let total = resp.content_length();

        let mut out = std::io::BufWriter::new(std::fs::File::create(dest)?);
        let mut hasher = Sha256::new();
        let (mut written, started) = (0u64, Instant::now());
        let mut last_report = Instant::now();
        on_progress(0, total);
        // 失敗時由呼叫端刪除暫存檔
        while let Some(chunk) = resp.chunk().await? {
            out.write_all(&chunk)?;
            hasher.update(&chunk);
            written += chunk.len() as u64;
            self.pace(written, started).await;
            if last_report.elapsed() >= Duration::from_millis(100) {
                on_progress(written, total);
                last_report = Instant::now();
            }
        }
        out.flush()?;
        on_progress(written, total);
        Ok(DownloadInfo {
            size: written,
            sha256: format!("{:x}", hasher.finalize()),
        })
    }
}

impl MoonrakerClient {
    /// 速率限制:已收 `written` bytes 理應花的時間 > 實際耗時,就睡到差額補齊。
    async fn pace(&self, written: u64, started: Instant) {
        if let Some(rate) = self.opts.max_bytes_per_sec.filter(|r| *r > 0) {
            let should = Duration::from_secs_f64(written as f64 / rate as f64);
            if let Some(wait) = should.checked_sub(started.elapsed()) {
                tokio::time::sleep(wait).await;
            }
        }
    }
}

/// 取回 `since` 之後的所有 history,逐頁抓到不足一頁為止。
/// 每抓完一頁呼叫 `on_page(累計筆數)`。
pub async fn fetch_history<S: HistorySource>(
    source: &S,
    since: Option<f64>,
    page_size: u32,
    on_page: &mut dyn FnMut(usize),
) -> Result<Vec<HistoryJob>> {
    let page_size = page_size.max(1);
    let mut all = Vec::new();
    let mut start = 0u32;
    loop {
        let page = source.history_page(since, start, page_size).await?;
        let n = page.jobs.len() as u32;
        all.extend(page.jobs);
        on_page(all.len());
        if n < page_size {
            return Ok(all);
        }
        start += n;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// 以記憶體資料模擬 Moonraker 的 since / start / limit 行為。
    pub struct FakeSource {
        pub jobs: Vec<HistoryJob>,
    }

    impl FakeSource {
        pub fn with_count(n: usize) -> Self {
            let jobs = (0..n)
                .map(|i| {
                    make_job(
                        &format!("{i:06x}"),
                        1_700_000_000.0 + i as f64 * 100.0,
                        "completed",
                    )
                })
                .collect();
            Self { jobs }
        }
    }

    pub fn make_job(id: &str, start: f64, status: &str) -> HistoryJob {
        HistoryJob::from_value(json!({
            "job_id": id, "filename": format!("{id}.gcode"), "status": status,
            "start_time": start, "end_time": null,
            "print_duration": 1.0, "total_duration": 2.0, "filament_used": 3.0
        }))
        .unwrap()
    }

    impl HistorySource for FakeSource {
        async fn history_page(
            &self,
            since: Option<f64>,
            start: u32,
            limit: u32,
        ) -> Result<HistoryPage> {
            let jobs = self
                .jobs
                .iter()
                .filter(|j| since.map_or(true, |s| j.start_time.unwrap_or(0.0) > s))
                .skip(start as usize)
                .take(limit as usize)
                .cloned()
                .collect();
            Ok(HistoryPage { jobs })
        }

        async fn history_total(&self) -> Result<Option<u64>> {
            Ok(Some(self.jobs.len() as u64))
        }
    }

    #[tokio::test]
    async fn fetches_across_page_boundaries_and_reports_progress() {
        for n in [0, 1, 49, 50, 51, 120] {
            let src = FakeSource::with_count(n);
            let mut seen = Vec::new();
            let got = fetch_history(&src, None, 50, &mut |c| seen.push(c))
                .await
                .unwrap();
            assert_eq!(got.len(), n, "n={n}");
            assert_eq!(*seen.last().unwrap(), n);
        }
    }

    #[tokio::test]
    async fn since_filters() {
        let src = FakeSource::with_count(10);
        let got = fetch_history(&src, Some(1_700_000_000.0 + 450.0), 50, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(got.len(), 5); // i = 5..9
    }

    #[test]
    fn ipv6_host_is_bracketed() {
        let c = MoonrakerClient::new("fe80::1", 7125, ClientOptions::default()).unwrap();
        assert_eq!(c.base, "http://[fe80::1]:7125");
        let c = MoonrakerClient::new("md01.local", 80, ClientOptions::default()).unwrap();
        assert_eq!(c.base, "http://md01.local:80");
    }

    #[tokio::test]
    async fn throttle_enforces_min_interval() {
        let c = MoonrakerClient::new(
            "x",
            80,
            ClientOptions {
                min_interval: Duration::from_millis(60),
                ..Default::default()
            },
        )
        .unwrap();
        let t0 = Instant::now();
        c.throttle().await; // 第一次不等待
        c.throttle().await;
        c.throttle().await;
        assert!(t0.elapsed() >= Duration::from_millis(120), "{:?}", t0.elapsed());
    }
}
