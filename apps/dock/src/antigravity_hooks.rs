//! Official Antigravity Lifecycle Hooks integration (`~/.gemini/config/hooks.json`).
//!
//! Tracks active conversations (`PreInvocation`) and emits Dynamic Island
//! completion notices (`Stop`) without touching OAuth tokens or local daemons.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use windows::Win32::{
    Foundation::{HWND, LPARAM},
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
    UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
};
use windows_core::BOOL;

use crate::claude::{self, Kind, Notice, Source};

pub const FLAG: &str = "--antigravity-hook";
pub const REMOVE_FLAG: &str = "--remove-antigravity-hooks";

const INPUT_LIMIT: u64 = 4 * 1024 * 1024;
const ACTIVE_TTL_MS: u64 = 10 * 60 * 1000;
const DONE_SHOWN_MS: u64 = 4_000;
const HOOK_KEY: &str = "muelle-notices";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct ActiveSession {
    id: String,
    project: String,
    updated_ms: u64,
}

fn active_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Muelle\\antigravity"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn safe_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "default".to_owned()
    } else {
        cleaned
    }
}

fn active_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("active-{id}.json"))
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}

/// Runs as `muelle --antigravity-hook <pre|stop>`.
/// Always writes `{}` to stdout to satisfy Antigravity's strict protojson contract.
pub fn hook_main(stage: Option<&str>) {
    let mut input = Vec::new();
    let _ = std::io::stdin()
        .take(INPUT_LIMIT)
        .read_to_end(&mut input);

    let text = String::from_utf8_lossy(&input);
    if let Ok(event) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
        && let Some(dir) = active_dir()
    {
        handle_event(&dir, stage, &event, now_ms());
    }

    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(b"{}\n");
    let _ = stdout.flush();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopOutcome {
    KeepActive,
    ClearOnly,
    NotifyDone,
}

fn classify_stop(event: &Value) -> StopOutcome {
    let reason = event
        .get("terminationReason")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if reason == "USER_CANCELED" {
        return StopOutcome::ClearOnly;
    }
    if reason == "TERMINAL_STEP_TYPE" {
        return StopOutcome::KeepActive;
    }
    if event
        .get("fullyIdle")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        StopOutcome::NotifyDone
    } else {
        StopOutcome::KeepActive
    }
}

fn handle_event(dir: &Path, stage: Option<&str>, event: &Value, now: u64) {
    let raw_id = event
        .get("conversationId")
        .or_else(|| event.get("session_id"))
        .and_then(Value::as_str)
        .unwrap_or("default");
    let id = safe_id(raw_id);
    let session = format!("agy-{id}");
    let project = extract_project(event);

    match stage.unwrap_or_default() {
        "pre" => {
            let entry = ActiveSession {
                id: id.clone(),
                project,
                updated_ms: now,
            };
            if let Ok(json_text) = serde_json::to_string(&entry) {
                let _ = write_atomic(&active_path(dir, &id), &json_text);
            }
            claude::clear_session_notices(&session);
            claude::notify_dock();
        }
        "stop" => match classify_stop(event) {
            StopOutcome::KeepActive => {
                let entry = ActiveSession {
                    id: id.clone(),
                    project,
                    updated_ms: now,
                };
                if let Ok(json_text) = serde_json::to_string(&entry) {
                    let _ = write_atomic(&active_path(dir, &id), &json_text);
                }
                claude::notify_dock();
            }
            StopOutcome::ClearOnly => {
                let _ = std::fs::remove_file(active_path(dir, &id));
                claude::clear_session_notices(&session);
                claude::notify_dock();
            }
            StopOutcome::NotifyDone => {
                let _ = std::fs::remove_file(active_path(dir, &id));
                if claude::notices_enabled() {
                    let notice = Notice::external(
                        format!("{session}-done"),
                        session,
                        Kind::Done,
                        Source::Antigravity,
                        project,
                        find_antigravity_window(),
                        now,
                        now + DONE_SHOWN_MS,
                    );
                    claude::write_external_notice(notice);
                }
                claude::notify_dock();
            }
        },
        _ => {}
    }
}

fn extract_project(event: &Value) -> String {
    let raw = event
        .get("workspacePath")
        .or_else(|| event.get("cwd"))
        .or_else(|| {
            event
                .get("workspacePaths")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
        })
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = raw
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default();
    if name.is_empty() {
        "Antigravity".to_owned()
    } else {
        name.to_owned()
    }
}

/// Counts currently active Antigravity conversations (pruning stale entries).
#[must_use]
pub fn active_count() -> usize {
    active_dir().map_or(0, |dir| count_active_in(&dir, now_ms()))
}

fn count_active_in(dir: &Path, now: u64) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("active-") || !name.ends_with(".json") {
            continue;
        }
        let path = entry.path();
        let valid = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<ActiveSession>(&text).ok())
            .is_some_and(|session| now.saturating_sub(session.updated_ms) <= ACTIVE_TTL_MS);
        if valid {
            count += 1;
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
    count
}

/// Installs or removes `muelle-notices` in `~/.gemini/config/hooks.json`.
pub fn sync_settings(enabled: bool) {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) else {
        return;
    };
    let gemini_dir = PathBuf::from(home).join(".gemini");
    if !gemini_dir.is_dir() {
        return;
    }
    let hooks_path = gemini_dir.join("config").join("hooks.json");
    let exe = if enabled {
        let Ok(path) = std::env::current_exe() else {
            return;
        };
        Some(path.to_string_lossy().into_owned())
    } else {
        None
    };
    match edit_hooks_file(&hooks_path, exe.as_deref()) {
        Ok(true) => muelle_shell::log::line(if enabled {
            "avisos de Antigravity: hooks registrados en ~/.gemini/config/hooks.json"
        } else {
            "avisos de Antigravity: hooks retirados de ~/.gemini/config/hooks.json"
        }),
        Ok(false) => {}
        Err(error) => muelle_shell::log::line(&format!("avisos de Antigravity: {error}")),
    }
}

