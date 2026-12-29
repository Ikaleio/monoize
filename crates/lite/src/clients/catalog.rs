mod metadata;

use super::{Client, Error, Record, defaults, invalid, roles};
use crate::{
    auth::{CompiledLiteInbound, keys::Key},
    edit::View,
};
use monoize_control::{ClientKind, ClientOption, ClientSettings};
use monoize_core::{
    config::ProviderType,
    handlers::{ModelProfile, model_profile, model_profiles},
};

#[derive(Default)]
pub(super) struct Catalog {
    pub models: Vec<(String, ModelProfile)>,
    /// Image-only entries for clients registering an OpenAI image runner.
    pub images: Vec<String>,
    other_images: Vec<String>,
}

fn conversation(profile: &ModelProfile) -> bool {
    profile.protocol.is_some()
        && !profile.image_only
        && !matches!(
            profile.protocol,
            Some(
                ProviderType::OpenaiDecisions
                    | ProviderType::OpenrouterDecisions
                    | ProviderType::SystemOne
            )
        )
}

fn model_option(id: &str) -> bool {
    matches!(id, "model" | "small_model") || id.starts_with("role_")
}

impl Catalog {
    pub fn load(
        view: &View,
        key: Option<&Key>,
        wanted: Option<&ClientSettings>,
        rules: Option<&roles::Rules>,
    ) -> Result<Self, Error> {
        let Some(gateway) = &view.gateway else {
            return Ok(Self::default());
        };
        let mut auth = match key {
            Some(key) => key.auth.clone(),
            None => CompiledLiteInbound::new_client_auth(),
        };
        // A preview must use the policy being saved, not yesterday's key.
        if let Some(rules) = rules {
            auth.model_redirects.clone_from(&rules.compiled);
        }
        let rt = tokio::runtime::Handle::current();
        let mut models = rt
            .block_on(model_profiles(gateway, auth.clone()))
            .map_err(|_| invalid("Cannot read the model catalog."))?;
        let mut images = Vec::new();
        let mut other_images = Vec::new();
        models.retain(|(id, profile)| {
            if profile.image_generation.unwrap_or(profile.image_only) {
                if image_runner(profile) {
                    images.push(id.clone());
                } else {
                    other_images.push(id.clone());
                }
            }
            conversation(profile)
        });
        if let Some(settings) = wanted {
            for (id, value) in &settings.options {
                if id == "role_image"
                    || !model_option(id)
                    || models.iter().any(|(name, _)| name == value)
                {
                    continue;
                }
                let profile = rt
                    .block_on(model_profile(gateway, auth.clone(), value))
                    .map_err(|_| {
                        invalid(format!(
                            "Choose a model this key can use for {}.",
                            model_setting(id)
                        ))
                    })?;
                if !conversation(&profile) {
                    return Err(invalid(format!(
                        "Choose a conversation model for {}.",
                        model_setting(id)
                    )));
                }
                models.push((value.clone(), profile));
            }
        }
        if view.models_dev && models.iter().any(|(_, profile)| profile.needs_metadata()) {
            metadata::complete(gateway, &mut models, wanted.is_some());
        }
        Ok(Self {
            models,
            images,
            other_images,
        })
    }

    pub fn image_targets(&self) -> impl Iterator<Item = &String> {
        self.images.iter().chain(&self.other_images)
    }

