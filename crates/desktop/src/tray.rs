use crate::service::{Profile, Service};
use crate::{Action, Proxy, preferences::Language};
use anyhow::Result;
use monoize_control::{ClientKind, Health};
use std::sync::Arc;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem as Native};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct Tray {
    icon: TrayIcon,
    pub clients: Vec<(ClientKind, String)>,
    #[cfg(target_os = "macos")]
    application: Menu,
    labels: Labels,
}

impl Tray {
    pub fn new(language: Language, proxy: &Proxy) -> Result<Self> {
        let proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let action = match event.id.0.as_str() {
                "open" => Action::Open,
                "quit" => Action::Quit,
                "settings" => Action::Settings,
                "default" => Action::Switch(None),
                key => {
                    if let Some(id) = key.strip_prefix("launch:") {
                        let Ok(client) = id.parse() else { return };
                        Action::Launch(client)
                    } else if let Some(name) = key.strip_prefix("profile:") {
                        Action::Switch(Some(name.into()))
                    } else {
                        return;
                    }
                }
            };
            _ = proxy.send_event(action);
        })));
        // A StatusNotifier host can use a dark panel even with a light GTK theme.
        #[cfg(target_os = "linux")]
        let icon = Icon::from_rgba(include_bytes!("../assets/tray-linux.rgba").to_vec(), 42, 42)?;
        // The menu bar shows the image at its full size, so the margin is part of it.
        #[cfg(target_os = "macos")]
        let icon = Icon::from_rgba(include_bytes!("../assets/tray-macos.rgba").to_vec(), 36, 36)?;
        #[cfg(target_os = "windows")]
        let icon = Icon::from_rgba(include_bytes!("../assets/tray.rgba").to_vec(), 36, 36)?;
        let labels = labels(language);
        #[cfg(target_os = "macos")]
        let builder = TrayIconBuilder::new().with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = TrayIconBuilder::new().with_icon(icon);
        Ok(Self {
            icon: builder
                .with_tooltip("Monoize")
                .with_menu(Box::new(labels.menu(None, &[], &[])?))
                .build()?,
            #[cfg(target_os = "macos")]
            application: labels.application()?,
            clients: Vec::new(),
            labels,
        })
    }

    pub fn language(&mut self, language: Language) -> Result<()> {
        self.labels = labels(language);
        #[cfg(target_os = "macos")]
        {
            self.application = self.labels.application()?;
        }
        Ok(())
    }

    pub fn update(&self, state: Option<&Service>, profiles: &[Profile]) -> Result<()> {
        self.icon.set_menu(Some(Box::new(self.labels.menu(
            state,
            profiles,
            &self.clients,
        )?)));
        Ok(())
    }
}

struct Labels {
    open: &'static str,
    quit: &'static str,
    settings: &'static str,
    launch: &'static str,
    all: &'static str,
    offline: &'static str,
    running: &'static str,
    no_provider: &'static str,
    key_missing: &'static str,
    config_error: &'static str,
    address_failed: &'static str,
    restart: &'static str,
    #[cfg(target_os = "macos")]
    edit: &'static str,
    #[cfg(target_os = "macos")]
    window: &'static str,
}

fn labels(language: Language) -> Labels {
    use Language::*;
    let lang = language.resolved();
    let text = |en, zh, tw, ja| match lang {
        Chinese => zh,
        Traditional => tw,
        Japanese => ja,
        _ => en,
    };
    Labels {
        open: text(
            "Open Monoize",
            "打开 Monoize",
            "開啟 Monoize",
            "Monoize を開く",
        ),
        quit: text(
            "Quit Monoize",
            "退出 Monoize",
            "結束 Monoize",
            "Monoize を終了",
        ),
        settings: text(
            "System Settings…",
            "系统设置…",
            "系統設定…",
            "システム設定…",
        ),
        launch: text("Launch", "启动", "啟動", "起動"),
        all: text(
            "All Providers",
            "全部 Provider",
            "所有 Provider",
            "すべての Provider",
        ),
        offline: text("Not running", "未运行", "未執行", "停止中"),
        running: text("Running", "运行中", "執行中", "稼働中"),
        restart: text("Restart needed", "需要重启", "需要重新啟動", "再起動が必要"),
        no_provider: text(
            "No Provider yet",
            "还没有 Provider",
            "還沒有 Provider",
            "Provider 未設定",
        ),
        key_missing: text("Key missing", "缺少密钥", "缺少金鑰", "キーがありません"),
        config_error: text(
            "Config file error",
            "配置文件有误",
            "設定檔有誤",
            "設定ファイルのエラー",
        ),
        address_failed: text(
            "Address unavailable",
            "地址不可用",
            "位址無法使用",
            "アドレス使用不可",
        ),
        #[cfg(target_os = "macos")]
        edit: text("Edit", "编辑", "編輯", "編集"),
        #[cfg(target_os = "macos")]
        window: text("Window", "窗口", "視窗", "ウインドウ"),
    }
}

