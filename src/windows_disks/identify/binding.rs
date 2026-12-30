//! USB NVMe recovery keys use the controller and its single exposed namespace.
//! Bridge descriptors are checked for races but never become job keys.
use super::*;
use crate::windows_disks::notifications::DiskRemoval;
use std::{os::windows::io::FromRawHandle, sync::atomic::Ordering};
use windows_sys::Win32::{
    Foundation::DuplicateHandle,
    Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_GENERIC_READ},
    System::Threading::GetCurrentProcess,
};

fn evidence(disk: &Disk, controller: Vec<u8>, ns: &[u8]) -> io::Result<(String, [u8; 32])> {
    // NN is the maximum NSID. These bridges can only address NSID 1.
    if u32_at(&controller, 516)? != 1 || ns.len() != 4096 {
        return Err(invalid("expected one NVMe namespace at NSID 1"));
    }
    let (model, serial) = fields(controller, false)?;
    let blocks = u64::from_le_bytes(ns[..8].try_into().unwrap());
    let capacity = u64::from_le_bytes(ns[8..16].try_into().unwrap());
    let format = usize::from(ns[26] & 15);
    let lbaf = 128 + format * 4;
    if ns[26] & 0xf0 != 0
        || format > usize::from(ns[25])
        || ns[lbaf..lbaf + 2] != [0, 0]
        || ns[lbaf + 2] != disk.sector_bytes.trailing_zeros() as u8
        || capacity == 0
        || capacity > blocks
        || blocks.checked_mul(u64::from(disk.sector_bytes)) != Some(disk.bytes)
    {
        return Err(invalid(
            "NVMe namespace format or size differs from Windows",
        ));
    }
    let mut hash = Sha256::new();
    hash.update(b"Simulacrum NVMe source v1");
    hash.update(model.as_bytes());
    hash.update([0]);
    hash.update(serial.as_bytes());
    hash.update([0]);
    hash.update(1u32.to_le_bytes());
    hash.update(&ns[104..128]); // NGUID and EUI-64, including explicit zero fields
    hash.update(disk.bytes.to_le_bytes());
    hash.update(disk.sector_bytes.to_le_bytes());
    Ok((model, hash.finalize().into()))
}

fn read_handle(file: &File) -> io::Result<File> {
    let mut handle = ptr::null_mut();
    // SAFETY: both process pseudo-handles refer to this process. The original
    // stays live and the new handle is exclusively owned by the returned File.
    unsafe {
        let process = GetCurrentProcess();
        if DuplicateHandle(
            process,
            file.as_raw_handle(),
            process,
            &mut handle,
            FILE_GENERIC_READ,
            0,
            0,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle))
    }
}

fn inspect(path: &Path, disk: &mut Disk) -> io::Result<(File, DiskRemoval)> {
    let method = bridge(path)?.ok_or_else(|| invalid("USB bridge changed"))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_NO_BUFFERING)
        .open(path)
        .map_err(|e| {
            if e.kind() == io::ErrorKind::PermissionDenied {
                io::Error::new(
                    e.kind(),
                    "USB NVMe identification requires administrator access",
                )
            } else {
                e
            }
        })?;
    // Reduce access on the very same file object. Never reopen by disk number.
    let reader = read_handle(&file)?;
    let removal = DiskRemoval::register(&reader)?;
    let check = || -> io::Result<()> {
        let now = probe(&reader)?;
        if removal.signal().load(Ordering::Acquire)
            || now.number != disk.number
            || now.bus_type != 7
            || now.bytes != disk.bytes
            || now.sector_bytes != disk.sector_bytes
            || now.model != disk.model
            || now.serial_digest != disk.serial_digest
            || bridge(path)? != Some(method)
        {
            return Err(invalid("USB source changed during identification"));
        }
        Ok(())
    };
    check()?;
    let controller = nvme_page(&file, method, false)?;
    check()?;
    let ns = nvme_page(&file, method, true)?;
    check()?;
    let (model, key) = evidence(disk, controller, &ns)?;
    disk.model = Some(model);
    disk.fingerprint = Some(key);
    Ok((reader, removal))
}

type Scan = (Inventory, Option<WindowsDiskSource>);

