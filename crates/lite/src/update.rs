//! The desktop asks its bundled Lite for a signed check or an explicitly requested file.
mod guard;
mod replace;

use crate::{config, install, secrets::Secrets};
use monoize_update::{Error, Manifest, Update};
use serde::Deserialize;
use serde_json::json;
use std::{fs, io::Write, path::Path, time::Duration};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DAY: Duration = Duration::from_secs(86400);

#[derive(Deserialize, Default)]
struct Options {
    check_updates: Option<bool>,
    proxy_url: Option<String>,
}

fn options(path: Option<&Path>) -> Options {
    path.and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| toml::from_str(&crate::files::body(&text)).ok())
        .unwrap_or_default()
}

fn client(options: Options) -> Result<reqwest::Client, Error> {
    monoize_core::upstream_websocket::ensure_rustls_crypto_provider();
    let proxy = config::proxy_url(options.proxy_url, &mut Secrets::default())
        .map_err(|_| Error::Network)?;
    let mut builder = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .referer(false);
    if let Some(url) = proxy {
        builder = builder.proxy(reqwest::Proxy::all(url).map_err(|_| Error::Network)?);
    }
    builder.build().map_err(|_| Error::Network)
}

fn runtime() -> Result<tokio::runtime::Runtime, Error> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

/// The mtime of the lock file records even a failed attempt. Never cache unsigned JSON.
async fn check(http: &reqwest::Client, daily: bool) -> Result<Manifest, Error> {
    let dir = monoize_control::config_dir()
        .ok_or(Error::Io)?
        .join("updates");
    fs::create_dir_all(&dir)?;
    let path = dir.join("latest.signed");
    let attempts = dir.join("attempt");
    let cached = || {
        if fs::metadata(&path)?.len() > 65536 + 64 {
            return Err(Error::Manifest);
        }
        Manifest::verify(fs::read(&path)?)
    };
    let mut lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&attempts)?;
    if daily {
        if lock.try_lock().is_err() {
            return cached().map_err(|_| Error::Unavailable);
        }
        let meta = lock.metadata()?;
        if meta.len() != 0 && meta.modified()?.elapsed().is_ok_and(|d| d < DAY) {
            return cached().map_err(|_| Error::Unavailable);
        }
    } else {
        lock.lock()?;
    }
    lock.write_all(b"1")?;
    let manifest = Manifest::fetch(http).await?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(manifest.signed_bytes())?;
    temp.persist(path).map_err(|_| Error::Io)?;
    Ok(manifest)
}

pub(super) fn status(config: &Path, standalone: bool) {
    let settings = options(Some(config));
    if settings.check_updates == Some(false) {
        return;
    }
    let (Ok(rt), Ok(http), Some(target)) =
        (runtime(), client(settings), monoize_update::native_target())
    else {
        return;
    };
    let Ok(manifest) = rt.block_on(check(&http, true)) else {
        return;
    };
    let product = if standalone {
        "monoize-lite"
    } else {
        "monoize"
    };
    if let Ok(Some(update)) = manifest.newer(product, target, CURRENT) {
        let how = if standalone {
            "monoize-lite update"
        } else {
            "https://monoize.dev/en/docs/upgrade"
        };
        println!("  {product} {} available: {how}", update.version);
    }
}

fn desktop_update<'a>(
    manifest: &'a Manifest,
    format: Option<&str>,
) -> Result<Option<Update<'a>>, Error> {
    let select = |target: &str| manifest.newer("monoize-desktop", target, CURRENT);
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => select("windows-x64-setup.exe"),
        ("macos", "aarch64") => select("macos-arm64.dmg"),
        ("linux", arch @ ("x86_64" | "aarch64")) => {
            let arch = if arch == "x86_64" { "x64" } else { "arm64" };
            if let Some(format) = format {
                return select(&format!("linux-{arch}.{format}"));
            }
            let mut update = match select(&format!("linux-{arch}.deb")) {
                Err(Error::Unavailable) => select(&format!("linux-{arch}.rpm"))?,
                result => result?,
            };
            if let Some(update) = &mut update {
                update.download_url = update.notes_url.into();
            }
            Ok(update)
        }
        _ => Err(Error::Unavailable),
    }
}

