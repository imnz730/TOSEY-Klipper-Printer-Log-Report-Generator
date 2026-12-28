use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("資料庫錯誤: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("I/O 錯誤: {0}")]
    Io(#[from] std::io::Error),

    #[error("連線錯誤: {0}")]
    Http(#[from] reqwest::Error),

    #[error("JSON 解析錯誤: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Moonraker 回應異常: {0}")]
    Moonraker(String),

    #[error("Excel 輸出錯誤: {0}")]
    Xlsx(#[from] rust_xlsxwriter::XlsxError),

    #[error("PDF 輸出失敗: {0}")]
    Pdf(String),

    #[error("印表機正在列印中,為避免影響列印已中止 (確定要同步請加 --force)")]
    PrinterBusy,

    #[error("輸入無效: {0}")]
    Invalid(String),

    #[error("找不到設備: {0}")]
    DeviceNotFound(String),

    #[error("設備名稱已存在: {0}")]
    DeviceNameTaken(String),

    #[error("設備 {name} 仍有 {jobs} 筆列印紀錄,無法刪除")]
    DeviceInUse { name: String, jobs: i64 },

    #[error("無法決定資料目錄,請用 --data-dir 指定")]
    NoDataDir,
}
