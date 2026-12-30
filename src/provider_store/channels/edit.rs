use super::{MonoizeRoutingStore, new_channel_id};
use jiff::Timestamp;
use monoize_core::monoize_routing::{
    CreateMonoizeChannelInput, MonoizeChannel,
    console::{validate_channel_protocols, validate_channel_proxy_urls},
    validation::{validate_channel_inputs, validate_channel_set},
};
use sea_orm::ConnectionTrait;
use serde_json::{Map, Value};

pub(crate) enum ChannelEdit<'a> {
    Create(Map<String, Value>),
    Patch(&'a str, Map<String, Value>),
    Delete(&'a str),
}

impl MonoizeRoutingStore {
    pub(crate) async fn edit_channel(
        &self,
        provider_id: &str,
        expected: Option<Timestamp>,
        edit: ChannelEdit<'_>,
    ) -> Result<Option<MonoizeChannel>, String> {
        let tx = self.db.begin_write().await.map_err(|e| e.to_string())?;
        self.bump_provider_version(&*tx, provider_id, expected)
            .await?;
        let channels = self.read_written_provider(&tx, provider_id).await?.channels;
        let (id, fields) = match edit {
            ChannelEdit::Create(fields) => (None, Some(fields)),
            ChannelEdit::Patch(id, fields) => (Some(id), Some(fields)),
            ChannelEdit::Delete(id) => (Some(id), None),
        };
        let position = match id {
            Some(id) => channels
                .iter()
                .position(|c| c.id == id)
                .ok_or("channel not found")?,
            None => channels.len(),
        };
        let previous = channels.get(position);
        let mut input = fields
            .map(|fields| channel_input(previous, fields))
            .transpose()?;
        let siblings_have_models = || {
            channels
                .iter()
                .enumerate()
                .any(|(i, c)| i != position && !c.models.is_empty())
        };
        validate_channel_set(
            input.is_some() || channels.len() > 1,
            input.as_ref().is_some_and(|c| !c.models.is_empty()) || siblings_have_models(),
        )?;

        // The delta sees just one slice. Siblings' models, keys and health are untouched.
        let channel_id = input.as_mut().map(|channel| {
            let id = id.map(str::to_owned).unwrap_or_else(new_channel_id);
            channel.id = Some(id.clone());
            id
        });
        self.apply_channel_delta(
            &*tx,
            provider_id,
            previous.map(std::slice::from_ref).unwrap_or_default(),
            input.as_mut_slice(),
            position,
        )
        .await?;
        let result = if let Some(id) = channel_id {
            let provider = self.read_written_provider(&tx, provider_id).await?;
            Some(
                provider
                    .channels
                    .into_iter()
                    .find(|c| c.id == id)
                    .ok_or("channel not found")?,
            )
        } else {
            // Keep positions contiguous so subsequent appends and provider reorders agree.
            tx.execute_raw(self.db.stmt(
                "UPDATE monoize_channels SET channel_position = channel_position - 1 \
                 WHERE provider_id = $1 AND channel_position > $2",
                vec![provider_id.into(), (position as i32).into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
            None
        };
        crate::settings::bump_routing_epoch_in_tx(&self.db, &tx).await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        self.invalidate_routing_catalog();
        Ok(result)
    }
}

fn channel_input(
    current: Option<&MonoizeChannel>,
    fields: Map<String, Value>,
) -> Result<CreateMonoizeChannelInput, String> {
    if fields.contains_key("id") {
        return Err("channel id is read-only".into());
    }
    if let Some(models) = fields.get("models").and_then(Value::as_object) {
        for (name, model) in models {
            if let Some(unknown) = model
                .as_object()
                .and_then(|m| m.keys().find(|k| *k != "redirect"))
            {
                return Err(format!("models.{name}: unknown field `{unknown}`"));
            }
        }
    }
    let needs_key = current.is_none() || fields.contains_key("api_key");
    let document = match current {
        None => Value::Object(fields),
        Some(channel) => {
            // Serialization deliberately omits the API key. The store preserves it on omission.
            let mut value = serde_json::to_value(channel).map_err(|e| e.to_string())?;
            let target = value
                .as_object_mut()
                .expect("channel serializes to an object");
            target.retain(|name, _| {
                !name.starts_with('_') && name != "wildcard_models" && name != "forward_client_key"
            });
            for (key, patch) in fields {
                match (key.as_str(), patch) {
                    ("models" | "weight" | "enabled", Value::Null) => {
                        target.remove(&key);
                    }
                    ("model_overrides", Value::Null) => {
                        target.insert(key, Value::Array(Vec::new()));
                    }
                    // Keep top-level nulls for nullable overrides and strict unknown-field errors.
                    (_, patch) => merge(target.entry(key).or_insert(Value::Null), patch),
                }
            }
            value
        }
    };
    let input = serde_path_to_error::deserialize(document).map_err(|e| e.to_string())?;
    let channels = std::slice::from_ref(&input);
    validate_channel_proxy_urls(channels).map_err(|e| e.message.clone())?;
    validate_channel_protocols(channels).map_err(|e| e.message.clone())?;
    validate_channel_inputs(channels, needs_key)?;
    Ok(input)
}

// RFC 7396: objects merge recursively, null removes a member, arrays and scalars replace.
fn merge(target: &mut Value, patch: Value) {
    let Value::Object(fields) = patch else {
        *target = patch;
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let object = target.as_object_mut().unwrap();
    for (key, value) in fields {
        if value.is_null() {
            object.remove(&key);
        } else {
            merge(object.entry(key).or_insert(Value::Null), value);
        }
    }
}
