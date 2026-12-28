// SPDX-License-Identifier: Apache-2.0

//! What the window and the process say to each other: the length of a JSON
//! header in 4 bytes, the header, then the pixels it announces, 16 bits
//! each, with the low byte first.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

const MOST_HEADER: usize = 1 << 20;
/// The largest map, 16384 pixels wide, with three channels.
const MOST_SAMPLES: usize = 16384 * 16384 * 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// Opens a model that makes a picture four times larger. `side` is what
    /// it will be given; a model may know better.
    Open {
        runtime: PathBuf,
        model: PathBuf,
        side: u32,
        cpu: bool,
    },
    /// Enlarges a square of RGB with the open model. What comes back is
    /// smaller by `shrink`.
    Enlarge { side: u32, shrink: u32 },
    /// Takes the noise out of a picture with one or three channels.
    Denoise {
        library: PathBuf,
        width: u32,
        height: u32,
        channels: u32,
        cpu: bool,
    },
}

impl Request {
    /// The pixels that follow the header.
    pub fn samples(&self) -> Option<usize> {
        let count = |w: u32, h: u32, c: u32| {
            let count = (w as usize).checked_mul(h as usize)?;
            let count = count.checked_mul(c as usize)?;
            (count <= MOST_SAMPLES).then_some(count)
        };
        match self {
            Request::Open { .. } => Some(0),
            Request::Enlarge { side, .. } => count(*side, *side, 3),
            Request::Denoise {
                width,
                height,
                channels,
                ..
            } => count(*width, *height, *channels),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Answer {
    /// The model is open, takes squares of this side, and runs there.
    Open {
        side: u32,
        card: bool,
    },
    /// Pixels follow.
    Pixels {
        count: usize,
        card: bool,
    },
    Failed {
        reason: String,
    },
}

impl Answer {
    pub fn samples(&self) -> Option<usize> {
        match self {
            Answer::Pixels { count, .. } => (*count <= MOST_SAMPLES).then_some(*count),
            _ => Some(0),
        }
    }
}

pub fn send(to: &mut impl Write, header: &impl Serialize, pixels: &[u16]) -> io::Result<()> {
    let header = serde_json::to_vec(header)?;
    to.write_all(&(header.len() as u32).to_le_bytes())?;
    to.write_all(&header)?;
    let mut bytes = Vec::with_capacity(pixels.len().min(1 << 19) * 2);
    for part in pixels.chunks(1 << 19) {
        bytes.clear();
        bytes.extend(part.iter().flat_map(|x| x.to_le_bytes()));
        to.write_all(&bytes)?;
    }
    to.flush()
}

/// The next header; None at the end.
pub fn header<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<Option<T>> {
    let mut length = [0u8; 4];
    match from.read_exact(&mut length) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MOST_HEADER {
        return Err(io::Error::other("the header is too long"));
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(Some(serde_json::from_slice(&bytes)?))
}

pub fn pixels(from: &mut impl Read, count: Option<usize>) -> io::Result<Vec<u16>> {
    let count = count.ok_or_else(|| io::Error::other("the picture is too large"))?;
    let mut out = Vec::with_capacity(count);
    let mut bytes = vec![0u8; count.min(1 << 19) * 2];
    while out.len() < count {
        let part = &mut bytes[..(count - out.len()).min(1 << 19) * 2];
        from.read_exact(part)?;
        out.extend(
            part.as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]])),
        );
    }
    Ok(out)
}
