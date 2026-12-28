/// 以固定 UTC 位移 (分鐘) 格式化 Unix 秒為 `YYYY-MM-DD HH:MM`。
/// 不依賴時區資料庫:呼叫端 (CLI/GUI) 從系統取得位移後放進 ReportSpec。
pub fn fmt_datetime(secs: f64, offset_min: i32) -> String {
    let t = secs.floor() as i64 + offset_min as i64 * 60;
    let (days, rem) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

/// `1h05m`、`42m`。
pub fn fmt_duration(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h > 0 {
        format!("{h}h{m:02}m")
    } else {
        format!("{m}m")
    }
}

/// Howard Hinnant 的 civil_from_days:自 1970-01-01 起算的天數 → (年, 月, 日)。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datetime_with_offset() {
        assert_eq!(fmt_datetime(1_700_000_000.0, 0), "2023-11-14 22:13");
        assert_eq!(fmt_datetime(1_700_000_000.0, 480), "2023-11-15 06:13");
        assert_eq!(fmt_datetime(0.0, 0), "1970-01-01 00:00");
        assert_eq!(fmt_datetime(951_782_400.0, 0), "2000-02-29 00:00"); // 閏日
        assert_eq!(fmt_datetime(-1.0, 0), "1969-12-31 23:59");
    }

    #[test]
    fn durations() {
        assert_eq!(fmt_duration(0.0), "0m");
        assert_eq!(fmt_duration(2520.0), "42m");
        assert_eq!(fmt_duration(3900.0), "1h05m");
        assert_eq!(fmt_duration(-5.0), "0m");
    }
}
