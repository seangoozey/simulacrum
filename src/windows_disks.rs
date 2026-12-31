//! Read-only inventory using Configuration Manager and storage metadata.

mod discovery;
mod identify;
pub use discovery::{discover, discovery_worker};
pub use identify::{identify_disk, usb_nvme_inventory};
mod location;
mod notifications;
mod source;
mod target;
pub use location::RecoveryLocation;
pub(crate) use location::backing_disk;
pub use notifications::{DiskEvent, DiskEvents};
pub use source::WindowsDiskSource;
pub use target::WindowsDiskTarget;

use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    mem::{offset_of, size_of},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::{
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
        CM_Get_Device_Interface_ListW, CR_BUFFER_SMALL, CR_SUCCESS,
    },
    Storage::FileSystem::{FILE_DEVICE_DISK, FILE_SHARE_READ, FILE_SHARE_WRITE},
    System::{
        IO::DeviceIoControl,
        Ioctl::{
            DISK_GEOMETRY, DISK_GEOMETRY_EX, GUID_DEVINTERFACE_DISK,
            IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_GET_DEVICE_NUMBER,
            IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
            STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
        },
    },
};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Disk {
    pub number: u32,
    pub bytes: u64,
    pub sector_bytes: u32,
    pub bus_type: u32,
    pub model: Option<String>,
    pub fingerprint: Option<[u8; 32]>,
    /// On these bridges descriptor evidence is never usable by itself.
    pub needs_usb_nvme: bool,
    // Used only to compare descriptor and controller evidence. Never a job key.
    #[serde(skip)]
    serial_digest: Option<[u8; 32]>,
}

#[derive(Debug)]
pub struct Inventory {
    pub disks: Vec<Disk>,
    pub unavailable: Vec<io::Error>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn interface_paths() -> io::Result<Vec<PathBuf>> {
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    for _ in 0..5 {
        let mut size = 0;
        // SAFETY: GUID and output count are live, and null selects all instances.
        let status = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut size,
                &GUID_DEVINTERFACE_DISK,
                ptr::null(),
                flags,
            )
        };
        if status != CR_SUCCESS {
            return Err(io::Error::other(format!(
                "disk interface list size failed ({status:#x})"
            )));
        }
        if !(1..=1_048_576).contains(&size) {
            return Err(invalid("invalid disk interface list size"));
        }
        let mut buffer = vec![0u16; size as usize];
        // SAFETY: buffer has space for the given count of UTF-16 code units.
        let status = unsafe {
            CM_Get_Device_Interface_ListW(
                &GUID_DEVINTERFACE_DISK,
                ptr::null(),
                buffer.as_mut_ptr(),
                size,
                flags,
            )
        };
        match status {
            CR_BUFFER_SMALL => continue,
            CR_SUCCESS => {
                let mut paths: Vec<_> = buffer
                    .split(|&unit| unit == 0)
                    .take_while(|path| !path.is_empty())
                    .map(|path| PathBuf::from(OsString::from_wide(path)))
                    .collect();
                paths.sort_unstable();
                paths.dedup();
                return Ok(paths);
            }
            _ => {
                return Err(io::Error::other(format!(
                    "disk interface list failed ({status:#x})"
                )));
            }
        }
    }
    Err(io::Error::other("disk interface list changed repeatedly"))
}

pub fn inventory() -> io::Result<Inventory> {
    let paths = interface_paths()?;
    if paths.len() > 128 {
        return Err(io::Error::other(
            "too many disk interfaces for one inventory",
        ));
    }
    let (send, receive) = mpsc::channel();
    let count = paths.len();
    let deadline = Instant::now() + Duration::from_secs(4);
    for path in paths {
        let send = send.clone();
        thread::Builder::new()
            .name("disk-metadata".into())
            .spawn(move || {
                let _ = send.send(probe_path(&path));
            })?;
    }
    drop(send);
    let mut result = Inventory {
        disks: Vec::new(),
        unavailable: Vec::new(),
    };
    for _ in 0..count {
        match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(disk)) => result.disks.push(disk),
            Ok(Err(error)) => result.unavailable.push(error),
            Err(_) => result.unavailable.push(io::Error::new(
                io::ErrorKind::TimedOut,
                "a disk interface did not return metadata",
            )),
        }
    }
    result.disks.sort_unstable_by_key(|disk| disk.number);
    flag_duplicate_identities(&mut result.disks);
    Ok(result)
}

