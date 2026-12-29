// SPDX-License-Identifier: Apache-2.0

//! A film as MP4. PeltIt has no encoder of its own: H.264 is patented, so
//! that of the system does the work, or ffmpeg if it is installed.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use rayon::prelude::*;

use crate::{Error, Next, Picture, Shot, Stage};

/// What a film is written with.
trait Writer {
    /// Takes a frame as NV12.
    fn add(&mut self, frame: &[u8]) -> Result<(), Error>;
    fn end(self: Box<Self>) -> Result<(), Error>;
}

#[derive(Clone, Copy)]
struct Form {
    width: u32,
    height: u32,
    rate: u32,
}

impl Form {
    /// Bits in a second: plenty, as a portfolio wants.
    fn bits(self) -> u32 {
        let each = f64::from(self.width) * f64::from(self.height) * f64::from(self.rate);
        (each * 0.16).clamp(3e6, 60e6) as u32
    }
}

/// Whether anything here can write MP4. The answer is found once.
pub fn can_film() -> bool {
    static CAN: OnceLock<bool> = OnceLock::new();
    *CAN.get_or_init(|| system::ready() || ffmpeg().is_some())
}

/// ffmpeg of the user, if there is one.
fn ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    // A program that was not started from a terminal has a short PATH.
    let usual = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from);
    let folders = std::env::split_paths(&path).filter(|p| p.is_absolute());
    folders
        .chain(usual)
        .map(|f| f.join(name))
        .find(|f| f.is_file())
}

struct Outside {
    child: std::process::Child,
}

impl Outside {
    fn start(program: &Path, file: &Path, form: Form) -> Result<Self, Error> {
        let mut run = Command::new(program);
        run.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
        run.args(["-f", "rawvideo", "-pix_fmt", "nv12", "-s"]);
        run.arg(format!("{}x{}", form.width, form.height));
        run.args([
            "-r",
            &form.rate.to_string(),
            "-i",
            "pipe:0",
            "-pix_fmt",
            "yuv420p",
        ]);
        run.args(["-b:v", &form.bits().to_string(), "-movflags", "+faststart"]);
        run.args(["-color_range", "tv", "-colorspace", "bt709"]);
        run.args([
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-f",
            "mp4",
        ]);
        run.arg(file)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            run.creation_flags(CREATE_NO_WINDOW);
        }
        Ok(Self {
            child: run.spawn()?,
        })
    }

    fn told(&mut self) -> Error {
        drop(self.child.stdin.take());
        let mut said = String::new();
        if let Some(from) = self.child.stderr.take() {
            let mut from = std::io::Read::take(from, 4096);
            let _ = std::io::Read::read_to_string(&mut from, &mut said);
        }
        Error::Film(said.trim().to_owned())
    }
}

impl Writer for Outside {
    fn add(&mut self, frame: &[u8]) -> Result<(), Error> {
        let to = self.child.stdin.as_mut();
        let done = to.map(|to| to.write_all(frame));
        match done {
            Some(Ok(())) => Ok(()),
            _ => Err(self.told()),
        }
    }

    fn end(mut self: Box<Self>) -> Result<(), Error> {
        drop(self.child.stdin.take());
        let said = self.told();
        if self.child.wait()?.success() {
            Ok(())
        } else {
            Err(said)
        }
    }
}

impl Drop for Outside {
    fn drop(&mut self) {
        // It has ended already, unless the film was stopped.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// NV12 by BT.709: how bright each pixel is, then the colour of every four.
fn nv12(from: &Picture) -> Vec<u8> {
    let (width, height) = (from.width as usize, from.height as usize);
    let mut out = vec![0u8; width * height * 3 / 2];
    let (bright, colour) = out.split_at_mut(width * height);
    let line = |y: usize| {
        from.pixels[y * width * 4..(y + 1) * width * 4]
            .as_chunks::<4>()
            .0
    };
    bright
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            for (to, p) in row.iter_mut().zip(line(y)) {
                let [r, g, b, _] = p.map(f32::from);
                *to = (16.5 + (0.2126 * r + 0.7152 * g + 0.0722 * b) * 219.0 / 255.0) as u8;
            }
        });
    colour
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            let (a, b) = (line(2 * y), line(2 * y + 1));
            for (x, to) in row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let four = [a[2 * x], a[2 * x + 1], b[2 * x], b[2 * x + 1]];
                let [r, g, b] =
                    [0, 1, 2].map(|c| four.iter().map(|p| f32::from(p[c])).sum::<f32>());
                let bright = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let part = |v: f32| (128.5 + v / 4.0 * 224.0 / 255.0) as u8;
                *to = [part((b - bright) / 1.8556), part((r - bright) / 1.5748)];
            }
        });
    out
}

