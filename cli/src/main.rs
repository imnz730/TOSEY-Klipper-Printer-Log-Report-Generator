use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use extractor_core::{
    build_report, html_to_pdf, render_html, render_xlsx, ReportSpec, Section, sync_device, sync_files, BlobStore, ClientOptions, DataDir, Device, DevicePatch, FileFilter,
    FileStage, FileSyncEvent, FileSyncOptions, MoonrakerClient, NewDevice, Store, SyncEvent,
    SyncOptions,
};

#[derive(Parser)]
#[command(name = "klipper-extract", version, about = "TOSEY Print Report Generator — Klipper / RatOS 列印紀錄擷取、分析與報告")]
struct Cli {
    /// 資料目錄 (預設為系統應用程式資料夾)
    #[arg(long, global = true, env = "KLIPPER_EXTRACT_DATA_DIR")]
    data_dir: Option<PathBuf>,

    /// Moonraker API key (設備有啟用授權時才需要)
    #[arg(long, global = true, env = "MOONRAKER_API_KEY", hide_env_values = true)]
    api_key: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 管理設備 (客戶機台) 的連線資料
    #[command(subcommand)]
    Device(DeviceCommand),
    /// 測試與設備 Moonraker 的連線
    Ping { device: String },
    /// 同步列印紀錄 (一次一台、一次一個請求,並限速以減輕 Pi 的負擔)
    Sync {
        /// 設備名稱或 id;搭配 --all 時省略
        device: Option<String>,
        /// 依序同步所有設備
        #[arg(long, conflicts_with = "device")]
        all: bool,
        /// 相鄰請求的最短間隔 (毫秒)
        #[arg(long, default_value_t = 250)]
        interval_ms: u64,
        /// 每次請求的筆數
        #[arg(long, default_value_t = extractor_core::moonraker::DEFAULT_PAGE_SIZE)]
        page_size: u32,
    },
    /// 同步 G-code 清單、中繼資料與縮圖 (一次一個檔案;不下載 G-code 本體)
    SyncFiles {
        /// 設備名稱或 id;搭配 --all 時省略
        device: Option<String>,
        #[arg(long, conflicts_with = "device")]
        all: bool,
        /// 相鄰請求的最短間隔 (毫秒)
        #[arg(long, default_value_t = 250)]
        interval_ms: u64,
        /// 下載速率上限 (KiB/秒),0 為不限
        #[arg(long, default_value_t = 2048)]
        max_kib_per_sec: u64,
        /// 即使機器正在列印也照常同步
        #[arg(long)]
        force: bool,
        /// 不下載縮圖
        #[arg(long)]
        no_thumbnails: bool,
        /// 連同 G-code 檔案本體一起下載 (預設不下載;檔案大,Pi 負擔較重)
        #[arg(long)]
        gcode: bool,
        /// 只處理這個路徑的檔案 (可重複指定)
        #[arg(long = "file", value_name = "路徑")]
        files: Vec<String>,
        /// 只處理路徑包含此文字的檔案 (不分大小寫)
        #[arg(long = "match", value_name = "文字")]
        contains: Option<String>,
    },
    /// 產生報告 (HTML、XLSX、PDF)
    Report(Box<ReportArgs>),
    /// 列出本機已同步的 G-code 檔案
    Files {
        device: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// 列出本機已同步的列印紀錄
    Jobs {
        /// 設備名稱或 id;省略則列出全部
        device: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// 顯示資料目錄位置
    Info,
}

#[derive(Subcommand)]
enum DeviceCommand {
    /// 新增設備
    Add {
        /// 顯示名稱,分析報告會用它標示資料來源 (如「客戶A-1號機」)
        name: String,
        /// IP、主機名稱或網址 (如 192.168.1.50、md01.local、http://md01.local/);網址中的埠號會套用
        host: String,
        #[command(flatten)]
        opts: AddOpts,
    },
    /// 列出所有設備
    List,
    /// 顯示單一設備 (名稱或 id)
    Show { device: String },
    /// 修改設備 (只改有指定的欄位)
    Edit {
        /// 名稱或 id
        device: String,
        #[arg(long)]
        name: Option<String>,
        /// IP、主機名稱或網址
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        moonraker_port: Option<u16>,
        #[arg(long)]
        ssh_port: Option<u16>,
        #[arg(long)]
        ssh_user: Option<String>,
        #[arg(long, conflicts_with = "clear_note")]
        note: Option<String>,
        #[arg(long)]
        clear_note: bool,
    },
    /// 刪除設備 (已有列印紀錄者無法刪除)
    Remove { device: String },
}

#[derive(Args)]
struct ReportArgs {
    /// 列出可選的欄位後結束
    #[arg(long)]
    list_fields: bool,
    /// 讀取已存的報告設定 (JSON) 作為基礎,其餘旗標會覆蓋它
    #[arg(long, value_name = "檔案")]
    spec: Option<PathBuf>,
    /// 把這次的設定存成範本 (JSON),下次用 --spec 重複使用
    #[arg(long, value_name = "檔案")]
    save_spec: Option<PathBuf>,
    /// 輸出檔,依副檔名決定格式:.html / .xlsx (LibreOffice、Excel 可開) / .pdf。可重複指定一次輸出多種
    #[arg(long, short, default_value = "report.html")]
    out: Vec<PathBuf>,
    #[arg(long)]
    title: Option<String>,
    /// 報告內的說明文字
    #[arg(long)]
    note: Option<String>,
    /// 設備名稱或 id (可重複);省略 = 全部設備
    #[arg(long = "device")]
    devices: Vec<String>,
    /// 起日 YYYY-MM-DD (含)
    #[arg(long)]
    from: Option<String>,
    /// 迄日 YYYY-MM-DD (含當天)
    #[arg(long)]
    to: Option<String>,
    /// 只含這些狀態 (可重複),如 completed、cancelled
    #[arg(long = "status")]
    statuses: Vec<String>,
    /// 只含這個檔名 (可重複)
    #[arg(long = "file")]
    files: Vec<String>,
    /// 只含檔名包含此文字者 (不分大小寫)
    #[arg(long = "match")]
    contains: Option<String>,
    /// 把所有未完成的列印結果 (取消、錯誤、中斷…) 歸類為「測試研發」,且不計成功率
    #[arg(long)]
    unfinished_as_rnd: bool,
    /// 欄位 key,逗號分隔,順序即顯示順序 (見 --list-fields)
    #[arg(long, value_delimiter = ',')]
    columns: Vec<String>,
    /// 章節,逗號分隔:summary, status, materials, table (縮圖請用 --columns 加入 thumbnail 欄;thumbnails 為舊版相容寫法)
    #[arg(long, value_delimiter = ',')]
    sections: Vec<String>,
}

#[derive(Args)]
struct AddOpts {
    #[arg(long, default_value_t = extractor_core::device::DEFAULT_MOONRAKER_PORT)]
    moonraker_port: u16,
    #[arg(long, default_value_t = extractor_core::device::DEFAULT_SSH_PORT)]
    ssh_port: u16,
    #[arg(long, default_value = extractor_core::device::DEFAULT_SSH_USER)]
    ssh_user: String,
    #[arg(long)]
    note: Option<String>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    let data = DataDir::resolve(cli.data_dir.as_deref())?;

    match cli.command {
        Command::Info => {
            println!("資料目錄: {}", data.root().display());
            println!("資料庫:   {}", data.db_path().display());
        }
        Command::Device(cmd) => run_device(&Store::open(&data.db_path())?, cmd)?,
        Command::Ping { device } => {
            let store = Store::open(&data.db_path())?;
            let d = store.find_device(&device)?;
            let client = MoonrakerClient::for_device(&d, client_opts(cli.api_key, 0))?;
            eprintln!("連線 {}:{} …", d.host, d.moonraker_port);
            let info = client.server_info().await?;
            println!(
                "OK  Moonraker {}  Klippy: {}",
                info.moonraker_version.as_deref().unwrap_or("?"),
                info.klippy_state.as_deref().unwrap_or("?")
            );
        }
        Command::Sync {
            device,
            all,
            interval_ms,
            page_size,
        } => {
            let store = Store::open(&data.db_path())?;
            let targets = match (device, all) {
                (Some(key), _) => vec![store.find_device(&key)?],
                (None, true) => store.list_devices()?,
                (None, false) => anyhow::bail!("請指定設備名稱,或使用 --all"),
            };
            if targets.is_empty() {
                anyhow::bail!("尚無設備,請先用 `device add` 新增");
            }
            let total = targets.len();
            let mut failed = 0;
            // 設備一台一台依序處理,不平行
            for (i, d) in targets.iter().enumerate() {
                eprintln!("[{}/{}] {} ({}:{})", i + 1, total, d.name, d.host, d.moonraker_port);
                if let Err(e) = sync_one(&store, d, cli.api_key.clone(), interval_ms, page_size).await
                {
                    eprintln!("  失敗: {e}");
                    failed += 1;
                }
            }
            if failed > 0 {
                anyhow::bail!("{failed}/{total} 台同步失敗");
            }
        }
        Command::SyncFiles {
            device,
            all,
            interval_ms,
            max_kib_per_sec,
            force,
            no_thumbnails,
            gcode,
            files,
            contains,
        } => {
            let store = Store::open(&data.db_path())?;
            let blobs = BlobStore::new(data.blobs_dir());
            let file_opts = FileSyncOptions {
                force,
                thumbnails: !no_thumbnails,
                gcode,
                filter: FileFilter { paths: files, contains },
            };
            let targets = match (device, all) {
                (Some(key), _) => vec![store.find_device(&key)?],
                (None, true) => store.list_devices()?,
                (None, false) => anyhow::bail!("請指定設備名稱,或使用 --all"),
            };
            if targets.is_empty() {
                anyhow::bail!("尚無設備,請先用 `device add` 新增");
            }
            let total = targets.len();
            let mut failed = 0;
            for (i, d) in targets.iter().enumerate() {
                eprintln!("[{}/{}] {} ({}:{})", i + 1, total, d.name, d.host, d.moonraker_port);
                let mut opts = client_opts(cli.api_key.clone(), interval_ms);
                opts.max_bytes_per_sec = (max_kib_per_sec > 0).then(|| max_kib_per_sec * 1024);
                if let Err(e) = sync_files_one(&store, d, &blobs, opts, &file_opts).await {
                    eprintln!("  失敗: {e}");
                    failed += 1;
                }
            }
            if failed > 0 {
                anyhow::bail!("{failed}/{total} 台同步失敗");
            }
        }
        Command::Report(args) => run_report(&data, *args)?,
        Command::Files { device, limit } => {
            let store = Store::open(&data.db_path())?;
            let id = device.map(|k| store.find_device(&k)).transpose()?.map(|d| d.id);
            let rows = store.list_files(id, limit)?;
            if rows.is_empty() {
                println!("沒有檔案紀錄。先執行 `sync-files`。");
            }
            for r in rows {
                println!(
                    "{:<16} {}  {:>9.1} KB  {}{}  {}",
                    r.device_name,
                    fmt_time(Some(r.modified)),
                    r.size as f64 / 1024.0,
                    if r.thumb_path.is_some() { "圖" } else { "　" },
                    if r.gcode_path.is_some() { "碼" } else { "　" },
                    r.path
                );
            }
        }
        Command::Jobs { device, limit } => {
            let store = Store::open(&data.db_path())?;
            let id = device.map(|k| store.find_device(&k)).transpose()?.map(|d| d.id);
            let rows = store.list_jobs(id, limit)?;
            if rows.is_empty() {
                println!("沒有紀錄。先執行 `sync`。");
            }
            for r in rows {
                println!(
                    "{:<16} {}  {:<14} {:>8}  {:>7.1} m  {}",
                    r.device_name,
                    fmt_time(r.start_time),
                    r.status,
                    fmt_duration(r.print_duration),
                    r.filament_used.unwrap_or(0.0) / 1000.0,
                    r.filename
                );
            }
        }
    }
    Ok(())
}

fn run_report(data: &DataDir, a: ReportArgs) -> Result<()> {
    use anyhow::Context;
    use extractor_core::report::fields::FIELDS;

    if a.list_fields {
        for f in FIELDS {
            println!("{:<24} {}", f.key, f.label);
        }
        return Ok(());
    }

    let store = Store::open(&data.db_path())?;
    let mut spec: ReportSpec = match &a.spec {
        Some(p) => serde_json::from_str(
            &std::fs::read_to_string(p).with_context(|| format!("讀取 {} 失敗", p.display()))?,
        )
        .with_context(|| format!("{} 不是有效的報告設定", p.display()))?,
        None => ReportSpec::default(),
    };

    if let Some(t) = a.title {
        spec.title = t;
    }
    if let Some(n) = a.note {
        spec.notes = n;
    }
    if !a.devices.is_empty() {
        spec.device_ids = a
            .devices
            .iter()
            .map(|k| Ok(store.find_device(k)?.id))
            .collect::<Result<_>>()?;
    }
    if let Some(d) = &a.from {
        spec.from = Some(local_midnight(d, 0)?);
    }
    if let Some(d) = &a.to {
        spec.to = Some(local_midnight(d, 1)?); // 含當天 → 取隔天 0 點為不含的上界
    }
    if !a.statuses.is_empty() {
        spec.statuses = a.statuses;
    }
    if !a.files.is_empty() {
        spec.filenames = a.files;
    }
    if a.contains.is_some() {
        spec.filename_contains = a.contains;
    }
    if a.unfinished_as_rnd {
        spec.unfinished_as_rnd = true;
    }
    if !a.columns.is_empty() {
        spec.columns = a.columns;
    }
    if !a.sections.is_empty() {
        spec.sections = a
            .sections
            .iter()
            .map(|s| match s.as_str() {
                "summary" => Ok(Section::Summary),
                "status" => Ok(Section::StatusBreakdown),
                "materials" => Ok(Section::Materials),
                "thumbnails" => Ok(Section::Thumbnails),
                "table" => Ok(Section::JobsTable),
                other => anyhow::bail!("未知的章節: {other} (可用: summary, status, materials, table, thumbnails)"),
            })
            .collect::<Result<_>>()?;
    }
    spec.utc_offset_minutes = chrono::Local::now().offset().local_minus_utc() / 60;

    let now = chrono::Utc::now().timestamp() as f64;
    let blobs = BlobStore::new(data.blobs_dir());
    let report = build_report(&store, &blobs, &spec, now)?;

    // 先檢查所有輸出格式都認得,免得做到一半才失敗
    let kinds = a
        .out
        .iter()
        .map(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            match ext.as_str() {
                "html" | "htm" | "xlsx" | "pdf" => Ok(ext),
                _ => anyhow::bail!("無法從副檔名判斷格式: {} (支援 .html .xlsx .pdf)", p.display()),
            }
        })
        .collect::<Result<Vec<_>>>()?;

    let html = render_html(&report);
    for (path, ext) in a.out.iter().zip(&kinds) {
        match ext.as_str() {
            "xlsx" => std::fs::write(path, render_xlsx(&report)?),
            "pdf" => {
                eprintln!("  轉換 PDF (使用本機 Edge/Chrome) …");
                html_to_pdf(&html, path)?;
                Ok(())
            }
            _ => std::fs::write(path, &html),
        }
        .with_context(|| format!("寫入 {} 失敗", path.display()))?;
        println!(
            "已產生報告: {} ({} 筆工作,{} 台設備)",
            path.display(),
            report.rows.len(),
            report.devices.len()
        );
    }

    if let Some(p) = &a.save_spec {
        std::fs::write(p, serde_json::to_string_pretty(&spec)?)?;
        println!("已儲存報告設定: {}", p.display());
    }
    Ok(())
}

/// `YYYY-MM-DD` 的本地 0 點 (Unix 秒),可加天數。
fn local_midnight(date: &str, plus_days: i64) -> Result<f64> {
    use chrono::TimeZone;
    let d = chrono::NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .map_err(|_| anyhow::anyhow!("日期格式需為 YYYY-MM-DD: {date}"))?
        + chrono::Days::new(plus_days as u64);
    let dt = chrono::Local
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).expect("valid"))
        .earliest()
        .ok_or_else(|| anyhow::anyhow!("無效的本地時間: {date}"))?;
    Ok(dt.timestamp() as f64)
}

