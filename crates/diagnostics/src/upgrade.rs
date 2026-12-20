//! A process-local shutdown request for the Windows installer. The event
//! carries no commands or paths and only exists while the process is running.
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    System::Threading::{CreateEventW, WaitForSingleObject},
};

pub fn upgrade_event_name(pid: u32) -> String {
    format!(r"Local\Trellis.UpgradeExit.v1.{pid}")
}

pub struct UpgradeExit(Option<OwnedHandle>);

impl UpgradeExit {
    pub fn listen() -> Self {
        let name: Vec<u16> = upgrade_event_name(std::process::id())
            .encode_utf16()
            .chain([0])
            .collect();
        let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if raw.is_null() {
            // Updates also support older releases without the event.
            super::event("upgrade_signal_unavailable");
            return Self(None);
        }
        Self(Some(unsafe { OwnedHandle::from_raw_handle(raw) }))
    }

    pub fn requested(&self) -> bool {
        self.0.as_ref().is_some_and(|handle| unsafe {
            WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_OBJECT_0
        })
    }
}

#[test]
fn update_exit_is_explicit_and_consumed_once() {
    use windows_sys::Win32::System::Threading::SetEvent;
    let signal = UpgradeExit::listen();
    assert!(!signal.requested());
    assert_ne!(
        unsafe { SetEvent(signal.0.as_ref().unwrap().as_raw_handle()) },
        0
    );
    assert!(signal.requested());
    assert!(!signal.requested());
}
