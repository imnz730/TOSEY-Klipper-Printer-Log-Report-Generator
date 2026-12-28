use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::error::{Error, Result};

/// 本機資料根目錄:`extractor.db` 與 `blobs/` (G-code、縮圖) 都放這裡。
#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// 決定資料目錄,優先順序:
    /// 1. `override_dir` (CLI `--data-dir`)
    /// 2. 環境變數 `KLIPPER_EXTRACT_DATA_DIR`
    /// 3. **exe 所在資料夾的 `data\`** (隨身版,整個資料夾可直接複製備份)
    /// 4. 退而求其次 `%APPDATA%\TOSEY\KlipperExtractor\data`:exe 資料夾不能寫入
    ///    (例如裝在 Program Files)。
    pub fn resolve(override_dir: Option<&Path>) -> Result<Self> {
        let root = match (override_dir, std::env::var_os("KLIPPER_EXTRACT_DATA_DIR")) {
            (Some(p), _) => p.to_path_buf(),
            (None, Some(env)) if !env.is_empty() => PathBuf::from(env),
            _ => Self::default_root()?,
        };
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    fn default_root() -> Result<PathBuf> {
        let appdata = ProjectDirs::from("", "TOSEY", "KlipperExtractor").map(|d| d.data_dir().to_path_buf());
        let portable = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("data")));
        let root = Self::pick_root(portable.clone(), appdata.clone(), dir_is_writable)?;
        // 舊版預設在 %APPDATA%:第一次改用 exe 資料夾時,把舊資料「複製」過來 (不刪除舊的)。
        // 複製失敗就繼續用舊位置,不讓使用者看到空資料庫。
        if let (Some(p), Some(a)) = (portable, appdata) {
            if root == p && !p.join("extractor.db").exists() && a.join("extractor.db").exists() {
                // 先複製 blobs,最後才複製資料庫檔:中途失敗時不會留下「有 db 卻缺縮圖」的半成品
                if copy_legacy(&a, &p).is_err() {
                    let _ = std::fs::remove_file(p.join("extractor.db"));
                    return Ok(a);
                }
            }
        }
        Ok(root)
    }

    /// 純邏輯,方便測試:`writable` 判斷目錄 (或其可建立性) 是否可寫。
    fn pick_root(
        portable: Option<PathBuf>,
        appdata: Option<PathBuf>,
        writable: impl Fn(&Path) -> bool,
    ) -> Result<PathBuf> {
        if let Some(p) = &portable {
            if p.join("extractor.db").exists() {
                return Ok(p.clone());
            }
            if writable(p) {
                return Ok(p.clone());
            }
        }
        appdata.ok_or(Error::NoDataDir)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("extractor.db")
    }

    pub fn blobs_dir(&self) -> PathBuf {
        self.root.join("blobs")
    }
}

/// 把舊資料目錄複製到新位置:子資料夾先,`extractor.db*` 最後。
fn copy_legacy(from: &Path, to: &Path) -> std::io::Result<()> {
    fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let (src, dst) = (e.path(), to.join(e.file_name()));
            if e.file_type()?.is_dir() {
                if e.file_name() != "tmp" {
                    copy_tree(&src, &dst)?;
                }
            } else if !e.file_name().to_string_lossy().starts_with("extractor.db") {
                std::fs::copy(&src, &dst)?;
            }
        }
        Ok(())
    }
    copy_tree(from, to)?;
    for name in ["extractor.db-wal", "extractor.db-shm", "extractor.db"] {
        let src = from.join(name);
        if src.exists() {
            std::fs::copy(&src, to.join(name))?;
        }
    }
    Ok(())
}

/// 試著建立目錄並寫入一個暫存檔,確認真的可寫。
fn dir_is_writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<PathBuf> {
        Some(PathBuf::from(s))
    }

    #[test]
    fn prefers_exe_folder_when_writable() {
        let r = DataDir::pick_root(p("exe/data"), p("appdata"), |_| true).unwrap();
        assert_eq!(r, PathBuf::from("exe/data"));
    }

    #[test]
    fn falls_back_to_appdata_when_exe_folder_readonly() {
        let r = DataDir::pick_root(p("exe/data"), p("appdata"), |_| false).unwrap();
        assert_eq!(r, PathBuf::from("appdata"));
    }

    #[test]
    fn legacy_copy_keeps_source_and_copies_db_and_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let (a, p) = (dir.path().join("a"), dir.path().join("p"));
        std::fs::create_dir_all(a.join("blobs/ab")).unwrap();
        std::fs::create_dir_all(a.join("blobs/tmp")).unwrap();
        std::fs::write(a.join("extractor.db"), b"db").unwrap();
        std::fs::write(a.join("blobs/ab/x.png"), b"png").unwrap();
        std::fs::write(a.join("blobs/tmp/y.part"), b"part").unwrap();
        copy_legacy(&a, &p).unwrap();
        assert_eq!(std::fs::read(p.join("extractor.db")).unwrap(), b"db");
        assert_eq!(std::fs::read(p.join("blobs/ab/x.png")).unwrap(), b"png");
        assert!(!p.join("blobs/tmp").exists());
        assert!(a.join("extractor.db").exists(), "舊資料不可被刪");
    }

    #[test]
    fn no_dirs_at_all_is_an_error() {
        assert!(DataDir::pick_root(None, None, |_| true).is_err());
    }

    #[test]
    fn writable_probe_works_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("x");
        assert!(dir_is_writable(&d));
        assert!(!d.join(".write-test").exists());
    }
}