fn client_opts(api_key: Option<String>, interval_ms: u64) -> ClientOptions {
    ClientOptions {
        api_key,
        min_interval: Duration::from_millis(interval_ms),
        ..Default::default()
    }
}

async fn sync_files_one(
    store: &Store,
    device: &Device,
    blobs: &BlobStore,
    opts: ClientOptions,
    file_opts: &FileSyncOptions,
) -> Result<()> {
    let client = MoonrakerClient::for_device(device, opts)?;
    let (mut idx, mut tot) = (0usize, 0usize);
    let mut on_event = |e: FileSyncEvent| match e {
        FileSyncEvent::Started { .. } => eprintln!(
            "  檢查印表機狀態並取得檔案清單 … (縮圖: {},G-code 本體: {})",
            if file_opts.thumbnails { "是" } else { "否" },
            if file_opts.gcode { "是" } else { "否" }
        ),
        FileSyncEvent::Listed { total, selected, to_process } => eprintln!(
            "  設備上共 {total} 個 G-code,勾選 {selected} 個,需要處理 {to_process} 個"
        ),
        FileSyncEvent::Working { index, total, path, stage } => {
            (idx, tot) = (index, total);
            let what = match stage {
                FileStage::Metadata => "讀取中繼資料",
                FileStage::Thumbnail => "下載縮圖",
                FileStage::Gcode => "下載 G-code",
            };
            eprint!("\r  [{index}/{total}] {what}: {path}\x1b[K");
        }
        FileSyncEvent::Bytes { path, done, total } => {
            let pct = total
                .filter(|t| *t > 0)
                .map(|t| format!(" {:>3}%", done * 100 / t))
                .unwrap_or_default();
            eprint!(
                "\r  [{idx}/{tot}] 下載 G-code: {path}  {:.1}/{} MB{pct}\x1b[K",
                done as f64 / 1_048_576.0,
                total.map_or("?".into(), |t| format!("{:.1}", t as f64 / 1_048_576.0))
            );
        }
        FileSyncEvent::Failed { path, error } => eprintln!("\n  ! {path}: {error}"),
        FileSyncEvent::Finished(r) => eprintln!(
            "\n  完成:中繼資料 {} / 縮圖 {} / G-code {} / 失敗 {}",
            r.synced, r.thumbnails, r.gcodes, r.failed
        ),
    };
    sync_files(store, device, &client, blobs, file_opts, &mut on_event).await?;
    Ok(())
}

