use super::{channels, *};
use jiff::Timestamp;
use monoize_core::monoize_routing::{
    CreateMonoizeProviderInput, MonoizeProvider, ReorderProvidersInput, UpdateMonoizeProviderInput,
};
use toml_edit::ArrayOfTables;

pub(in crate::lite) fn conflict() -> Error {
    error(
        ErrorCode::ProviderConflict,
        "The provider or its channels changed. Reload before saving.",
    )
}

fn checked<'a>(
    view: &'a View,
    id: &str,
    expected: Option<Timestamp>,
) -> Result<&'a MonoizeProvider, Error> {
    let provider = view.provider(id)?;
    if expected.is_some_and(|t| t != provider.updated_at) {
        return Err(conflict());
    }
    Ok(provider)
}

// A profile with inline providers owns a different array. A selection, on
// the other hand, only refers to entries in the top-level array.
fn owner(doc: &mut DocumentMut) -> &mut dyn TableLike {
    if let Some(name) = doc.get("active_profile").and_then(Item::as_str)
        && doc["profiles"][name].get("upstreams").is_some()
    {
        let name = name.to_owned();
        return doc["profiles"][&name].as_table_like_mut().unwrap();
    }
    doc.as_table_mut()
}

fn entry<'a>(doc: &'a mut DocumentMut, id: &str) -> Result<&'a mut dyn TableLike, Error> {
    let list = owner(doc)
        .get_mut("upstreams")
        .ok_or_else(|| missing("Provider", id))?;
    let i = array_items(Some(list))
        .position(|u| string_field(u, "id") == Some(id))
        .ok_or_else(|| missing("Provider", id))?;
    Ok(list[i].as_table_like_mut().unwrap())
}

pub(in crate::lite) fn create(
    doc: &mut DocumentMut,
    id: &str,
    body: CreateMonoizeProviderInput,
) -> Result<(), Error> {
    if !body.downstream_wire.is_empty() {
        return Err(invalid("Set downstream wire options in Settings."));
    }
    let list = owner(doc)
        .entry("upstreams")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    let index = if let Some(array) = list.as_array_of_tables_mut() {
        array.push(Table::new());
        array.len() - 1
    } else {
        let a = list.as_array_mut().unwrap();
        a.push(InlineTable::new());
        a.len() - 1
    };
    let table = list[index].as_table_like_mut().unwrap();
    set_field(table, "id", id);
    if body.name != id {
        set_field(table, "name", body.name);
    }
    macro_rules! save {
        ($($name:ident => $default:expr),+ $(,)?)=>{$(
            field(table,stringify!($name).trim_end_matches("_override"),&body.$name,Some(&$default))?;
        )+};
    }
    save!(
        enabled => true,
        max_retries => -1,
        channel_max_retries => 0,
        channel_retry_interval_ms => 0,
        circuit_breaker_enabled => true,
        per_model_circuit_break => false,
        transforms => Vec::new(),
        media_policy => Default::default(),
        capability_overrides => Vec::new(),
        forwarding => Default::default(),
        honor_rate_limit_override => None,
        active_probe_interval_seconds_override => None,
        active_probe_success_threshold_override => None,
        active_probe_model_override => None,
        active_probe_stream_override => None,
        request_timeout_ms_override => None,
    );
    channels::save(table, id, &[], body.channels)
}

pub(in crate::lite) fn update(
    doc: &mut DocumentMut,
    view: &View,
    id: &str,
    body: UpdateMonoizeProviderInput,
) -> Result<(), Error> {
    let old = checked(view, id, body.expected_updated_at)?;
    if body.downstream_wire.is_some_and(|wire| !wire.is_empty()) {
        return Err(invalid("Set downstream wire options in Settings."));
    }
    let table = entry(doc, id)?;
    macro_rules! save {
        ($($name:ident),+ $(,)?)=>{$(
            if let Some(v)=body.$name {field(table,stringify!($name).trim_end_matches("_override"),&v,Some(&old.$name))?;}
        )+};
    }
    save!(
        name,
        enabled,
        max_retries,
        channel_max_retries,
        channel_retry_interval_ms,
        circuit_breaker_enabled,
        per_model_circuit_break,
        transforms,
        media_policy,
        capability_overrides,
        forwarding,
        honor_rate_limit_override,
        active_probe_interval_seconds_override,
        active_probe_success_threshold_override,
        active_probe_model_override,
        active_probe_stream_override,
        request_timeout_ms_override
    );
    if let Some(channels) = body.channels {
        channels::save(table, id, &old.channels, channels)?;
    }
    Ok(())
}

