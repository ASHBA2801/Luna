//! The fixture profile serializes only preferences and explicit bookmarks.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;

use url::Url;

use crate::fixture_browser::{MAX_ADDRESS, address};

const FORMAT: &str = "luna-fixture-ui 1";
const MAX_BOOKMARKS: usize = 100;
const MAX_TITLE: usize = 512;
const MAX_BYTES: usize = (MAX_ADDRESS + MAX_TITLE + 2) * MAX_BOOKMARKS + 128;

#[derive(Clone)]
pub struct Bookmark {
    pub url: Url,
    pub title: String,
}

#[derive(Default)]
pub struct Preferences {
    pub large_text: bool,
    pub bookmarks: Vec<Bookmark>,
}

impl Preferences {
    pub fn add_bookmark(&mut self, bookmark: Bookmark) -> io::Result<()> {
        if self.bookmarks.iter().any(|saved| saved.url == bookmark.url) {
            return Ok(());
        }
        if self.bookmarks.len() == MAX_BOOKMARKS {
            return Err(io::Error::other("Bookmark limit reached"));
        }
        if bookmark.title.len() > MAX_TITLE || bookmark.title.chars().any(char::is_control) {
            return Err(invalid());
        }
        self.bookmarks.push(bookmark);
        Ok(())
    }
}

pub struct Profile {
    directory: PathBuf,
}

impl Profile {
    pub fn new(path: Option<PathBuf>) -> io::Result<Self> {
        let directory = match path {
            Some(path) => path,
            None => PathBuf::from(
                std::env::var_os("LOCALAPPDATA")
                    .ok_or_else(|| io::Error::other("Local AppData is unavailable"))?,
            )
            .join("Luna")
            .join("FixtureUi"),
        };
        let profile = Self { directory };
        let pending = profile.directory.join("preferences.pending");
        if pending.exists()
            && let Ok(_lock) = profile.write_lock()
        {
            let _ = fs::remove_file(pending);
        }
        Ok(profile)
    }

    pub fn load(&self) -> io::Result<Preferences> {
        let file = match File::open(self.directory.join("preferences.txt")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Preferences::default());
            }
            Err(error) => return Err(error),
        };
        let mut content = String::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut content)?;
        if content.len() > MAX_BYTES {
            return Err(invalid());
        }
        let mut lines = content.lines();
        if lines.next() != Some(FORMAT) {
            return Err(invalid());
        }
        let large_text = match lines.next() {
            Some("large-text=on") => true,
            Some("large-text=off") => false,
            _ => return Err(invalid()),
        };
        let mut preferences = Preferences {
            large_text,
            bookmarks: Vec::new(),
        };
        for line in lines {
            let (url, title) = line.split_once('\t').ok_or_else(invalid)?;
            let url = address(url)
                .filter(|parsed| parsed.as_str() == url)
                .ok_or_else(invalid)?;
            preferences.add_bookmark(Bookmark {
                url,
                title: title.into(),
            })?;
        }
        Ok(preferences)
    }

    pub fn update(
        &self,
        change: impl FnOnce(&mut Preferences) -> io::Result<()>,
    ) -> io::Result<Preferences> {
        fs::create_dir_all(&self.directory)?;
        let _lock = self.write_lock()?;
        let mut preferences = self.load()?;
        change(&mut preferences)?;
        let pending = self.directory.join("preferences.pending");
        let result = (|| {
            match fs::remove_file(&pending) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error),
            }
            let mut output = File::create_new(&pending)?;
            writeln!(output, "{FORMAT}")?;
            writeln!(
                output,
                "large-text={}",
                if preferences.large_text { "on" } else { "off" }
            )?;
            for bookmark in &preferences.bookmarks {
                writeln!(output, "{}\t{}", bookmark.url, bookmark.title)?;
            }
            output.sync_all()?;
            drop(output);
            fs::rename(&pending, self.directory.join("preferences.txt"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(pending);
        }
        result?;
        Ok(preferences)
    }

    fn write_lock(&self) -> io::Result<File> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.directory.join("preferences.lock"))?;
        lock.try_lock().map_err(io::Error::other)?;
        Ok(lock)
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid Luna fixture preferences",
    )
}