fn flag_duplicate_identities(disks: &mut [Disk]) {
    let mut fingerprints = HashMap::new();
    for disk in disks.iter() {
        if let Some(id) = disk.fingerprint {
            *fingerprints.entry(id).or_insert(0) += 1;
        }
    }
    for disk in disks {
        if disk.fingerprint.is_some_and(|id| fingerprints[&id] > 1) {
            disk.fingerprint = None;
        }
    }
}

fn probe_path(path: &Path) -> io::Result<Disk> {
    let device = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)?;
    let mut disk = probe(&device)?;
    if disk.bus_type == 7 && identify::needs_check(path)? {
        disk.needs_usb_nvme = true;
        disk.fingerprint = None;
    }
    Ok(disk)
}

pub(crate) fn control(
    device: &File,
    code: u32,
    input: &[u8],
    output: &mut [u8],
) -> io::Result<usize> {
    let input_ptr = if input.is_empty() {
        ptr::null()
    } else {
        input.as_ptr().cast()
    };
    let output_ptr = if output.is_empty() {
        ptr::null_mut()
    } else {
        output.as_mut_ptr().cast()
    };
    let mut returned = 0u32;
    // SAFETY: live synchronous device handle, bounded input/output buffers, and
    // a live byte count. The call completes before the buffers can be dropped.
    if unsafe {
        DeviceIoControl(
            device.as_raw_handle(),
            code,
            input_ptr,
            input.len() as u32,
            output_ptr,
            output.len() as u32,
            &mut returned,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if returned as usize > output.len() {
        return Err(invalid("invalid I/O control response length"));
    }
    Ok(returned as usize)
}

fn u32_at(bytes: &[u8], offset: usize) -> io::Result<u32> {
    let value = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| invalid("short disk metadata"))?;
    Ok(u32::from_le_bytes(
        value.try_into().expect("four-byte field"),
    ))
}

fn probe(device: &File) -> io::Result<Disk> {
    let mut number = [0; size_of::<STORAGE_DEVICE_NUMBER>()];
    let count = control(device, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut number)?;
    let number = &number[..count];
    if u32_at(number, offset_of!(STORAGE_DEVICE_NUMBER, DeviceType))? != FILE_DEVICE_DISK {
        return Err(invalid("device interface is not a disk"));
    }
    let number = u32_at(number, offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber))?;
    if number == u32::MAX {
        return Err(invalid("device has no physical disk number"));
    }
    let mut geometry = [0; 1024];
    let count = control(device, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut geometry)?;
    let geometry = &geometry[..count];
    let position = offset_of!(DISK_GEOMETRY_EX, DiskSize);
    let bytes = geometry
        .get(position..position + 8)
        .ok_or_else(|| invalid("short disk geometry"))?;
    let bytes = i64::from_le_bytes(bytes.try_into().expect("eight-byte geometry field"));
    let sector_bytes = u32_at(geometry, offset_of!(DISK_GEOMETRY, BytesPerSector))?;
    if bytes <= 0
        || !(512..=65536).contains(&sector_bytes)
        || !sector_bytes.is_power_of_two()
        || !(bytes as u64).is_multiple_of(u64::from(sector_bytes))
    {
        return Err(invalid("invalid disk geometry"));
    }
    let mut properties = [0; size_of::<STORAGE_PROPERTY_QUERY>()];
    properties[..4].copy_from_slice(&StorageDeviceProperty.to_le_bytes());
    properties[4..8].copy_from_slice(&PropertyStandardQuery.to_le_bytes());
    let mut descriptor = [0; 4096];
    let count = control(
        device,
        IOCTL_STORAGE_QUERY_PROPERTY,
        &properties,
        &mut descriptor,
    )?;
    parse_descriptor(number, bytes as u64, sector_bytes, &descriptor[..count])
}

