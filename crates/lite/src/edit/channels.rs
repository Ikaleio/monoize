use super::*;
use monoize_core::monoize_routing::{
    CreateMonoizeChannelInput as Input, MonoizeChannel, MonoizeModelEntry, MonoizeProviderType,
    channel_chat_dialect,
};
use toml_edit::ArrayOfTables;

fn new_row(inline: bool) -> Item {
    if inline {
        toml_edit::value(InlineTable::new())
    } else {
        Item::Table(Table::new())
    }
}

pub(super) fn enable(table: &mut dyn TableLike, index: usize, enabled: bool) {
    if !table.contains_key("channels") {
        let mut row = Table::new();
        set_field(&mut row, "enabled", enabled);
        let mut channels = ArrayOfTables::new();
        channels.push(row);
        table.insert("channels", Item::ArrayOfTables(channels));
        return;
    }
    let row = table.get_mut("channels").unwrap()[index]
        .as_table_like_mut()
        .unwrap();
    set_field(row, "enabled", enabled);
}

pub(super) fn save(
    table: &mut dyn TableLike,
    id: &str,
    old: &[MonoizeChannel],
    inputs: Vec<Input>,
) -> Result<(), Error> {
    if inputs.is_empty() {
        return Err(invalid("At least one channel is required."));
    }
    let mut list = table.get_mut("channels").map(std::mem::take);
    let position = list
        .as_ref()
        .and_then(Item::as_array_of_tables)
        .and_then(|a| a.get(0))
        .and_then(Table::position);
    let inline = list.as_ref().is_some_and(Item::is_array);
    let flat = list.is_none() && inputs.len() == 1;
    let mut rows = Vec::with_capacity(inputs.len());
    let mut previous = Vec::with_capacity(inputs.len());
    for (i, input) in inputs.iter().enumerate() {
        let index = old.iter().position(|c| input.id.as_ref() == Some(&c.id));
        let mut row = match (index, &mut list) {
            (Some(j), Some(items)) => std::mem::take(&mut items[j]),
            _ => new_row(inline),
        };
        if let Some(position) = position
            && let Some(t) = row.as_table_mut()
        {
            move_table(t, position);
        }
        let own = row
            .as_table_like_mut()
            .ok_or_else(|| invalid("Channel IDs must be unique."))?;
        let default_id = format!("{id}:{}", i + 1);
        let channel_id = input.id.clone().unwrap_or_else(|| {
            if i == 0 && old.is_empty() {
                default_id.clone()
            } else {
                uuid::Uuid::new_v4().simple().to_string()
            }
        });
        if old.len() > 1
            && inputs.len() == 1
            && channel_id == default_id
            && !own
                .get("id")
                .is_some_and(|item| item.to_string().contains('#'))
        {
            own.remove("id");
        } else if (channel_id != default_id && index != Some(i)) || own.contains_key("id") {
            set_field(own, "id", channel_id.as_str());
        }
        if input.name != channel_id || own.contains_key("name") {
            set_field(own, "name", input.name.as_str());
        }
        if !input.enabled || own.contains_key("enabled") {
            set_field(own, "enabled", input.enabled);
        }
        let prev = index.map(|j| &old[j]);
        macro_rules! own {
            ($($name:ident),+)=>{$(field(own,stringify!($name).trim_end_matches("_override"),&input.$name,prev.map(|c|&c.$name))?;)+};
        }
        own!(
            honor_rate_limit_override,
            active_probe_interval_seconds_override,
            active_probe_success_threshold_override,
            active_probe_model_override,
            active_probe_stream_override
        );
        previous.push(prev);
        rows.push(row);
    }
    for (i, (input, prev)) in inputs.iter().zip(previous).enumerate() {
        let mut edit = ChannelEdit {
            parent: table,
            rows: &mut rows,
            index: i,
            flat,
        };
        edit.apply(input, prev)?;
    }
    if rows.len() == 1
        && rows[0].as_table_like().unwrap().is_empty()
        && (list.is_none() || old.len() > 1)
    {
        table.remove("channels");
        return Ok(());
    }
    let mut channels = if inline {
        let mut existing = list.unwrap();
        existing.as_array_mut().unwrap().clear();
        existing
    } else {
        Item::ArrayOfTables(ArrayOfTables::new())
    };
    for row in rows {
        if let Some(list) = channels.as_array_mut() {
            list.push_formatted(row.into_value().unwrap());
        } else {
            channels
                .as_array_of_tables_mut()
                .unwrap()
                .push(row.into_table().unwrap());
        }
    }
    if let Some(slot) = table.get_mut("channels") {
        *slot = channels;
    } else {
        table.insert("channels", channels);
    }
    Ok(())
}

