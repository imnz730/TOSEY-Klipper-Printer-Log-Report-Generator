use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

pub const DEFAULT_MOONRAKER_PORT: u16 = 80;
pub const DEFAULT_SSH_PORT: u16 = 22;
pub const DEFAULT_SSH_USER: &str = "pi";

/// 已儲存的設備 (一台客戶機台)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub moonraker_port: u16,
    pub ssh_port: u16,
    pub ssh_user: String,
    pub note: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 新增設備所需欄位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDevice {
    pub name: String,
    pub host: String,
    pub moonraker_port: u16,
    pub ssh_port: u16,
    pub ssh_user: String,
    pub note: Option<String>,
}

impl NewDevice {
    pub fn new(name: impl Into<String>, host: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            host: host.into(),
            moonraker_port: DEFAULT_MOONRAKER_PORT,
            ssh_port: DEFAULT_SSH_PORT,
            ssh_user: DEFAULT_SSH_USER.to_string(),
            note: None,
        }
    }

    /// 修剪空白、正規化主機欄位並驗證,回傳可直接寫入資料庫的版本。
    /// 主機欄位可直接貼網址 (如 `http://vc4-300-enc-01.local/`);網址裡的埠號會取代 `moonraker_port`。
    pub fn validated(mut self) -> Result<Self> {
        self.name = self.name.trim().to_string();
        let (host, port) = normalize_host(&self.host)?;
        self.host = host;
        if let Some(p) = port {
            self.moonraker_port = p;
        }
        self.ssh_user = self.ssh_user.trim().to_string();
        self.note = self
            .note
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());

        if self.name.is_empty() || self.name.chars().count() > 64 {
            return Err(Error::Invalid("設備名稱需為 1–64 個字元".into()));
        }
        if self.host.is_empty()
            || self
                .host
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '/' | '@' | '\\'))
        {
            return Err(Error::Invalid(
                "host 只能是 IP 或主機名稱 (不可含空白、/、@)".into(),
            ));
        }
        if self.ssh_user.is_empty() {
            return Err(Error::Invalid("SSH 使用者不可為空".into()));
        }
        if self.moonraker_port == 0 || self.ssh_port == 0 {
            return Err(Error::Invalid("連接埠不可為 0".into()));
        }
        Ok(self)
    }
}

/// 把使用者輸入的「主機」整理成純主機名稱/IP,並取出網址中的埠號。
/// 接受:`host`、`host:7125`、`http://host/`、`http://host:7125/mainsail/#/`、`[fe80::1]:7125`。
/// 目前只支援 http (Moonraker 在區網內通常不走 TLS)。
pub fn normalize_host(input: &str) -> Result<(String, Option<u16>)> {
    let s = input.trim();
    let rest = match s.split_once("://") {
        Some((scheme, rest)) => {
            if !scheme.eq_ignore_ascii_case("http") {
                return Err(Error::Invalid(format!(
                    "目前只支援 http:// 網址 (收到 {scheme}://);請改用 IP 或主機名稱"
                )));
            }
            rest
        }
        None => s,
    };
    // 去掉路徑、查詢字串與 #fragment (例如瀏覽器網址列複製來的 /#/dashboard)
    let rest = rest.split(['/', '?', '#']).next().unwrap_or("");

    let (host, port) = if let Some(r) = rest.strip_prefix('[') {
        let (h, after) = r
            .split_once(']')
            .ok_or_else(|| Error::Invalid("IPv6 位址缺少 ]".into()))?;
        let port = match after.strip_prefix(':') {
            Some(p) => Some(parse_port(p)?),
            None if after.is_empty() => None,
            None => return Err(Error::Invalid(format!("無效的位址: {rest}"))),
        };
        (h, port)
    } else if rest.matches(':').count() == 1 {
        let (h, p) = rest.split_once(':').expect("one colon");
        (h, Some(parse_port(p)?))
    } else {
        (rest, None) // 一般主機名稱,或未加括號的 IPv6
    };
    Ok((host.to_ascii_lowercase(), port))
}

