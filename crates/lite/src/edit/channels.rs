use super::*;
use monoize_core::{
    monoize_routing::{MonoizeChannel, MonoizeModelEntry, MonoizeProviderType},
    urp::ChatDialect,
};
use toml_edit::ArrayOfTables;

struct Row<'a> {
    table: Item,
    old: Option<&'a MonoizeChannel>,
    next: &'a MonoizeChannel,
}

impl Row<'_> {
    fn own(&mut self, default_id: &str, old_count: usize) -> Result<(), Error> {
        let table = self.table.as_table_like_mut().ok_or_else(shape)?;
        let c = self.next;
        if c.id != default_id {
            set_field(table, "id", c.id.as_str());
        } else if old_count > 1
            && !table
                .get("id")
                .is_some_and(|item| item.to_string().contains('#'))
        {
            table.remove("id");
        }
        macro_rules! own {
            ($($name:ident => $default:expr),+ $(,)?) => {$(
                let key = stringify!($name).trim_end_matches("_override");
                sparse(table, key, &c.$name, self.old.map(|v| &v.$name), &$default)?;
            )+};
        }
        own!(
            name => c.id,
            enabled => true,
            honor_rate_limit_override => None,
            active_probe_interval_seconds_override => None,
            active_probe_success_threshold_override => None,
            active_probe_model_override => None,
            active_probe_stream_override => None,
        );
        Ok(())
    }
}

