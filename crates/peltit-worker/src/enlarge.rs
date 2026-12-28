// SPDX-License-Identifier: Apache-2.0

//! Real-ESRGAN by ONNX Runtime.

use std::path::Path;

use ort::environment::Environment;
#[cfg(any(windows, target_os = "macos"))]
use ort::ep;
use ort::session::Session;
use ort::value::Tensor;

use crate::Fault;

/// How much larger the models make a picture.
const TIMES: usize = 4;

pub struct Model {
    session: Session,
    input: String,
    pub side: u32,
    pub card: bool,
}

fn session(environment: &Environment, file: &Path, side: u32, card: bool) -> ort::Result<Session> {
    let mut builder = Session::builder(environment)?;
    // The card works faster when it knows the size beforehand.
    for name in ["height", "width"] {
        builder = builder.with_dimension_override(name, i64::from(side))?;
    }
    if card {
        #[cfg(windows)]
        {
            // DirectML asks for one step after another without patterns.
            let preference = ep::directml::PerformancePreference::HighPerformance;
            let card = ep::DirectML::default().with_performance_preference(preference);
            builder = builder
                .with_memory_pattern(false)?
                .with_parallel_execution(false)?
                .with_execution_providers([card.build().error_on_failure()])?;
        }
        #[cfg(target_os = "macos")]
        {
            let card = ep::CoreML::default().build().error_on_failure();
            builder = builder.with_execution_providers([card])?;
        }
    }
    builder.commit_from_file(file)
}

pub fn environment(runtime: &Path) -> Result<Environment, Fault> {
    let builder = ort::init_from(runtime).map_err(Fault::of)?;
    let builder = builder.with_name("peltit").with_telemetry(false);
    builder.build().map_err(Fault::of)
}

impl Model {
    pub fn open(
        environment: &Environment,
        file: &Path,
        side: u32,
        cpu: bool,
    ) -> Result<Self, Fault> {
        let wanted = !cpu && cfg!(any(windows, target_os = "macos"));
        let first = session(environment, file, side, wanted);
        let (session, card) = match first {
            Ok(session) => (session, wanted),
            Err(e) if wanted => {
                eprintln!("the card does not take the model: {e}");
                let session = session(environment, file, side, false);
                (session.map_err(Fault::of)?, false)
            }
            Err(e) => return Err(Fault::of(e)),
        };
        let input = session.inputs().first().ok_or(Fault::new("no input"))?;
        // Some models are made for one size only.
        let shape = input.dtype().tensor_shape();
        let own = shape.and_then(|s| s.get(2).copied());
        let own = own.and_then(|x| u32::try_from(x).ok()).filter(|x| *x > 0);
        Ok(Self {
            input: input.name().to_owned(),
            side: own.unwrap_or(side),
            card,
            session,
        })
    }

    pub fn run(&mut self, pixels: &[u16], side: u32, shrink: u32) -> Result<Vec<u16>, Fault> {
        let n = side as usize;
        let shrink = shrink as usize;
        if side != self.side || ![1, 2].contains(&shrink) || pixels.len() != n * n * 3 {
            return Err(Fault::new("wrong size"));
        }
        let mut planes = vec![0.0f32; n * n * 3];
        for (i, pixel) in pixels.as_chunks::<3>().0.iter().enumerate() {
            for (c, x) in pixel.iter().enumerate() {
                planes[c * n * n + i] = f32::from(*x) / 65535.0;
            }
        }
        let tensor = Tensor::from_array(([1, 3, n, n], planes)).map_err(Fault::of)?;
        let given = ort::inputs![self.input.as_str() => tensor];
        let out = self.session.run(given).map_err(Fault::of)?;
        let (shape, data) = out[0].try_extract_tensor::<f32>().map_err(Fault::of)?;
        let big = n * TIMES;
        if shape
            .iter()
            .skip(1)
            .copied()
            .ne([3, big as i64, big as i64])
        {
            return Err(Fault::new("the model gives another size"));
        }
        let small = big / shrink;
        let mut result = Vec::with_capacity(small * small * 3);
        let part = 65535.0 / (shrink * shrink) as f32;
        for y in 0..small {
            for x in 0..small {
                for c in 0..3 {
                    let mut sum = 0.0;
                    for row in 0..shrink {
                        let at = c * big * big + (y * shrink + row) * big + x * shrink;
                        sum += data[at..at + shrink].iter().sum::<f32>();
                    }
                    result.push((sum * part).round().clamp(0.0, 65535.0) as u16);
                }
            }
        }
        Ok(result)
    }
}
