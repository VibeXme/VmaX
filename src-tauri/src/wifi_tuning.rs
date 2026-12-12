//! Wi-Fi tuning for the length of a streaming session (host and viewer).
//!
//! Windows scans for other networks in the background about once a minute, and
//! each scan takes the radio off its channel for ~100 ms: on Wi-Fi, and worst
//! on crowded 2.4 GHz, that is a visible stutter. Media streaming mode and a
//! disabled background scan are the documented fix (Moonlight does the same).
//! Both settings belong to our WLAN handle, so Windows restores them on its own
//! when the guard drops or the process exits. No admin rights are needed.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct InterfaceInfo {
        guid: Guid,
        description: [u16; 256],
        state: i32,
    }

    #[repr(C)]
    struct InterfaceList {
        count: u32,
        index: u32,
        items: [InterfaceInfo; 1],
    }

    // WLAN_INTF_OPCODE / WLAN_INTERFACE_STATE values from wlanapi.h.
    const BACKGROUND_SCAN_ENABLED: i32 = 2;
    const MEDIA_STREAMING_MODE: i32 = 3;
    const STATE_CONNECTED: i32 = 1;
    const CLIENT_VERSION: u32 = 2;

    #[link(name = "wlanapi")]
    unsafe extern "system" {
        fn WlanOpenHandle(version: u32, reserved: *const c_void, negotiated: *mut u32, handle: *mut isize) -> u32;
        fn WlanCloseHandle(handle: isize, reserved: *const c_void) -> u32;
        fn WlanEnumInterfaces(handle: isize, reserved: *const c_void, list: *mut *mut InterfaceList) -> u32;
        fn WlanSetInterface(
            handle: isize,
            guid: *const Guid,
            opcode: i32,
            size: u32,
            data: *const c_void,
            reserved: *const c_void,
        ) -> u32;
        fn WlanFreeMemory(memory: *const c_void);
    }

    pub struct WifiStreamingGuard {
        handle: isize,
    }

    // SAFETY: a WLAN client handle is a process-wide token, usable from any thread.
    unsafe impl Send for WifiStreamingGuard {}
    unsafe impl Sync for WifiStreamingGuard {}

    impl WifiStreamingGuard {
        /// `None` when the PC has no Wi-Fi (the WLAN service is absent or stopped)
        /// or no Wi-Fi interface is connected.
        pub fn acquire() -> Option<Self> {
            let mut handle = 0isize;
            let mut negotiated = 0u32;
            // SAFETY: plain FFI with valid out-pointers.
            if unsafe { WlanOpenHandle(CLIENT_VERSION, ptr::null(), &mut negotiated, &mut handle) } != 0 {
                return None;
            }
            let guard = Self { handle };
            let mut list: *mut InterfaceList = ptr::null_mut();
            // SAFETY: on success `list` points to memory owned by wlanapi until WlanFreeMemory.
            if unsafe { WlanEnumInterfaces(handle, ptr::null(), &mut list) } != 0 || list.is_null() {
                return None;
            }
            let mut tuned = 0;
            unsafe {
                let count = (*list).count as usize;
                let items = ptr::addr_of!((*list).items) as *const InterfaceInfo;
                for index in 0..count {
                    let info = &*items.add(index);
                    if info.state != STATE_CONNECTED {
                        continue;
                    }
                    let off: i32 = 0;
                    let on: i32 = 1;
                    let scan = WlanSetInterface(
                        handle,
                        &info.guid,
                        BACKGROUND_SCAN_ENABLED,
                        4,
                        (&off as *const i32).cast(),
                        ptr::null(),
                    );
                    let streaming = WlanSetInterface(
                        handle,
                        &info.guid,
                        MEDIA_STREAMING_MODE,
                        4,
                        (&on as *const i32).cast(),
                        ptr::null(),
                    );
                    tracing::info!(scan_error = scan, streaming_error = streaming, "Wi-Fi tuned for streaming");
                    if scan == 0 || streaming == 0 {
                        tuned += 1;
                    }
                }
                WlanFreeMemory(list.cast());
            }
            (tuned > 0).then_some(guard)
        }
    }

    impl Drop for WifiStreamingGuard {
        fn drop(&mut self) {
            // SAFETY: the handle came from WlanOpenHandle; closing it restores
            // background scans and normal (non-streaming) mode.
            unsafe {
                WlanCloseHandle(self.handle, ptr::null());
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct WifiStreamingGuard;

    impl WifiStreamingGuard {
        pub fn acquire() -> Option<Self> {
            None
        }
    }
}

pub use imp::WifiStreamingGuard;

#[cfg(test)]
mod tests {
    #[test]
    fn acquiring_and_releasing_never_panics() {
        // On a PC without Wi-Fi this is None; with Wi-Fi the guard restores on drop.
        drop(super::WifiStreamingGuard::acquire());
    }
}
