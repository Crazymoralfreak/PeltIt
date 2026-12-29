// SPDX-License-Identifier: Apache-2.0

//! What can be downloaded: exact files, each with its address, size and
//! hash. Nothing is fetched until the user asks for it (MY-82 rule 14).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Runs the models that make textures larger.
    Runtime,
    Enlarge,
    Denoise,
    /// ComfyUI, a program of its own.
    Program,
    /// What ComfyUI draws with.
    Draw,
}

#[derive(Clone, Copy, Debug)]
pub enum Hash {
    /// In hexadecimal digits, as GitHub and Hugging Face give it.
    Sha256(&'static str),
    /// In Base64, as NuGet gives it.
    Sha512(&'static str),
}

/// What is kept of a file.
#[derive(Clone, Copy, Debug)]
pub enum Take {
    /// All of it, under this name.
    File(&'static str),
    /// One file in a large ZIP; only this part is fetched. The hash is that
    /// of the unpacked file.
    Piece {
        offset: u64,
        name: &'static str,
        size: u64,
    },
    /// Files of a ZIP and the names they get.
    Zip(&'static [(&'static str, &'static str)]),
    /// The files in the folder `lib` of a `.tar.gz` that begin so, without
    /// those that have one of the other words in their names.
    Tar(&'static [&'static str], &'static [&'static str]),
    /// All of a `.7z`.
    Seven,
}

#[derive(Clone, Copy, Debug)]
pub struct Fetch {
    pub url: &'static str,
    /// How much is transferred.
    pub bytes: u64,
    pub hash: Hash,
    pub take: Take,
}

#[derive(Debug)]
pub struct Item {
    pub id: &'static str,
    pub kind: Kind,
    pub name: &'static str,
    pub version: &'static str,
    pub license: &'static str,
    pub source: &'static str,
    /// Empty where there is none for this system.
    pub files: &'static [Fetch],
    /// The file that is opened.
    pub main: &'static str,
    pub needs: Option<&'static str>,
}

impl Item {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    pub fn is_offered(&self) -> bool {
        !self.files.is_empty()
    }

    /// The folder that ComfyUI and its friends keep such files in. Others may
    /// use the same one, so only the files themselves are touched there.
    pub fn shared(&self) -> Option<&'static str> {
        match self.id {
            SDXL | SD15 => Some("checkpoints"),
            SDXL_SHAPE | SD15_SHAPE => Some("controlnet"),
            _ => None,
        }
    }

    /// How much of the disk is needed at most while it is installed.
    pub fn room(&self) -> u64 {
        let one = |f: &Fetch| match f.take {
            Take::File(_) => f.bytes,
            // The archive lies beside what comes out of it.
            Take::Seven => f.bytes * 5,
            _ => f.bytes * 4,
        };
        self.files.iter().map(one).sum()
    }
}

pub const RUNTIME: &str = "onnxruntime";
pub const FAST: &str = "realesr-general-x4v3";
pub const FINE: &str = "realesrgan-x4plus";
pub const OIDN: &str = "oidn";
/// ComfyUI for the graphics cards of each maker.
pub const COMFY: [&str; 3] = ["comfyui-nvidia", "comfyui-amd", "comfyui-intel"];
pub const SDXL: &str = "sdxl";
pub const SDXL_SHAPE: &str = "sdxl-shape";
pub const SD15: &str = "sd15";
pub const SD15_SHAPE: &str = "sd15-shape";

/// The package of 1.24.4 for all systems but Windows.
#[cfg(not(windows))]
const ORT: Fetch = Fetch {
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.24.4/microsoft.ml.onnxruntime.1.24.4.nupkg",
    bytes: 125_194_303,
    hash: Hash::Sha512(
        "9d1BXfyvyzp0YfEKCPAzfqIsG6j4r4Exbaq/dJYHWt0YGuyw3jyr6+vbn12jr75QdICq80t24RiUCQiMzFwurA==",
    ),
    take: Take::Zip(ORT_FILES),
};
#[cfg(target_os = "macos")]
const ORT_FILES: &[(&str, &str)] = &[("runtimes/osx-arm64/native/libonnxruntime.dylib", ORT_MAIN)];
#[cfg(all(not(windows), not(target_os = "macos"), target_arch = "x86_64"))]
const ORT_FILES: &[(&str, &str)] = &[("runtimes/linux-x64/native/libonnxruntime.so", ORT_MAIN)];
#[cfg(all(not(windows), not(target_os = "macos"), not(target_arch = "x86_64")))]
const ORT_FILES: &[(&str, &str)] = &[("runtimes/linux-arm64/native/libonnxruntime.so", ORT_MAIN)];

#[cfg(target_os = "macos")]
const ORT_MAIN: &str = "libonnxruntime.dylib";
#[cfg(all(not(windows), not(target_os = "macos")))]
const ORT_MAIN: &str = "libonnxruntime.so";
#[cfg(windows)]
const ORT_MAIN: &str = "onnxruntime.dll";

/// The packages for Windows are 215 MB, with files for five kinds of
/// processors; the two that are needed are 15 MB.
#[cfg(all(windows, target_arch = "x86_64"))]
const ORT_ALL: &[Fetch] = &[
    Fetch {
        url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg",
        bytes: 6_039_111,
        hash: Hash::Sha256("e7eedec6a6f26dc39dc948276a75ef6d2bee3fff944d874ceed0bbd3b97bff40"),
        take: Take::Piece {
            offset: 6_342_542,
            name: ORT_MAIN,
            size: 17_328_152,
        },
    },
    Fetch {
        url: "https://api.nuget.org/v3-flatcontainer/microsoft.ai.directml/1.15.4/microsoft.ai.directml.1.15.4.nupkg",
        bytes: 9_332_741,
        hash: Hash::Sha256("9c9e6d822561c6c41b90e6994b3e8857cf1d66dbfb1e0c4c799c7c89b4e92da1"),
        take: Take::Piece {
            offset: 142_873_434,
            name: "DirectML.dll",
            size: 18_527_776,
        },
    },
];
#[cfg(all(windows, not(target_arch = "x86_64")))]
const ORT_ALL: &[Fetch] = &[
    Fetch {
        url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.24.4/microsoft.ml.onnxruntime.directml.1.24.4.nupkg",
        bytes: 12_458_649,
        hash: Hash::Sha512(
            "ZjOyv495vhfVXoTJp2utRyn8ir1TFIvCj0B9JP8QZGBXS0oFx+lY7ZCZqSdnVShQX6EtxYi2T3VOtYXcmBTV4A==",
        ),
        take: Take::Zip(&[("runtimes/win-arm64/native/onnxruntime.dll", ORT_MAIN)]),
    },
    Fetch {
        url: "https://api.nuget.org/v3-flatcontainer/microsoft.ai.directml/1.15.4/microsoft.ai.directml.1.15.4.nupkg",
        bytes: 202_292_617,
        hash: Hash::Sha512(
            "/edn9WkEq8kP1T9l2HKckYq39uPF4ezdR5kI/AK0U1zysIYPerKsubcx1suAm3LD1dTQKFP7j16gIqR7xE7yhQ==",
        ),
        take: Take::Zip(&[("bin/arm64-win/DirectML.dll", "DirectML.dll")]),
    },
];
/// Its makers no longer build it for Intel Macs.
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const ORT_ALL: &[Fetch] = &[];
#[cfg(not(any(windows, all(target_os = "macos", target_arch = "x86_64"))))]
const ORT_ALL: &[Fetch] = &[ORT];

#[cfg(any(target_os = "macos", all(target_os = "linux", target_arch = "x86_64")))]
const OIDN_PARTS: &[&str] = &["libOpenImageDenoise", "libtbb"];
#[cfg(any(target_os = "macos", all(target_os = "linux", target_arch = "x86_64")))]
/// The parts for AMD and Intel cards are large and need drivers that few
/// have; without them the processor does the work.
const OIDN_NOT: &[&str] = &["_hip", "_sycl"];

#[cfg(all(windows, target_arch = "x86_64"))]
const OIDN_ALL: &[Fetch] = &[Fetch {
    url: "https://github.com/RenderKit/oidn/releases/download/v2.5.1/oidn-2.5.1.x64.windows.zip",
    bytes: 56_619_412,
    hash: Hash::Sha256("f11f91bc072a5e3a564515724cb72ab8fcfbc445c84a84c197ff9b16cc01396f"),
    take: Take::Zip(&[
        (
            "oidn-2.5.1.x64.windows/bin/OpenImageDenoise.dll",
            "OpenImageDenoise.dll",
        ),
        (
            "oidn-2.5.1.x64.windows/bin/OpenImageDenoise_core.dll",
            "OpenImageDenoise_core.dll",
        ),
        (
            "oidn-2.5.1.x64.windows/bin/OpenImageDenoise_device_cpu.dll",
            "OpenImageDenoise_device_cpu.dll",
        ),
        (
            "oidn-2.5.1.x64.windows/bin/OpenImageDenoise_device_cuda.dll",
            "OpenImageDenoise_device_cuda.dll",
        ),
        ("oidn-2.5.1.x64.windows/bin/tbb12.dll", "tbb12.dll"),
        ("oidn-2.5.1.x64.windows/doc/LICENSE.txt", "LICENSE.txt"),
    ]),
}];
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const OIDN_ALL: &[Fetch] = &[Fetch {
    url: "https://github.com/RenderKit/oidn/releases/download/v2.5.1/oidn-2.5.1.arm64.macos.tar.gz",
    bytes: 51_382_095,
    hash: Hash::Sha256("98e0aca8e7ab69e9f4f0191582a500fd8b0d9085d68662f18ab6469e934a6efd"),
    take: Take::Tar(OIDN_PARTS, OIDN_NOT),
}];
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const OIDN_ALL: &[Fetch] = &[Fetch {
    url: "https://github.com/RenderKit/oidn/releases/download/v2.5.1/oidn-2.5.1.x86_64.macos.tar.gz",
    bytes: 51_748_390,
    hash: Hash::Sha256("a4341639005a33ce0d944bd7c771ce34de1465be7eb3189b7c3b5b0064429832"),
    take: Take::Tar(OIDN_PARTS, OIDN_NOT),
}];
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const OIDN_ALL: &[Fetch] = &[Fetch {
    url: "https://github.com/RenderKit/oidn/releases/download/v2.5.1/oidn-2.5.1.x86_64.linux.tar.gz",
    bytes: 66_613_458,
    hash: Hash::Sha256("743c3e2aff8c220d5d70fe6cb970fb3d36f2702d2693c61d1d148e404cf37cd6"),
    take: Take::Tar(OIDN_PARTS, OIDN_NOT),
}];
/// There is no build for the other systems, such as Windows on ARM.
#[cfg(not(any(
    all(windows, target_arch = "x86_64"),
    target_os = "macos",
    all(target_os = "linux", target_arch = "x86_64")
)))]
const OIDN_ALL: &[Fetch] = &[];

