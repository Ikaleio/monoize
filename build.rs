use std::path::PathBuf;
use std::process::Command;

fn run_command(command: &mut Command, label: &str) {
    let status = command.status().unwrap_or_else(|err| {
        panic!("failed to spawn {label}: {err}");
    });
    if !status.success() {
        panic!("{label} failed with status {status}");
    }
}

fn main() {
    let profile = std::env::var("PROFILE").unwrap_or_default();

    if profile != "release" {
        return;
    }

    println!("cargo:rustc-cfg=embed_frontend");
    println!("cargo:rerun-if-env-changed=MONOIZE_PREBUILT_FRONTEND");

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let frontend_dir = PathBuf::from(manifest_dir).join("frontend");

    if std::env::var("MONOIZE_PREBUILT_FRONTEND").as_deref() == Ok("1") {
        let index_html = frontend_dir.join("dist").join("index.html");
        assert!(
            index_html.is_file(),
            "MONOIZE_PREBUILT_FRONTEND=1 requires prebuilt {}",
            index_html.display()
        );
        println!("cargo:rerun-if-changed=frontend/dist");
        return;
    }

    println!("cargo:rerun-if-changed=frontend/index.html");
    println!("cargo:rerun-if-changed=frontend/package.json");
    println!("cargo:rerun-if-changed=frontend/bunfig.toml");
    println!("cargo:rerun-if-changed=frontend/bun.lock");
    println!("cargo:rerun-if-changed=frontend/tsconfig.json");
    println!("cargo:rerun-if-changed=frontend/tsconfig.app.json");
    println!("cargo:rerun-if-changed=frontend/tsconfig.node.json");
    println!("cargo:rerun-if-changed=frontend/vite.config.ts");
    println!("cargo:rerun-if-changed=frontend/vite.desktop.ts");
    println!("cargo:rerun-if-changed=frontend/vite.features.ts");
    println!("cargo:rerun-if-changed=frontend/vite.texts.ts");
    println!("cargo:rerun-if-changed=frontend/tailwind.config.cjs");
    println!("cargo:rerun-if-changed=frontend/postcss.config.js");
    println!("cargo:rerun-if-changed=frontend/components.json");
    println!("cargo:rerun-if-changed=frontend/public");
    println!("cargo:rerun-if-changed=frontend/src");

    // The page names its commit, so it has to follow HEAD even when none of its own files changed.
    if let Ok(git) = Command::new("git")
        .args(["rev-parse", "--git-path", "logs/HEAD"])
        .output()
    {
        let log = PathBuf::from(String::from_utf8_lossy(&git.stdout).trim());
        if log.is_file() {
            println!("cargo:rerun-if-changed={}", log.display());
        }
    }

    let mut install = Command::new("bun");
    install.arg("install").current_dir(&frontend_dir);
    run_command(&mut install, "bun install");

    let mut build = Command::new("bun");
    build.arg("run").arg("build").current_dir(&frontend_dir);
    run_command(&mut build, "bun run build");
}
