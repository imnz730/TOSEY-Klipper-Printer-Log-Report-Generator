//! PDF 輸出:把 HTML 報告交給本機已安裝的 Edge / Chrome 無頭模式列印成 PDF。
//! 好處是排版、中文字型、圖片都與 HTML 一致,且不必在程式內嵌字型或排版引擎。
//! 需要本機有 Edge 或 Chrome (Windows 11 內建 Edge)。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

const TIMEOUT: Duration = Duration::from_secs(180);

/// 找出可用的瀏覽器執行檔。可用環境變數 `KLIPPER_EXTRACT_BROWSER` 指定。
pub fn find_browser() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("KLIPPER_EXTRACT_BROWSER") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let roots: Vec<PathBuf> = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .iter()
        .filter_map(|k| std::env::var_os(k).map(PathBuf::from))
        .collect();
    let rel = [
        r"Microsoft\Edge\Application\msedge.exe",
        r"Google\Chrome\Application\chrome.exe",
    ];
    roots
        .iter()
        .flat_map(|r| rel.iter().map(move |x| r.join(x)))
        .find(|p| p.is_file())
}

/// 把 HTML 字串轉成 PDF 檔。
pub fn html_to_pdf(html: &str, pdf_path: &Path) -> Result<()> {
    let browser = find_browser().ok_or_else(|| {
        Error::Pdf("找不到 Edge 或 Chrome;請安裝其一,或用 KLIPPER_EXTRACT_BROWSER 指定瀏覽器路徑".into())
    })?;

    let pdf_abs = std::path::absolute(pdf_path)?;
    // 暫存目錄放 HTML 與瀏覽器的獨立設定檔,避免與使用者正在開的瀏覽器互相干擾
    let tmp = std::env::temp_dir().join(format!(
        "klipper-extract-pdf-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&tmp)?;
    let result = run_browser(&browser, html, &tmp, &pdf_abs);
    let _ = std::fs::remove_dir_all(&tmp); // 自己建立的暫存目錄
    result
}

fn run_browser(browser: &Path, html: &str, tmp: &Path, pdf: &Path) -> Result<()> {
    let html_path = tmp.join("report.html");
    std::fs::write(&html_path, html)?;
    let url = reqwest::Url::from_file_path(&html_path)
        .map_err(|_| Error::Pdf("無法建立本機網址".into()))?;
    if pdf.exists() {
        std::fs::remove_file(pdf)?;
    }

    let mut child = Command::new(browser)
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--no-pdf-header-footer")
        .arg(format!("--user-data-dir={}", tmp.join("profile").display()))
        .arg(format!("--print-to-pdf={}", pdf.display()))
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Error::Pdf(format!("無法啟動 {}: {e}", browser.display())))?;

    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() && !pdf.exists() {
                return Err(Error::Pdf(format!("瀏覽器異常結束 ({status})")));
            }
            break;
        }
        // 有些版本寫完 PDF 後仍不會立刻結束;檔案出現且大小穩定就視為完成
        if pdf.exists() && started.elapsed() > Duration::from_secs(2) {
            let s1 = std::fs::metadata(pdf).map(|m| m.len()).unwrap_or(0);
            std::thread::sleep(Duration::from_millis(500));
            let s2 = std::fs::metadata(pdf).map(|m| m.len()).unwrap_or(0);
            if s1 > 0 && s1 == s2 {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
        if started.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Pdf("逾時 (180 秒) 仍未產生 PDF".into()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    match std::fs::metadata(pdf) {
        Ok(m) if m.len() > 0 => Ok(()),
        _ => Err(Error::Pdf("瀏覽器已結束但沒有產生 PDF 檔".into())),
    }
}