fn scan(selected: Option<(u32, [u8; 32])>, timeout: Duration) -> io::Result<Scan> {
    let deadline = Instant::now() + timeout;
    Worker::new("USB NVMe source check", timeout, move |()| {
        let _guard = PROBE
            .try_lock()
            .map_err(|_| invalid("another identification is pending"))?;
        let paths = interface_paths()?;
        if paths.len() > 128 {
            return Err(invalid("too many disk interfaces"));
        }
        let mut disks = Vec::new();
        let mut opened = None;
        for path in &paths {
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut disk = probe_path(path)?;
            if disk.needs_usb_nvme {
                let handles = inspect(path, &mut disk)
                    .map_err(|e| io::Error::new(e.kind(), format!("Disk {}: {e}", disk.number)))?;
                if selected.is_some_and(|(number, _)| number == disk.number) {
                    opened = Some(handles);
                }
            }
            disks.push(disk);
        }
        if interface_paths()? != paths {
            return Err(invalid("device list changed during USB check"));
        }
        disks.sort_unstable_by_key(|d| d.number);
        if disks
            .windows(2)
            .any(|pair| pair[0].number == pair[1].number)
        {
            return Err(invalid("ambiguous disk number"));
        }
        flag_duplicate_identities(&mut disks);
        if disks
            .iter()
            .any(|d| d.needs_usb_nvme && d.fingerprint.is_none())
        {
            return Err(invalid(
                "Duplicate USB NVMe identities. Disconnect the duplicate before checking again.",
            ));
        }
        let source = if let Some((number, key)) = selected {
            let disk = matching(&disks, number, key)?;
            let (device, removal) = opened.ok_or_else(|| invalid("USB source missing"))?;
            if removal.signal().load(Ordering::Acquire) {
                return Err(io::ErrorKind::NotConnected.into());
            }
            Some(WindowsDiskSource::from_verified_usb(
                device,
                removal,
                disk.clone(),
            )?)
        } else {
            None
        };
        Ok((
            Inventory {
                disks,
                unavailable: Vec::new(),
            },
            source,
        ))
    })?
    .call(())?
}

fn matching(disks: &[Disk], number: u32, key: [u8; 32]) -> io::Result<&Disk> {
    disks
        .iter()
        .find(|d| d.number == number && d.needs_usb_nvme && d.fingerprint == Some(key))
        .ok_or_else(|| {
            invalid(
                "USB NVMe source missing, replaced or ambiguous. Check the original fingerprint.",
            )
        })
}

/// Operator requested identification of NVMe media on all supported USB bridges.
pub fn usb_nvme_inventory() -> io::Result<Inventory> {
    Ok(scan(None, Duration::from_secs(20))?.0)
}

pub(in crate::windows_disks) fn open_usb_nvme(
    number: u32,
    key: [u8; 32],
) -> io::Result<WindowsDiskSource> {
    scan(Some((number, key)), Duration::from_secs(20))?
        .1
        .ok_or_else(|| invalid("USB NVMe source missing"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Disk, Vec<u8>, Vec<u8>) {
        let d = Disk {
            number: 3,
            bytes: 4096,
            sector_bytes: 512,
            bus_type: 7,
            model: Some("Bridge".into()),
            fingerprint: None,
            serial_digest: None,
            needs_usb_nvme: true,
        };
        let mut c = vec![0; 4096];
        c[0] = 1;
        c[4..64].fill(b' ');
        c[4..9].copy_from_slice(b"TEST1");
        c[24..29].copy_from_slice(b"Bench");
        c[516] = 1;
        let mut ns = vec![0; 4096];
        ns[0] = 8;
        ns[8] = 8;
        ns[130] = 9;
        (d, c, ns)
    }

    #[test]
    fn reconnect_ignores_bridge_and_number_but_rejects_replacement_and_duplicates() {
        let (mut d, mut c, ns) = fixture();
        let key = evidence(&d, c.clone(), &ns).unwrap().1;
        d.number = 8;
        d.model = Some("Different bridge".into());
        d.serial_digest = Some([2; 32]);
        d.fingerprint = Some(evidence(&d, c.clone(), &ns).unwrap().1);
        assert!(matching(std::slice::from_ref(&d), 8, key).is_ok());
        assert!(matching(std::slice::from_ref(&d), 3, key).is_err());
        let mut other = d.clone();
        other.number = 3;
        let mut disks = [d.clone(), other];
        flag_duplicate_identities(&mut disks);
        assert!(matching(&disks, 8, key).is_err());
        c[8] = b'2';
        d.fingerprint = Some(evidence(&d, c, &ns).unwrap().1);
        assert!(matching(&[d], 8, key).is_err());
    }

    #[test]
    fn rejects_inconsistent_geometry_namespace_and_serial() {
        let (d, mut c, mut ns) = fixture();
        let key = evidence(&d, c.clone(), &ns).unwrap().1;
        for (index, value) in [(0, 9), (8, 0), (26, 1), (128, 8), (130, 12)] {
            let mut bad = ns.clone();
            bad[index] = value;
            assert!(evidence(&d, c.clone(), &bad).is_err());
        }
        ns[104] = 1;
        assert_ne!(key, evidence(&d, c.clone(), &ns).unwrap().1);
        assert!(evidence(&d, c.clone(), &ns[..1024]).is_err());
        c[516] = 2;
        assert!(evidence(&d, c.clone(), &ns).is_err());
        c[516] = 1;
        c[4..24].fill(b'0');
        assert!(evidence(&d, c, &ns).is_err());
    }

    #[test]
    fn namespace_commands_only_identify_nsid_one() {
        let h = size_of::<SCSI_PASS_THROUGH>() + 32;
        let p = packet(Step::SubmitNamespace);
        let mut expected = [0; 512];
        expected[..4].copy_from_slice(b"NVME");
        expected[8] = 6;
        expected[12] = 1;
        assert_eq!(&p[h..], expected);
        let r = packet(Step::RealtekNamespace);
        assert_eq!(r[offset_of!(SCSI_PASS_THROUGH, DataIn)], 1);
        assert_eq!(
            &r[offset_of!(SCSI_PASS_THROUGH, Cdb)..][..5],
            &[0xe4, 0, 16, 6, 0]
        );
    }
}