pub fn write(file: &Path, shot: &Shot, stage: &mut Stage, next: &Next<'_>) -> Result<(), Error> {
    let form = Form {
        width: shot.how.width,
        height: shot.how.height,
        rate: shot.how.rate,
    };
    let mut writer: Box<dyn Writer> = if system::ready() {
        Box::new(system::Film::start(file, form)?)
    } else {
        let program = ffmpeg().ok_or(Error::NoFilm)?;
        Box::new(Outside::start(&program, file, form)?)
    };
    for number in 0..shot.frames() {
        let picture = next(stage, number)?;
        writer.add(&nv12(&picture))?;
    }
    writer.end()
}

/// Media Foundation of Windows. Some editions come without it, so it is
/// loaded when it is needed: the program must start there too.
#[cfg(windows)]
#[allow(unsafe_code)]
mod system {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Path;
    use std::ptr::null_mut;
    use std::sync::OnceLock;

    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
    use windows::Win32::Media::MediaFoundation as mf;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::{GUID, HRESULT, Interface};

    use super::{Error, Form, Writer};

    type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
    type Shutdown = unsafe extern "system" fn() -> HRESULT;
    type Make = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
    type MakeBuffer = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
    type MakeWriter = unsafe extern "system" fn(
        *const u16,
        *mut c_void,
        *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT;

    struct Api {
        startup: Startup,
        shutdown: Shutdown,
        kind: Make,
        sample: Make,
        buffer: MakeBuffer,
        writer: MakeWriter,
    }

    fn load() -> Option<Api> {
        // SAFETY: these are libraries of Windows, taken from its own folder
        // only, and the types are those of their documentation. They are
        // never let go, so the functions stay.
        unsafe {
            let open = |name: &str| Library::load_with_flags(name, LOAD_LIBRARY_SEARCH_SYSTEM32);
            let base = Box::leak(Box::new(open("mfplat.dll").ok()?));
            let files = Box::leak(Box::new(open("mfreadwrite.dll").ok()?));
            Some(Api {
                startup: *base.get::<Startup>(b"MFStartup\0").ok()?,
                shutdown: *base.get::<Shutdown>(b"MFShutdown\0").ok()?,
                kind: *base.get::<Make>(b"MFCreateMediaType\0").ok()?,
                sample: *base.get::<Make>(b"MFCreateSample\0").ok()?,
                buffer: *base.get::<MakeBuffer>(b"MFCreateMemoryBuffer\0").ok()?,
                writer: *files
                    .get::<MakeWriter>(b"MFCreateSinkWriterFromURL\0")
                    .ok()?,
            })
        }
    }

    fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(load).as_ref()
    }

    pub fn ready() -> bool {
        api().is_some()
    }

    fn failed(e: windows::core::Error) -> Error {
        Error::Film(e.message())
    }