fn parse_descriptor(
    number: u32,
    bytes: u64,
    sector_bytes: u32,
    descriptor: &[u8],
) -> io::Result<Disk> {
    let limit = u32_at(descriptor, offset_of!(STORAGE_DEVICE_DESCRIPTOR, Size))? as usize;
    let descriptor = descriptor
        .get(..limit)
        .ok_or_else(|| invalid("truncated storage descriptor"))?;
    let bus_type = u32_at(descriptor, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType))?;
    let string_at = |field| -> Option<&[u8]> {
        let offset = u32_at(descriptor, field).ok()? as usize;
        if offset < offset_of!(STORAGE_DEVICE_DESCRIPTOR, RawDeviceProperties) {
            return None;
        }
        let data = descriptor.get(offset..)?;
        let text = data
            .get(..data.iter().position(|&byte| byte == 0)?)?
            .trim_ascii();
        (!text.is_empty()).then_some(text)
    };
    let vendor = string_at(offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset));
    let model = string_at(offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset));
    let serial = string_at(offset_of!(STORAGE_DEVICE_DESCRIPTOR, SerialNumberOffset))
        .filter(|s| s.iter().any(|b| b.is_ascii_alphanumeric() && *b != b'0'));
    let fingerprint = model.zip(serial).map(|(model, serial)| {
        let mut hash = Sha256::new();
        hash.update(b"Simulacrum Windows storage descriptor v1");
        hash.update(bus_type.to_le_bytes());
        hash.update(bytes.to_le_bytes());
        hash.update(sector_bytes.to_le_bytes());
        for field in [vendor.unwrap_or_default(), model, serial] {
            hash.update((field.len() as u32).to_le_bytes());
            hash.update(field);
        }
        hash.finalize().into()
    });
    Ok(Disk {
        number,
        bytes,
        sector_bytes,
        bus_type,
        model: model.map(|value| String::from_utf8_lossy(value).into_owned()),
        serial_digest: serial.map(|s| Sha256::digest(s).into()),
        fingerprint,
        needs_usb_nvme: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor(serial: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; size_of::<STORAGE_DEVICE_DESCRIPTOR>()];
        for (field, text) in [
            (
                offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset),
                b"Bench disk".as_slice(),
            ),
            (
                offset_of!(STORAGE_DEVICE_DESCRIPTOR, SerialNumberOffset),
                serial,
            ),
        ] {
            let offset = bytes.len() as u32;
            bytes[field..field + 4].copy_from_slice(&offset.to_le_bytes());
            bytes.extend_from_slice(text);
            bytes.push(0);
        }
        let size = bytes.len() as u32;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn fingerprints_ignore_disk_number_but_reject_identical_visible_devices() {
        let descriptor = descriptor(b"DISK-123");
        let first = parse_descriptor(1, 4096, 512, &descriptor).unwrap();
        let second = parse_descriptor(8, 4096, 512, &descriptor).unwrap();
        assert!(first.fingerprint.is_some());
        assert_eq!(first.fingerprint, second.fingerprint);
        assert_ne!(
            first.fingerprint,
            parse_descriptor(1, 8192, 512, &descriptor)
                .unwrap()
                .fingerprint
        );
        let mut snapshot = [first, second];
        flag_duplicate_identities(&mut snapshot);
        assert!(snapshot.iter().all(|disk| disk.fingerprint.is_none()));
    }

    #[test]
    fn malformed_and_missing_serials_do_not_supply_an_identity() {
        let mut descriptor = descriptor(b"000");
        assert!(
            parse_descriptor(1, 4096, 512, &descriptor)
                .unwrap()
                .fingerprint
                .is_none()
        );
        descriptor.pop();
        assert!(parse_descriptor(1, 4096, 512, &descriptor).is_err());
    }
}
