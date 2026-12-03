use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub(super) struct Preferences {
    pub(super) recovery_limit: bool,
    pub(super) recovery_seconds: u64,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            recovery_limit: false,
            recovery_seconds: 300,
        }
    }
}

impl Preferences {
    fn path() -> io::Result<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .map(|path| path.join("Simulacrum/desktop-settings.txt"))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Windows user settings folder is unavailable",
                )
            })
    }

    pub(super) fn load() -> io::Result<Self> {
        Self::load_from(&Self::path()?)
    }

    fn load_from(file: &Path) -> io::Result<Self> {
        let data = match fs::read_to_string(file) {
            Ok(data) => data,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut fields = data.split_ascii_whitespace();
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "The desktop settings file is invalid",
            )
        };
        if fields.next() != Some("1") {
            return Err(invalid());
        }
        let recovery_limit = match fields.next() {
            Some("on") => true,
            Some("off") => false,
            _ => return Err(invalid()),
        };
        let recovery_seconds = fields
            .next()
            .and_then(|value| value.parse().ok())
            .filter(|value| (1..=86_400).contains(value))
            .ok_or_else(invalid)?;
        if fields.next().is_some() {
            return Err(invalid());
        }
        Ok(Self {
            recovery_limit,
            recovery_seconds,
        })
    }

    pub(super) fn save(self) -> io::Result<()> {
        self.save_to(&Self::path()?)
    }

    fn save_to(self, file: &Path) -> io::Result<()> {
        let parent = file
            .parent()
            .ok_or_else(|| io::Error::other("Missing settings folder"))?;
        fs::create_dir_all(parent)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        writeln!(
            staged,
            "1 {} {}",
            if self.recovery_limit { "on" } else { "off" },
            self.recovery_seconds
        )?;
        staged.as_file().sync_all()?;
        staged.persist(file).map_err(|error| error.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_recovery_defaults_can_be_read_and_replaced() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("settings.txt");
        let initial = Preferences::load_from(&file).unwrap();
        assert!(!initial.recovery_limit);
        let changed = Preferences {
            recovery_limit: true,
            recovery_seconds: 45,
        };
        changed.save_to(&file).unwrap();
        let saved = Preferences::load_from(&file).unwrap();
        assert!(saved.recovery_limit);
        assert_eq!(saved.recovery_seconds, 45);
        initial.save_to(&file).unwrap();
        assert!(!Preferences::load_from(&file).unwrap().recovery_limit);
    }
}
