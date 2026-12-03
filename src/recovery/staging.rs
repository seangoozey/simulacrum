use std::{fs, io, path::Path};

#[cfg(windows)]
pub(super) fn publish_new_directory(
    destination: &Path,
    prefix: &str,
    populate: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, path::Component};
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

    let occupied = || {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination directory already exists",
        )
    };
    match fs::symlink_metadata(destination) {
        Ok(_) => return Err(occupied()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let invalid_path = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "destination needs a directory name and existing parent",
        )
    };
    let absolute = std::path::absolute(destination)?;
    let parent = absolute.parent().ok_or_else(invalid_path)?;
    let name = absolute.file_name().ok_or_else(invalid_path)?;
    // Preserve volume GUID paths supplied by the physical disk location guard.
    // Resolve ordinary paths to extended-length syntax for the native rename.
    let parent = match parent.components().next() {
        Some(Component::Prefix(prefix)) if prefix.kind().is_verbatim() => parent.to_path_buf(),
        _ => fs::canonicalize(parent)?,
    };
    let staged = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&parent)?;
    populate(staged.path())?;

    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "destination path contains an embedded NUL",
            ));
        }
        name.push(0);
        Ok(name)
    };
    let from = wide(staged.path())?;
    let to = wide(&parent.join(name))?;
    // SAFETY: both paths are NUL-terminated and live for the call. The move
    // stays on the same volume and does not replace an existing directory.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
        let _ = staged.keep();
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if fs::symlink_metadata(destination).is_ok() {
        Err(occupied())
    } else {
        Err(error)
    }
}

#[cfg(not(windows))]
pub(super) fn publish_new_directory(
    destination: &Path,
    _prefix: &str,
    populate: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    fs::create_dir(destination)?;
    populate(destination)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn failed_export_keeps_the_destination_available() {
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("archive");
        assert!(
            publish_new_directory(&archive, ".archive-", |staged| {
                fs::write(staged.join("recovery.tsv"), b"report")?;
                Err(io::Error::other("simulated image conversion failure"))
            })
            .is_err()
        );
        assert!(!archive.exists());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        publish_new_directory(&archive, ".archive-", |staged| {
            fs::write(staged.join("recovery.tsv"), b"report")?;
            fs::write(staged.join("disk.raw"), b"verified")
        })
        .unwrap();
        assert_eq!(fs::read(archive.join("disk.raw")).unwrap(), b"verified");
    }

    #[test]
    fn staging_preserves_a_concurrently_created_destination() {
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("archive");
        let error = publish_new_directory(&archive, ".archive-", |staged| {
            fs::write(staged.join("disk.raw"), b"verified")?;
            fs::create_dir(&archive)?;
            fs::write(archive.join("original"), b"keep")
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(archive.join("original")).unwrap(), b"keep");
        assert!(!archive.join("disk.raw").exists());
    }
}
