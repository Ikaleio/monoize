//! Cold launches only. An already-running app does not adopt a new environment.
use crate::{commands::Failure, connection};
use block2::RcBlock;
use monoize_control::{ClientAppKind, ClientKind, ClientLaunch};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSBundle, NSError, NSMutableDictionary, NSString};
use tokio::sync::{Mutex, mpsc};

struct App {
    name: &'static str,
    bundle_id: &'static str,
    endpoint: &'static str,
    env_prefix: &'static str,
}

pub async fn launch(client: ClientKind, app: ClientAppKind) -> Result<(), Failure> {
    let target = match (client, app) {
        (ClientKind::Agy, ClientAppKind::Desktop) => App {
            name: "Antigravity",
            bundle_id: "com.google.antigravity",
            endpoint: "/api/dashboard/clients/agy/launch?app=desktop",
            env_prefix: "AGY_LLM_GATEWAY_",
        },
        (ClientKind::Agy, ClientAppKind::Ide) => App {
            name: "Antigravity IDE",
            bundle_id: "com.google.antigravity-ide",
            endpoint: "/api/dashboard/clients/agy/launch?app=ide",
            env_prefix: "AGY_LLM_GATEWAY_",
        },
        (ClientKind::Kimi, ClientAppKind::Desktop) => App {
            name: "Kimi Code",
            bundle_id: "com.kimi.code.desktop",
            endpoint: "/api/dashboard/clients/kimi/launch?app=desktop",
            env_prefix: "KIMI_MODEL_",
        },
        _ => return Err(Failure::other("Unsupported application")),
    };
    target.launch().await
}

impl App {
    fn check_closed(&self) -> Result<(), Failure> {
        let id = NSString::from_str(self.bundle_id);
        if NSRunningApplication::runningApplicationsWithBundleIdentifier(&id).count() != 0 {
            return Err(Failure::running(self.name));
        }
        Ok(())
    }

    async fn launch(&self) -> Result<(), Failure> {
        static LAUNCH: Mutex<()> = Mutex::const_new(());
        let _guard = LAUNCH.lock().await;
        autoreleasepool(|_| self.check_closed())?;
        let launch = connection::app_launch(self.endpoint).await?;
        let mut completion = autoreleasepool(|_| self.open(launch))?;
        if completion.recv().await != Some(true) {
            return Err(Failure::other(format!("Could not open {}.", self.name)));
        }
        Ok(())
    }

    fn open(&self, launch: ClientLaunch) -> Result<mpsc::Receiver<bool>, Failure> {
        let bundle = NSBundle::bundleWithPath(&NSString::from_str(&launch.program))
            .filter(|b| {
                b.bundleIdentifier().as_deref() == Some(&*NSString::from_str(self.bundle_id))
            })
            .ok_or_else(|| Failure::other(format!("Could not find {}.", self.name)))?;
        let env = NSMutableDictionary::<NSString, NSString>::new();
        for (key, value) in launch.env {
            if !key.starts_with(self.env_prefix) {
                return Err(Failure::other("Unexpected launch setting"));
            }
            env.insert(&*NSString::from_str(&key), &NSString::from_str(&value));
        }
        let config = NSWorkspaceOpenConfiguration::configuration();
        config.setAllowsRunningApplicationSubstitution(false);
        config.setEnvironment(&env);
        let (tx, rx) = mpsc::channel(1);
        // Never forward NSError or the launch response to the page: either could contain the key.
        let completion =
            RcBlock::new(move |app: *mut NSRunningApplication, error: *mut NSError| {
                _ = tx.try_send(!app.is_null() && error.is_null());
            });
        self.check_closed()?;
        NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
            &bundle.bundleURL(),
            &config,
            Some(&completion),
        );
        Ok(rx)
    }
}