    pub fn select<'a>(&'a self, settings: &ClientSettings) -> Option<&'a (String, ModelProfile)> {
        if let Some(value) = settings.options.get("model") {
            self.models.iter().find(|(id, _)| id == value)
        } else if self.models.len() == 1 {
            self.models.first()
        } else {
            None
        }
    }

    /// A single process-wide limit can protect unfamiliar model IDs, but must
    /// not shrink the selected conversation's window to that of a side task.
    pub fn context_ceiling(&self, settings: &ClientSettings, main: &ModelProfile) -> Option<i64> {
        let window = main.working_window()?;
        let mut foreign = !self.select(settings)?.0.starts_with("claude-");
        for (id, value) in &settings.options {
            if !model_option(id) {
                continue;
            }
            foreign |= !value.starts_with("claude-");
            let (_, profile) = self.models.iter().find(|(name, _)| name == value)?;
            if profile.working_window()? < window {
                return None;
            }
        }
        foreign.then_some(window)
    }

    pub fn options(
        &self,
        client: &Client,
        record: Option<&Record>,
        key: Option<&Key>,
    ) -> Vec<ClientOption> {
        let changed = roles::Ownership::changes(record, key);
        let fallback = defaults();
        let settings = record.map_or(&fallback, |r| &r.settings);
        let selected = self.select(settings).map(|(_, profile)| profile);
        client
            .options
            .iter()
            .copied()
            .chain(roles::table(client.kind).iter().map(|role| role.id))
            .filter_map(|id| {
                let changed_by_user = changed.contains(id);
                let choices = match id {
                    "role_image" if self.images.is_empty() && self.other_images.is_empty() => {
                        return None;
                    }
                    "role_image" => self.image_targets().cloned().collect(),
                    "web_search" => vec!["cached".into(), "live".into(), "disabled".into()],
                    "profile" => vec!["headless".into(), "web".into(), "desktop".into()],
                    "title" => vec!["primary".into()],
                    "thinking" | "reasoning" => {
                        let levels = levels(selected?);
                        if levels.is_empty() {
                            return None;
                        }
                        levels
                    }
                    _ => self
                        .models
                        .iter()
                        .filter(|(_, profile)| supports(id, profile))
                        .map(|(name, _)| name.clone())
                        .collect(),
                };
                Some(ClientOption {
                    id: id.into(),
                    kind: if model_option(id) { "model" } else { "choice" }.into(),
                    choices,
                    value: settings
                        .options
                        .get(id)
                        .filter(|_| !changed_by_user)
                        .cloned(),
                    required: id == "model" && self.models.len() != 1,
                    changed_by_user,
                })
            })
            .collect()
    }

    pub fn validate(&self, client: &Client, settings: &ClientSettings) -> Result<(), Error> {
        for (id, value) in &settings.options {
            if value.is_empty()
                || value.chars().any(char::is_control)
                || !self.valid_choice(client, settings, id, value)
            {
                let known = client.options.contains(&id.as_str())
                    || roles::table(client.kind).iter().any(|role| role.id == id);
                if !known {
                    return Err(invalid(format!(
                        "{} does not support this option.",
                        client.name
                    )));
                }
                // Never echo arbitrary input. A model in the catalog is already visible to
                // this key, while an invalid option value could be a pasted credential.
                let model = if model_option(id) {
                    self.models.iter().find(|(name, _)| name == value)
                } else {
                    self.select(settings)
                };
                let label = id.replace('_', " ");
                let message = match model {
                    Some((name, _)) => {
                        format!("Choose a supported {label} for {name} in {}.", client.name)
                    }
                    None => format!("Choose a supported {label} in {}.", client.name),
                };
                return Err(invalid(message));
            }
        }
        Ok(())
    }

    fn valid_choice(
        &self,
        client: &Client,
        settings: &ClientSettings,
        id: &str,
        value: &str,
    ) -> bool {
        if !client.options.contains(&id) && !roles::table(client.kind).iter().any(|r| r.id == id) {
            return false;
        }
        match id {
            "role_image" => self.image_targets().any(|name| name == value),
            "web_search" => matches!(value, "cached" | "live" | "disabled"),
            "profile" => {
                matches!(value, "headless" | "web")
                    || (value == "desktop" && settings.mode == super::ClientMode::Beside)
            }
            "title" => value == "primary",
            "thinking" | "reasoning" => self.select(settings).is_some_and(|(_, p)| {
                p.reasoning_levels
                    .iter()
                    .flatten()
                    .any(|level| level.as_str() == value)
            }),
            _ => self
                .models
                .iter()
                .any(|(name, profile)| name == value && supports(id, profile)),
        }
    }
}

fn model_setting(id: &str) -> String {
    match id {
        "model" => "the conversation".into(),
        "small_model" => "small tasks".into(),
        _ => [ClientKind::Codex, ClientKind::ClaudeCode, ClientKind::Agy]
            .into_iter()
            .flat_map(roles::table)
            .find(|role| role.id == id)
            .map_or_else(
                || "this role".into(),
                |role| role.id.trim_start_matches("role_").replace('_', " "),
            ),
    }
}

fn image_runner(profile: &ModelProfile) -> bool {
    profile.image_only
        && matches!(
            profile.protocol,
            Some(
                ProviderType::OpenaiImage | ProviderType::OpenrouterImage | ProviderType::Responses
            )
        )
}

fn supports(id: &str, profile: &ModelProfile) -> bool {
    match id {
        "role_web" => profile.web_search != Some(false),
        "role_vision" => profile.image_input != Some(false),
        _ => true,
    }
}

pub(super) fn levels(profile: &ModelProfile) -> Vec<String> {
    profile
        .reasoning_levels
        .iter()
        .flatten()
        .map(|v| v.as_str().to_owned())
        .collect()
}
