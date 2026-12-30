//! Explicit controller diagnostics. Never substitute this evidence for a job identity.
use super::*;
use crate::deadline::Worker;
use std::os::windows::ffi::OsStrExt;
use windows_sys::Win32::{
    Devices::{
        DeviceAndDriverInstallation::{
            CM_Get_Device_IDW, CM_Get_Device_Interface_PropertyW, CM_Get_Parent, CM_Locate_DevNodeW,
        },
        Properties::{DEVPKEY_Device_InstanceId, DEVPROP_TYPE_STRING},
    },
    Storage::IscsiDisc::{
        IOCTL_SCSI_PASS_THROUGH, SCSI_IOCTL_DATA_IN, SCSI_IOCTL_DATA_OUT, SCSI_PASS_THROUGH,
    },
    System::Ioctl::{
        NVMeDataTypeIdentify, ProtocolTypeNvme, STORAGE_PROTOCOL_SPECIFIC_DATA,
        StorageAdapterProtocolSpecificProperty,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Method {
    Native,
    Realtek,
    Jmicron,
    Sat,
}

fn allowed(method: Method, parent: &str) -> bool {
    let mut parts = parent.split('\\');
    if parts.next() != Some("USB") {
        return false;
    }
    let product = parts.next().unwrap_or_default();
    matches!(
        (method, product),
        (Method::Realtek, "VID_0BDA&PID_9210")
            | (Method::Jmicron | Method::Sat, "VID_152D&PID_0562")
    )
}

fn bridge(path: &Path) -> io::Result<Option<Method>> {
    let id = usb_parent(path)?;
    Ok([Method::Realtek, Method::Jmicron]
        .into_iter()
        .find(|&m| allowed(m, &id)))
}

pub(super) fn needs_check(path: &Path) -> io::Result<bool> {
    Ok(bridge(path)?.is_some())
}

fn usb_parent(path: &Path) -> io::Result<String> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut buf = [0u16; 512];
    let mut len = size_of_val(&buf) as u32;
    let (mut ty, mut node) = (0, 0);
    // SAFETY: path is terminated and the property buffer has len bytes.
    let status = unsafe {
        CM_Get_Device_Interface_PropertyW(
            path.as_ptr(),
            &DEVPKEY_Device_InstanceId,
            &mut ty,
            buf.as_mut_ptr().cast(),
            &mut len,
            0,
        )
    };
    if status != CR_SUCCESS || ty != DEVPROP_TYPE_STRING || !buf.contains(&0) {
        return Err(invalid("cannot establish disk interface instance"));
    }
    // SAFETY: the instance ID is terminated and node is writable.
    if unsafe { CM_Locate_DevNodeW(&mut node, buf.as_ptr(), 0) } != CR_SUCCESS {
        return Err(invalid("disk instance missing"));
    }
    for _ in 0..4 {
        let mut parent = 0;
        buf.fill(0);
        // SAFETY: the node is a Configuration Manager ID, and the output size is in WCHARs.
        if unsafe {
            CM_Get_Parent(&mut parent, node, 0) != CR_SUCCESS
                || CM_Get_Device_IDW(parent, buf.as_mut_ptr(), buf.len() as u32, 0) != CR_SUCCESS
        } {
            break;
        }
        let end = buf
            .iter()
            .position(|&c| c == 0)
            .ok_or_else(|| invalid("invalid device ID"))?;
        let id = String::from_utf16_lossy(&buf[..end]).to_ascii_uppercase();
        if id.starts_with("USB\\VID_") {
            return Ok(id);
        }
        node = parent;
    }
    Err(invalid("USB bridge not found"))
}

fn native(device: &File) -> io::Result<Vec<u8>> {
    let header = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
    let mut request = vec![0u8; 8 + header + 4096];
    for (field, value) in request.as_chunks_mut::<4>().0.iter_mut().zip([
        StorageAdapterProtocolSpecificProperty,
        PropertyStandardQuery,
        ProtocolTypeNvme,
        NVMeDataTypeIdentify,
        1,
        0,
        header as i32,
        4096,
    ]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    let mut response = vec![0; request.len()];
    let count = control(
        device,
        IOCTL_STORAGE_QUERY_PROPERTY,
        &request,
        &mut response,
    )?;
    let data = &response[..count];
    if u32_at(data, 0)? != (8 + header) as u32
        || u32_at(data, 4)? != (8 + header) as u32
        || u32_at(data, 8)? != ProtocolTypeNvme as u32
        || u32_at(data, 12)? != NVMeDataTypeIdentify as u32
        || u32_at(data, 24)? != header as u32
        || u32_at(data, 28)? != 4096
        || count != request.len()
    {
        return Err(invalid("invalid NVMe Identify response"));
    }
    Ok(data[8 + header..].to_vec())
}

// Only these fixed Identify operations are representable. No user-provided CDBs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Realtek,
    RealtekNamespace,
    Ata,
    Submit,
    SubmitNamespace,
    Data,
    Completion,
}

fn packet(step: Step) -> Vec<u8> {
    let (cmd, len): (&[u8], usize) = match step {
        Step::Realtek => (
            &[0xe4, 0, 0x10, 6, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            4096,
        ),
        Step::RealtekNamespace => (
            &[0xe4, 0, 0x10, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            4096,
        ),
        Step::Ata => (
            &[0x85, 8, 0x0e, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0xec, 0],
            512,
        ),
        Step::Submit | Step::SubmitNamespace => (&[0xa1, 0x80, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0], 512),
        Step::Data => (&[0xa1, 0x82, 0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0], 4096),
        Step::Completion => (&[0xa1, 0x8f, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0], 512),
    };
    let h = size_of::<SCSI_PASS_THROUGH>();
    let offset = h + 32;
    let mut b = vec![0; offset + len];
    b[..2].copy_from_slice(&(h as u16).to_le_bytes());
    b[offset_of!(SCSI_PASS_THROUGH, CdbLength)] = cmd.len() as u8;
    b[offset_of!(SCSI_PASS_THROUGH, SenseInfoLength)] = 32;
    let submit = matches!(step, Step::Submit | Step::SubmitNamespace);
    b[offset_of!(SCSI_PASS_THROUGH, DataIn)] = if submit {
        SCSI_IOCTL_DATA_OUT
    } else {
        SCSI_IOCTL_DATA_IN
    } as u8;
    for (pos, value) in [
        (
            offset_of!(SCSI_PASS_THROUGH, DataTransferLength),
            len as u32,
        ),
        (offset_of!(SCSI_PASS_THROUGH, TimeOutValue), 3),
        (offset_of!(SCSI_PASS_THROUGH, SenseInfoOffset), h as u32),
    ] {
        b[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
    }
    let pos = offset_of!(SCSI_PASS_THROUGH, DataBufferOffset);
    b[pos..pos + size_of::<usize>()].copy_from_slice(&offset.to_le_bytes());
    let pos = offset_of!(SCSI_PASS_THROUGH, Cdb);
    b[pos..pos + cmd.len()].copy_from_slice(cmd);
    if submit {
        // The only outbound payload is an Identify command envelope.
        b[offset..offset + 4].copy_from_slice(b"NVME");
        b[offset + 8] = 6;
        if step == Step::Submit {
            b[offset + 48] = 1;
        } else {
            b[offset + 12] = 1; // NSID 1, CNS 0
        }
    }
    b
}

fn exchange(device: &File, step: Step) -> io::Result<Vec<u8>> {
    let input = packet(step);
    let mut out = vec![0; input.len()];
    let n = control(device, IOCTL_SCSI_PASS_THROUGH, &input, &mut out)?;
    let start = size_of::<SCSI_PASS_THROUGH>() + 32;
    if n < size_of::<SCSI_PASS_THROUGH>() || out[offset_of!(SCSI_PASS_THROUGH, ScsiStatus)] != 0 {
        return Err(invalid("bridge rejected Identify"));
    }
    if matches!(step, Step::Submit | Step::SubmitNamespace) {
        return Ok(Vec::new());
    }
    if n != input.len()
        || u32_at(&out, offset_of!(SCSI_PASS_THROUGH, DataTransferLength))? as usize != n - start
    {
        return Err(invalid("short bridge response"));
    }
    Ok(out[start..].to_vec())
}

fn fields(mut bytes: Vec<u8>, ata: bool) -> io::Result<(String, String)> {
    let (serial, model) = if ata {
        if bytes.len() != 512 {
            return Err(invalid("invalid ATA Identify size"));
        }
        for word in bytes.as_chunks_mut::<2>().0 {
            word.swap(0, 1);
        }
        (&bytes[20..40], &bytes[54..94])
    } else {
        if bytes.len() != 4096 || matches!(&bytes[..2], [0, 0] | [255, 255]) {
            return Err(invalid("invalid NVMe Identify header"));
        }
        (&bytes[4..24], &bytes[24..64])
    };
    let clean = |s: &[u8]| {
        let s = s.trim_ascii();
        if !s.iter().all(|b| (32..=126).contains(b))
            || !s.iter().any(|b| b.is_ascii_alphanumeric() && *b != b'0')
        {
            return Err(invalid("missing or invalid controller identity"));
        }
        Ok(String::from_utf8_lossy(s).into_owned())
    };
    Ok((clean(model)?, clean(serial)?))
}

fn controller_tag(model: &str, serial: &str, ata: bool) -> String {
    let mut hash = Sha256::new();
    hash.update(b"Simulacrum controller comparison v1");
    hash.update([u8::from(ata)]);
    hash.update(model.as_bytes());
    hash.update([0]);
    hash.update(serial.as_bytes());
    format!("{:x}", hash.finalize())[..32].to_owned()
}

fn comparison(descriptor: Option<[u8; 32]>, serial: &str) -> &'static str {
    match descriptor {
        None => "unavailable",
        Some(id) if id == <[u8; 32]>::from(Sha256::digest(serial.as_bytes())) => "matches",
        Some(_) => "differs",
    }
}

fn nvme_page(file: &File, method: Method, namespace: bool) -> io::Result<Vec<u8>> {
    match method {
        Method::Realtek => exchange(
            file,
            if namespace {
                Step::RealtekNamespace
            } else {
                Step::Realtek
            },
        ),
        Method::Jmicron => {
            exchange(
                file,
                if namespace {
                    Step::SubmitNamespace
                } else {
                    Step::Submit
                },
            )?;
            let payload = exchange(file, Step::Data)?;
            let reply = exchange(file, Step::Completion)?;
            if &reply[..4] != b"NVME" || u32_at(&reply, 20)? >> 17 != 0 {
                return Err(invalid("invalid NVMe completion"));
            }
            Ok(payload)
        }
        _ => Err(invalid("unsupported USB NVMe protocol")),
    }
}

// A timed-out driver may still own an unfinished multi-command transaction.
static PROBE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn run(number: u32, method: Method) -> io::Result<String> {
    let _guard = PROBE
        .try_lock()
        .map_err(|_| invalid("another identification is pending"))?;
    let mut found = None;
    let paths = interface_paths()?;
    if paths.len() > 128 {
        return Err(invalid("too many disk interfaces"));
    }
    for path in paths {
        let d = probe_path(&path)?;
        if d.number == number && found.replace((path, d)).is_some() {
            return Err(invalid("ambiguous disk number"));
        }
    }
    let (path, d) = found.ok_or_else(|| invalid("disk missing"))?;
    let pass = method != Method::Native;
    if pass && (d.bus_type != 7 || !allowed(method, &usb_parent(&path)?)) {
        return Err(invalid("method not allowed for this USB bridge"));
    }
    if !pass && !matches!(d.bus_type, 7 | 17) {
        return Err(invalid("expected USB or NVMe disk"));
    }
    // Windows requires both access flags for the SCSI pass-through IOCTL.
    let file = OpenOptions::new()
        .access_mode(if pass { 0xc0000000 } else { 0 })
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&path)?;
    let check = || -> io::Result<()> {
        let current = probe(&file)?;
        if current.number != number
            || current.bytes != d.bytes
            || current.sector_bytes != d.sector_bytes
            || current.model != d.model
            || (!d.needs_usb_nvme && current.fingerprint != d.fingerprint)
            || current.serial_digest != d.serial_digest
            || current.bus_type != d.bus_type
            || (pass && !allowed(method, &usb_parent(&path)?))
        {
            return Err(invalid("device changed during identification"));
        }
        Ok(())
    };
    check()?;
    let raw = match method {
        Method::Native => native(&file)?,
        Method::Sat => exchange(&file, Step::Ata)?,
        Method::Realtek | Method::Jmicron => nvme_page(&file, method, false)?,
    };
    check()?;
    let (model, serial) = fields(raw, method == Method::Sat)?;
    let tag = controller_tag(&model, &serial, method == Method::Sat);
    let comparison = comparison(d.serial_digest, &serial);
    let suffix = if serial.len() > 4 {
        &serial[serial.len() - 4..]
    } else {
        "hidden"
    };
    Ok(format!(
        "Disk {number} via {method:?}: controller model {model:?}, serial ending {suffix}. Windows descriptor serial {comparison}. Controller tag {tag}. Diagnostic only. No resume or write authorization."
    ))
}

pub fn identify_disk(number: u32, method: &str) -> io::Result<String> {
    let method = match method {
        "native" => Method::Native,
        "realtek" => Method::Realtek,
        "sat" => Method::Sat,
        "jmicron" => Method::Jmicron,
        _ => return Err(invalid("unknown identification method")),
    };
    Worker::new(
        "controller identification",
        Duration::from_secs(12),
        move |()| run(number, method),
    )?
    .call(())?
}

mod binding;
pub(super) use binding::open_usb_nvme;
pub use binding::usb_nvme_inventory;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_full_serial_even_when_suffix_matches() {
        let id = Some(Sha256::digest(b"first1234").into());
        assert_eq!(comparison(id, "first1234"), "matches");
        assert_eq!(comparison(id, "other1234"), "differs");
        assert_eq!(comparison(None, "other1234"), "unavailable");
        let tag = controller_tag("Model", "first1234", false);
        assert_ne!(tag, controller_tag("Model", "other1234", false));
        assert_ne!(tag, controller_tag("Model", "first1234", true));
        assert_eq!(tag.len(), 32);
    }
    #[test]
    fn strict_bridge_matching() {
        let rtl = r"USB\VID_0BDA&PID_9210\example";
        let jm = r"USB\VID_152D&PID_0562\example";
        assert!(allowed(Method::Realtek, rtl));
        assert!(allowed(Method::Jmicron, jm));
        assert!(allowed(Method::Sat, jm));
        assert!(!allowed(Method::Realtek, jm));
        assert!(!allowed(Method::Jmicron, rtl));
        assert!(!allowed(Method::Sat, r"USB\VID_152D&PID_05620\example"));
        assert!(!allowed(Method::Realtek, r"PCI\VID_0BDA&PID_9210\example"));
    }
    #[test]
    fn identify_requires_complete_controller_data() {
        let mut b = vec![0; 4096];
        b[..2].copy_from_slice(&[1, 2]);
        b[4..64].fill(b' ');
        b[4..10].copy_from_slice(b"000000");
        b[24..29].copy_from_slice(b"Bench");
        assert!(fields(b.clone(), false).is_err());
        b[4..10].copy_from_slice(b"ABC123");
        assert_eq!(
            fields(b.clone(), false).unwrap(),
            ("Bench".into(), "ABC123".into())
        );
        b[4] = 0;
        assert!(fields(b.clone(), false).is_err());
        b.pop();
        assert!(fields(b, false).is_err());
        assert!(fields(vec![255; 4096], false).is_err());
    }
    #[test]
    fn ata_identify_swaps_words() {
        let mut b = vec![b' '; 512];
        b[20..26].copy_from_slice(b"BA1C32");
        b[54..60].copy_from_slice(b"eBcn h");
        assert_eq!(fields(b, true).unwrap(), ("Bench".into(), "ABC123".into()));
    }
    #[test]
    fn controller_request_contains_only_identify_fields() {
        let h = size_of::<SCSI_PASS_THROUGH>() + 32;
        for step in [Step::Realtek, Step::Ata, Step::Data, Step::Completion] {
            let p = packet(step);
            assert_eq!(p[offset_of!(SCSI_PASS_THROUGH, DataIn)], 1);
            assert!(p[h..].iter().all(|&v| v == 0));
        }
        let p = packet(Step::Submit);
        let mut expected = [0; 512];
        expected[..4].copy_from_slice(b"NVME");
        expected[8] = 6;
        expected[48] = 1;
        assert_eq!(&p[h..], expected);
        assert_eq!(
            packet(Step::Ata)[offset_of!(SCSI_PASS_THROUGH, Cdb) + 14],
            0xec
        );
        assert_eq!(
            &packet(Step::Realtek)[offset_of!(SCSI_PASS_THROUGH, Cdb)..][..5],
            &[0xe4, 0, 16, 6, 1]
        );
    }
}
