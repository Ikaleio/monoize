use crate::preferences::{Frame, Preferences};
use crate::{Action, Proxy};
use crate::{commands::Shell, streams};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

#[cfg(desktop_dev)]
const ENTRY: &str = "http://localhost:5174/";
#[cfg(not(desktop_dev))]
const ENTRY: &str = "monoize://localhost/";

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Message {
    Shell {
        id: u64,
        shell: Shell,
    },
    Update {
        desktop_update: crate::updates::Request,
    },
    Stream(streams::Input),
}

pub struct Page {
    pub streams: streams::Streams,
    web: WebView,
    pub window: Window,
    pub ready: bool,
}

fn trusted(url: &str) -> bool {
    #[cfg(all(windows, not(desktop_dev)))]
    let route = url
        .strip_prefix("http://monoize.localhost/")
        .or_else(|| url.strip_prefix(ENTRY));
    #[cfg(not(all(windows, not(desktop_dev))))]
    let route = url.strip_prefix(ENTRY);
    route.is_some_and(|route| {
        let path = route.split(['?', '#']).next().unwrap_or_default();
        matches!(path, "" | "index.html" | "dashboard") || path.starts_with("dashboard/")
    })
}

fn external(url: &str) {
    if (url.starts_with("https://") || url.starts_with("http://"))
        && let Err(e) = open::that_detached(url)
    {
        eprintln!("{e}");
    }
}

fn background(dark: bool) -> wry::RGBA {
    if dark {
        (17, 17, 17, 255)
    } else {
        (250, 250, 250, 255)
    }
}

impl Page {
    pub fn open(
        target: &EventLoopWindowTarget<Action>,
        proxy: Proxy,
        generation: u64,
        prefs: Preferences,
        frame: Option<Frame>,
    ) -> Result<Self> {
        let window = window(target, frame)?;
        let dark = prefs.dark(&window);
        let color = background(dark);
        window.set_background_color(Some(color));
        let init = json!({"preferences":prefs,"locale":sys_locale::get_locale().unwrap_or_default(),"dark":dark});
        #[cfg(not(desktop_dev))]
        let api_proxy = proxy.clone();
        let builder = WebViewBuilder::new()
            .with_incognito(true)
            .with_background_color(color)
            .with_initialization_script(format!("window.monoize={init};"))
            .with_navigation_handler(|url| {
                if trusted(&url) {
                    return true;
                }
                external(&url);
                false
            })
            .with_new_window_req_handler(|url, _| {
                external(&url);
                NewWindowResponse::Deny
            })
            .with_ipc_handler(move |request| {
                if trusted(&request.uri().to_string()) {
                    _ = proxy.send_event(Action::Page(generation, request.into_body()));
                }
            })
            .with_url(ENTRY);
        #[cfg(not(desktop_dev))]
        let builder = {
            let runtime = tokio::runtime::Handle::current();
            builder.with_asynchronous_custom_protocol(
                "monoize".into(),
                move |_, request, responder| {
                    if request.uri().path().starts_with(crate::connection::API) {
                        // Writes finish even if the window closes. Wry discards the late response.
                        let notify =
                            crate::assets::changes_clients(&request).then(|| api_proxy.clone());
                        runtime.spawn(async move {
                            let reply = crate::assets::api(request).await;
                            if reply.status().is_success()
                                && let Some(proxy) = notify
                            {
                                _ = proxy.send_event(Action::ClientsChanged);
                            }
                            responder.respond(reply);
                        });
                    } else {
                        responder.respond(crate::assets::serve(request.uri().path()));
                    }
                },
            )
        };
        #[cfg(target_os = "linux")]
        let web = {
            use tao::platform::unix::WindowExtUnix;
            use wry::WebViewBuilderExtUnix;
            let host = window
                .default_vbox()
                .ok_or_else(|| anyhow::anyhow!("Missing GTK container"))?;
            builder.build_gtk(host)?
        };
        #[cfg(not(target_os = "linux"))]
        let web = builder.build(&window)?;
        window.set_visible(true);
        window.set_focus();
        Ok(Self {
            web,
            window,
            ready: false,
            streams: streams::Streams::default(),
        })
    }

    pub fn theme(&self, prefs: Preferences) -> Result<()> {
        let color = background(prefs.dark(&self.window));
        self.window.set_background_color(Some(color));
        self.web.set_background_color(color)?;
        Ok(())
    }

    pub fn send(&self, detail: &impl Serialize) -> Result<()> {
        let value = serde_json::to_string(detail)?;
        self.web.evaluate_script(&format!(
            "window.dispatchEvent(new CustomEvent('monoize',{{detail:{value}}}))"
        ))?;
        Ok(())
    }
}

fn window(target: &EventLoopWindowTarget<Action>, frame: Option<Frame>) -> Result<Window> {
    let monitor = frame.and_then(|pos| {
        target.available_monitors().find(|m| {
            let start = m.position();
            let size = m.size();
            (pos.x.wrapping_sub(start.x) as u32) < size.width
                && (pos.y.wrapping_sub(start.y) as u32) < size.height
        })
    });
    let restore = monitor.is_some();
    let monitor = monitor.or_else(|| target.primary_monitor());
    let size = frame.map_or((1200, 800), |f| (f.width, f.height));
    let area = monitor
        .as_ref()
        .map(|m| m.size().to_logical::<u32>(m.scale_factor()));
    let (mut width, mut height) = size;
    if let Some(area) = area {
        width = width.min(area.width);
        height = height.min(area.height);
    }
    let builder = WindowBuilder::new();
    #[cfg(target_os = "linux")]
    let builder = builder.with_window_icon(Some(tao::window::Icon::from_rgba(
        include_bytes!("../assets/tray-linux.rgba").to_vec(),
        42,
        42,
    )?));
    #[cfg(windows)]
    let builder = {
        use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
        // Direct cargo builds have no installer resources.
        let icon = tao::window::Icon::from_resource(1, None).ok();
        builder
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
    };
    let compact = area.is_some_and(|area| height >= area.height || width >= area.width);
    let min_height = if compact { 600 } else { 680 };
    let requested = LogicalSize::new(width.max(960), height.max(min_height));
    let window = builder
        .with_title("Monoize")
        .with_visible(false)
        .with_inner_size(requested)
        .with_min_inner_size(LogicalSize::new(960, min_height))
        .build(target)?;
    if compact {
        // A monitor includes the Dock or taskbar. Let the window manager fit the frame.
        window.set_maximized(true);
    } else if let Some(monitor) = monitor {
        let origin = monitor.position();
        let area = monitor.size();
        let size = window.outer_size();
        // GTK reports the pre-layout size until the first draw.
        let min = requested.to_physical::<u32>(monitor.scale_factor());
        let dx = area.width.saturating_sub(size.width.max(min.width)) as i32;
        let dy = area.height.saturating_sub(size.height.max(min.height)) as i32;
        let (x, y) = match frame.filter(|_| restore) {
            Some(f) => (
                f.x.clamp(origin.x, origin.x + dx),
                f.y.clamp(origin.y, origin.y + dy),
            ),
            None => (origin.x + dx / 2, origin.y + dy / 2),
        };
        window.set_outer_position(PhysicalPosition::new(x, y));
    }
    Ok(window)
}
