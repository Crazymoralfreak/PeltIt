// SPDX-License-Identifier: Apache-2.0

//! The terminal of a program that is built without one.
//!
//! Windows starts a program with a window without standard streams, unless
//! they lead to a file or another program. For commands that are typed in a
//! terminal the program joins the console of its parent.

#[cfg(windows)]
#[allow(unsafe_code)]
mod joined {
    use std::fs::OpenOptions;
    use std::os::windows::io::IntoRawHandle;

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };

    fn missing(stream: STD_HANDLE) -> bool {
        // SAFETY: it only looks a handle up.
        let handle = unsafe { GetStdHandle(stream) };
        handle.is_null() || handle == INVALID_HANDLE_VALUE
    }

    pub fn attach() {
        let gone = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|s| (s, missing(s)));
        if !gone.iter().any(|g| g.1) {
            return;
        }
        // SAFETY: no conditions. Without a console above, as when started
        // from the Explorer, it fails and there is nowhere to print.
        if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
            return;
        }
        for (stream, _) in gone.into_iter().filter(|g| g.1) {
            let file = OpenOptions::new().read(true).write(true).open("CONOUT$");
            if let Ok(file) = file {
                // SAFETY: the handle is open and from now on belongs to the
                // process until it ends.
                unsafe { SetStdHandle(stream, file.into_raw_handle()) };
            }
        }
    }
}

/// Makes the standard streams usable for a command.
pub fn attach_console() {
    #[cfg(windows)]
    joined::attach();
}
