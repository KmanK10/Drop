//! Remember which release the person already dismissed.
//!
//! Stored next to the server address as `updates.json`. Missing or unreadable
//! means nothing is snoozed. Only the version string is kept — never a token.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use drop_core::normalize_version;

static SNOOZED: Mutex<Option<String>> = Mutex::new(None);

const FILE_NAME: &str = "updates.json";

pub fn load() {
    let snoozed = pref_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| parse(&text));
    if let Ok(mut slot) = SNOOZED.lock() {
        *slot = snoozed;
    }
}

pub fn snoozed_version() -> Option<String> {
    SNOOZED.lock().ok().and_then(|slot| slot.clone())
}

pub fn snooze(version: &str) {
    let version = normalize_version(version);
    if version.is_empty() {
        return;
    }
    if let Ok(mut slot) = SNOOZED.lock() {
        *slot = Some(version.clone());
    }
    if let Some(path) = pref_path() {
        let _ = save(&path, &version);
    }
}

fn pref_path() -> Option<PathBuf> {
    drop_core::default_config_dir().map(|dir| dir.join(FILE_NAME))
}

fn save(path: &std::path::Path, version: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = format!("{{\n  \"snoozedVersion\": \"{}\"\n}}\n", escape(version));
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(tmp, path)
}

fn parse(text: &str) -> Option<String> {
    let key = "\"snoozedVersion\"";
    let start = text.find(key)? + key.len();
    let after = text.get(start..)?;
    let after = after.trim_start().trim_start_matches(':').trim_start();
    let after = after.strip_prefix('"')?;
    let end = after.find('"')?;
    let version = normalize_version(&after[..end]);
    if version.is_empty() {
        None
    } else {
        Some(version)
    }
}

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_the_snoozed_version() {
        assert_eq!(
            parse("{\n  \"snoozedVersion\": \"v1.0.1\"\n}\n").as_deref(),
            Some("1.0.1")
        );
        assert!(parse("{}").is_none());
        assert!(parse("not json").is_none());
    }
}