fn parse_port(p: &str) -> Result<u16> {
    p.parse::<u16>()
        .ok()
        .filter(|p| *p != 0)
        .ok_or_else(|| Error::Invalid(format!("無效的連接埠: {p:?}")))
}

/// 編輯設備:`None` 代表不變。`note` 用雙層 Option 以區分「不變」與「清除」。
#[derive(Debug, Clone, Default)]
pub struct DevicePatch {
    pub name: Option<String>,
    pub host: Option<String>,
    pub moonraker_port: Option<u16>,
    pub ssh_port: Option<u16>,
    pub ssh_user: Option<String>,
    pub note: Option<Option<String>>,
}

impl DevicePatch {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.host.is_none()
            && self.moonraker_port.is_none()
            && self.ssh_port.is_none()
            && self.ssh_user.is_none()
            && self.note.is_none()
    }

    pub(crate) fn apply(self, current: &Device) -> NewDevice {
        NewDevice {
            name: self.name.unwrap_or_else(|| current.name.clone()),
            host: self.host.unwrap_or_else(|| current.host.clone()),
            moonraker_port: self.moonraker_port.unwrap_or(current.moonraker_port),
            ssh_port: self.ssh_port.unwrap_or(current.ssh_port),
            ssh_user: self.ssh_user.unwrap_or_else(|| current.ssh_user.clone()),
            note: self.note.unwrap_or_else(|| current.note.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_and_accepts_ip_and_hostname() {
        let d = NewDevice::new("  客戶A  ", " 192.168.1.50 ").validated().unwrap();
        assert_eq!(d.name, "客戶A");
        assert_eq!(d.host, "192.168.1.50");
        assert!(NewDevice::new("x", "md01.local").validated().is_ok());
    }

    fn norm(s: &str) -> (String, Option<u16>) {
        normalize_host(s).unwrap()
    }

    #[test]
    fn accepts_pasted_urls() {
        assert_eq!(norm("http://vc4-300-enc-01.local/"), ("vc4-300-enc-01.local".into(), None));
        assert_eq!(norm("  HTTP://Md01.Local:7125/mainsail/#/dashboard "), ("md01.local".into(), Some(7125)));
        assert_eq!(norm("http://192.168.1.5"), ("192.168.1.5".into(), None));
        assert_eq!(norm("192.168.1.5:7125"), ("192.168.1.5".into(), Some(7125)));
        assert_eq!(norm("host.local?x=1"), ("host.local".into(), None));
        assert_eq!(norm("http://[fe80::1]:7125/"), ("fe80::1".into(), Some(7125)));
        assert_eq!(norm("[fe80::1]"), ("fe80::1".into(), None));
        assert_eq!(norm("fe80::1"), ("fe80::1".into(), None)); // 未加括號的 IPv6 原樣保留
    }

    #[test]
    fn url_port_overrides_and_host_is_stored_clean() {
        let d = NewDevice::new("A", "http://vc4-300-enc-01.local/").validated().unwrap();
        assert_eq!((d.host.as_str(), d.moonraker_port), ("vc4-300-enc-01.local", 80));
        let d = NewDevice::new("A", "http://x.local:7125/").validated().unwrap();
        assert_eq!(d.moonraker_port, 7125);
    }

    #[test]
    fn rejects_unsupported_or_malformed_urls() {
        for bad in ["https://x.local/", "ftp://x", "http://", "http://[fe80::1", "x:0", "x:abc", "x:99999", "http://u@h/", "x: "] {
            assert!(NewDevice::new("A", bad).validated().is_err(), "應拒絕: {bad}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(NewDevice::new("", "1.2.3.4").validated().is_err());
        assert!(NewDevice::new("a", "").validated().is_err());
        assert!(NewDevice::new("a", "pi@host").validated().is_err());
        assert!(NewDevice::new("a", "ho st").validated().is_err());
        let mut d = NewDevice::new("a", "h");
        d.ssh_port = 0;
        assert!(d.validated().is_err());
    }
}
