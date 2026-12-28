// SPDX-License-Identifier: Apache-2.0

//! What can be downloaded: exact files, each with its address, size and
//! hash. Nothing is fetched until the user asks for it (MY-82 rule 14).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Runs the models that make textures larger.
    Runtime,
    Enlarge,
    Denoise,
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
}

pub const RUNTIME: &str = "onnxruntime";
pub const FAST: &str = "realesr-general-x4v3";
pub const FINE: &str = "realesrgan-x4plus";
pub const OIDN: &str = "oidn";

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

pub static ITEMS: [Item; 4] = [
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
];

pub fn find(id: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.id == id)
}
