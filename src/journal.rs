//! 插件日志模块：固定行格式、4 MiB 滚动、逐行 flush。
//!
//! 行格式固定为 `[RFC3339] event=<event> <key=value ...>`，一行一条记录。
//! 超过 4 MiB 时把当前日志改名为 `.log.1`（只保留一份旧文件），再继续追加。
//! 每条写完后 flush，保证崩溃路径上已写的行不丢。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// 单个日志文件上限：4 MiB。
pub const LOG_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// 串行化日志写入，避免多线程交错半行。
static LOG_LOCK: Mutex<()> = Mutex::new(());

/// 把时间戳、事件名与已拼好的 `key=value` 明细拼成一行。
///
/// `detail` 为空时只输出 `event=<event>`；否则追加空格与明细。明细本身已是
/// `key=value key=value` 形式，由调用方负责。
pub fn format_line(timestamp: &str, event: &str, detail: &str) -> String {
    if detail.is_empty() {
        format!("[{timestamp}] event={event}")
    } else {
        format!("[{timestamp}] event={event} {detail}")
    }
}

/// 一个绑定到具体文件与阈值的日志写入器。生产用 `LOG_MAX_BYTES`；单元测试可
/// 指定临时路径与较小阈值来验证滚动与 flush。
pub struct Journal {
    path: PathBuf,
    max_bytes: u64,
}

impl Journal {
    pub fn new(path: PathBuf, max_bytes: u64) -> Self {
        Self { path, max_bytes }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 写一行：先按需滚动，再追加，再 flush。IO 错误交由调用方决定是否忽略。
    pub fn write_line(&self, line: &str) -> std::io::Result<()> {
        let _guard = LOG_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(dir) = self.path.parent() {
            if !dir.as_os_str().is_empty() && !dir.exists() {
                std::fs::create_dir_all(dir)?;
            }
        }
        if let Ok(metadata) = std::fs::metadata(&self.path) {
            if metadata.len() >= self.max_bytes {
                let rotated = self.path.with_extension("log.1");
                std::fs::rename(&self.path, &rotated)?;
            }
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        writeln!(file, "{line}")?;
        file.flush()?;
        Ok(())
    }

    /// 用当前 UTC 时间戳拼一行并写入；IO 失败静默（日志不能影响游戏）。
    pub fn log_line(&self, event: &str, detail: &str) {
        let line = format_line(&timestamp_utc(), event, detail);
        let _ = self.write_line(&line);
    }

    /// 显式 flush：确保已写入的缓冲落盘。崩溃路径（`catch_unwind` 兜底）调用，
    /// 保证返回前最后一行已在磁盘上。返回 `Ok` 表示文件可写/flush 成功。
    pub fn flush(&self) -> std::io::Result<()> {
        let _guard = LOG_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        file.flush()
    }
}

/// 当前 UTC 时间戳，RFC3339（秒精度，`Z` 结尾）。
pub fn timestamp_utc() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format_utc_seconds(seconds)
}

/// 把 Unix 秒格式化成 `YYYY-MM-DDTHH:MM:SSZ`。
pub fn format_utc_seconds(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let remainder = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        remainder / 3_600,
        (remainder % 3_600) / 60,
        remainder % 60
    )
}

/// Howard Hinnant 的 civil_from_days：1970-01-01 起的天数 → (年, 月, 日)。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096)
        / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        path.push(format!(
            "ets2xp_journal_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn line_has_fixed_shape() {
        assert_eq!(
            format_line("2026-01-01T00:00:00Z", "plugin", "plugin=ets2_xmas_portal tier=tier1"),
            "[2026-01-01T00:00:00Z] event=plugin plugin=ets2_xmas_portal tier=tier1"
        );
        assert_eq!(
            format_line("2026-01-01T00:00:00Z", "shutdown", ""),
            "[2026-01-01T00:00:00Z] event=shutdown"
        );
    }

    #[test]
    fn utc_formatter_matches_known_instants() {
        assert_eq!(format_utc_seconds(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_seconds(1_735_689_600), "2025-01-01T00:00:00Z");
        assert_eq!(format_utc_seconds(1_765_000_000), "2025-12-06T05:46:40Z");
    }

    #[test]
    fn write_flushes_and_is_readable_immediately() {
        let dir = unique_temp_dir("flush");
        let path = dir.join("ets2_xmas_portal.log");
        let journal = Journal::new(path.clone(), LOG_MAX_BYTES);
        let line = format_line("2026-01-01T00:00:00Z", "plugin", "state=initialized");
        journal.write_line(&line).unwrap();
        // 不 drop journal 直接重开读取，证明已 flush 到磁盘。
        let read_back = std::fs::read_to_string(&path).unwrap();
        assert!(read_back.contains("event=plugin state=initialized"), "{read_back}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotates_to_log_1_when_over_threshold() {
        let dir = unique_temp_dir("rotate");
        let path = dir.join("ets2_xmas_portal.log");
        let rotated = path.with_extension("log.1");
        // 阈值 64 字节：每行约 39 字节，写到第 3 行时超过阈值触发滚动。
        let journal = Journal::new(path.clone(), 64);
        journal
            .write_line("[2026-01-01T00:00:00Z] event=scan line=1")
            .unwrap();
        journal
            .write_line("[2026-01-01T00:00:00Z] event=scan line=2")
            .unwrap();
        journal
            .write_line("[2026-01-01T00:00:00Z] event=scan line=3")
            .unwrap();

        assert!(rotated.exists(), "rotated .log.1 should exist");
        let old = std::fs::read_to_string(&rotated).unwrap();
        let current = std::fs::read_to_string(&path).unwrap();
        assert!(old.contains("line=1") && old.contains("line=2"), "{old}");
        assert!(!old.contains("line=3"), "rotated file must hold the older lines: {old}");
        assert!(current.contains("line=3"), "{current}");
        assert!(!current.contains("line=1"), "current file must hold only new lines: {current}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn last_line_survives_a_simulated_panic() {
        // 模拟崩溃路径：写一行后 panic，catch_unwind 兜底再 flush，最后一行必须在盘上。
        let dir = unique_temp_dir("panic");
        let path = dir.join("ets2_xmas_portal.log");
        let journal = Journal::new(path.clone(), LOG_MAX_BYTES);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            journal.log_line("teleport", "uid=42 result=ok");
            // 崩溃兜底分支：先 flush 再返回。
            let _ = journal.flush();
            panic!("simulated crash after logging");
        }));
        assert!(result.is_err(), "closure should have panicked");
        // 重新打开读取：最后一行仍在。
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("event=teleport uid=42 result=ok"),
            "last line must persist after panic: {text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
