// SPDX-License-Identifier: Apache-2.0

//! Intel Open Image Denoise, called by its C interface, version 2.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;

use libloading::Library;

use crate::Fault;

const CPU: c_int = 1;
const FLOAT3: c_int = 3;

type Handle = *mut c_void;

/// The calls that are used, as `oidn.h` has them.
struct Calls {
    new_device: unsafe extern "C" fn(c_int) -> Handle,
    commit_device: unsafe extern "C" fn(Handle),
    release_device: unsafe extern "C" fn(Handle),
    device_error: unsafe extern "C" fn(Handle, *mut *const c_char) -> c_int,
    device_int: unsafe extern "C" fn(Handle, *const c_char) -> c_int,
    new_buffer: unsafe extern "C" fn(Handle, usize) -> Handle,
    write_buffer: unsafe extern "C" fn(Handle, usize, usize, *const c_void),
    read_buffer: unsafe extern "C" fn(Handle, usize, usize, *mut c_void),
    release_buffer: unsafe extern "C" fn(Handle),
    new_filter: unsafe extern "C" fn(Handle, *const c_char) -> Handle,
    #[allow(clippy::type_complexity)]
    filter_image: unsafe extern "C" fn(
        Handle,
        *const c_char,
        Handle,
        c_int,
        usize,
        usize,
        usize,
        usize,
        usize,
    ),
    commit_filter: unsafe extern "C" fn(Handle),
    execute_filter: unsafe extern "C" fn(Handle),
    release_filter: unsafe extern "C" fn(Handle),
}

pub struct Denoiser {
    calls: Calls,
    device: Handle,
    cpu: bool,
    pub card: bool,
    /// Holds what `calls` points to, so it goes last.
    _library: Library,
}

fn open(file: &Path) -> Result<Library, libloading::Error> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as System};
        // SAFETY: the file is part of a component whose hash was checked;
        // the flag makes the system look for its other parts beside it.
        unsafe { System::load_with_flags(file, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(Library::from)
    }
    #[cfg(not(windows))]
    {
        // SAFETY: the file is part of a component whose hash was checked.
        unsafe { Library::new(file) }
    }
}

fn calls(library: &Library) -> Result<Calls, libloading::Error> {
    macro_rules! get {
        ($name:literal) => {
            // SAFETY: the types are those of `oidn.h` of version 2.
            *unsafe { library.get($name) }?
        };
    }
    Ok(Calls {
        new_device: get!(b"oidnNewDevice\0"),
        commit_device: get!(b"oidnCommitDevice\0"),
        release_device: get!(b"oidnReleaseDevice\0"),
        device_error: get!(b"oidnGetDeviceError\0"),
        device_int: get!(b"oidnGetDeviceInt\0"),
        new_buffer: get!(b"oidnNewBuffer\0"),
        write_buffer: get!(b"oidnWriteBuffer\0"),
        read_buffer: get!(b"oidnReadBuffer\0"),
        release_buffer: get!(b"oidnReleaseBuffer\0"),
        new_filter: get!(b"oidnNewFilter\0"),
        filter_image: get!(b"oidnSetFilterImage\0"),
        commit_filter: get!(b"oidnCommitFilter\0"),
        execute_filter: get!(b"oidnExecuteFilter\0"),
        release_filter: get!(b"oidnReleaseFilter\0"),
    })
}

impl Denoiser {
    pub fn new(file: &Path, cpu: bool) -> Result<Self, Fault> {
        let library = open(file).map_err(Fault::of)?;
        let calls = calls(&library).map_err(Fault::of)?;
        let kind = if cpu { CPU } else { 0 };
        // SAFETY: a plain call; a null handle is looked for below.
        let device = unsafe { (calls.new_device)(kind) };
        let mut own = Self {
            calls,
            device,
            cpu,
            card: false,
            _library: library,
        };
        if device.is_null() {
            own.check()?;
            return Err(Fault::new("no device"));
        }
        // SAFETY: the device is alive until `own` is dropped.
        unsafe { (own.calls.commit_device)(device) };
        own.check()?;
        // SAFETY: as above; the name ends with a zero.
        own.card = unsafe { (own.calls.device_int)(device, c"type".as_ptr()) } != CPU;
        Ok(own)
    }

    pub fn is_for(&self, cpu: bool) -> bool {
        self.cpu == cpu
    }

    fn check(&self) -> Result<(), Fault> {
        let mut text = ptr::null();
        // SAFETY: the call takes a null device too, and fills `text` with a
        // string of its own that lives until the next call.
        let code = unsafe { (self.calls.device_error)(self.device, &mut text) };
        if code == 0 {
            return Ok(());
        }
        if text.is_null() {
            return Err(Fault::new(format!("error {code}")));
        }
        // SAFETY: not null, and it ends with a zero.
        let text = unsafe { CStr::from_ptr(text) };
        Err(Fault::new(text.to_string_lossy()))
    }

    pub fn run(
        &self,
        pixels: &[u16],
        width: u32,
        height: u32,
        channels: u32,
    ) -> Result<Vec<u16>, Fault> {
        let count = width as usize * height as usize;
        let step = channels as usize;
        if count == 0 || ![1, 3].contains(&step) || pixels.len() != count * step {
            return Err(Fault::new("wrong size"));
        }
        // It knows colours only; grey is a colour with equal parts.
        let mut colours: Vec<f32> = Vec::with_capacity(count * 3);
        for pixel in pixels.chunks_exact(step) {
            colours.extend([0, 1, 2].map(|c| f32::from(pixel[c % step]) / 65535.0));
        }
        let bytes = count * 3 * size_of::<f32>();
        let (w, h) = (width as usize, height as usize);
        let calls = &self.calls;
        // SAFETY: the device is alive. The buffer has room for `bytes`, and
        // so has `colours`, which is read before and written after the
        // filter; all calls wait for their end. The library makes nothing
        // of null handles but an error, which `check` finds.
        unsafe {
            let buffer = (calls.new_buffer)(self.device, bytes);
            if buffer.is_null() {
                self.check()?;
                return Err(Fault::new("no memory"));
            }
            (calls.write_buffer)(buffer, 0, bytes, colours.as_ptr().cast());
            let filter = (calls.new_filter)(self.device, c"RT".as_ptr());
            for name in [c"color", c"output"] {
                (calls.filter_image)(filter, name.as_ptr(), buffer, FLOAT3, w, h, 0, 0, 0);
            }
            (calls.commit_filter)(filter);
            (calls.execute_filter)(filter);
            (calls.read_buffer)(buffer, 0, bytes, colours.as_mut_ptr().cast());
            if !filter.is_null() {
                (calls.release_filter)(filter);
            }
            (calls.release_buffer)(buffer);
        }
        self.check()?;
        let to = |x: f32| (x * 65535.0).round().clamp(0.0, 65535.0) as u16;
        Ok(match step {
            1 => colours
                .as_chunks::<3>()
                .0
                .iter()
                .map(|c| to((c[0] + c[1] + c[2]) / 3.0))
                .collect(),
            _ => colours.into_iter().map(to).collect(),
        })
    }
}

impl Drop for Denoiser {
    fn drop(&mut self) {
        if !self.device.is_null() {
            // SAFETY: the device is alive, and nobody uses it after this.
            unsafe { (self.calls.release_device)(self.device) };
        }
    }
}
