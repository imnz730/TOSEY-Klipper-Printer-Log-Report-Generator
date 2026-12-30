# TOSEY Klipper Print Log Extractor

從 V-Core RatOS (Klipper / Moonraker) 設備擷取列印紀錄、G-code、縮圖與設定,於本機彙整、備份、分析並產生報告。

## 桌面介面 (`klipper-extract-gui.exe`)

雙擊即可使用,三個分頁:

- **設備**:新增、編輯、刪除客戶機台 (名稱、IP/主機名稱、埠、備註),可「測試連線」。
- **同步**:勾選要同步的設備與資料 (歷史紀錄、檔案清單與中繼資料、縮圖、**G-code 本體 — 預設不勾**),
  選一台設備就會列出設備上的 G-code 清單 (唯讀),每列附縮圖預覽 (捲到才載入、一次一張;已同步的讀本機,
  新檔才向設備取一張小縮圖);可只處理檔名包含某文字、或逐檔指定的檔案;設定請求間隔與下載速率上限保護 Pi;
  即時進度條與記錄,可隨時取消 (已完成的部分保留);一台一台、一個請求一個請求依序進行。
- **報告**:勾選設備、時間區間、狀態、檔案 (文字篩選或逐檔勾選)、欄位 (可調順序)、章節,
  右側即時預覽;可匯出 HTML / Excel / PDF,並可儲存、載入報告設定範本。

資料與 CLI 共用同一個資料庫,預設放在 **exe 所在資料夾的 `data\`** (`extractor.db` 與 `blobs\`),
整個資料夾複製走就能備份或搬機;exe 資料夾不可寫入時改用 `%APPDATA%\TOSEY\KlipperExtractor\data`。
可用環境變數 `KLIPPER_EXTRACT_DATA_DIR` 或 CLI `--data-dir` 改位置。
舊版放在 `%APPDATA%` 的資料,第一次啟動時會自動「複製」過來 (舊的不刪)。需要 Windows 10/11 內建的 WebView2 執行環境;
匯出 PDF 需要 Edge 或 Chrome。

## 結構

```
core/   函式庫:設備資料、SQLite、Moonraker client、同步、報告 (HTML/XLSX/PDF)
cli/    指令列 `klipper-extract`
gui/    桌面介面 `klipper-extract-gui` (Tauri,前端為原生 HTML/JS,無需 npm)
```

## 設備 (客戶機台) 管理

IP、連線名稱由使用者自行維護,存在本機 SQLite。所有列印紀錄以 `device_id` 關聯設備,
所以改名或換 IP 不會斷掉歷史資料的來源;已有紀錄的設備不可刪除。

```
klipper-extract device add "客戶A-1號機" 192.168.1.50 --note "2F 產線"
klipper-extract device list
klipper-extract device edit "客戶A-1號機" --host 10.0.0.5
klipper-extract device show 1
klipper-extract info
```

## 同步列印紀錄

Moonraker 的 history 以唯讀 GET 抓取,為了不拖累 Pi 4B:**一次一台、一次一個請求、
相鄰請求預設間隔 250 ms、每頁 50 筆**,過程會顯示進度。第二次起是增量同步 (只抓上次之後的紀錄,
進行中的工作會在完成後被更新),可重複執行。

```
klipper-extract ping "客戶A-1號機"               # 測試連線
klipper-extract sync "客戶A-1號機"               # 同步單台
klipper-extract sync --all --interval-ms 500     # 依序同步全部,放慢速度
klipper-extract jobs --limit 20                  # 看本機已存的紀錄
```

### 檔案同步 (使用者勾選要抓什麼)

```
klipper-extract sync-files "客戶A-1號機"                       # 預設:清單 + 中繼資料 + 縮圖
klipper-extract sync-files "客戶A-1號機" --no-thumbnails       # 不抓縮圖
klipper-extract sync-files "客戶A-1號機" --gcode --match 零件   # 另外下載 G-code 本體 (只選路徑含「零件」的)
klipper-extract sync-files "客戶A-1號機" --gcode --file "a/b.gcode"   # 精確指定檔案 (可重複)
klipper-extract files                                          # 圖=有縮圖 碼=已下載 G-code
```

**G-code 本體預設不下載**,必須加 `--gcode` 明確勾選。下載同樣一次一個檔案、限速 (`--max-kib-per-sec`)、
顯示百分比進度;邊下載邊算 SHA-256 (不整檔載入記憶體),大小與設備清單不符會丟棄並可重試;
內容相同的檔案只存一份。機器正在列印時一律中止,除非加 `--force`。

## 產生報告 (HTML / Excel / PDF)

選擇設備、時間區間、檔案、欄位與章節,一次輸出多種格式 (依副檔名判斷,`-o` 可重複):

```
klipper-extract report --title "6月報告" --from 2026-06-01 --to 2026-06-30 ^
  --device "客戶A-1號機" --status completed ^
  --columns device,filename,start_time,print_duration,filament_used_m,slicer ^
  --sections summary,status,table ^
  --note "給客戶的說明文字" --save-spec 月報.json ^
  -o 月報.html -o 月報.xlsx -o 月報.pdf
klipper-extract report --spec 月報.json --from 2026-07-01 --to 2026-07-31 -o 七月.xlsx   # 重用範本
klipper-extract report --list-fields                                                    # 可選欄位
```

- **HTML**:單一檔案、無外部資源與 JavaScript,縮圖內嵌;可用瀏覽器或 LibreOffice Writer 開啟再編輯。
- **XLSX**:資料是真正的數字/日期/時間長度 (可排序、篩選、套公式);含自動篩選、凍結標題列、
  `SUBTOTAL` 合計列 (依篩選結果變動)、狀態分布圖表與縮圖頁;LibreOffice Calc 與 Excel 皆可開啟。
- **PDF**:由 HTML 經本機 Edge 或 Chrome (無頭模式) 列印而成,欄位多時自動橫向 A4。
  需要本機有 Edge 或 Chrome (Windows 11 內建 Edge);可用環境變數 `KLIPPER_EXTRACT_BROWSER` 指定路徑。
- 報告標頭會列出實際出現的設備名稱,標示資料來源。

設備有啟用 Moonraker 授權時,用 `--api-key` 或環境變數 `MOONRAKER_API_KEY`。

資料目錄預設在 exe 旁的 `data\`,可用 `--data-dir` 或環境變數 `KLIPPER_EXTRACT_DATA_DIR` 覆寫。

## 開發

```
cargo test
cargo run -p extractor-cli -- device list
```
