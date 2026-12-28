use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::error::{Error, Result};

/// 本機資料根目錄:`extractor.db` 與日後的 `blobs/` (G-code、縮圖、備份) 都放這裡。
#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// `override_dir` 優先,否則用系統預設 (Windows: %APPDATA%\TOSEY\KlipperExtractor\data)。
    pub fn resolve(override_dir: Option<&Path>) -> Result<Self> {
        let root = match (override_dir, std::env::var_os("KLIPPER_EXTRACT_DATA_DIR")) {
            (Some(p), _) => p.to_path_buf(),
            (None, Some(env)) if !env.is_empty() => PathBuf::from(env),
            _ => ProjectDirs::from("", "TOSEY", "KlipperExtractor")
                .ok_or(Error::NoDataDir)?
                .data_dir()
                .to_path_buf(),
        };
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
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