pub(in crate::lite) fn enable(
    doc: &mut DocumentMut,
    view: &View,
    id: &str,
    channel: &str,
    enabled: bool,
    expected: Option<Timestamp>,
) -> Result<(), Error> {
    let old = checked(view, id, expected)?;
    let index = old
        .channels
        .iter()
        .position(|c| c.id == channel)
        .ok_or_else(|| missing("Channel", channel))?;
    if old.channels[index].enabled != enabled {
        channels::enable(entry(doc, id)?, index, enabled);
    }
    Ok(())
}

pub(in crate::lite) fn remove_upstream(doc: &mut DocumentMut, id: &str) -> Result<(), Error> {
    let inline = doc
        .get("active_profile")
        .and_then(Item::as_str)
        .is_some_and(|name| doc["profiles"][name].get("upstreams").is_some());
    let list = owner(doc)
        .get_mut("upstreams")
        .ok_or_else(|| invalid("No upstreams in the file."))?;
    let index = array_items(Some(list))
        .position(|u| string_field(u, "id") == Some(id))
        .ok_or_else(|| missing("Upstream", id))?;
    if let Some(array) = list.as_array_of_tables_mut() {
        array.remove(index);
    } else if let Some(array) = list.as_array_mut() {
        array.remove(index);
    }
    if !inline {
        update_profile_references(doc, id)?;
    }
    Ok(())
}

pub(in crate::lite) fn reorder(
    doc: &mut DocumentMut,
    view: &View,
    input: ReorderProvidersInput,
) -> Result<(), Error> {
    let ids = &input.provider_ids;
    if let Some(versions) = &input.expected_updated_at
        && (versions.len() != view.providers.len()
            || view
                .providers
                .iter()
                .any(|p| versions.get(&p.id) != Some(&p.updated_at) || !ids.contains(&p.id)))
    {
        return Err(conflict());
    }
    validate_names(ids.iter().map(String::as_str))?;
    if ids.len() != view.providers.len() || ids.iter().any(|id| view.provider(id).is_err()) {
        return Err(invalid("Include every provider exactly once."));
    }
    if let Some(name) = &view.service.active_profile
        && let Some(profile) = view.profiles.iter().find(|p| &p.name == name)
        && doc["profiles"][name].get("upstreams").is_none()
    {
        let members: HashSet<_> = profile.providers.iter().collect();
        let selected = ids
            .iter()
            .filter(|id| members.contains(id))
            .map(String::as_str);
        if !selected
            .clone()
            .eq(profile.providers.iter().map(String::as_str))
        {
            update_list(
                doc["profiles"][name].as_table_like_mut().unwrap(),
                "use_upstreams",
                selected,
            );
        }
        return Ok(());
    }
    if ids.is_empty() {
        return Ok(());
    }
    let list = owner(doc).get_mut("upstreams").unwrap();
    let mut indices = HashMap::new();
    for (index, item) in array_items(Some(list)).enumerate() {
        indices.insert(
            string_field(item, "id")
                .ok_or_else(|| invalid(format!("Upstream {index} has no ID.")))?
                .to_owned(),
            index,
        );
    }

    if let Some(array) = list.as_array_of_tables_mut() {
        let mut tables: Vec<_> = std::mem::take(array).into_iter().map(Some).collect();
        let positions: Vec<_> = tables
            .iter()
            .map(|t| t.as_ref().unwrap().position())
            .collect();
        for (id, position) in ids.iter().zip(positions) {
            let mut table = tables[indices[id]].take().unwrap();
            // toml_edit writes tables in their original document positions, even
            // when moved in memory. Keep nested tables with their parent.
            if let Some(position) = position {
                move_table(&mut table, position);
            }
            array.push(table);
        }
    } else if let Some(array) = list.as_array_mut() {
        let mut items: Vec<_> = array
            .iter_mut()
            .map(|v| std::mem::replace(v, Value::from("")))
            .collect();
        for (value, id) in array.iter_mut().zip(ids) {
            std::mem::swap(value, &mut items[indices[id]]);
        }
    }
    Ok(())
}
