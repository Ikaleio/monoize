use anyhow::{Context, Result};
use auto_launch::{AutoLaunch, AutoLaunchBuilder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tao::window::{Theme, Window};

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
pub enum Language {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh")]
    Chinese,
    #[serde(rename = "zh-TW")]
    Traditional,
    #[serde(rename = "ja")]
    Japanese,
}

impl Language {
    pub fn resolved(self) -> Self {
        if !matches!(self, Self::System) {
            return self;
        }
        let locale = sys_locale::get_locale()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if locale.starts_with("ja") {
            Self::Japanese
        } else if !locale.starts_with("zh") {
            Self::English
        } else if ["hant", "tw", "hk", "mo"]
            .iter()
            .any(|tag| locale.contains(tag))
        {
            Self::Traditional
        } else {
            Self::Chinese
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub language: Language,
    pub theme: Appearance,
    pub login: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Frame {
    pub fn capture(window: &Window) -> Option<Self> {
        if window.is_maximized() || window.is_minimized() {
            return None;
        }
        let pos = window.outer_position().ok()?;
        let size = window.inner_size().to_logical::<u32>(window.scale_factor());
        Some(Self {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        })
    }
    pub fn load() -> Option<Self> {
        read("frame").ok().flatten()
    }
    pub fn save(&self) -> Result<()> {
        write("frame", self)
    }
}

fn path(name: &str) -> Result<PathBuf> {
    let home = env::home_dir().context("Home directory unavailable")?;
    #[cfg(target_os = "macos")]
    let directory = home.join("Library/Preferences");
    #[cfg(windows)]
    let directory = home.join("AppData/Roaming/Monoize");
    #[cfg(not(any(target_os = "macos", windows)))]
    let directory = home.join(".config/monoize");
    Ok(directory.join(format!("io.monoize.desktop.{name}.json")))
}

/// Starts the app in the menu bar or the tray, without its window.
pub const BACKGROUND: &str = "--background";

fn login() -> Result<AutoLaunch> {
    let mut builder = AutoLaunchBuilder::new();
    builder
        .set_app_name("monoize-desktop")
        .set_app_path(
            env::current_exe()?
                .to_str()
                .context("Invalid application path")?,
        )
        .set_args(&[BACKGROUND]);
    #[cfg(windows)]
    builder.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
    Ok(builder.build()?)
}

fn read<T: DeserializeOwned>(name: &str) -> Result<Option<T>> {
    match fs::read(path(name)?) {
        Ok(data) => Ok(Some(serde_json::from_slice(&data)?)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn write(name: &str, value: &impl Serialize) -> Result<()> {
    let path = path(name)?;
    fs::create_dir_all(path.parent().context("Missing preferences directory")?)?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(value)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

pub fn folder(client: &str) -> Option<PathBuf> {
    read::<PathBuf>(&format!("folder-{client}"))
        .ok()
        .flatten()
        .filter(|dir| dir.is_dir())
}

pub fn remember_folder(client: &str, dir: &Path) -> Result<()> {
    write(&format!("folder-{client}"), &dir)
}

impl Preferences {
    pub fn load() -> Result<Self> {
        let mut prefs = read::<Self>("preferences")?.unwrap_or_default();
        prefs.login = login()?.is_enabled()?;
        Ok(prefs)
    }
    pub fn save(self) -> Result<()> {
        let item = login()?;
        if self.login != item.is_enabled()? {
            if self.login {
                item.enable()?;
            } else {
                item.disable()?;
            }
        }
        write("preferences", &self)
    }
    pub fn dark(self, window: &Window) -> bool {
        match self.theme {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => window.theme() == Theme::Dark,
        }
    }
}
