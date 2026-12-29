use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Error {
    pub code: ErrorCode,
    /// English detail for the log and for text the controller cannot translate.
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The file changed after the controller read it.
    ConfigConflict,
    ProviderConflict,
    Invalid,
    NotFound,
    AlreadyExists,
    /// A file could not be read or written.
    File,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub version: String,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    ClaudeCode,
    Codex,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClientState {
    pub client: ClientKind,
    pub installed: bool,
    pub config_path: String,
    pub connection: ClientConnection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ClientConnection {
    Disconnected,
    Connected {
        model: String,
        small_model: Option<String>,
    },
    /// Connected earlier, then changed by the user or another tool.
    Changed,
    /// The client's own file cannot be parsed, so it is left alone.
    Unreadable {
        message: String,
    },
}

/// Change the TCP bind address.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listen {
    pub listen: String,
}

/// A null name returns to the top-level configuration.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectProfile {
    pub name: Option<String>,
}

/// Ordered selection of configured providers.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveProfile {
    pub name: String,
    pub providers: Vec<String>,
}

/// Models written into the selected client's own settings.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectClient {
    pub model: String,
    pub small_model: Option<String>,
}