#[cfg(windows)]
const OIDN_MAIN: &str = "OpenImageDenoise.dll";
#[cfg(target_os = "macos")]
const OIDN_MAIN: &str = "libOpenImageDenoise.2.dylib";
#[cfg(not(any(windows, target_os = "macos")))]
const OIDN_MAIN: &str = "libOpenImageDenoise.so.2";

const COMFY_MAIN: &str = "ComfyUI_windows_portable/ComfyUI/main.py";
const COMFY_VERSION: &str = "0.50.0";
const COMFY_LICENSE: &str = "GPL-3.0";
const COMFY_SOURCE: &str = "https://github.com/Comfy-Org/ComfyUI";

/// Its makers have ready ones for Windows only; elsewhere the user installs
/// it as they describe, and PeltIt finds it.
#[cfg(all(windows, target_arch = "x86_64"))]
mod portable {
    use super::{Fetch, Hash, Take};

    pub const NVIDIA: &[Fetch] = &[Fetch {
        url: "https://github.com/Comfy-Org/ComfyUI/releases/download/v0.50.0/ComfyUI_windows_portable_nvidia.7z",
        bytes: 1_970_315_900,
        hash: Hash::Sha256("ee186ed7678eba4ce4afde6c1d4c0ff8eff708043fa7bf926c2bdb28e7b59f1d"),
        take: Take::Seven,
    }];
    pub const AMD: &[Fetch] = &[Fetch {
        url: "https://github.com/Comfy-Org/ComfyUI/releases/download/v0.50.0/ComfyUI_windows_portable_amd.7z",
        bytes: 1_587_621_825,
        hash: Hash::Sha256("e225d57f159956f0625d7118ce92f6a370e01d71751b7440c55cb3ed8baf7563"),
        take: Take::Seven,
    }];
    pub const INTEL: &[Fetch] = &[Fetch {
        url: "https://github.com/Comfy-Org/ComfyUI/releases/download/v0.50.0/ComfyUI_windows_portable_intel.7z",
        bytes: 1_403_003_776,
        hash: Hash::Sha256("85404bb9242ed73f56c0eef7eb67f766433632744ecd93bfbb4789f6a146bbc7"),
        take: Take::Seven,
    }];
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
mod portable {
    use super::Fetch;

