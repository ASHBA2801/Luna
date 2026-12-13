use super::*;
use serde_json::Value;
use std::{fs, path::PathBuf};
use windows::Win32::Security::Credentials::*;

pub const SCHEMA: &str = include_str!("interactive_settings.json");
pub struct Store {
    pub values: Value,
    schema: Vec<Value>,
    pub directory: PathBuf,
}

impl Store {
    pub fn load(directory: PathBuf) -> Result<Self> {
        fs::create_dir_all(&directory)?;
        let schema: Vec<Value> = serde_json::from_str(SCHEMA)?;
        let mut values = json!({});
        for row in &schema {
            values[row[1].as_str().unwrap()] = row[3].clone();
        }
        let mut store = Self {
            values,
            schema,
            directory,
        };
        if let Some(data) = store.read("settings.json")? {
            let mut restored = store.values.clone();
            for row in &store.schema {
                let key = row[1].as_str().unwrap();
                if valid(row, &data[key]) {
                    restored[key] = data[key].clone();
                }
            }
            if !unique_shortcuts(&restored) {
                for key in SHORTCUTS {
                    restored[key] = store.values[key].clone();
                }
            }
            store.values = restored;
        }
        Ok(store)
    }

    pub fn read(&self, name: &str) -> Result<Option<Value>> {
        use std::io::Read;
        let file = match fs::File::open(self.directory.join(name)) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        file.take(65537).read_to_end(&mut bytes)?;
        Ok((bytes.len() <= 65536)
            .then(|| serde_json::from_slice(&bytes).ok())
            .flatten())
    }

    pub fn save(&self, name: &str, data: &Value) -> Result<()> {
        save_json(&self.directory, name, data)
    }

    pub fn change(&mut self, key: &str, value: Value) -> Result<()> {
        if !self.schema.iter().any(|r| r[1] == key && valid(r, &value)) {
            return Err("Invalid setting".into());
        }
        let mut next = self.values.clone();
        if key == "provider" && next[key] != value {
            next["model"] = json!("");
        }
        next[key] = value;
        if !unique_shortcuts(&next) {
            return Err("Shortcut already assigned".into());
        }
        self.save("settings.json", &next)?;
        self.values = next;
        Ok(())
    }
}

pub(super) fn save_json(directory: &Path, name: &str, data: &impl serde::Serialize) -> Result<()> {
    use std::io::Write;
    let path = directory.join(format!("{name}.{}.tmp", std::process::id()));
    let mut file = fs::File::create(&path)?;
    serde_json::to_writer_pretty(&mut file, data)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);
    fs::rename(path, directory.join(name))?;
    Ok(())
}

pub const SHORTCUTS: [&str; 5] = ["focus", "new", "close", "sidebar", "settings"];
fn unique_shortcuts(values: &Value) -> bool {
    let mut used = std::collections::HashSet::new();
    SHORTCUTS.iter().all(|k| used.insert(&values[*k]))
}
fn valid(row: &Value, value: &Value) -> bool {
    let spec = &row[4];
    let s = value.as_str().unwrap_or("");
    match &row[3] {
        Value::Bool(_) => value.is_boolean(),
        Value::Number(_) => value
            .as_i64()
            .is_some_and(|n| n >= spec[0].as_i64().unwrap() && n <= spec[1].as_i64().unwrap()),
        _ if spec.is_array() => spec.as_array().unwrap().contains(value),
        _ if !value.is_string() => false,
        _ => match spec.as_str() {
            Some("color") => {
                s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            }
            Some("model") => {
                s.len() <= 128
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
            }
            Some("template") => {
                s.len() <= 2048
                    && s.starts_with("https://")
                    && s.matches("{query}").count() == 1
                    && s.split_once('?')
                        .is_some_and(|(_, q)| q.contains("{query}"))
                    && is_web_url(s)
            }
            Some("pages") => {
                s.len() <= 7000
                    && s.lines().count() <= MAX_TABS
                    && s.lines().all(|p| address(p).is_some() && is_web_url(p))
            }
            Some("shortcut") => {
                s.strip_prefix("Ctrl+Shift+")
                    .or_else(|| s.strip_prefix("Ctrl+"))
                    .is_some_and(|k| {
                        k.len() == 1 && (k.as_bytes()[0].is_ascii_uppercase() || k == ",")
                    })
                    && !matches!(s, "Ctrl+R" | "Ctrl+Shift+B" | "Ctrl+Shift+N")
            }
            _ => false,
        },
    }
}

pub fn credential(profile: &str, provider: &str, action: &str, key: &str) -> Result<bool> {
    if provider != "gemini" {
        return Err("Only the optional Gemini API key is stored here".into());
    }
    credential_at(&credential_target(profile, provider), action, key)
}

