use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::Result;

/// 內容定址檔案庫:檔名為內容的 SHA-256,相同內容只存一份。
#[derive(Debug, Clone)]
pub struct BlobStore {
    root: PathBuf,
}

impl BlobStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 寫入內容,回傳相對路徑 (如 `ab/abcd….png`,一律用 `/`)。
    pub fn put(&self, bytes: &[u8], ext: &str) -> Result<String> {
        let hash = format!("{:x}", Sha256::digest(bytes));
        let ext = ext.trim_start_matches('.');
        let rel = format!("{}/{hash}.{ext}", &hash[..2]);
        let full = self.root.join(&rel);
        if !full.exists() {
            std::fs::create_dir_all(full.parent().expect("has parent"))?;
            // 先寫暫存檔再改名,避免中斷時留下半個檔案
            let tmp = full.with_extension(format!("{ext}.tmp"));
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &full)?;
        }
        Ok(rel)
    }

    /// 配一個暫存檔路徑 (在檔案庫內,之後可用 rename 原子搬入),供串流下載大檔使用。
    pub fn temp_path(&self) -> Result<PathBuf> {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = self.root.join("tmp");
        std::fs::create_dir_all(&dir)?;
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(dir.join(format!("{}-{n}.part", std::process::id())))
    }

    /// 把已寫好的暫存檔依其 SHA-256 搬進檔案庫;內容已存在就丟棄暫存檔。回傳相對路徑。
    pub fn commit_file(&self, tmp: &Path, sha256: &str, ext: &str) -> Result<String> {
        let ext: String = ext
            .trim_start_matches('.')
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        let ext = if ext.is_empty() { "bin".to_string() } else { ext };
        let rel = format!("{}/{sha256}.{ext}", &sha256[..2]);
        let full = self.root.join(&rel);
        if full.exists() {
            let _ = std::fs::remove_file(tmp);
        } else {
            std::fs::create_dir_all(full.parent().expect("has parent"))?;
            std::fs::rename(tmp, &full)?;
        }
        Ok(rel)
    }

    pub fn path_of(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_identical_content() {
        let dir = tempfile::tempdir().unwrap();
        let b = BlobStore::new(dir.path());
        let a1 = b.put(b"hello", "png").unwrap();
        let a2 = b.put(b"hello", ".png").unwrap();
        let other = b.put(b"world", "png").unwrap();
        assert_eq!(a1, a2);
        assert_ne!(a1, other);
        assert_eq!(std::fs::read(b.path_of(&a1)).unwrap(), b"hello");
        assert!(a1.ends_with(".png") && a1.as_bytes()[2] == b'/');
    }

    #[test]
    fn commit_file_moves_temp_and_dedupes() {
        let dir = tempfile::tempdir().unwrap();
        let b = BlobStore::new(dir.path());
        let sha = format!("{:x}", Sha256::digest(b"data"));

        let t1 = b.temp_path().unwrap();
        std::fs::write(&t1, b"data").unwrap();
        let rel = b.commit_file(&t1, &sha, ".GCODE").unwrap();
        assert!(rel.ends_with(".gcode") && !t1.exists());
        assert_eq!(std::fs::read(b.path_of(&rel)).unwrap(), b"data");

        // 相同內容再提交:暫存檔被丟棄,路徑相同
        let t2 = b.temp_path().unwrap();
        assert_ne!(t1, t2);
        std::fs::write(&t2, b"data").unwrap();
        assert_eq!(b.commit_file(&t2, &sha, "gcode").unwrap(), rel);
        assert!(!t2.exists());
    }
}
