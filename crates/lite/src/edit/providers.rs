use super::{channels, *};
use jiff::Timestamp;
use monoize_core::monoize_routing::{
    CreateMonoizeProviderInput, MonoizeProvider, ReorderProvidersInput, UpdateMonoizeProviderInput,
};
use toml_edit::ArrayOfTables;

pub(crate) fn conflict() -> Error {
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

pub(crate) enum Expected {
    Other,
    Keys(keys::Requested),
    Provider(Box<MonoizeProvider>),
    Removed(String),
    Order(Vec<String>),
}

impl Expected {
    pub(super) fn verify(self, old: &View, next: &mut View) -> Result<(), Error> {
        let wrong = || {
            invalid(
                "The file would not preserve the requested providers and channels. No changes were saved.",
            )
        };
        let mut expected: Vec<_> = old.providers.iter().collect();
        match &self {
            Self::Other => return Ok(()),
            Self::Keys(keys) => return keys.verify(&next.keys),
            Self::Provider(p) => {
                if let Some(slot) = expected.iter_mut().find(|v| v.id == p.id) {
                    *slot = p;
                } else {
                    expected.push(p);
                }
            }
            Self::Removed(id) => expected.retain(|p| &p.id != id),
            Self::Order(ids) => {
                expected = ids
                    .iter()
                    .map(|id| old.provider(id))
                    .collect::<Result<_, _>>()?;
            }
        }
        if expected.len() != next.providers.len() {
            return Err(wrong());
        }
        for (actual, wanted) in next.providers.iter_mut().zip(expected) {
            // Order was checked by the zip. Priority and timestamps are server-assigned.
            let metadata = (actual.priority, actual.created_at, actual.updated_at);
            (actual.priority, actual.created_at, actual.updated_at) =
                (wanted.priority, wanted.created_at, wanted.updated_at);
            if actual != wanted {
                return Err(wrong());
            }
            (actual.priority, actual.created_at, actual.updated_at) = metadata;
        }
        Ok(())
    }
}

fn active(doc: &DocumentMut) -> Option<&Item> {
    let name = doc.get("active_profile")?.as_str()?;
    doc.get("profiles")?.get(name)
}

fn owner(doc: &mut DocumentMut) -> Result<&mut dyn TableLike, Error> {
    if active(doc).is_some_and(|profile| profile.get("upstreams").is_some()) {
        let name = doc
            .get("active_profile")
            .and_then(Item::as_str)
            .ok_or_else(shape)?
            .to_owned();
        return doc
            .get_mut("profiles")
            .and_then(|p| p.get_mut(&name))
            .and_then(Item::as_table_like_mut)
            .ok_or_else(shape);
    }
    Ok(doc.as_table_mut())
}

fn entry<'a>(
    doc: &'a mut DocumentMut,
    id: &str,
    create: bool,
) -> Result<&'a mut dyn TableLike, Error> {
    let list = owner(doc)?
        .entry("upstreams")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    let index = if create {
        if let Some(a) = list.as_array_of_tables_mut() {
            a.push(Table::new());
            a.len() - 1
        } else {
            let a = list.as_array_mut().ok_or_else(shape)?;
            a.push(InlineTable::new());
            a.len() - 1
        }
    } else {
        array_items(Some(list))
            .position(|u| string_field(u, "id") == Some(id))
            .ok_or_else(|| missing("Provider", id))?
    };
    list.get_mut(index)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(shape)
}

