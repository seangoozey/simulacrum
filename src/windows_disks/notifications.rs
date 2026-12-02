use std::{ffi::c_void, io, mem::size_of, ptr, sync::mpsc, time::Duration};
use std::{
    fs::File,
    os::windows::io::AsRawHandle,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Devices::DeviceAndDriverInstallation::{
        CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
        CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_ACTION_DEVICEQUERYREMOVE,
        CM_NOTIFY_ACTION_DEVICEREMOVECOMPLETE, CM_NOTIFY_ACTION_DEVICEREMOVEPENDING,
        CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE,
        CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification,
        CM_Unregister_Notification, CR_SUCCESS, HCMNOTIFICATION,
    },
    System::Ioctl::GUID_DEVINTERFACE_DISK,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiskEvent {
    Arrived,
    Removed,
    Rescan,
}

struct Context {
    sender: mpsc::SyncSender<DiskEvent>,
    overflow: std::sync::atomic::AtomicBool,
}

pub struct DiskEvents {
    handle: HCMNOTIFICATION,
    context: *mut Context,
    receiver: mpsc::Receiver<DiskEvent>,
}

unsafe extern "system" fn callback(
    _: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    let event = match action {
        CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL => DiskEvent::Arrived,
        CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL => DiskEvent::Removed,
        _ => return 0,
    };
    // SAFETY: registration keeps the context live through unregistration.
    let context = unsafe { &*context.cast::<Context>() };
    if context.sender.try_send(event).is_err() {
        context
            .overflow
            .store(true, std::sync::atomic::Ordering::Release);
    }
    0
}

impl DiskEvents {
    /// Register before taking the initial snapshot so events are not missed
    /// between enumeration and subscription.
    pub fn register() -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(64);
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        filter.u.DeviceInterface.ClassGuid = GUID_DEVINTERFACE_DISK;
        let context = Box::into_raw(Box::new(Context {
            sender,
            overflow: std::sync::atomic::AtomicBool::new(false),
        }));
        let mut handle = ptr::null_mut();
        // SAFETY: the filter and handle output are live for the call, and
        // context remains allocated until no callbacks can use it.
        let status = unsafe {
            CM_Register_Notification(&filter, context.cast(), Some(callback), &mut handle)
        };
        if status != CR_SUCCESS {
            // SAFETY: failed registration leaves no active callback.
            drop(unsafe { Box::from_raw(context) });
            return Err(io::Error::other(format!(
                "disk event registration failed ({status:#x})"
            )));
        }
        Ok(Self {
            handle,
            context,
            receiver,
        })
    }

    pub fn next(&self, timeout: Duration) -> io::Result<Option<DiskEvent>> {
        let result = self.receiver.recv_timeout(timeout);
        // SAFETY: an active registration owns this context.
        let context = unsafe { &*self.context };
        if context
            .overflow
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            return Ok(Some(DiskEvent::Rescan));
        }
        match result {
            Ok(event) => Ok(Some(event)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(io::Error::other("disk events disconnected"))
            }
        }
    }
}

impl Drop for DiskEvents {
    fn drop(&mut self) {
        // SAFETY: unregister runs outside the callback and waits for pending
        // callbacks on success. If it fails, keep their context alive.
        if unsafe { CM_Unregister_Notification(self.handle) } == CR_SUCCESS {
            drop(unsafe { Box::from_raw(self.context) });
        }
    }
}

pub(super) struct DiskRemoval {
    handle: HCMNOTIFICATION,
    signal: Arc<AtomicBool>,
}

// SAFETY: Windows permits unregistering from any thread other than the
// callback. The callback only accesses an atomic value owned by the Arc.
unsafe impl Send for DiskRemoval {}

unsafe extern "system" fn removal_callback(
    _: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    if matches!(
        action,
        CM_NOTIFY_ACTION_DEVICEQUERYREMOVE
            | CM_NOTIFY_ACTION_DEVICEREMOVEPENDING
            | CM_NOTIFY_ACTION_DEVICEREMOVECOMPLETE
    ) {
        // SAFETY: registration retains the Arc until pending callbacks end.
        unsafe { &*context.cast::<AtomicBool>() }.store(true, Ordering::Release);
    }
    0
}

impl DiskRemoval {
    pub(super) fn register(file: &File) -> io::Result<Self> {
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE,
            ..Default::default()
        };
        filter.u.DeviceHandle.hTarget = file.as_raw_handle();
        let signal = Arc::new(AtomicBool::new(false));
        let mut handle = ptr::null_mut();
        // SAFETY: file remains open, the filter and output live for the call,
        // and the callback context is retained by signal through unregister.
        let status = unsafe {
            CM_Register_Notification(
                &filter,
                Arc::as_ptr(&signal).cast(),
                Some(removal_callback),
                &mut handle,
            )
        };
        if status != CR_SUCCESS {
            return Err(io::Error::other(format!(
                "device removal registration failed ({status:#x})"
            )));
        }
        Ok(Self { handle, signal })
    }

    pub(super) fn signal(&self) -> Arc<AtomicBool> {
        self.signal.clone()
    }
}

impl Drop for DiskRemoval {
    fn drop(&mut self) {
        // SAFETY: success waits for callers. On failure retain one reference
        // so an outstanding callback never sees released memory.
        if unsafe { CM_Unregister_Notification(self.handle) } != CR_SUCCESS {
            std::mem::forget(self.signal.clone());
        }
    }
}
