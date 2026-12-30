//! Klipper / RatOS 列印紀錄擷取與分析的核心函式庫。
//! CLI 與日後的 GUI 都只依賴這個 crate。

pub mod blobs;
pub mod db;
pub mod device;
pub mod error;
pub mod filemeta;
pub mod history;
pub mod moonraker;
pub mod paths;
pub mod report;
pub mod sync;

pub use blobs::BlobStore;
pub use db::{DeviceOverview, FileRecord, FileRow, JobFull, JobQuery, JobRow, JobStat, Store, UpsertCounts};
pub use filemeta::FileMeta;
pub use report::{
    build_report, html::render_html, pdf::html_to_pdf, xlsx::render_xlsx, ReportData, ReportSpec,
    Section,
};
pub use device::{Device, DevicePatch, NewDevice};
pub use error::{Error, Result};
pub use history::{HistoryJob, HistoryPage};
pub use moonraker::{ClientOptions, FileSource, HistorySource, MoonrakerClient, RemoteFile};
pub use paths::DataDir;
pub use sync::{
    preview_thumbnail, sync_device, sync_files, FileFilter, FileStage, FileSyncEvent, FileSyncOptions, FileSyncReport,
    SyncEvent, SyncOptions, SyncReport,
};
