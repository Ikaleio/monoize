use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn bundle(root: &Path, dir: &Path, output: &mut String) -> std::io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            bundle(root, &path, output)?;
        } else if kind.is_file() {
            let key = path
                .strip_prefix(root)
                .map_err(std::io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            output.push_str(&format!(
                "{key:?} => Some(&include_bytes!({path:?})[..]),\n"
            ));
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The macOS SDK re-exports these frameworks, but the Linux stubs name
    // only the original providers of CGDisplayCreateUUIDFromDisplayID and UCKeyTranslate.
    if env::var("CARGO_CFG_TARGET_OS")? == "macos" {
        println!("cargo:rustc-link-lib=framework=ColorSync");
        println!("cargo:rustc-link-lib=framework=CoreServices");
    }
    println!("cargo:rustc-check-cfg=cfg(desktop_dev)");
    println!("cargo:rerun-if-env-changed=MONOIZE_DESKTOP_DEV");
    if env::var("PROFILE")? == "debug" && env::var("MONOIZE_DESKTOP_DEV").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=desktop_dev");
        return Ok(());
    }
    let dist = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("No manifest directory")?)
        .join("../../frontend/dist-desktop");
    if !dist.join("index.html").is_file() {
        return Err(
            "Missing frontend/dist-desktop/index.html; run 'bun run build:desktop' in frontend/."
                .into(),
        );
    }
    println!("cargo:rerun-if-changed={}", dist.display());
    let mut source = String::from("match key {\n");
    bundle(&dist, &dist, &mut source)?;
    source.push_str("_ => None }");
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("No build output directory")?);
    fs::write(out.join("assets.rs"), source)?;
    Ok(())
}
