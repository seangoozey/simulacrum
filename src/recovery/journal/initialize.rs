use super::{super::staging::publish_new_directory, check_regular_file};
use std::{
    fs::{File, OpenOptions},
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

pub(super) fn initialize_job(
    directory: &Path,
    populate: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    match publish_new_directory(directory, ".simulacrum-job-", populate) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}