pub fn read_credential(profile: &str, provider: &str) -> Result<Option<String>> {
    if provider != "gemini" {
        return Ok(None);
    }
    read_credential_at(&credential_target(profile, provider))
}

fn credential_target(profile: &str, provider: &str) -> String {
    if profile == "profile_1" {
        format!("Luna/Interactive/{provider}")
    } else {
        format!("Luna/Interactive/{profile}/{provider}")
    }
}

pub fn remove_credentials(profile: &str) -> Result<()> {
    for provider in ["gemini", "OpenAI", "Google", "Anthropic"] {
        let target = credential_target(profile, provider);
        if credential_at(&target, "status", "")? {
            credential_at(&target, "remove", "")?;
        }
    }
    Ok(())
}

fn read_credential_at(target: &str) -> Result<Option<String>> {
    let target = window::wide(target);
    let name = PCWSTR(target.as_ptr());
    unsafe {
        let mut ptr = std::ptr::null_mut();
        match CredReadW(name, CRED_TYPE_GENERIC, None, &mut ptr) {
            Ok(()) => {
                let cred = &*ptr;
                let value = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                    None
                } else {
                    let bytes = std::slice::from_raw_parts(
                        cred.CredentialBlob,
                        cred.CredentialBlobSize as usize,
                    );
                    std::str::from_utf8(bytes)
                        .ok()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                };
                CredFree(ptr.cast());
                Ok(value)
            }
            Err(e) if e.code() == windows::Win32::Foundation::ERROR_NOT_FOUND.to_hresult() => {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }
}

fn credential_at(target: &str, action: &str, key: &str) -> Result<bool> {
    let mut target = window::wide(target);
    let name = PCWSTR(target.as_ptr());
    unsafe {
        match action {
            "status" => {
                let mut ptr = std::ptr::null_mut();
                match CredReadW(name, CRED_TYPE_GENERIC, None, &mut ptr) {
                    Ok(()) => {
                        CredFree(ptr.cast());
                        Ok(true)
                    }
                    Err(e)
                        if e.code() == windows::Win32::Foundation::ERROR_NOT_FOUND.to_hresult() =>
                    {
                        Ok(false)
                    }
                    Err(e) => Err(e.into()),
                }
            }
            "remove" => {
                CredDeleteW(name, CRED_TYPE_GENERIC, None)?;
                Ok(false)
            }
            "save" if !key.trim().is_empty() && key.len() <= 2560 => {
                let record = CREDENTIALW {
                    Type: CRED_TYPE_GENERIC,
                    TargetName: PWSTR(target.as_mut_ptr()),
                    Persist: CRED_PERSIST_LOCAL_MACHINE,
                    CredentialBlob: key.as_ptr().cast_mut(),
                    CredentialBlobSize: key.len() as u32,
                    ..Default::default()
                };
                CredWriteW(&record, 0)?;
                Ok(true)
            }
            _ => Err("Invalid credential action".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows credential store"]
    fn keyring_round_trip() -> Result<()> {
        let target = format!(
            "Luna/SettingsTest/{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        );
        assert!(!credential_at(&target, "status", "")?);
        assert!(credential_at(&target, "save", "synthetic-test-key")?);
        let stored = credential_at(&target, "status", "");
        credential_at(&target, "remove", "")?;
        assert!(stored?);
        assert!(!credential_at(&target, "status", "")?);
        Ok(())
    }

    #[test]
    fn store_validates_edits_and_recovers_partial_files() -> Result<()> {
        let path = std::env::temp_dir().join(format!(
            "luna-settings-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let mut store = Store::load(path.clone())?;
        assert_eq!(store.values["clearExit"], false);
        store.change("theme", json!("Dark"))?;
        assert!(store.change("steps", json!(0)).is_err());
        assert!(store.change("focus", json!("Ctrl+T")).is_err());
        assert!(store.change("custom", json!("javascript:{query}")).is_err());
        assert!(store.change("pages", json!("file:///private")).is_err());
        store.change("provider", json!("gemini"))?;
        assert_eq!(Store::load(path.clone())?.values["model"], "");
        store.change("model", json!("gemini-live-model"))?;
        assert_eq!(
            Store::load(path.clone())?.values["model"],
            "gemini-live-model"
        );
        store.save(
            "settings.json",
            &json!({"theme":"Dark","private":"no","steps":-1,"unexpected":123}),
        )?;
        let recovered = Store::load(path.clone())?;
        assert_eq!(recovered.values["theme"], "Dark");
        assert_eq!(recovered.values["steps"], 12);
        assert_eq!(recovered.values["savePasswords"], false);
        store.change("savePasswords", json!(true))?;
        assert_eq!(Store::load(path.clone())?.values["savePasswords"], true);
        assert!(recovered.values.get("unexpected").is_none());
        fs::remove_file(path.join("settings.json"))?;
        fs::remove_dir(path)?;
        Ok(())
    }
}
