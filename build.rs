fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Bake the icon and version details into the .exe (taskbar, title bar,
    // Explorer, Task Manager).
    println!("cargo:rerun-if-changed=assets/viv.rc");
    println!("cargo:rerun-if-changed=assets/viv.ico");
    let version = env!("CARGO_PKG_VERSION");
    let commas = format!(
        "{},{},{},0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    embed_resource::compile(
        "assets/viv.rc",
        [
            format!("VIV_VERSION=\"{version}\""),
            format!("VIV_VERSION_COMMAS={commas}"),
        ],
    )
    .manifest_optional()
    .unwrap();

    #[cfg(windows)]
    shaders::compile();
}

/// Compile the lyrics background's shaders now, which takes a couple of
/// seconds, so the app starts with them ready.
#[cfg(windows)]
mod shaders {
    use std::{fs, path::Path};

    use windows::{
        Win32::Graphics::Direct3D::{
            Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile},
            ID3DBlob,
        },
        core::{PCSTR, s},
    };

    const PARTS: [&str; 2] = ["src/lyrics/swirl.hlsl", "src/lyrics/visuals.hlsl"];

    pub fn compile() {
        let mut source = String::new();
        for part in PARTS {
            println!("cargo:rerun-if-changed={part}");
            source += &fs::read_to_string(part).unwrap();
        }
        let out = std::env::var("OUT_DIR").unwrap();
        for (entry, target, file) in [
            (s!("vertex"), s!("vs_4_0"), "vertex.cso"),
            (s!("pixel"), s!("ps_4_0"), "pixel.cso"),
        ] {
            let code = one(&source, entry, target);
            fs::write(Path::new(&out).join(file), bytes(&code)).unwrap();
        }
    }

    fn one(source: &str, entry: PCSTR, target: PCSTR) -> ID3DBlob {
        let (mut code, mut errors) = (None, None);
        // SAFETY: the source is passed with its length, and the rest are locals.
        let done = unsafe {
            D3DCompile(
                source.as_ptr().cast(),
                source.len(),
                s!("swirl.hlsl"),
                None,
                None,
                entry,
                target,
                D3DCOMPILE_OPTIMIZATION_LEVEL3,
                0,
                &mut code,
                Some(&mut errors),
            )
        };
        if let Err(err) = done {
            let why = errors
                .as_ref()
                .map(|e| String::from_utf8_lossy(bytes(e)).into_owned());
            panic!(
                "the shader doesn't compile: {err}\n{}",
                why.unwrap_or_default()
            );
        }
        code.expect("no shader code")
    }

    fn bytes(blob: &ID3DBlob) -> &[u8] {
        // SAFETY: the blob owns this many bytes for as long as it is borrowed.
        unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
    }
}
