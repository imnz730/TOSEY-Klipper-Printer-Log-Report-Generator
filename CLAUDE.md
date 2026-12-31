# TOSEY Print Report Generator：專案指引

從 V-Core RatOS（Klipper / Moonraker）列印機擷取列印紀錄、G-code 中繼資料與縮圖，存在本機，並產生 HTML / Excel / PDF 報告的 Windows 工具。公開 repo：`imnz730/TOSEY-Klipper-Printer-Log-Report-Generator`。

## 語言與文字規則

- 與使用者的對話、commit message、PR、release 說明、README、介面文字一律使用**繁體中文（zh-TW）**。tag 與 release 標題（`v0.x.y`）、程式識別字、CLI 旗標維持英文。
- **標點**：中文脈絡用全形（，。：；？！、「」）；括號若包住中文用全形（）或【】；包住英文或數字的括號、引號，以及程式碼、網址、行內程式碼一律半形（符合 en-US）。
- **讀者**：README、release 說明、GitHub About 的讀者是「不懂程式與列印機的一般工程師」，用白話，少用術語；技術內容放 `docs/進階說明-命令列與開發.md`。
- commit message 必須說明「為何改」，結尾附上 harness 指定的 `Co-Authored-By` 與 `Claude-Session` 兩行。
- 公開 repo：不要寫入個人資料、真實客戶或機台的名稱與主機名稱、本機路徑。截圖與範例一律用虛構的示範資料（客戶A-1號機、`printer-01.local`、192.168.1.x）。

## 對真實機台的安全規則

- 對真實設備**一律唯讀**，不得啟動、暫停或更動任何列印與設定。
- 正在列印的機台不要碰。測試用本機假伺服器（Moonraker 的 `/server/info`、`/server/history/list`、`/printer/objects/query`、`/server/files/list|metadata|gcodes/…`），只監聽 127.0.0.1。
- G-code 本體預設不下載（opt-in）。同步一律一次一台、一個請求、有間隔與速率上限，且列印中要先警告（倒數 3 秒才能強制）。

## 架構

```
core/  extractor-core：設備、SQLite（WAL，migrations 001–003）、內容定址 BlobStore、Moonraker client、同步、報告
cli/   命令列 tosey-report（package extractor-cli）
gui/   桌面介面 TOSEY-Print-Report-Generator（package extractor-gui，Tauri v2，原生 HTML/JS/CSS，不用 npm）
docs/  進階說明與截圖（docs/images）
```

- 報告流程：`ReportSpec` → `build_report` → `render_html` / `render_xlsx` / `html_to_pdf`（本機 Edge/Chrome 無頭列印）。章節：summary、status_breakdown、materials、jobs_table。`unfinished_as_rnd` 會把未完成結果歸為「測試研發」且不計成功率；篩選仍用原始狀態。
- 資料目錄解析順序：`--data-dir` > 環境變數 `KLIPPER_EXTRACT_DATA_DIR` > exe 旁的 `data\` > `%APPDATA%\TOSEY\KlipperExtractor\data`。**不要改資料夾名稱與資料庫路徑**，否則使用者既有資料會被孤立。
- 所有紀錄以 `device_id` 關聯設備，改名或換 IP 不影響歷史；有紀錄的設備不可刪除。

## 建置與測試

```
cargo test --workspace
cargo build --release --workspace     # 產物在 target\release\
```

- Windows 需把 `%USERPROFILE%\.cargo\bin` 加進 PATH；GUI 套件名是 `extractor-gui`。
- **介面檔（`gui/ui/*`）在編譯時嵌入 exe**，改完要重新編譯（必要時 `touch gui/src/main.rs`）。
- Tauri 非同步指令在 `.await` 之前必須釋放 `Store`；同步在獨立執行緒執行，事件為 `sync-event {kind, text, fraction}`。
- 介面固定淺色主題；視窗最小 1000×640，1100 px 以下側欄收成圖示。
- 修改 `app.js` 後執行 `node --check gui/ui/app.js`。批次改文字（例如標點轉換）要避開 HTML 實體（`&gt;`）、JS 正規表示式與 Rust `//!` 註解標記。

## 驗證 GUI（CDP）

以環境變數啟動 exe：`KLIPPER_EXTRACT_DATA_DIR=<測試資料夾>`、`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`，並**每次使用全新的** `WEBVIEW2_USER_DATA_FOLDER`（重用被強制結束的資料夾會讓 exe 直接退出）。再用 Chrome DevTools Protocol 驅動畫面、截圖。只停止自己啟動的程序（先確認 Id、路徑），不要動使用者正在執行的實例。

## 發版

1. `Cargo.toml` 與 `gui/tauri.conf.json` 的版本號一致。
2. `cargo test --workspace` 全過、`cargo build --release --workspace`。
3. 壓縮檔命名 `TOSEY-Print-Report-Generator-<版本>-windows-x64.zip`，內含 `TOSEY-Print-Report-Generator.exe`、`tosey-report.exe`、`README.md`、`docs\`。
4. `gh release create v<版本> <zip> --target main --title v<版本> --notes-file <說明>`；說明先寫「怎麼使用」再寫新功能，附 SHA-256（標註一般使用者可忽略）。tag 必須指向最新 commit。
5. 未簽章的執行檔，說明裡要提醒 SmartScreen 的「其他資訊 → 仍要執行」。

## 禁止事項（延續全域規則）

- 不使用 `rm -rf`、`git reset --hard`、force push、`--no-verify`，除非使用者在該次請求明確授權。
- 不刪除使用者的真實資料（`%APPDATA%\TOSEY\KlipperExtractor\data`、exe 旁的 `data\`）。
- 不要殺掉不是自己啟動的程序。
