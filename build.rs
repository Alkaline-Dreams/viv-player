fn main() {
    credits::write();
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

/// Compile the shaders now, which takes a couple of seconds, so the app starts with
/// them ready.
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

    pub fn compile() {
        program(
            &["src/lyrics/swirl.hlsl", "src/lyrics/visuals.hlsl"],
            &[
                (s!("vertex"), s!("vs_4_0"), "vertex.cso"),
                (s!("pixel"), s!("ps_4_0"), "pixel.cso"),
                (s!("window"), s!("ps_4_0"), "window.cso"),
            ],
        );
        program(
            &["src/ui/glyphs.hlsl", "src/lyrics/wipe.hlsl"],
            &[
                (s!("vertex"), s!("vs_4_1"), "wipe_vertex.cso"),
                (s!("pixel"), s!("ps_4_1"), "wipe_pixel.cso"),
            ],
        );
        program(
            &["src/ui/glyphs.hlsl", "src/ui/scrolling_title.hlsl"],
            &[
                (s!("vertex"), s!("vs_4_1"), "title_vertex.cso"),
                (s!("pixel"), s!("ps_4_1"), "title_pixel.cso"),
            ],
        );
        program(
            &["src/ui/glyphs.hlsl", "src/ui/playing_bars.hlsl"],
            &[
                (s!("vertex"), s!("vs_4_1"), "bars_vertex.cso"),
                (s!("pixel"), s!("ps_4_1"), "bars_pixel.cso"),
            ],
        );
    }

    /// Compile what these files are together: each entry point, for what, and the
    /// name for the result.
    fn program(parts: &[&str], entries: &[(PCSTR, PCSTR, &str)]) {
        let mut source = String::new();
        for part in parts {
            println!("cargo:rerun-if-changed={part}");
            source += &fs::read_to_string(part).unwrap();
        }
        let out = std::env::var("OUT_DIR").unwrap();
        for &(entry, target, file) in entries {
            let code = one(&source, &parts.join(" + "), entry, target);
            fs::write(Path::new(&out).join(file), bytes(&code)).unwrap();
        }
    }

    fn one(source: &str, name: &str, entry: PCSTR, target: PCSTR) -> ID3DBlob {
        let (mut code, mut errors) = (None, None);
        // SAFETY: the source is passed with its length, and the rest are locals.
        let done = unsafe {
            D3DCompile(
                source.as_ptr().cast(),
                source.len(),
                None,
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
            panic!("{name} doesn't compile: {err}\n{}", why.unwrap_or_default());
        }
        code.expect("no shader code")
    }

    fn bytes(blob: &ID3DBlob) -> &[u8] {
        // SAFETY: the blob owns this many bytes for as long as it is borrowed.
        unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
    }
}

/// The list of what the app is built from, with licenses, for the Credits in
/// Settings. Only the crates that end up in the app are listed: not ones used
/// just to build it or test it.
mod credits {
    use std::{
        collections::{BTreeMap, HashMap},
        env, fs,
        path::Path,
        process::Command,
    };

    use serde_json::Value;

    pub fn write() {
        println!("cargo:rerun-if-changed=Cargo.lock");
        println!("cargo:rerun-if-changed=Cargo.toml");
        let cargo = env::var("CARGO").unwrap();
        let target = env::var("TARGET").unwrap();
        let out = Command::new(cargo)
            .args(["metadata", "--format-version", "1", "--locked", "--offline"])
            .args(["--filter-platform", &target])
            .current_dir(env::var("CARGO_MANIFEST_DIR").unwrap())
            .output()
            .expect("cargo metadata didn't run");
        assert!(
            out.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let meta: Value = serde_json::from_slice(&out.stdout).unwrap();

        let packages: HashMap<&str, &Value> = meta["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["id"].as_str().unwrap(), p))
            .collect();
        let nodes: HashMap<&str, &Value> = meta["resolve"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| (n["id"].as_str().unwrap(), n))
            .collect();
        let root = meta["resolve"]["root"].as_str().unwrap();

        // Follow normal dependencies only, from the app down.
        let mut seen = vec![root];
        let mut next = vec![root];
        while let Some(id) = next.pop() {
            for dep in nodes[id]["deps"].as_array().unwrap() {
                let normal = dep["dep_kinds"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|k| k["kind"].is_null());
                let dep_id = dep["pkg"].as_str().unwrap();
                if normal && !seen.contains(&dep_id) {
                    seen.push(dep_id);
                    next.push(dep_id);
                }
            }
        }

        let mut lines = BTreeMap::new();
        for id in seen.into_iter().filter(|&id| id != root) {
            let p = packages[id];
            let text = |key: &str| p[key].as_str().unwrap_or_default().to_string();
            let name = text("name");
            let version = text("version");
            let license = match text("license") {
                l if l.is_empty() => "See its files".to_string(),
                l => l.replace(" OR ", " or ").replace('/', " or "),
            };
            let url = [text("repository"), text("homepage")]
                .into_iter()
                .find(|u| !u.is_empty())
                .unwrap_or_else(|| format!("https://crates.io/crates/{name}"));
            lines.insert(
                (name.to_lowercase(), version.clone()),
                format!("{name}\t{version}\t{license}\t{url}"),
            );
        }
        if target.contains("android") {
            // From android/app/build.gradle.kts.
            for (name, version) in [("core", "1.12.0"), ("core-splashscreen", "1.0.1")] {
                let name = format!("androidx.core:{name}");
                let url = "https://developer.android.com/jetpack/androidx";
                lines.insert(
                    (name.clone(), version.to_string()),
                    format!("{name}\t{version}\tApache-2.0\t{url}"),
                );
            }
        }
        let list: Vec<String> = lines.into_values().collect();
        let path = Path::new(&env::var("OUT_DIR").unwrap()).join("credits.tsv");
        fs::write(path, list.join("\n")).unwrap();
    }
}