impl Labels {
    fn menu(
        &self,
        state: Option<&Service>,
        profiles: &[Profile],
        clients: &[(ClientKind, String)],
    ) -> Result<Menu> {
        let status = match state.map(|s| &s.health) {
            None => self.offline,
            Some(Health::NeedsUpstream) => self.no_provider,
            Some(Health::MissingVariable { .. }) => self.key_missing,
            Some(Health::InvalidConfig { .. }) => self.config_error,
            Some(Health::ListenFailed { .. }) => self.address_failed,
            Some(Health::Running) if state.is_some_and(|s| s.restart_required) => self.restart,
            Some(Health::Running) => self.running,
        };
        let status = match state {
            Some(s) => format!("{status} · {}", s.serving.as_deref().unwrap_or(&s.listen)),
            None => status.to_owned(),
        };
        let menu = Menu::with_items(&[
            &MenuItem::new(status, false, None),
            &MenuItem::with_id("open", self.open, true, None),
            &MenuItem::with_id("settings", self.settings, true, None),
        ])?;
        if !clients.is_empty() {
            let launch = tray_icon::menu::Submenu::new(self.launch, true);
            for (kind, name) in clients {
                let id = format!("launch:{}", kind.as_str());
                launch.append(&MenuItem::with_id(id, name, true, None))?;
            }
            menu.append(&launch)?;
        }
        if let Some(state) = state
            && !profiles.is_empty()
        {
            menu.append(&Native::separator())?;
            menu.append(&CheckMenuItem::with_id(
                "default",
                self.all,
                state.active_profile.is_some(),
                state.active_profile.is_none(),
                None,
            ))?;
            for profile in profiles {
                let active = state.active_profile.as_ref() == Some(&profile.name);
                menu.append(&CheckMenuItem::with_id(
                    format!("profile:{}", profile.name),
                    profile.name.replace('&', "&&"),
                    !active,
                    active,
                    None,
                ))?;
            }
        }
        menu.append_items(&[
            &Native::separator(),
            &MenuItem::with_id("quit", self.quit, true, None),
        ])?;
        Ok(menu)
    }

    #[cfg(target_os = "macos")]
    fn application(&self) -> Result<Menu> {
        use tray_icon::menu::{
            Submenu,
            accelerator::{Accelerator, CMD_OR_CTRL, Code},
        };
        let app = Submenu::new("Monoize", true);
        app.append_items(&[
            &MenuItem::with_id(
                "settings",
                self.settings,
                true,
                Some(Accelerator::new(CMD_OR_CTRL, Code::Comma)),
            ),
            &Native::separator(),
            &Native::hide(None),
            &Native::hide_others(None),
            &Native::separator(),
            &MenuItem::with_id(
                "quit",
                self.quit,
                true,
                Some(Accelerator::new(CMD_OR_CTRL, Code::KeyQ)),
            ),
        ])?;
        let edit = Submenu::new(self.edit, true);
        edit.append_items(&[
            &Native::undo(None),
            &Native::redo(None),
            &Native::separator(),
            &Native::cut(None),
            &Native::copy(None),
            &Native::paste(None),
            &Native::select_all(None),
        ])?;
        let window = Submenu::new(self.window, true);
        window.append_items(&[&Native::minimize(None), &Native::close_window(None)])?;
        let menu = Menu::with_items(&[&app, &edit, &window])?;
        menu.init_for_nsapp();
        Ok(menu)
    }
}