struct ChannelEdit<'a> {
    parent: &'a mut dyn TableLike,
    rows: &'a mut [Item],
    index: usize,
    flat: bool,
}

impl ChannelEdit<'_> {
    fn target(&mut self, key: &str) -> &mut dyn TableLike {
        if self.flat
            || (self.rows.len() == 1
                && !self.rows[0].as_table_like().unwrap().contains_key(key)
                && (self.parent.contains_key(key)
                    || (key == "api_key" && self.parent.contains_key("api_key_env"))))
        {
            self.parent
        } else {
            self.rows[self.index].as_table_like_mut().unwrap()
        }
    }

    fn write<T: serde::Serialize + PartialEq>(
        &mut self,
        key: &str,
        value: &T,
        previous: Option<&T>,
        default: &T,
    ) -> Result<(), Error> {
        if previous == Some(value) {
            return Ok(());
        }
        if self.rows.len() > 1
            && let Some(shared) = self.parent.get(key)
        {
            let current = serde_json::to_value(value).map_err(|e| invalid(e.to_string()))?;
            if current.is_null() {
                // TOML has no null: when a channel returns to automatic, keep
                // the inherited setting only on siblings that still use it.
                let inherited = self.parent.remove(key).unwrap();
                for (i, row) in self.rows.iter_mut().enumerate() {
                    if i != self.index {
                        row.as_table_like_mut()
                            .unwrap()
                            .entry(key)
                            .or_insert_with(|| inherited.clone());
                    }
                }
            } else if shared
                .as_str()
                .map(serde_json::Value::from)
                .or_else(|| shared.as_integer().map(Into::into))
                .or_else(|| shared.as_bool().map(Into::into))
                .as_ref()
                == Some(&current)
            {
                self.rows[self.index]
                    .as_table_like_mut()
                    .unwrap()
                    .remove(key);
                return Ok(());
            }
        } else if previous.is_none() && value == default {
            return Ok(());
        }
        field(self.target(key), key, value, previous)
    }

    fn apply(&mut self, input: &Input, prev: Option<&MonoizeChannel>) -> Result<(), Error> {
        if input.name.trim().is_empty() {
            return Err(invalid("Channel name must not be empty."));
        }
        let inherited = if self.rows.len() > 1
            && !self.rows[self.index]
                .as_table_like()
                .unwrap()
                .contains_key("protocol")
        {
            self.parent
                .get("protocol")
                .and_then(Item::as_str)
                .and_then(|s| crate::config::protocol(s).ok())
        } else {
            None
        };
        self.write(
            "protocol",
            &input.provider_type,
            prev.map(|c| &c.provider_type).or(inherited.as_ref()),
            &MonoizeProviderType::Responses,
        )?;
        self.write(
            "base_url",
            &input.base_url,
            prev.map(|c| &c.base_url),
            &String::new(),
        )?;
        self.write("weight", &input.weight, prev.map(|c| &c.weight), &1)?;
        if let Some(key) = input.api_key.as_deref().filter(|k| !k.trim().is_empty()) {
            let table = self.target("api_key");
            table.remove("api_key_env");
            table.remove("forward_client_key");
            set_field(table, "api_key", key);
        } else if prev.is_none() {
            return Err(invalid("A new channel needs an API key."));
        }
        macro_rules! option {
            ($($name:ident),+)=>{$(self.write(stringify!($name).trim_end_matches("_override"),&input.$name,prev.map(|c|&c.$name),&None)?;)+};
        }
        option!(
            proxy_url,
            ip_version,
            extra_headers,
            websocket_supported,
            passive_failure_count_threshold_override,
            passive_cooldown_seconds_override,
            passive_window_seconds_override,
            passive_rate_limit_cooldown_seconds_override,
            affinity_enabled_override,
            affinity_idle_ttl_seconds_override,
            affinity_failback_mode_override,
            affinity_failback_delay_seconds_override,
            session_affinity_auto
        );
        let dialect = channel_chat_dialect(input).map_err(invalid)?;
        self.write(
            "chat_dialect",
            &dialect,
            prev.map(|c| &c.chat_dialect),
            &dialect.filter(|d| *d == monoize_core::urp::ChatDialect::Generic),
        )?;
        if let Some(options) = input
            .responses
            .or_else(|| (input.provider_type != MonoizeProviderType::Responses).then_some(None))
        {
            self.write("responses", &options, prev.map(|c| &c.responses), &None)?;
        }
        if let Some(overrides) = &input.model_overrides {
            self.write(
                "model_overrides",
                overrides,
                prev.map(|c| &c.model_overrides),
                &Vec::new(),
            )?;
        }
        self.models(&input.models, prev)
    }

    fn models(
        &mut self,
        models: &HashMap<String, MonoizeModelEntry>,
        prev: Option<&MonoizeChannel>,
    ) -> Result<(), Error> {
        if models.is_empty() {
            return Err(invalid("At least one model is required."));
        }
        if prev.is_some_and(|c| {
            c.models.len() + c.wildcard_models.len() == models.len()
                && c.models.iter().all(|(k, v)| models.get(k) == Some(v))
                && c.wildcard_models
                    .iter()
                    .all(|(k, v)| models.get(k) == Some(v))
        }) {
            return Ok(());
        }
        if self.rows.len() > 1
            && let Some(shared) = self.parent.get("models")
            && matches_models(shared, models)
        {
            self.rows[self.index]
                .as_table_like_mut()
                .unwrap()
                .remove("models");
            return Ok(());
        }
        if prev.is_none()
            && !self.parent.contains_key("models")
            && models.len() == 1
            && models.get("*").is_some_and(|m| m.redirect.is_none())
        {
            return Ok(());
        }
        let table = self.target("models");
        let mut names: Vec<_> = models.keys().map(String::as_str).collect();
        let current = table.get("models");
        let mut order = HashMap::new();
        if let Some(a) = current.and_then(Item::as_array) {
            order.extend(
                a.iter()
                    .filter_map(Value::as_str)
                    .enumerate()
                    .map(|(i, k)| (k, i)),
            );
        }
        if let Some(t) = current.and_then(Item::as_table_like) {
            order.extend(t.iter().enumerate().map(|(i, (k, _))| (k, i)));
        }
        names.sort_unstable_by_key(|k| (order.get(k).copied().unwrap_or(usize::MAX), *k));
        if current.and_then(Item::as_table_like).is_none()
            && models.values().all(|m| m.redirect.is_none())
        {
            update_list(table, "models", names.into_iter());
            return Ok(());
        }
        if !table.get("models").is_some_and(Item::is_table_like) {
            if let Some(mapping) = table
                .get("models")
                .and_then(Item::as_array)
                .and_then(commented_mapping)
            {
                table.insert("models", Item::Table(mapping));
            } else {
                set_field(table, "models", InlineTable::new());
            }
        }
        let map = table
            .get_mut("models")
            .unwrap()
            .as_table_like_mut()
            .unwrap();
        let removed: Vec<_> = map
            .iter()
            .filter(|(k, _)| !models.contains_key(*k))
            .map(|(k, _)| k.to_owned())
            .collect();
        for name in removed {
            map.remove(&name);
        }
        for name in names {
            set_field(
                map,
                name,
                models[name].redirect.as_deref().unwrap_or_default(),
            );
        }
        Ok(())
    }
}

fn matches_models(item: &Item, models: &HashMap<String, MonoizeModelEntry>) -> bool {
    if let Some(list) = item.as_array() {
        list.len() == models.len()
            && list.iter().all(|v| {
                v.as_str()
                    .and_then(|k| models.get(k))
                    .is_some_and(|m| m.redirect.is_none())
            })
    } else {
        item.as_table_like().is_some_and(|t| {
            t.len() == models.len()
                && t.iter().all(|(k, v)| {
                    models.get(k).is_some_and(|m| {
                        m.redirect.as_deref().unwrap_or_default() == v.as_str().unwrap_or_default()
                    })
                })
        })
    }
}