const CREDENTIALS: [&str; 3] = ["api_key", "api_key_env", "forward_client_key"];
fn credentials(parent: &mut dyn TableLike, rows: &mut [Row<'_>]) -> Result<(), Error> {
    let single = rows.len() == 1;
    let mut shared = false;
    for row in rows {
        let own = row.table.as_table_like_mut().ok_or_else(shape)?;
        let explicit = CREDENTIALS.iter().any(|k| own.contains_key(k));
        if row.old.is_some_and(|old| {
            old.api_key == row.next.api_key && old.forward_client_key == row.next.forward_client_key
        }) {
            shared |= !explicit;
            continue;
        }
        let target: &mut dyn TableLike = if single && !explicit {
            shared = true;
            parent
        } else {
            own
        };
        target.remove("api_key_env");
        target.remove("forward_client_key");
        set_field(target, "api_key", row.next.api_key.as_str());
    }
    if !shared {
        for k in CREDENTIALS {
            parent.remove(k);
        }
    }
    Ok(())
}

// Reconcile a whole column at once. TOML has no null; when a row needs
// automatic behaviour, materialize the old shared item on the siblings
// still using it. A concrete weight, protocol or model list can override it.
fn column<T: PartialEq>(
    parent: &mut dyn TableLike,
    rows: &mut [Row<'_>],
    key: &str,
    get: fn(&MonoizeChannel) -> &T,
    default: impl Fn(&T) -> bool,
    write: impl Fn(&mut dyn TableLike, &str, &T, Option<&T>) -> Result<(), Error>,
) -> Result<(), Error> {
    // A flat entry owns its editable values directly. Update them in place
    // so that model comments, literal placeholders and aliases survive.
    if let [row] = rows
        && row.table.get(key).is_none()
    {
        let prior = row.old.map(get);
        let next = get(row.next);
        if prior == Some(next) {
            return Ok(());
        }
        if default(next) {
            parent.remove(key);
            return Ok(());
        }
        return write(parent, key, next, prior);
    }
    let shared = rows
        .iter()
        .find_map(|row| row.old.filter(|_| row.table.get(key).is_none()).map(get));
    let retain = parent.contains_key(key)
        && shared.is_some_and(|v| rows.iter().any(|r| get(r.next) == v))
        && (matches!(key, "protocol" | "weight" | "models")
            || !rows.iter().any(|r| default(get(r.next))));
    let retained = if retain { None } else { parent.remove(key) };
    for row in rows {
        let next = get(row.next);
        let prior = row.old.map(get);
        let own = row.table.as_table_like_mut().ok_or_else(shape)?;
        if retain && shared == Some(next) {
            if prior != Some(next) {
                own.remove(key);
            }
            continue;
        }
        let local = own.contains_key(key);
        if !retain && default(next) {
            if prior != Some(next) {
                own.remove(key);
            }
            continue;
        }
        if local && prior == Some(next) {
            continue;
        }
        let target = own;
        if !local
            && shared == Some(next)
            && let Some(original) = &retained
        {
            target.insert(key, original.clone());
        } else {
            write(target, key, next, if local { prior } else { None })?;
        }
    }
    Ok(())
}

fn fields(parent: &mut dyn TableLike, rows: &mut [Row<'_>]) -> Result<(), Error> {
    credentials(parent, rows)?;
    column(
        parent,
        rows,
        "protocol",
        |c| &c.provider_type,
        |t| *t == MonoizeProviderType::Responses,
        field,
    )?;
    column(parent, rows, "base_url", |c| &c.base_url, |_| false, field)?;
    column(parent, rows, "weight", |c| &c.weight, |v| *v == 1, field)?;
    column(
        parent,
        rows,
        "chat_dialect",
        |c| &c.chat_dialect,
        |v| v.is_none_or(|d| d == ChatDialect::Generic),
        field,
    )?;
    column(
        parent,
        rows,
        "model_overrides",
        |c| &c.model_overrides,
        Vec::is_empty,
        field,
    )?;
    column(
        parent,
        rows,
        "models",
        |c| &c.models,
        |m| m.len() == 1 && m.get("*").is_some_and(|entry| entry.redirect.is_none()),
        |t, _, models, _| save_models(t, models),
    )?;
    macro_rules! optional {
        ($($name:ident),+ $(,)?)=>{$(
            column(parent,rows,stringify!($name).trim_end_matches("_override"),|c|&c.$name,Option::is_none,field)?;
        )+};
    }
    optional!(
        proxy_url,
        extra_headers,
        responses,
        passive_failure_count_threshold_override,
        passive_cooldown_seconds_override,
        passive_window_seconds_override,
        passive_rate_limit_cooldown_seconds_override,
        affinity_enabled_override,
        affinity_idle_ttl_seconds_override,
        affinity_failback_mode_override,
        affinity_failback_delay_seconds_override,
        session_affinity_auto,
        websocket_supported,
        ip_version
    );
    Ok(())
}

pub(super) fn save(
    table: &mut dyn TableLike,
    id: &str,
    old: &[MonoizeChannel],
    next: &[MonoizeChannel],
) -> Result<(), Error> {
    if next.is_empty() {
        return Err(invalid("At least one channel is required."));
    }
    let mut list = table.get_mut("channels").map(std::mem::take);
    let position = list
        .as_ref()
        .and_then(Item::as_array_of_tables)
        .and_then(|a| a.get(0))
        .and_then(Table::position);
    let inline = list.as_ref().is_some_and(Item::is_array);
    let mut rows = Vec::with_capacity(next.len());
    for (i, c) in next.iter().enumerate() {
        let index = old.iter().position(|ch| ch.id == c.id);
        let mut item = match (index, &mut list) {
            (Some(j), Some(items)) => std::mem::take(items.get_mut(j).ok_or_else(shape)?),
            _ if inline => toml_edit::value(InlineTable::new()),
            _ => Item::Table(Table::new()),
        };
        if let Some(position) = position
            && let Some(t) = item.as_table_mut()
        {
            move_table(t, position);
        }
        let mut row = Row {
            table: item,
            old: index.and_then(|j| old.get(j)),
            next: c,
        };
        row.own(&format!("{id}:{}", i + 1), old.len())?;
        rows.push(row);
    }
    fields(table, &mut rows)?;
    if let [row] = rows.as_slice()
        && row.table.as_table_like().is_some_and(|t| t.is_empty())
    {
        table.remove("channels");
        return Ok(());
    }
    let channels = if inline {
        let mut item = list.ok_or_else(shape)?;
        let array = item.as_array_mut().ok_or_else(shape)?;
        array.clear();
        for row in rows {
            array.push_formatted(row.table.into_value().map_err(|_| shape())?);
        }
        item
    } else {
        let mut array = ArrayOfTables::new();
        for row in rows {
            array.push(row.table.into_table().map_err(|_| shape())?);
        }
        Item::ArrayOfTables(array)
    };
    if let Some(slot) = table.get_mut("channels") {
        *slot = channels;
    } else {
        table.insert("channels", channels);
    }
    Ok(())
}

fn save_models(
    table: &mut dyn TableLike,
    models: &HashMap<String, MonoizeModelEntry>,
) -> Result<(), Error> {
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
        .and_then(Item::as_table_like_mut)
        .ok_or_else(shape)?;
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
            models
                .get(name)
                .and_then(|m| m.redirect.as_deref())
                .unwrap_or_default(),
        );
    }
    Ok(())
}
