-- 設備 (客戶機台)。分析資料一律以 devices.id 關聯,
-- 因此使用者改名或更換 IP 不會斷掉歷史資料的來源。
CREATE TABLE devices (
    id             INTEGER PRIMARY KEY,
    name           TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    host           TEXT    NOT NULL,                 -- IP 或 hostname (如 md01.local)
    moonraker_port INTEGER NOT NULL DEFAULT 80,
    ssh_port       INTEGER NOT NULL DEFAULT 22,
    ssh_user       TEXT    NOT NULL DEFAULT 'pi',
    note           TEXT,
    created_at     TEXT    NOT NULL DEFAULT (datetime('now')),
    updated_at     TEXT    NOT NULL DEFAULT (datetime('now'))
);

-- 列印工作 (來自 Moonraker history)。同一台設備的 remote_uid 唯一,供增量同步去重。
CREATE TABLE jobs (
    id             INTEGER PRIMARY KEY,
    device_id      INTEGER NOT NULL REFERENCES devices(id) ON DELETE RESTRICT,
    remote_uid     TEXT    NOT NULL,
    filename       TEXT    NOT NULL,
    status         TEXT    NOT NULL,
    start_time     REAL,
    end_time       REAL,
    print_duration REAL,
    total_duration REAL,
    filament_used  REAL,
    raw_json       TEXT    NOT NULL,                 -- 原始 history 項目,保留以便日後重新解析
    synced_at      TEXT    NOT NULL DEFAULT (datetime('now')),
    UNIQUE (device_id, remote_uid)
);

CREATE INDEX idx_jobs_device_start ON jobs(device_id, start_time);