async fn sync_one(
    store: &Store,
    device: &Device,
    api_key: Option<String>,
    interval_ms: u64,
    page_size: u32,
) -> Result<()> {
    let client = MoonrakerClient::for_device(device, client_opts(api_key, interval_ms))?;
    let mut full = false;
    let mut on_event = |e: SyncEvent| match e {
        SyncEvent::Started { since, .. } => {
            full = since.is_none();
            eprintln!(
                "  {}",
                if full { "首次全量同步" } else { "增量同步 (只抓上次之後的紀錄)" }
            );
        }
        SyncEvent::Fetched { fetched, total } => {
            let t = total.map(|t| format!(" / {t}")).unwrap_or_default();
            eprint!("\r  從設備取得 {fetched}{t} 筆 …   ");
        }
        SyncEvent::Saving { jobs } => eprintln!("\n  寫入本機資料庫 ({jobs} 筆) …"),
        SyncEvent::Finished(r) => eprintln!(
            "  完成:新增 {} / 更新 {} / 未變 {}",
            r.counts.inserted, r.counts.updated, r.counts.unchanged
        ),
    };
    sync_device(store, device, &client, SyncOptions { page_size }, &mut on_event).await?;
    Ok(())
}

fn fmt_time(t: Option<f64>) -> String {
    t.and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0))
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "-".into())
}

