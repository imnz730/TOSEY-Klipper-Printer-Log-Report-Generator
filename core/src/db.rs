use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::device::{Device, DevicePatch, NewDevice};
use crate::error::{Error, Result};
use crate::history::HistoryJob;

/// 依序套用;`PRAGMA user_version` 記錄已套用到第幾個。只能往後新增,不可改舊檔。
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/001_init.sql"),
    include_str!("migrations/002_files.sql"),
    include_str!("migrations/003_gcode_path.sql"),
];

const DEVICE_COLS: &str =
    "id, name, host, moonraker_port, ssh_port, ssh_user, note, created_at, updated_at";

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpsertCounts {
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
}

/// 報告用的查詢條件;空集合代表不限。時間為 Unix 秒,`from` 含、`to` 不含。
#[derive(Debug, Clone, Default)]
pub struct JobQuery {
    pub device_ids: Vec<i64>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub statuses: Vec<String>,
    /// 精確檔名 (GUI 勾選)。
    pub filenames: Vec<String>,
    /// 檔名包含的文字,不分大小寫;與 `filenames` 為「或」關係。
    pub filename_contains: Option<String>,
}

/// 一筆完整的列印工作 (含來源設備與原始 JSON)。
#[derive(Debug, Clone)]
pub struct JobFull {
    pub device_id: i64,
    pub device_name: String,
    pub remote_uid: String,
    pub filename: String,
    pub status: String,
    pub start_time: Option<f64>,
    pub end_time: Option<f64>,
    pub print_duration: Option<f64>,
    pub total_duration: Option<f64>,
    pub filament_used: Option<f64>,
    pub raw: serde_json::Value,
}

/// 要寫入的檔案紀錄。
#[derive(Debug, Clone)]
pub struct FileRecord {
    pub path: String,
    pub size: u64,
    pub modified: f64,
    pub metadata: serde_json::Value,
    pub thumb_path: Option<String>,
    pub gcode_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FileRow {
    pub device_name: String,
    pub path: String,
    pub size: u64,
    pub modified: f64,
    pub thumb_path: Option<String>,
    pub gcode_path: Option<String>,
}

/// 設備頁用的資料量摘要。`last_synced_at` 為 SQLite 的 UTC 時間字串 (`YYYY-MM-DD HH:MM:SS`)。
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceOverview {
    pub device_id: i64,
    pub jobs: u64,
    pub files: u64,
    pub last_job_start: Option<f64>,
    pub last_synced_at: Option<String>,
}

/// 某個檔名在列印歷史中的統計。
#[derive(Debug, Clone)]
pub struct JobStat {
    pub count: u32,
    pub completed: u32,
    pub last_start: Option<f64>,
    pub last_status: Option<String>,
}

/// 列表顯示用的列印工作摘要 (附設備名稱,標示資料來源)。
#[derive(Debug, Clone)]
pub struct JobRow {
    pub device_name: String,
    pub remote_uid: String,
    pub filename: String,
    pub status: String,
    pub start_time: Option<f64>,
    pub print_duration: Option<f64>,
    pub filament_used: Option<f64>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        // 同步 (背景執行緒) 與介面查詢會同時使用資料庫:WAL 讓讀寫互不阻擋,忙碌時等待而非直接報錯
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        migrate(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn add_device(&self, new: NewDevice) -> Result<Device> {
        let new = new.validated()?;
        let res = self.conn.execute(
            "INSERT INTO devices (name, host, moonraker_port, ssh_port, ssh_user, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new.name,
                new.host,
                new.moonraker_port,
                new.ssh_port,
                new.ssh_user,
                new.note
            ],
        );
        match res {
            Ok(_) => self.get_device(self.conn.last_insert_rowid()),
            Err(e) if is_unique_violation(&e) => Err(Error::DeviceNameTaken(new.name)),
            Err(e) => Err(e.into()),
        }
    }

    pub fn list_devices(&self) -> Result<Vec<Device>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {DEVICE_COLS} FROM devices ORDER BY name COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map([], row_to_device)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_device(&self, id: i64) -> Result<Device> {
        self.conn
            .query_row(
                &format!("SELECT {DEVICE_COLS} FROM devices WHERE id = ?1"),
                [id],
                row_to_device,
            )
            .optional()?
            .ok_or_else(|| Error::DeviceNotFound(id.to_string()))
    }