fn write(
    doc: &mut DocumentMut,
    old: Option<&MonoizeProvider>,
    p: MonoizeProvider,
) -> Result<Expected, Error> {
    if !p.downstream_wire.is_empty() {
        return Err(invalid("Set downstream wire options in Settings."));
    }
    let table = entry(doc, &p.id, old.is_none())?;
    if old.is_none() {
        set_field(table, "id", p.id.as_str());
    }
    macro_rules! save {
        ($($name:ident => $default:expr),+ $(,)?) => {$(
            let key = stringify!($name).trim_end_matches("_override");
            sparse(table, key, &p.$name, old.map(|v| &v.$name), &$default)?;
        )+};
    }
    save!(
        name => p.id,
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
    let before = old.map(|v| v.channels.as_slice()).unwrap_or_default();
    if p.channels != before {
        channels::save(table, &p.id, before, &p.channels)?;
    }
    Ok(Expected::Provider(Box::new(p)))
}

pub(crate) fn create(
    doc: &mut DocumentMut,
    id: &str,
    body: CreateMonoizeProviderInput,
) -> Result<Expected, Error> {
    write(doc, None, super::requested::create(id, body)?)
}

pub(crate) fn update(
    doc: &mut DocumentMut,
    view: &View,
    id: &str,
    body: UpdateMonoizeProviderInput,
) -> Result<Expected, Error> {
    let old = checked(view, id, body.expected_updated_at)?;
    write(doc, Some(old), super::requested::update(old, body)?)
}

pub(crate) fn enable(
    doc: &mut DocumentMut,
    view: &View,
    id: &str,
    channel: &str,
    enabled: bool,
    expected: Option<Timestamp>,
) -> Result<Expected, Error> {
    let old = checked(view, id, expected)?;
    let mut next = old.clone();
    next.channels
        .iter_mut()
        .find(|c| c.id == channel)
        .ok_or_else(|| missing("Channel", channel))?
        .enabled = enabled;
    write(doc, Some(old), next)
}

pub(crate) fn remove_upstream(doc: &mut DocumentMut, id: &str) -> Result<Expected, Error> {
    let inline = active(doc).is_some_and(|p| p.get("upstreams").is_some());
    let list = owner(doc)?
        .get_mut("upstreams")
        .ok_or_else(|| invalid("No upstreams in the file."))?;
    let index = array_items(Some(list))
        .position(|u| string_field(u, "id") == Some(id))
        .ok_or_else(|| missing("Upstream", id))?;
    if let Some(array) = list.as_array_of_tables_mut() {
        array.remove(index);
        if inline && array.is_empty() {
            *list = toml_edit::value(Array::new());
        }
    } else if let Some(array) = list.as_array_mut() {
        array.remove(index);
    }
    if !inline {
        update_profile_references(doc, id)?;
    }
    Ok(Expected::Removed(id.into()))
}

pub(crate) fn reorder(
    doc: &mut DocumentMut,
    view: &View,
    input: ReorderProvidersInput,
) -> Result<Expected, Error> {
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
        && active(doc).is_some_and(|profile| profile.get("upstreams").is_none())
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
                doc.get_mut("profiles")
                    .and_then(|p| p.get_mut(name))
                    .and_then(Item::as_table_like_mut)
                    .ok_or_else(shape)?,
                "use_upstreams",
                selected.clone(),
            );
        }
        let actual = selected
            .map(str::to_owned)
            .chain(
                view.providers
                    .iter()
                    .filter(|p| !members.contains(&p.id))
                    .map(|p| p.id.clone()),
            )
            .collect();
        return Ok(Expected::Order(actual));
    }
    if ids.is_empty() {
        return Ok(Expected::Order(Vec::new()));
    }
    let list = owner(doc)?.get_mut("upstreams").ok_or_else(shape)?;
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
            .map(|t| t.as_ref().and_then(Table::position))
            .collect();
        for (id, position) in ids.iter().zip(positions) {
            let mut table = indices
                .get(id)
                .and_then(|&i| tables.get_mut(i))
                .and_then(Option::take)
                .ok_or_else(shape)?;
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
            std::mem::swap(
                value,
                indices
                    .get(id)
                    .and_then(|&i| items.get_mut(i))
                    .ok_or_else(shape)?,
            );
        }
    }
    Ok(Expected::Order(input.provider_ids))
}