fn fmt_duration(secs: Option<f64>) -> String {
    match secs {
        Some(s) if s >= 0.0 => {
            let s = s as u64;
            format!("{}h{:02}m", s / 3600, (s % 3600) / 60)
        }
        _ => "-".into(),
    }
}

fn run_device(store: &Store, cmd: DeviceCommand) -> Result<()> {
    match cmd {
        DeviceCommand::Add { name, host, opts } => {
            let mut new = NewDevice::new(name, host);
            new.moonraker_port = opts.moonraker_port;
            new.ssh_port = opts.ssh_port;
            new.ssh_user = opts.ssh_user;
            new.note = opts.note;
            let d = store.add_device(new)?;
            println!("已新增設備 #{} {}", d.id, d.name);
        }
        DeviceCommand::List => {
            let devices = store.list_devices()?;
            if devices.is_empty() {
                println!("尚無設備。用 `device add <名稱> <host>` 新增。");
            }
            for d in devices {
                println!(
                    "#{:<3} {:<24} {}:{}  ssh {}@{}:{}",
                    d.id, d.name, d.host, d.moonraker_port, d.ssh_user, d.host, d.ssh_port
                );
            }
        }
        DeviceCommand::Show { device } => print_device(&store.find_device(&device)?),
        DeviceCommand::Edit {
            device,
            name,
            host,
            moonraker_port,
            ssh_port,
            ssh_user,
            note,
            clear_note,
        } => {
            let id = store.find_device(&device)?.id;
            let patch = DevicePatch {
                name,
                host,
                moonraker_port,
                ssh_port,
                ssh_user,
                note: if clear_note { Some(None) } else { note.map(Some) },
            };
            if patch.is_empty() {
                anyhow::bail!("未指定任何要修改的欄位");
            }
            print_device(&store.update_device(id, patch)?);
        }
        DeviceCommand::Remove { device } => {
            let d = store.find_device(&device)?;
            store.remove_device(d.id)?;
            println!("已刪除設備 #{} {}", d.id, d.name);
        }
    }
    Ok(())
}

fn print_device(d: &Device) {
    println!("id:             {}", d.id);
    println!("名稱:           {}", d.name);
    println!("host:           {}", d.host);
    println!("Moonraker 埠:   {}", d.moonraker_port);
    println!("SSH:            {}@{}:{}", d.ssh_user, d.host, d.ssh_port);
    println!("備註:           {}", d.note.as_deref().unwrap_or("-"));
    println!("建立 / 更新:    {} / {}", d.created_at, d.updated_at);
}
