use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    time::SystemTime,
};

const HEADER: &[u8] = b"SIMULACRUM-RECENT-JOB-1\n";
const MAX_PATH_BYTES: usize = 65_534;
pub(super) const VISIBLE_JOBS: usize = 8;

#[derive(Clone)]
pub(super) struct History(PathBuf);

impl History {
    pub(super) fn local() -> Option<Self> {
        let root = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        root.is_absolute()
            .then(|| Self(root.join("Simulacrum/recent-jobs")))
    }

    pub(super) fn remember(&self, directory: &Path) -> io::Result<PathBuf> {
        let path = std::path::absolute(directory)?;
        let data: Vec<_> = path
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect();
        if data.len() > MAX_PATH_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "recovery job path is too long",
            ));
        }
        fs::create_dir_all(&self.0)?;
        let mut staged = tempfile::NamedTempFile::new_in(&self.0)?;
        staged.write_all(HEADER)?;
        staged.write_all(&data)?;
        staged.as_file().sync_all()?;
        staged.persist(self.0.join(record_name(&data)))?;
        Ok(path)
    }

    pub(super) fn load(&self) -> io::Result<Vec<PathBuf>> {
        let entries = match fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut records = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name
                .to_str()
                .is_none_or(|name| name.len() != 68 || !name.ends_with(".job"))
            {
                continue;
            }
            if let Ok(metadata) = fs::symlink_metadata(entry.path())
                && metadata.file_type().is_file()
                && metadata.len() <= (HEADER.len() + MAX_PATH_BYTES) as u64
            {
                records.push((
                    metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    name,
                    entry.path(),
                ));
            }
        }
        records.sort_unstable_by(|left, right| (right.0, &right.1).cmp(&(left.0, &left.1)));
        Ok(records
            .into_iter()
            .filter_map(|(_, name, file)| read_record(&file, name))
            .take(VISIBLE_JOBS)
            .collect())
    }
}

fn record_name(data: &[u8]) -> String {
    format!("{:x}.job", Sha256::digest(data))
}

fn read_record(file: &Path, name: OsString) -> Option<PathBuf> {
    let limit = (HEADER.len() + MAX_PATH_BYTES + 1) as u64;
    let mut record = Vec::new();
    File::open(file)
        .ok()?
        .take(limit)
        .read_to_end(&mut record)
        .ok()?;
    let data = record.strip_prefix(HEADER)?;
    if data.len() > MAX_PATH_BYTES || name != record_name(data).as_str() {
        return None;
    }
    let (units, trailing) = data.as_chunks::<2>();
    if !trailing.is_empty() {
        return None;
    }
    let wide: Vec<_> = units.iter().copied().map(u16::from_le_bytes).collect();
    if wide.contains(&0) {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&wide));
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_absent_jobs_and_ignores_torn_cache_entries() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("recent");
        let history = History(folder.clone());
        assert!(history.load().unwrap().is_empty());
        let first = root.path().join("néw job");
        assert_eq!(history.remember(&first).unwrap(), first);
        history.remember(&first).unwrap();
        let broken = folder.join(format!("{}.job", "0".repeat(64)));
        fs::write(&broken, HEADER).unwrap();
        fs::write(folder.join(".tmp-unpublished"), HEADER).unwrap();
        let reopened = History(folder);
        assert_eq!(reopened.load().unwrap(), [first]);
    }
}