    /// 以名稱 (不分大小寫) 查找,找不到再嘗試當作數字 id。
    pub fn find_device(&self, key: &str) -> Result<Device> {
        let key = key.trim();
        let by_name = self
            .conn
            .query_row(
                &format!("SELECT {DEVICE_COLS} FROM devices WHERE name = ?1"),
                [key],
                row_to_device,
            )
            .optional()?;
        if let Some(d) = by_name {
            return Ok(d);
        }
        if let Ok(id) = key.parse::<i64>() {
            if let Ok(d) = self.get_device(id) {
                return Ok(d);
            }
        }
        Err(Error::DeviceNotFound(key.to_string()))
    }

    pub fn update_device(&self, id: i64, patch: DevicePatch) -> Result<Device> {
        let current = self.get_device(id)?;
        if patch.is_empty() {
            return Ok(current);
        }
        let new = patch.apply(&current).validated()?;
        let res = self.conn.execute(
            "UPDATE devices
                SET name = ?1, host = ?2, moonraker_port = ?3, ssh_port = ?4,
                    ssh_user = ?5, note = ?6, updated_at = datetime('now')
              WHERE id = ?7",
            params![
                new.name,
                new.host,
                new.moonraker_port,
                new.ssh_port,
                new.ssh_user,
                new.note,
                id
            ],
        );
        match res {
            Ok(_) => self.get_device(id),
            Err(e) if is_unique_violation(&e) => Err(Error::DeviceNameTaken(new.name)),
            Err(e) => Err(e.into()),
        }
    }

    /// 增量同步的起點:最早的「進行中」工作 (它之後還會變動),否則最新一筆的開始時間;
    /// 都扣 1 秒當緩衝,重抓的資料由 upsert 去重。沒有紀錄時回傳 `None` (全量同步)。
    pub fn sync_cursor(&self, device_id: i64) -> Result<Option<f64>> {
        let q = |sql: &str| -> Result<Option<f64>> {
            Ok(self
                .conn
                .query_row(sql, [device_id], |r| r.get::<_, Option<f64>>(0))?)
        };
        let unfinished = q(
            "SELECT MIN(start_time) FROM jobs WHERE device_id = ?1 AND status = 'in_progress'",
        )?;
        let t = match unfinished {
            Some(t) => Some(t),
            None => q("SELECT MAX(start_time) FROM jobs WHERE device_id = ?1")?,
        };
        Ok(t.map(|t| t - 1.0))
    }