    /// Takes over what `make` gives.
    fn made<T: Interface>(make: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<T, Error> {
        let mut out = null_mut();
        make(&mut out).ok().map_err(failed)?;
        if out.is_null() {
            return Err(Error::Film("nothing was made".to_owned()));
        }
        // SAFETY: a call that went well gives an object of the type it is
        // named after, and the one count of it is ours.
        Ok(unsafe { T::from_raw(out) })
    }

    /// COM and Media Foundation for as long as a film is written.
    struct Session(&'static Api, bool);

    impl Session {
        fn start() -> Result<Self, Error> {
            let api = api().ok_or(Error::NoFilm)?;
            // SAFETY: no conditions. On a thread that has another kind of
            // COM it fails, and that kind does as well.
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let session = Self(api, com);
            // SAFETY: as documented; the end is in `drop`.
            unsafe { (api.startup)(mf::MF_VERSION, mf::MFSTARTUP_LITE) }
                .ok()
                .map_err(failed)?;
            Ok(session)
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: everything made in the session is gone by now.
            unsafe {
                let _ = (self.0.shutdown)();
                if self.1 {
                    CoUninitialize();
                }
            }
        }
    }

    pub struct Film {
        // Dropped in this order: the session goes last.
        writer: mf::IMFSinkWriter,
        stream: u32,
        number: i64,
        rate: i64,
        session: Session,
    }

    /// Hundreds of nanoseconds in a second.
    const SECOND: i64 = 10_000_000;

    impl Film {
        pub fn start(file: &Path, form: Form) -> Result<Self, Error> {
            let session = Session::start()?;
            let api = session.0;
            let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: the name ends with zero and outlives the call; the
            // other two may be missing.
            let writer: mf::IMFSinkWriter =
                made(|out| unsafe { (api.writer)(name.as_ptr(), null_mut(), null_mut(), out) })?;
            let kind = |format: &GUID| -> Result<mf::IMFMediaType, Error> {
                let kind: mf::IMFMediaType = made(|out| unsafe { (api.kind)(out) })?;
                let two = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
                let numbers = [
                    (mf::MF_MT_INTERLACE_MODE, mf::MFVideoInterlace_Progressive.0),
                    (mf::MF_MT_YUV_MATRIX, mf::MFVideoTransferMatrix_BT709.0),
                    (mf::MF_MT_VIDEO_PRIMARIES, mf::MFVideoPrimaries_BT709.0),
                    (mf::MF_MT_TRANSFER_FUNCTION, mf::MFVideoTransFunc_709.0),
                    (mf::MF_MT_VIDEO_NOMINAL_RANGE, mf::MFNominalRange_16_235.0),
                ];
                // SAFETY: the object is alive and copies what it is given.
                unsafe {
                    kind.SetGUID(&mf::MF_MT_MAJOR_TYPE, &mf::MFMediaType_Video)?;
                    kind.SetGUID(&mf::MF_MT_SUBTYPE, format)?;
                    kind.SetUINT64(&mf::MF_MT_FRAME_SIZE, two(form.width, form.height))?;
                    kind.SetUINT64(&mf::MF_MT_FRAME_RATE, two(form.rate, 1))?;
                    kind.SetUINT64(&mf::MF_MT_PIXEL_ASPECT_RATIO, two(1, 1))?;
                    for (key, value) in numbers {
                        kind.SetUINT32(&key, value as u32)?;
                    }
                }
                Ok(kind)
            };
            let film = kind(&mf::MFVideoFormat_H264)?;
            let frame = kind(&mf::MFVideoFormat_NV12)?;
            // SAFETY: both kinds and the writer are alive.
            let stream = unsafe {
                film.SetUINT32(&mf::MF_MT_AVG_BITRATE, form.bits())?;
                film.SetUINT32(
                    &mf::MF_MT_MPEG2_PROFILE,
                    mf::eAVEncH264VProfile_High.0 as u32,
                )?;
                let stream = writer.AddStream(&film)?;
                writer.SetInputMediaType(stream, &frame, None)?;
                writer.BeginWriting()?;
                stream
            };
            Ok(Self {
                writer,
                stream,
                number: 0,
                rate: i64::from(form.rate),
                session,
            })
        }
    }

    impl From<windows::core::Error> for Error {
        fn from(e: windows::core::Error) -> Self {
            failed(e)
        }
    }

    impl Writer for Film {
        fn add(&mut self, frame: &[u8]) -> Result<(), Error> {
            let api = self.session.0;
            let size = u32::try_from(frame.len()).map_err(|_| Error::TooLarge)?;
            let buffer: mf::IMFMediaBuffer = made(|out| unsafe { (api.buffer)(size, out) })?;
            let sample: mf::IMFSample = made(|out| unsafe { (api.sample)(out) })?;
            let at = |n: i64| n * SECOND / self.rate;
            // SAFETY: the buffer was made for `size` bytes, and it is not
            // touched between `Lock` and `Unlock` by anyone else.
            unsafe {
                let mut to = null_mut();
                buffer.Lock(&mut to, None, None)?;
                std::ptr::copy_nonoverlapping(frame.as_ptr(), to, frame.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(size)?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(at(self.number))?;
                sample.SetSampleDuration(at(self.number + 1) - at(self.number))?;
                self.writer.WriteSample(self.stream, &sample)?;
            }
            self.number += 1;
            Ok(())
        }

        fn end(self: Box<Self>) -> Result<(), Error> {
            // SAFETY: the writer has begun and is ended once.
            Ok(unsafe { self.writer.Finalize() }?)
        }
    }
}

#[cfg(not(windows))]
mod system {
    use std::path::Path;

    use super::{Error, Form, Writer};

    pub enum Film {}

    impl Film {
        pub fn start(_: &Path, _: Form) -> Result<Self, Error> {
            Err(Error::NoFilm)
        }
    }

    impl Writer for Film {
        fn add(&mut self, _: &[u8]) -> Result<(), Error> {
            match *self {}
        }

        fn end(self: Box<Self>) -> Result<(), Error> {
            match *self {}
        }
    }

    pub fn ready() -> bool {
        false
    }
}
