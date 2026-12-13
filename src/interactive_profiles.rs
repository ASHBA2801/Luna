use super::{Result, json, preferences};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const INDEX: &str = "profiles_index.json";
const MAX_PROFILES: usize = 64;
pub const COLORS: [&str; 6] = [
    "#7354B3", "#2461A7", "#157754", "#906011", "#AB4164", "#56657A",
];
pub const ICONS: [&str; 5] = ["initial", "star", "moon", "flower", "bolt"];

#[derive(Clone, Deserialize, Serialize)]
pub struct Appearance {
    pub name: String,
    pub avatar_color: String,
    pub avatar_icon: String,
}

impl Appearance {
    fn validate(mut self) -> Result<Self> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty()
            || self.name.chars().count() > 40
            || self.name.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
            || !COLORS.contains(&self.avatar_color.as_str())
            || !ICONS.contains(&self.avatar_icon.as_str())
        {
            return Err("Enter a profile name of up to 40 characters and select an avatar".into());
        }
        Ok(self)
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Profile {
    pub id: String,
    #[serde(flatten)]
    pub appearance: Appearance,
    created_at: String,
    last_active_at: String,
    is_last_used: bool,
}

impl Profile {
    fn new(number: u64, appearance: Appearance) -> Result<Self> {
        let now = timestamp()?;
        let id = if number == 1 {
            "profile_1".to_owned()
        } else {
            let guid = unsafe { windows::Win32::System::Com::CoCreateGuid()? };
            format!("profile_{number}-{:032x}", guid.to_u128())
        };
        Ok(Self {
            id,
            appearance: appearance.validate()?,
            created_at: now.clone(),
            last_active_at: now,
            is_last_used: false,
        })
    }
}

pub fn timestamp() -> Result<String> {
    Ok(OffsetDateTime::now_utc().format(&Rfc3339)?)
}

fn profile_number(id: &str) -> Option<u64> {
    if id == "profile_1" {
        return Some(1);
    }
    let (number, suffix) = id.strip_prefix("profile_")?.split_once('-')?;
    let value = number.parse::<u64>().ok()?;
    (value > 1
        && number == value.to_string()
        && suffix.len() == 32
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))
    .then_some(value)
}

#[derive(Clone, Deserialize, Serialize)]
struct Index {
    profiles: Vec<Profile>,
    next_number: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_deletions: Vec<String>,
}

impl Index {
    fn validate(&self) -> Result<()> {
        let mut ids = HashSet::new();
        for id in self
            .profiles
            .iter()
            .map(|p| &p.id)
            .chain(&self.pending_deletions)
        {
            if !ids.insert(id) || !profile_number(id).is_some_and(|n| n < self.next_number) {
                return Err("Invalid or duplicate profile ID in the registry".into());
            }
        }
        if self.profiles.is_empty()
            || self.profiles.len() > MAX_PROFILES
            || self.profiles.iter().filter(|p| p.is_last_used).count() != 1
        {
            return Err("Invalid profile registry".into());
        }
        for profile in &self.profiles {
            profile.appearance.clone().validate()?;
            OffsetDateTime::parse(&profile.created_at, &Rfc3339)?;
            OffsetDateTime::parse(&profile.last_active_at, &Rfc3339)?;
        }
        Ok(())
    }
}

pub struct Registry {
    root: PathBuf,
    private_root: PathBuf,
    index: Index,
    _lock: File,
}

