//! 结构化事件：每类事件有固定的必填字段。
//!
//! 事件表：`plugin` / `scan` / `anchor` / `teleport` / `cargo` / `shutdown`。
//! 每类渲染成一串 `key=value`，由 [`crate::journal::Journal`] 拼成
//! `[RFC3339] event=<name> key=value ...`。必填字段固定：
//!
//! * `teleport`：`uid` + `result`；
//! * `cargo`：`cargo_id` + `result`；
//! * `scan`：`path` + `hit`；
//! * `plugin`：`version` + `dll_path` + `log_path` + `game_version`；
//! * `anchor`：`anchor` + `resolved` + `code`；
//! * `shutdown`：`result`。

/// 一个可直接写日志的结构化事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogEvent<'a> {
    Plugin {
        version: &'a str,
        dll_path: &'a str,
        log_path: &'a str,
        game_version: &'a str,
    },
    Scan {
        path: &'a str,
        hit: bool,
    },
    Anchor {
        anchor: &'a str,
        resolved: bool,
        code: &'a str,
    },
    Teleport {
        uid: u64,
        result: &'a str,
        code: Option<&'a str>,
    },
    Cargo {
        cargo_id: &'a str,
        result: &'a str,
        code: Option<&'a str>,
    },
    Shutdown {
        result: &'a str,
    },
}

impl<'a> LogEvent<'a> {
    /// 事件名（写进 `event=`）。
    pub fn name(&self) -> &'static str {
        match self {
            LogEvent::Plugin { .. } => "plugin",
            LogEvent::Scan { .. } => "scan",
            LogEvent::Anchor { .. } => "anchor",
            LogEvent::Teleport { .. } => "teleport",
            LogEvent::Cargo { .. } => "cargo",
            LogEvent::Shutdown { .. } => "shutdown",
        }
    }

    /// 渲染 `key=value` 明细（含 `plugin=` 前缀）。
    pub fn detail(&self) -> String {
        let plugin = crate::PLUGIN_NAME;
        match self {
            LogEvent::Plugin {
                version,
                dll_path,
                log_path,
                game_version,
            } => format!(
                "plugin={plugin} version={version} dll_path={dll_path} log_path={log_path} game_version={game_version}"
            ),
            LogEvent::Scan { path, hit } => format!(
                "plugin={plugin} path={path} hit={hit}"
            ),
            LogEvent::Anchor {
                anchor,
                resolved,
                code,
            } => format!(
                "plugin={plugin} anchor={anchor} resolved={resolved} code={code}"
            ),
            LogEvent::Teleport { uid, result, code } => {
                let code_field = code.map(|c| format!(" code={c}")).unwrap_or_default();
                format!("plugin={plugin} uid={uid}{code_field} result={result}")
            }
            LogEvent::Cargo {
                cargo_id,
                result,
                code,
            } => {
                let code_field = code.map(|c| format!(" code={c}")).unwrap_or_default();
                format!("plugin={plugin} cargo_id={cargo_id}{code_field} result={result}")
            }
            LogEvent::Shutdown { result } => format!("plugin={plugin} result={result}"),
        }
    }

    /// 把事件写进日志（`event=<name>` + detail）。
    pub fn write_to(&self, journal: &crate::journal::Journal) {
        journal.log_line(self.name(), &self.detail());
    }
}

/// 某类事件的必填字段清单。
pub fn required_fields(event: &str) -> &'static [&'static str] {
    match event {
        "plugin" => &["plugin", "version", "dll_path", "log_path", "game_version"],
        "scan" => &["plugin", "path", "hit"],
        "anchor" => &["plugin", "anchor", "resolved", "code"],
        "teleport" => &["plugin", "uid", "result"],
        "cargo" => &["plugin", "cargo_id", "result"],
        "shutdown" => &["plugin", "result"],
        _ => &["plugin"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{Journal, LOG_MAX_BYTES};
    use std::path::PathBuf;

    fn temp_journal(tag: &str) -> (PathBuf, Journal) {
        let mut dir = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        dir.push(format!("ets2xp_events_{tag}_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ets2_xmas_portal.log");
        (dir, Journal::new(path, LOG_MAX_BYTES))
    }

    fn detail_fields(detail: &str) -> Vec<&str> {
        detail
            .split_whitespace()
            .filter_map(|token| token.split('=').next())
            .collect()
    }

    #[test]
    fn every_event_kind_has_its_required_fields_and_writes_a_line() {
        let (dir, journal) = temp_journal("all");

        let events = vec![
            LogEvent::Plugin {
                version: "0.1.0",
                dll_path: r"...\plugins\ets2_xmas_portal.dll",
                log_path: r"...\plugins\ets2_xmas_portal\ets2_xmas_portal.log",
                game_version: "1.62.3.3",
            },
            LogEvent::Scan {
                path: "ui/online/portal_teleport.sii",
                hit: false,
            },
            LogEvent::Anchor {
                anchor: "portal_ui_lookup",
                resolved: true,
                code: "ok",
            },
            LogEvent::Teleport {
                uid: 11599701694518788,
                result: "ok",
                code: None,
            },
            LogEvent::Cargo {
                cargo_id: "cargo.x_amail",
                result: "failed",
                code: Some("CargoTrailerMismatch"),
            },
            LogEvent::Shutdown { result: "ok" },
        ];

        for event in &events {
            let detail = event.detail();
            let fields = detail_fields(&detail);
            for required in required_fields(event.name()) {
                assert!(
                    fields.contains(required),
                    "event {} missing required field {}: {detail}",
                    event.name(),
                    required
                );
            }
            event.write_to(&journal);
        }

        let text = std::fs::read_to_string(journal.path()).unwrap();
        for name in ["plugin", "scan", "anchor", "teleport", "cargo", "shutdown"] {
            assert!(
                text.contains(&format!("event={name} ")),
                "log should contain an event={name} line:\n{text}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn teleport_and_cargo_carry_uid_and_id_with_result() {
        let tp = LogEvent::Teleport {
            uid: 42,
            result: "ok",
            code: Some("TeleportTimeout"),
        }
        .detail();
        assert!(tp.contains("uid=42") && tp.contains("result=ok") && tp.contains("code=TeleportTimeout"), "{tp}");

        let cargo = LogEvent::Cargo {
            cargo_id: "cargo.x_amail",
            result: "ok",
            code: None,
        }
        .detail();
        assert!(cargo.contains("cargo_id=cargo.x_amail") && cargo.contains("result=ok"), "{cargo}");

        let scan = LogEvent::Scan { path: "def/europe.wotr_portals.sii", hit: true }.detail();
        assert!(scan.contains("path=def/europe.wotr_portals.sii") && scan.contains("hit=true"), "{scan}");
    }
}