fn edit_hooks_file(path: &Path, exe: Option<&str>) -> Result<bool, String> {
    if exe.is_none() && !path.exists() {
        return Ok(false);
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{}".to_owned(),
        Err(error) => return Err(error.to_string()),
    };
    let mut root: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("hooks.json no es JSON válido: {error}"))?;
    let Some(object) = root.as_object_mut() else {
        return Err("hooks.json no es un objeto".into());
    };
    let before = object.clone();
    edit_hooks_object(object, exe);
    if *object == before {
        return Ok(false);
    }
    let backup = path.with_extension("json.bak-muelle");
    if path.exists() && !backup.exists() {
        std::fs::copy(path, backup).map_err(|error| error.to_string())?;
    }
    let mut out = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    out.push('\n');
    write_atomic(path, &out).map_err(|error| error.to_string())?;
    Ok(true)
}

fn edit_hooks_object(root: &mut Map<String, Value>, exe: Option<&str>) {
    match exe {
        Some(exe) => {
            let pre_cmd = format!("\"{exe}\" {FLAG} pre");
            let stop_cmd = format!("\"{exe}\" {FLAG} stop");
            root.insert(
                HOOK_KEY.to_owned(),
                json!({
                    "PreInvocation": [
                        {
                            "type": "command",
                            "command": pre_cmd,
                            "timeout": 5
                        }
                    ],
                    "Stop": [
                        {
                            "type": "command",
                            "command": stop_cmd,
                            "timeout": 5
                        }
                    ]
                }),
            );
        }
        None => {
            root.remove(HOOK_KEY);
        }
    }
}

fn find_antigravity_window() -> isize {
    let mut pids = Vec::new();
    // SAFETY: `TH32CS_SNAPPROCESS` snapshot is closed below.
    if let Ok(snapshot) = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: `entry.dwSize` is initialized above.
        if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&ch| ch == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if name.eq_ignore_ascii_case("Antigravity.exe") {
                    pids.push(entry.th32ProcessID);
                }
                if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                    break;
                }
            }
        }
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(snapshot) };
    }
    if pids.is_empty() {
        return 0;
    }

    struct Search {
        pids: Vec<u32>,
        found: HWND,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to `Search` on the stack for the duration of `EnumWindows`.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        // SAFETY: Read-only window visibility and owner PID queries.
        if unsafe { IsWindowVisible(hwnd) }.as_bool() {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if search.pids.contains(&pid) {
                search.found = hwnd;
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut search = Search {
        pids,
        found: HWND::default(),
    };
    // SAFETY: `search` outlives `EnumWindows`.
    let _ = unsafe { EnumWindows(Some(enum_proc), LPARAM(&raw mut search as isize)) };
    search.found.0 as isize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_hooks_json_preserving_other_entries() {
        let mut root = json!({
            "custom-linter": { "PostToolUse": [] }
        })
        .as_object()
        .cloned()
        .unwrap_or_default();

        edit_hooks_object(&mut root, Some(r"C:\Muelle\muelle.exe"));
        assert!(root.contains_key("custom-linter"));
        assert!(root.contains_key(HOOK_KEY));

        edit_hooks_object(&mut root, None);
        assert!(root.contains_key("custom-linter"));
        assert!(!root.contains_key(HOOK_KEY));
    }

    #[test]
    fn active_count_expires_stale_entries() {
        let dir = std::env::temp_dir().join(format!("muelle-agy-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok();
        let now = 1_000_000;
        let fresh = ActiveSession {
            id: "one".into(),
            project: "P".into(),
            updated_ms: now - 1_000,
        };
        let stale = ActiveSession {
            id: "two".into(),
            project: "P".into(),
            updated_ms: now - ACTIVE_TTL_MS - 1,
        };
        let _ = std::fs::write(
            active_path(&dir, "one"),
            serde_json::to_string(&fresh).unwrap_or_default(),
        );
        let _ = std::fs::write(
            active_path(&dir, "two"),
            serde_json::to_string(&stale).unwrap_or_default(),
        );
        assert_eq!(count_active_in(&dir, now), 1);
        assert!(!active_path(&dir, "two").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_is_classified_by_idle_state_and_termination_reason() {
        assert_eq!(
            classify_stop(&json!({ "fullyIdle": false, "terminationReason": "NO_TOOL_CALL" })),
            StopOutcome::KeepActive
        );
        assert_eq!(
            classify_stop(&json!({ "terminationReason": "NO_TOOL_CALL" })),
            StopOutcome::KeepActive
        );
        assert_eq!(
            classify_stop(&json!({ "fullyIdle": true, "terminationReason": "TERMINAL_STEP_TYPE" })),
            StopOutcome::KeepActive
        );
        assert_eq!(
            classify_stop(&json!({ "fullyIdle": true, "terminationReason": "USER_CANCELED" })),
            StopOutcome::ClearOnly
        );
        assert_eq!(
            classify_stop(&json!({ "fullyIdle": true, "terminationReason": "NO_TOOL_CALL" })),
            StopOutcome::NotifyDone
        );
    }

    #[test]
    fn extract_project_reads_workspace_paths_array() {
        let event = json!({
            "workspacePaths": ["G:\\AI\\Antigravity Projects\\Software Development"]
        });
        assert_eq!(extract_project(&event), "Software Development");
    }
}
