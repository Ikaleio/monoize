use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub version: String,
    /// Used by the CLI to avoid restarting another installation during a self-update.
    #[serde(default)]
    pub executable: Option<std::path::PathBuf>,
    /// Identifies the file content this state was read from.
    pub revision: String,
    pub config_path: std::path::PathBuf,
    pub health: Health,
    /// The address in the file.
    pub listen: String,
    /// The base URL that accepts requests now, without `/v1`.
    pub serving: Option<String>,
    /// Changes to worker thread counts need a restart. Listen addresses change live.
    pub restart_required: bool,
    #[serde(default)]
    pub draining: bool,
    pub active_profile: Option<String>,
    /// Exact model names a client can ask for now.
    pub models: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Health {
    Running,
    NeedsUpstream,
    /// Background services do not see variables exported in a shell.
    MissingVariable {
        upstream: String,
        variable: String,
    },
    /// The last valid configuration keeps serving when [`Service::serving`] is set.
    InvalidConfig {
        message: String,
    },
    ListenFailed {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub providers: Vec<String>,
    /// False when saving the upstream selection would replace settings from the file.
    pub editable: bool,
}

macro_rules! client_kinds {
    ($($variant:ident = $id:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum ClientKind { $(#[serde(rename=$id)] $variant),+ }

        impl ClientKind {
            /// Stable display order for clients in the local console.
            pub const ALL:&[Self]=&[$(Self::$variant),+];

            /// Stable ID used by the CLI and dashboard.
            pub fn as_str(&self) -> &'static str {
                match self { $(Self::$variant => $id),+ }
            }
        }

        impl std::str::FromStr for ClientKind {
            type Err = String;
            fn from_str(value:&str) -> Result<Self,Self::Err> {
                match value {
                    $($id => Ok(Self::$variant),)+
                    _=>Err(format!("Choose one of: {}.",[$($id),+].join(", "))),
                }
            }
        }
    };
}

client_kinds! {
    ClaudeCode = "claude_code", ClaudeDesktop = "claude_desktop", Codex = "codex",
    Omp = "omp", Pi = "pi", Opencode = "opencode", Fx = "fx", Agy = "agy",
    Kimi = "kimi", Zcode = "zcode", Dsh = "dsh",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientMode {
    Launch,
    Beside,
    Default,
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientStatus {
    Current,
    Changed,
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClientFile {
    pub path: String,
    /// Only managed settings. Credentials are masked even on the private socket.
    /// Empty for a file that belongs to Monoize as a whole.
    pub change: String,
    pub status: ClientStatus,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClientOption {
    pub id: String,
    pub kind: String,
    pub choices: Vec<String>,
    pub value: Option<String>,
    pub required: bool,
    /// The corresponding key rule is no longer managed by the client page.
    pub changed_by_user: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClientApp {
    pub kind: ClientAppKind,
    pub name: String,
    pub launchable: bool,
    pub installed: bool,
    pub version: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientAppKind {
    Cli,
    Desktop,
    Ide,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClientState {
    pub client: ClientKind,
    pub name: String,
    pub apps: Vec<ClientApp>,
    pub modes: Vec<ClientMode>,
    pub active: Option<ClientMode>,
    /// The local file to import by hand, never an indication of import success.
    pub export_path: Option<String>,
    pub status: ClientStatus,
    pub key_id: Option<String>,
    pub last_used_at: Option<String>,
    pub options: Vec<ClientOption>,
    pub files: Vec<ClientFile>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientSettings {
    pub mode: ClientMode,
    #[serde(default)]
    pub options: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
pub struct ClientPreview {
    pub revision: String,
    pub files: Vec<ClientFile>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct ClientUndo {
    pub kept_keys: Vec<String>,
    pub errors: Vec<String>,
}

/// For the local CLI only. Environment values may contain credentials.
#[derive(Default, Serialize, Deserialize)]
pub struct ClientLaunch {
    pub program: String,
    pub args: Vec<String>,
    pub unset_env: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
}

/// A null name returns to the top-level configuration.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectProfile {
    pub name: Option<String>,
}