    pub const NVIDIA: &[Fetch] = &[];
    pub const AMD: &[Fetch] = &[];
    pub const INTEL: &[Fetch] = &[];
}

pub static ITEMS: [Item; 11] = [
    Item {
        id: FAST,
        kind: Kind::Enlarge,
        name: "Real-ESRGAN general x4v3",
        version: "0.2.5",
        license: "BSD-3-Clause",
        source: "https://github.com/xinntao/Real-ESRGAN",
        files: &[Fetch {
            url: "https://huggingface.co/CoderViking/realesr-general-x4v3-onnx/resolve/c6a971706797c7502945a2b4c4274fce4900d4ab/realesr-general-x4v3.onnx",
            bytes: 4_866_417,
            hash: Hash::Sha256("1940a93ee08283a0a7286183186357b1688fe9fa8ede74604b424586aaddf112"),
            take: Take::File("realesr-general-x4v3.onnx"),
        }],
        main: "realesr-general-x4v3.onnx",
        needs: Some(RUNTIME),
    },
    Item {
        id: FINE,
        kind: Kind::Enlarge,
        name: "Real-ESRGAN x4plus",
        version: "0.1.0",
        license: "BSD-3-Clause",
        source: "https://github.com/xinntao/Real-ESRGAN",
        files: &[Fetch {
            url: "https://huggingface.co/bukuroo/RealESRGAN-ONNX/resolve/e45e9be5844c286aefee70aeabf99917cef1c9f2/real-esrgan-x4plus-128.onnx",
            bytes: 67_160_311,
            hash: Hash::Sha256("6a6f4a3d58553d40fdd443d9e5f4b2deb9b52bef1ec2947700fc2167ac876c7d"),
            take: Take::File("real-esrgan-x4plus-128.onnx"),
        }],
        main: "real-esrgan-x4plus-128.onnx",
        needs: Some(RUNTIME),
    },
    Item {
        id: OIDN,
        kind: Kind::Denoise,
        name: "Intel Open Image Denoise",
        version: "2.5.1",
        license: "Apache-2.0",
        source: "https://www.openimagedenoise.org",
        files: OIDN_ALL,
        main: OIDN_MAIN,
        needs: None,
    },
    Item {
        id: RUNTIME,
        kind: Kind::Runtime,
        name: if cfg!(windows) {
            "ONNX Runtime + DirectML"
        } else {
            "ONNX Runtime"
        },
        version: "1.24.4",
        license: if cfg!(windows) {
            "MIT, Microsoft DirectML"
        } else {
            "MIT"
        },
        source: "https://onnxruntime.ai",
        files: ORT_ALL,
        main: ORT_MAIN,
        needs: None,
    },
    Item {
        id: COMFY[0],
        kind: Kind::Program,
        name: "ComfyUI (NVIDIA)",
        version: COMFY_VERSION,
        license: COMFY_LICENSE,
        source: COMFY_SOURCE,
        files: portable::NVIDIA,
        main: COMFY_MAIN,
        needs: None,
    },
    Item {
        id: COMFY[1],
        kind: Kind::Program,
        name: "ComfyUI (AMD)",
        version: COMFY_VERSION,
        license: COMFY_LICENSE,
        source: COMFY_SOURCE,
        files: portable::AMD,
        main: COMFY_MAIN,
        needs: None,
    },
    Item {
        id: COMFY[2],
        kind: Kind::Program,
        name: "ComfyUI (Intel)",
        version: COMFY_VERSION,
        license: COMFY_LICENSE,
        source: COMFY_SOURCE,
        files: portable::INTEL,
        main: COMFY_MAIN,
        needs: None,
    },
    Item {
        id: SDXL,
        kind: Kind::Draw,
        name: "Stable Diffusion XL 1.0",
        version: "1.0",
        license: "CreativeML Open RAIL++-M",
        source: "https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0",
        files: &[Fetch {
            url: "https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0/resolve/462165984030d82259a11f4367a4eed129e94a7b/sd_xl_base_1.0.safetensors",
            bytes: 6_938_078_334,
            hash: Hash::Sha256("31e35c80fc4829d14f90153f4c74cd59c90b779f6afe05a74cd6120b893f7e5b"),
            take: Take::File("sd_xl_base_1.0.safetensors"),
        }],
        main: "sd_xl_base_1.0.safetensors",
        needs: Some(SDXL_SHAPE),
    },
    Item {
        id: SDXL_SHAPE,
        kind: Kind::Draw,
        name: "ControlNet Union SDXL",
        version: "1.0",
        license: "Apache-2.0",
        source: "https://huggingface.co/xinsir/controlnet-union-sdxl-1.0",
        files: &[Fetch {
            url: "https://huggingface.co/xinsir/controlnet-union-sdxl-1.0/resolve/801a4a3fa3d4c936f4feea95b98607bc6726f80c/diffusion_pytorch_model.safetensors",
            bytes: 2_512_030_408,
            hash: Hash::Sha256("a9e13fd61f3193887791c8a0dd07a07202174dc47d5ddaea94ea1344f07c7467"),
            take: Take::File("controlnet-union-sdxl-1.0.safetensors"),
        }],
        main: "controlnet-union-sdxl-1.0.safetensors",
        needs: None,
    },
    Item {
        id: SD15,
        kind: Kind::Draw,
        name: "Stable Diffusion 1.5",
        version: "1.5",
        license: "CreativeML Open RAIL-M",
        source: "https://huggingface.co/Comfy-Org/stable-diffusion-1.5",
        files: &[Fetch {
            url: "https://huggingface.co/Comfy-Org/stable-diffusion-1.5/resolve/9cfd069101959ca3828bf9c04a4419870832b74f/v1-5-pruned-emaonly-fp16.safetensors",
            bytes: 2_132_696_762,
            hash: Hash::Sha256("e9476a13728cd75d8279f6ec8bad753a66a1957ca375a1464dc63b37db6e3916"),
            take: Take::File("v1-5-pruned-emaonly-fp16.safetensors"),
        }],
        main: "v1-5-pruned-emaonly-fp16.safetensors",
        needs: Some(SD15_SHAPE),
    },
    Item {
        id: SD15_SHAPE,
        kind: Kind::Draw,
        name: "ControlNet Depth 1.5",
        version: "1.1",
        license: "Open RAIL",
        source: "https://huggingface.co/lllyasviel/ControlNet-v1-1",
        files: &[Fetch {
            url: "https://huggingface.co/comfyanonymous/ControlNet-v1-1_fp16_safetensors/resolve/ab830a51c5c573a5b85bfdbaa3ae0ab7e1baf5f7/control_v11f1p_sd15_depth_fp16.safetensors",
            bytes: 722_601_100,
            hash: Hash::Sha256("1c4a79aa52fb63f607cb9ff479ea5aa1923b6ceb21267bd14b69bd05d7b617be"),
            take: Take::File("control_v11f1p_sd15_depth_fp16.safetensors"),
        }],
        main: "control_v11f1p_sd15_depth_fp16.safetensors",
        needs: None,
    },
];

pub fn find(id: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.id == id)
}
