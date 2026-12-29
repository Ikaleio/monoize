use crate::{Action, Proxy};
use anyhow::{Context, Result};
use interprocess::local_socket::{Listener, ListenerOptions, Stream, prelude::*};
use std::{fs, thread};

// This listener carries no commands or data. Connecting merely raises the window.
pub fn claim() -> Result<Option<Listener>> {
    let dir = monoize_control::config_dir()
        .context("Missing home directory")?
        .join("run");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&dir)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("desktop.lock"))?;
    lock.lock()?;
    #[cfg(unix)]
    let name = dir
        .join("desktop.sock")
        .to_fs_name::<interprocess::local_socket::GenericFilePath>()?;
    #[cfg(windows)]
    let name = format!("monoize-desktop-{}", std::env::var("USERNAME")?)
        .to_ns_name::<interprocess::local_socket::GenericNamespaced>()?;
    if Stream::connect(name.clone()).is_ok() {
        return Ok(None);
    }
    Ok(Some(
        ListenerOptions::new()
            .name(name)
            .try_overwrite(true)
            .create_sync()?,
    ))
}

pub fn listen(listener: Listener, proxy: Proxy) -> Result<()> {
    thread::Builder::new()
        .name("reopen".into())
        .spawn(move || {
            for connection in listener.incoming() {
                if connection.is_err() || proxy.send_event(Action::Open).is_err() {
                    break;
                }
            }
        })?;
    Ok(())
}
