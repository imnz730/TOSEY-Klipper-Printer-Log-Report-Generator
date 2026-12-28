-- 設備上的 G-code 檔案:Moonraker 中繼資料快照 + 縮圖 (存於 blobs/,此處只記相對路徑)。
-- size / modified 作為「檔案是否變動」的指紋,沒變就不重抓。
CREATE TABLE files (
    id            INTEGER PRIMARY KEY,
    device_id     INTEGER NOT NULL REFERENCES devices(id) ON DELETE RESTRICT,
    path          TEXT    NOT NULL,                 -- gcodes 根目錄下的相對路徑
    size          INTEGER NOT NULL,
    modified      REAL    NOT NULL,
    metadata_json TEXT    NOT NULL,
    thumb_path    TEXT,                             -- blobs/ 下的相對路徑
    synced_at     TEXT    NOT NULL DEFAULT (datetime('now')),
    UNIQUE (device_id, path)
);