async fn desktop(
    http: &reqwest::Client,
    exe: &Path,
    daily: bool,
    download: Option<&str>,
) -> Result<(), Error> {
    let format = replace::package_owner(exe).map(|(format, _)| format);
    let manifest = check(http, daily).await?;
    let Some(update) = desktop_update(&manifest, format)? else {
        if download.is_some() {
            return Err(Error::Unavailable);
        }
        println!("{}", json!({"status":"current"}));
        return Ok(());
    };
    let mut reply = serde_json::to_value(&update).map_err(|_| Error::Manifest)?;
    reply["format"] = json!(format);
    reply["status"] = json!("available");
    if let Some(version) = download {
        if version != update.version || cfg!(target_os = "linux") && format.is_none() {
            return Err(Error::Unavailable);
        }
        let dir = tempfile::Builder::new()
            .prefix("monoize-desktop-")
            .tempdir()?;
        let path = dir.path().join(update.filename());
        let mut file = tokio::fs::File::create_new(&path).await?;
        let mut last = 0;
        update
            .download(http, &mut file, |received, size| {
                if received == size || received - last >= 256 * 1024 {
                    println!(
                        "{}",
                        json!({"status":"progress","received":received,"size":size})
                    );
                    last = received;
                }
            })
            .await?;
        file.sync_all().await?;
        drop(file);
        reply["status"] = json!("downloaded");
        reply["path"] = json!(path);
        let _ = dir.keep();
    }
    println!("{reply}");
    Ok(())
}

fn notify(state: &str) {
    println!("{}", json!({"status":state}));
}

fn run_desktop(args: &[String], exe: &Path, settings: Options) -> Result<(), Error> {
    let (daily, download) = match args {
        [flag] if flag == "--daily" => (true, None),
        [flag] if flag == "--check" => (false, None),
        [flag, version] if flag == "--download" => (false, Some(version.as_str())),
        _ => return Err(Error::Unavailable),
    };
    if daily && settings.check_updates == Some(false) {
        notify("disabled");
        return Ok(());
    }
    let result = runtime()?.block_on(desktop(&client(settings)?, exe, daily, download));
    if download.is_none() && matches!(result, Err(Error::Unavailable)) {
        notify("unavailable");
        return Ok(());
    }
    result
}

/// Handle the standalone binary's update command. Desktop errors are single code words.
pub fn update(args: &[String]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|_| "io")?;
    if let [flag] = args
        && flag == "--guard"
    {
        return guard::watch(&exe);
    }
    let config = std::env::var_os("MONOIZE_LITE_CONFIG")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(install::current_path)
        .or_else(crate::cli::user_config);
    let settings = options(config.as_deref());
    if args.first().is_some_and(|arg| arg == "--desktop") {
        return run_desktop(&args[1..], &exe, settings).map_err(|e| e.code().to_owned());
    }
    if !args.is_empty() {
        return Err("Usage: monoize-lite update".into());
    }
    if let Some(command) = replace::managed(&exe) {
        println!("This copy is managed externally. {command}");
        return Ok(());
    }
    let guard = guard::Guard::start(&exe)?;
    let rt = runtime().map_err(|e| e.code())?;
    let http = client(settings).map_err(|e| e.code())?;
    let manifest = rt.block_on(check(&http, false)).map_err(|e| e.code())?;
    let target = monoize_update::native_target().ok_or("Unsupported platform.")?;
    let Some(update) = manifest
        .newer("monoize-lite", target, CURRENT)
        .map_err(|e| e.code())?
    else {
        println!("Monoize Lite {CURRENT} is up to date.");
        return Ok(());
    };
    let result = replace::install(&exe, &rt, &http, &update, &guard.work);
    guard.complete(result.is_ok())?;
    result?;
    println!("Updated Monoize Lite to {}.", update.version);
    Ok(())
}
