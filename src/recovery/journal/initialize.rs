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

pub(super) fn initialize_output(output: &File, size: u64) -> io::Result<()> {
    #[cfg(windows)]
    {
        use crate::windows_disks::control;
        use windows_sys::Win32::{
            Foundation::{ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED},
            System::Ioctl::FSCTL_SET_SPARSE,
        };

        if let Err(error) = control(output, FSCTL_SET_SPARSE, &[], &mut [])
            && !matches!(
                error.raw_os_error().map(|code| code as u32),
                Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED)
            )
        {
            return Err(error);
        }
    }
    output.set_len(size)?;
    output.sync_all()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        io::{Read, Seek, SeekFrom},
        os::windows::{fs::MetadataExt, io::AsRawHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_ATTRIBUTE_SPARSE_FILE, GetVolumeInformationByHandleW},
        System::SystemServices::FILE_SUPPORTS_SPARSE_FILES,
    };

    #[test]
    fn new_working_output_is_sparse_where_supported_and_reads_as_zero() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("work.raw");
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        initialize_output(&file, 64 * 1024 * 1024).unwrap();
        let mut flags = 0;
        // SAFETY: the handle and flags output are live. Other outputs are optional.
        assert_ne!(
            unsafe {
                GetVolumeInformationByHandleW(
                    file.as_raw_handle(),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut flags,
                    ptr::null_mut(),
                    0,
                )
            },
            0
        );
        if flags & FILE_SUPPORTS_SPARSE_FILES != 0 {
            assert_ne!(
                file.metadata().unwrap().file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE,
                0
            );
        }
        file.seek(SeekFrom::End(-512)).unwrap();
        let mut bytes = [0xA5; 512];
        file.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, [0; 512]);
    }
}