    /// 已存檔案的狀態 (指紋、中繼資料、縮圖與 G-code 是否已存),供增量同步判斷。
    pub fn file_state(&self, device_id: i64, path: &str) -> Result<Option<FileRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT size, modified, metadata_json, thumb_path, gcode_path
                   FROM files WHERE device_id = ?1 AND path = ?2",
                params![device_id, path],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u64,
                        r.get::<_, f64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((size, modified, meta, thumb_path, gcode_path)) => Ok(Some(FileRecord {
                path: path.to_string(),
                size,
                modified,
                metadata: serde_json::from_str(&meta)?,
                thumb_path,
                gcode_path,
            })),
        }
    }

    /// 寫入或更新檔案紀錄;`thumb_path` / `gcode_path` 以傳入值為準 (呼叫端負責保留舊值)。
    pub fn upsert_file(&self, device_id: i64, f: &FileRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO files (device_id, path, size, modified, metadata_json, thumb_path, gcode_path)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (device_id, path) DO UPDATE SET
                size = excluded.size, modified = excluded.modified,
                metadata_json = excluded.metadata_json,
                thumb_path = excluded.thumb_path,
                gcode_path = excluded.gcode_path,
                synced_at = datetime('now')",
            params![
                device_id,
                f.path,
                f.size as i64,
                f.modified,
                f.metadata.to_string(),
                f.thumb_path,
                f.gcode_path
            ],
        )?;
        Ok(())
    }

    pub fn list_files(&self, device_id: Option<i64>, limit: usize) -> Result<Vec<FileRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.name, f.path, f.size, f.modified, f.thumb_path, f.gcode_path
               FROM files f JOIN devices d ON d.id = f.device_id
              WHERE (?1 IS NULL OR f.device_id = ?1)
              ORDER BY f.modified DESC
              LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![device_id, limit as i64], |r| {
            Ok(FileRow {
                device_name: r.get(0)?,
                path: r.get(1)?,
                size: r.get::<_, i64>(2)? as u64,
                modified: r.get(3)?,
                thumb_path: r.get(4)?,
                gcode_path: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 每台設備的資料量與最近同步時間,供設備頁顯示。
    pub fn device_overview(&self) -> Result<Vec<DeviceOverview>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.id,
                    (SELECT COUNT(*) FROM jobs j WHERE j.device_id = d.id),
                    (SELECT COUNT(*) FROM files f WHERE f.device_id = d.id),
                    (SELECT MAX(start_time) FROM jobs j WHERE j.device_id = d.id),
                    (SELECT MAX(t) FROM (SELECT MAX(synced_at) AS t FROM jobs WHERE device_id = d.id
                                         UNION ALL SELECT MAX(synced_at) FROM files WHERE device_id = d.id))
               FROM devices d ORDER BY d.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DeviceOverview {
                device_id: r.get(0)?,
                jobs: r.get::<_, i64>(1)? as u64,
                files: r.get::<_, i64>(2)? as u64,
                last_job_start: r.get(3)?,
                last_synced_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 某設備已同步檔案的 Moonraker 中繼資料,以路徑為鍵。
    pub fn file_metadata_map(&self, device_id: i64) -> Result<std::collections::HashMap<String, serde_json::Value>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, metadata_json FROM files WHERE device_id = ?1")?;
        let rows = stmt.query_map([device_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (path, json) = row?;
            out.insert(path, serde_json::from_str(&json).unwrap_or(serde_json::Value::Null));
        }
        Ok(out)
    }

    /// 某設備每個檔名的列印統計 (來自已同步的列印歷史),以檔名為鍵。
    pub fn job_stats_by_filename(&self, device_id: i64) -> Result<std::collections::HashMap<String, JobStat>> {
        let mut stmt = self.conn.prepare(
            "SELECT filename, COUNT(*), SUM(status = 'completed'), MAX(start_time),
                    (SELECT j2.status FROM jobs j2
                      WHERE j2.device_id = j.device_id AND j2.filename = j.filename
                      ORDER BY j2.start_time DESC, j2.id DESC LIMIT 1)
               FROM jobs j WHERE device_id = ?1 GROUP BY filename",
        )?;
        let rows = stmt.query_map([device_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                JobStat {
                    count: r.get::<_, i64>(1)? as u32,
                    completed: r.get::<_, Option<i64>>(2)?.unwrap_or(0) as u32,
                    last_start: r.get(3)?,
                    last_status: r.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// 以 (device_id, remote_uid) 去重寫入,整批同一個交易。內容沒變的不重寫。
    pub fn upsert_jobs(&self, device_id: i64, jobs: &[HistoryJob]) -> Result<UpsertCounts> {
        let tx = self.conn.unchecked_transaction()?;
        let mut counts = UpsertCounts::default();
        {
            let mut existing = tx.prepare(
                "SELECT raw_json FROM jobs WHERE device_id = ?1 AND remote_uid = ?2",
            )?;
            let mut upsert = tx.prepare(
                "INSERT INTO jobs (device_id, remote_uid, filename, status, start_time, end_time,
                                   print_duration, total_duration, filament_used, raw_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT (device_id, remote_uid) DO UPDATE SET
                    filename = excluded.filename, status = excluded.status,
                    start_time = excluded.start_time, end_time = excluded.end_time,
                    print_duration = excluded.print_duration,
                    total_duration = excluded.total_duration,
                    filament_used = excluded.filament_used,
                    raw_json = excluded.raw_json, synced_at = datetime('now')",
            )?;
            for j in jobs {
                let raw = j.raw.to_string();
                let old: Option<String> = existing
                    .query_row(params![device_id, j.job_id], |r| r.get(0))
                    .optional()?;
                match old {
                    Some(o) if o == raw => {
                        counts.unchanged += 1;
                        continue;
                    }
                    Some(_) => counts.updated += 1,
                    None => counts.inserted += 1,
                }
                upsert.execute(params![
                    device_id,
                    j.job_id,
                    j.filename,
                    j.status,
                    j.start_time,
                    j.end_time,
                    j.print_duration,
                    j.total_duration,
                    j.filament_used,
                    raw
                ])?;
            }
        }
        tx.commit()?;
        Ok(counts)
    }

    /// 依報告條件查詢列印工作 (開始時間由舊到新),附完整原始 JSON。
    pub fn query_jobs(&self, q: &JobQuery) -> Result<Vec<JobFull>> {
        use rusqlite::types::Value as Sql;
        let mut sql = String::from(
            "SELECT d.id, d.name, j.remote_uid, j.filename, j.status, j.start_time, j.end_time,
                    j.print_duration, j.total_duration, j.filament_used, j.raw_json
               FROM jobs j JOIN devices d ON d.id = j.device_id WHERE 1 = 1",
        );
        let mut args: Vec<Sql> = Vec::new();
        let marks = |n: usize| vec!["?"; n].join(",");

        if !q.device_ids.is_empty() {
            sql += &format!(" AND j.device_id IN ({})", marks(q.device_ids.len()));
            args.extend(q.device_ids.iter().map(|i| Sql::Integer(*i)));
        }
        if let Some(t) = q.from {
            sql += " AND j.start_time >= ?";
            args.push(Sql::Real(t));
        }
        if let Some(t) = q.to {
            sql += " AND j.start_time < ?";
            args.push(Sql::Real(t));
        }
        if !q.statuses.is_empty() {
            sql += &format!(" AND j.status IN ({})", marks(q.statuses.len()));
            args.extend(q.statuses.iter().cloned().map(Sql::Text));
        }
        if !q.filenames.is_empty() || q.filename_contains.is_some() {
            let mut ors = Vec::new();
            if !q.filenames.is_empty() {
                ors.push(format!("j.filename IN ({})", marks(q.filenames.len())));
                args.extend(q.filenames.iter().cloned().map(Sql::Text));
            }
            if let Some(c) = &q.filename_contains {
                ors.push("instr(lower(j.filename), lower(?)) > 0".to_string());
                args.push(Sql::Text(c.clone()));
            }
            sql += &format!(" AND ({})", ors.join(" OR "));
        }
        sql += " ORDER BY j.start_time, j.id";

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok((
                JobFull {
                    device_id: r.get(0)?,
                    device_name: r.get(1)?,
                    remote_uid: r.get(2)?,
                    filename: r.get(3)?,
                    status: r.get(4)?,
                    start_time: r.get(5)?,
                    end_time: r.get(6)?,
                    print_duration: r.get(7)?,
                    total_duration: r.get(8)?,
                    filament_used: r.get(9)?,
                    raw: serde_json::Value::Null,
                },
                r.get::<_, String>(10)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (mut job, raw) = row?;
            job.raw = serde_json::from_str(&raw)?;
            out.push(job);
        }
        Ok(out)
    }

    /// 列印紀錄中出現過的檔名 (去重、排序),可限定設備;供報告的「勾選檔案」使用。
    pub fn list_job_filenames(&self, device_ids: &[i64]) -> Result<Vec<String>> {
        let mut sql = String::from("SELECT DISTINCT filename FROM jobs");
        if !device_ids.is_empty() {
            sql += &format!(" WHERE device_id IN ({})", vec!["?"; device_ids.len()].join(","));
        }
        sql += " ORDER BY filename COLLATE NOCASE";
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(device_ids.iter()), |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    /// 列印紀錄中出現過的狀態 (去重、排序)。
    pub fn list_job_statuses(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT status FROM jobs ORDER BY status")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    /// 某設備上某檔名的縮圖相對路徑 (若已同步)。
    pub fn thumb_path_for(&self, device_id: i64, filename: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT thumb_path FROM files WHERE device_id = ?1 AND path = ?2",
                params![device_id, filename],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// 最近的列印工作 (新到舊),可限定單一設備。
    pub fn list_jobs(&self, device_id: Option<i64>, limit: usize) -> Result<Vec<JobRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.name, j.remote_uid, j.filename, j.status, j.start_time,
                    j.print_duration, j.filament_used
               FROM jobs j JOIN devices d ON d.id = j.device_id
              WHERE (?1 IS NULL OR j.device_id = ?1)
              ORDER BY j.start_time DESC, j.id DESC
              LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![device_id, limit as i64], |r| {
            Ok(JobRow {
                device_name: r.get(0)?,
                remote_uid: r.get(1)?,
                filename: r.get(2)?,
                status: r.get(3)?,
                start_time: r.get(4)?,
                print_duration: r.get(5)?,
                filament_used: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 已有列印紀錄的設備不可刪除,避免分析資料失去來源。
    pub fn remove_device(&self, id: i64) -> Result<()> {
        let device = self.get_device(id)?;
        let jobs: i64 = self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM jobs WHERE device_id = ?1)
                  + (SELECT COUNT(*) FROM files WHERE device_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if jobs > 0 {
            return Err(Error::DeviceInUse {
                name: device.name,
                jobs,
            });
        }
        self.conn.execute("DELETE FROM devices WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

fn row_to_device(r: &Row<'_>) -> rusqlite::Result<Device> {
    Ok(Device {
        id: r.get("id")?,
        name: r.get("name")?,
        host: r.get("host")?,
        moonraker_port: r.get("moonraker_port")?,
        ssh_port: r.get("ssh_port")?,
        ssh_user: r.get("ssh_user")?,
        note: r.get("note")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

fn is_unique_violation(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    #[test]
    fn add_list_find() {
        let s = store();
        let a = s.add_device(NewDevice::new("客戶A", "192.168.1.10")).unwrap();
        s.add_device(NewDevice::new("Beta", "md02.local")).unwrap();
        assert_eq!(s.list_devices().unwrap().len(), 2);
        assert_eq!(s.find_device("客戶a").unwrap().id, a.id); // 名稱不分大小寫
        assert_eq!(s.find_device(&a.id.to_string()).unwrap().id, a.id);
        assert!(matches!(s.find_device("nope"), Err(Error::DeviceNotFound(_))));
    }

    #[test]
    fn duplicate_name_rejected() {
        let s = store();
        s.add_device(NewDevice::new("A", "1.1.1.1")).unwrap();
        let err = s.add_device(NewDevice::new("a", "2.2.2.2")).unwrap_err();
        assert!(matches!(err, Error::DeviceNameTaken(_)));
    }

    #[test]
    fn edit_keeps_id_so_history_stays_linked() {
        let s = store();
        let d = s.add_device(NewDevice::new("A", "1.1.1.1")).unwrap();
        let e = s
            .update_device(
                d.id,
                DevicePatch {
                    name: Some("客戶A-新廠".into()),
                    host: Some("10.0.0.5".into()),
                    note: Some(Some("搬遷後換網段".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(e.id, d.id);
        assert_eq!(e.host, "10.0.0.5");
        assert_eq!(e.note.as_deref(), Some("搬遷後換網段"));

        let cleared = s
            .update_device(d.id, DevicePatch { note: Some(None), ..Default::default() })
            .unwrap();
        assert_eq!(cleared.note, None);
    }

    #[test]
    fn remove_blocked_when_jobs_exist() {
        let s = store();
        let d = s.add_device(NewDevice::new("A", "1.1.1.1")).unwrap();
        s.conn
            .execute(
                "INSERT INTO jobs (device_id, remote_uid, filename, status, raw_json)
                 VALUES (?1, 'u1', 'a.gcode', 'completed', '{}')",
                [d.id],
            )
            .unwrap();
        assert!(matches!(
            s.remove_device(d.id),
            Err(Error::DeviceInUse { jobs: 1, .. })
        ));

        let empty = s.add_device(NewDevice::new("B", "2.2.2.2")).unwrap();
        s.remove_device(empty.id).unwrap();
    }

    #[test]
    fn job_stats_and_device_overview() {
        let s = store();
        let a = s.add_device(NewDevice::new("A", "1.1.1.1")).unwrap();
        let b = s.add_device(NewDevice::new("B", "2.2.2.2")).unwrap();
        let ins = |dev: i64, uid: &str, file: &str, status: &str, start: f64| {
            s.conn
                .execute(
                    "INSERT INTO jobs (device_id, remote_uid, filename, status, start_time, raw_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, '{}')",
                    params![dev, uid, file, status, start],
                )
                .unwrap();
        };
        ins(a.id, "1", "x.gcode", "completed", 100.0);
        ins(a.id, "2", "x.gcode", "cancelled", 300.0); // 最近一次
        ins(a.id, "3", "x.gcode", "completed", 200.0);
        ins(a.id, "4", "sub/y.gcode", "completed", 150.0);
        ins(b.id, "9", "x.gcode", "error", 50.0); // 別台設備不能混進來

        let st = s.job_stats_by_filename(a.id).unwrap();
        let x = &st["x.gcode"];
        assert_eq!((x.count, x.completed), (3, 2));
        assert_eq!(x.last_start, Some(300.0));
        assert_eq!(x.last_status.as_deref(), Some("cancelled"));
        assert_eq!(st["sub/y.gcode"].count, 1);

        let ov = s.device_overview().unwrap();
        assert_eq!((ov[0].device_id, ov[0].jobs, ov[0].files), (a.id, 4, 0));
        assert_eq!(ov[0].last_job_start, Some(300.0));
        assert!(ov[0].last_synced_at.is_some());
        assert_eq!((ov[1].jobs, ov[1].last_job_start), (1, Some(50.0)));
    }

    #[test]
    fn upsert_dedupes_and_cursor_tracks_unfinished() {
        use crate::moonraker::tests::make_job;
        let s = store();
        let d = s.add_device(NewDevice::new("A", "h")).unwrap();
        assert_eq!(s.sync_cursor(d.id).unwrap(), None);

        let first = [make_job("1", 1000.0, "completed"), make_job("2", 2000.0, "completed")];
        let c = s.upsert_jobs(d.id, &first).unwrap();
        assert_eq!((c.inserted, c.updated, c.unchanged), (2, 0, 0));
        assert_eq!(s.sync_cursor(d.id).unwrap(), Some(1999.0));

        // 重抓同樣資料 → 全部 unchanged
        let c = s.upsert_jobs(d.id, &first).unwrap();
        assert_eq!((c.inserted, c.updated, c.unchanged), (0, 0, 2));

        // 進行中的工作:游標回退到它的開始時間,之後狀態變化會被更新
        s.upsert_jobs(d.id, &[make_job("3", 3000.0, "in_progress")]).unwrap();
        assert_eq!(s.sync_cursor(d.id).unwrap(), Some(2999.0));
        let c = s.upsert_jobs(d.id, &[make_job("3", 3000.0, "completed")]).unwrap();
        assert_eq!((c.inserted, c.updated, c.unchanged), (0, 1, 0));
        assert_eq!(s.sync_cursor(d.id).unwrap(), Some(2999.0)); // 最新一筆 3000 - 1

        // 不同設備的相同 remote_uid 互不影響
        let other = s.add_device(NewDevice::new("B", "h2")).unwrap();
        let c = s.upsert_jobs(other.id, &first).unwrap();
        assert_eq!(c.inserted, 2);

        let rows = s.list_jobs(Some(d.id), 10).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].remote_uid, "3");
        assert_eq!(rows[0].device_name, "A");
        assert_eq!(s.list_jobs(None, 10).unwrap().len(), 5);
    }

    #[test]
    fn filename_and_status_lists() {
        use crate::moonraker::tests::make_job;
        let s = store();
        let a = s.add_device(NewDevice::new("A", "h")).unwrap();
        let b = s.add_device(NewDevice::new("B", "h2")).unwrap();
        s.upsert_jobs(a.id, &[make_job("1", 1.0, "completed"), make_job("2", 2.0, "cancelled")]).unwrap();
        s.upsert_jobs(b.id, &[make_job("9", 3.0, "completed")]).unwrap();
        assert_eq!(s.list_job_filenames(&[]).unwrap(), ["1.gcode", "2.gcode", "9.gcode"]);
        assert_eq!(s.list_job_filenames(&[b.id]).unwrap(), ["9.gcode"]);
        assert_eq!(s.list_job_statuses().unwrap(), ["cancelled", "completed"]);
    }

    #[test]
    fn migrations_are_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        Store::open(&path).unwrap().add_device(NewDevice::new("A", "h")).unwrap();
        assert_eq!(Store::open(&path).unwrap().list_devices().unwrap().len(), 1);
    }
}
