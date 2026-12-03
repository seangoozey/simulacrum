use super::{check_regular_file, invalid};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
};

pub(super) fn create_checked(
    path: &Path,
    check: &impl Fn(&File) -> io::Result<()>,
) -> io::Result<File> {
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    check(&file)?;
    Ok(file)
}

pub(super) fn open_existing(
    path: &Path,
    check: &impl Fn(&File) -> io::Result<()>,
) -> io::Result<File> {
    check_regular_file(path)?;
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    check(&file)?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

#[cfg(windows)]
pub(super) fn initialize_job(
    directory: &Path,
    populate: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, path::Component};
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

    match fs::symlink_metadata(directory) {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let absolute = std::path::absolute(directory)?;
    let parent = absolute
        .parent()
        .ok_or_else(|| invalid("job needs an existing parent"))?;
    let name = absolute
        .file_name()
        .ok_or_else(|| invalid("job needs a directory name"))?;
    // Preserve volume GUID paths supplied by the physical disk location guard.
    // Resolve ordinary paths to extended-length syntax for the native rename.
    let parent = match parent.components().next() {
        Some(Component::Prefix(prefix)) if prefix.kind().is_verbatim() => parent.to_path_buf(),
        _ => fs::canonicalize(parent)?,
    };
    let staged = tempfile::Builder::new()
        .prefix(".simulacrum-job-")
        .tempdir_in(&parent)?;
    populate(staged.path())?;

    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err(invalid("job path contains an embedded NUL"));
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
    if fs::symlink_metadata(directory).is_ok() {
        // A concurrent creator won. The ordinary open path verifies its job
        // identity and locks the files before doing further work.
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg(not(windows))]
pub(super) fn initialize_job(
    directory: &Path,
    populate: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    match fs::create_dir(directory) {
        Ok(()) => populate(directory),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}