impl Registry {
    pub fn open(app: &Path) -> Result<Self> {
        let root = app.join("profiles");
        let private_root = app.join("private-windows");
        for folder in [app, &root, &private_root] {
            ensure_directory(folder)?;
        }
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("profiles.lock"))?;
        lock.try_lock().map_err(|err| format!("Could not lock Luna profiles. Close any other Luna Interactive Browser instance and try again. {err}"))?;
        let index = match File::open(root.join(INDEX)) {
            Ok(file) => serde_json::from_reader(file.take(1024 * 1024))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut profile = Profile::new(1, default_appearance(1))?;
                profile.is_last_used = true;
                let directory = root.join(&profile.id);
                ensure_directory(&directory)?;
                // Both moves are restart-safe if the process exits before the first index write.
                for (old, new) in [
                    ("InteractiveWebView2", "storage"),
                    ("InteractiveSettings", "preferences"),
                ] {
                    let old = app.join(old);
                    if old.try_exists()? {
                        check_directory(&old)?;
                        fs::rename(&old, directory.join(new))?;
                    }
                }
                let index = Index {
                    profiles: vec![profile],
                    next_number: 2,
                    pending_deletions: Vec::new(),
                };
                preferences::save_json(&root, INDEX, &index)?;
                index
            }
            Err(e) => return Err(e.into()),
        };
        index.validate()?;
        let mut registry = Self {
            root,
            private_root,
            index,
            _lock: lock,
        };
        registry.retry_deletions()?;
        for entry in fs::read_dir(&registry.private_root)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_str().is_some_and(is_private_directory) {
                let _ = remove_directory(&entry.path());
            }
        }
        Ok(registry)
    }

    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.index.profiles.iter().find(|p| p.id == id)
    }

    pub fn last_used(&self) -> &Profile {
        self.index.profiles.iter().find(|p| p.is_last_used).unwrap()
    }

    pub fn fallback(&self, excluded: &str) -> Option<&Profile> {
        self.index
            .profiles
            .iter()
            .find(|profile| profile.id != excluded)
    }

    pub fn view(&self) -> Value {
        json!({
            "profiles": self.index.profiles,
            "suggested": default_appearance(self.index.next_number),
            "colors": COLORS, "icons": ICONS,
            "canAdd": self.index.profiles.len() < MAX_PROFILES
        })
    }

    pub fn directory(&self, id: &str) -> Result<PathBuf> {
        let profile = self.get(id).ok_or("Unknown profile")?;
        let base = self.root.join(&profile.id);
        ensure_directory(&base)?;
        Ok(base)
    }

    pub fn private_directory(&self, serial: u64) -> Result<PathBuf> {
        let id = format!(
            "window-{}-{}-{serial}",
            std::process::id(),
            OffsetDateTime::now_utc().unix_timestamp_nanos()
        );
        let path = self.private_root.join(id);
        fs::create_dir(&path)?;
        Ok(path)
    }

    pub fn create(&mut self, appearance: Appearance) -> Result<Profile> {
        if self.index.profiles.len() >= MAX_PROFILES {
            return Err("Profile limit reached".into());
        }
        let profile = Profile::new(self.index.next_number, appearance)?;
        let mut next = self.index.clone();
        next.next_number = next
            .next_number
            .checked_add(1)
            .ok_or("Profile ID limit reached")?;
        next.profiles.push(profile.clone());
        self.commit(next)?;
        Ok(profile)
    }

    pub fn edit(&mut self, id: &str, appearance: Appearance) -> Result<()> {
        let mut next = self.index.clone();
        let profile = next
            .profiles
            .iter_mut()
            .find(|profile| profile.id == id)
            .ok_or("Unknown profile")?;
        profile.appearance = appearance.validate()?;
        self.commit(next)
    }

    pub fn activate(&mut self, id: &str, touch: bool) -> Result<()> {
        if !touch && self.last_used().id == id {
            return Ok(());
        }
        let mut next = self.index.clone();
        for profile in &mut next.profiles {
            profile.is_last_used = profile.id == id;
            if profile.is_last_used {
                profile.last_active_at = timestamp()?;
            }
        }
        self.commit(next)
    }

    pub fn remove(&mut self, id: &str, fallback: &str) -> Result<()> {
        let mut next = self.index.clone();
        next.profiles.retain(|profile| profile.id != id);
        for profile in &mut next.profiles {
            profile.is_last_used = profile.id == fallback;
            if profile.is_last_used {
                profile.last_active_at = timestamp()?;
            }
        }
        next.pending_deletions.push(id.to_owned());
        self.commit(next)
    }

    pub fn retry_deletions(&mut self) -> Result<bool> {
        let mut next = self.index.clone();
        next.pending_deletions.retain(|id| {
            remove_directory(&self.root.join(id)).is_err()
                || preferences::remove_credentials(id).is_err()
        });
        if next.pending_deletions != self.index.pending_deletions {
            self.commit(next)?;
        }
        Ok(self.index.pending_deletions.is_empty())
    }

    fn commit(&mut self, next: Index) -> Result<()> {
        next.validate()?;
        preferences::save_json(&self.root, INDEX, &next)?;
        self.index = next;
        Ok(())
    }
}

fn default_appearance(number: u64) -> Appearance {
    Appearance {
        name: format!("Person {number}"),
        avatar_color: COLORS[((number - 1) % COLORS.len() as u64) as usize].to_owned(),
        avatar_icon: "initial".into(),
    }
}

fn is_private_directory(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("window-") else {
        return false;
    };
    let parts: Vec<_> = rest.split('-').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

pub fn ensure_directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    check_directory(path)
}

fn check_directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    // Do not use redirected directories as profile storage or migration sources.
    if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
        return Err("Luna profile directory is redirected".into());
    }
    Ok(())
}

pub fn remove_directory(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => {
            check_directory(path)?;
            fs::remove_dir_all(path)?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_legacy_storage_and_reopens_the_last_profile_with_isolated_preferences() -> Result<()>
    {
        let guid = unsafe { windows::Win32::System::Com::CoCreateGuid()? };
        let app = std::env::temp_dir().join(format!("luna-profile-test-{:032x}", guid.to_u128()));
        let old_storage = app.join("InteractiveWebView2");
        let old_settings = app.join("InteractiveSettings");
        fs::create_dir_all(&old_storage)?;
        fs::create_dir(&old_settings)?;
        fs::write(old_storage.join("synthetic-state"), b"site data")?;
        fs::write(
            old_settings.join("settings.json"),
            br#"{"theme":"Dark","private":true}"#,
        )?;
        let mut registry = Registry::open(&app)?;
        assert!(Registry::open(&app).is_err());
        let first = registry.directory("profile_1")?;
        assert!(first.join("storage/synthetic-state").is_file());
        let prefs = preferences::Store::load(first.join("preferences"))?;
        assert_eq!(prefs.values["theme"], "Dark");
        assert!(prefs.values.get("private").is_none());

        let mut appearance = default_appearance(2);
        appearance.name = "Work".into();
        let profile = registry.create(appearance)?;
        let second = registry.directory(&profile.id)?;
        assert!(!second.join("storage/synthetic-state").exists());
        let mut edited = profile.appearance.clone();
        edited.avatar_icon = "star".into();
        registry.edit(&profile.id, edited)?;
        registry.activate(&profile.id, true)?;
        assert!(registry.remove(&profile.id, &profile.id).is_err());
        drop(registry);

        let registry = Registry::open(&app)?;
        assert_eq!(registry.last_used().id, profile.id);
        assert_eq!(registry.last_used().appearance.name, "Work");
        assert_eq!(registry.last_used().appearance.avatar_icon, "star");
        assert_eq!(registry.fallback(&profile.id).unwrap().id, "profile_1");
        drop(registry);
        remove_directory(&app)?;
        Ok(())
    }
}
