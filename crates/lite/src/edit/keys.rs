use super::*;
use crate::auth::keys::{KeyConfig, Keys};
use jiff::Timestamp;
use monoize_core::{
    api_keys::{
        CreateApiKeyRequest, UpdateApiKeyRequest, canonicalize_ip_whitelist,
        validate_api_key_policies,
    },
    monoize_routing::groups::canonicalize_group_ids,
    timestamps,
    transforms::legacy::{lower_legacy_transform_rules, lower_legacy_update},
};
use std::{net::SocketAddr, sync::Arc};
use toml_edit::ArrayOfTables;

pub(crate) struct Requested {
    require_key: Option<bool>,
    short: usize,
    rows: Vec<Arc<KeyConfig>>,
}

impl Requested {
    fn from(keys: &Keys) -> Self {
        Self {
            require_key: keys.require_key,
            short: keys.short,
            rows: keys.rows.iter().map(|k| k.config.clone()).collect(),
        }
    }

    pub(super) fn verify(&self, keys: &Keys) -> Result<(), Error> {
        if self.short != keys.short
            || self.require_key != keys.require_key
            || !self.rows.iter().eq(keys.rows.iter().map(|k| &k.config))
        {
            return Err(invalid(
                "The file would not preserve the requested API keys. No changes were saved.",
            ));
        }
        Ok(())
    }
}

pub(crate) fn missing_key() -> Error {
    error(ErrorCode::NotFound, "API key not found")
}

fn inbound(doc: &mut DocumentMut) -> Result<&mut dyn TableLike, Error> {
    doc.entry("inbound")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(shape)
}

fn append(doc: &mut DocumentMut) -> Result<&mut dyn TableLike, Error> {
    let inline = doc.get("inbound").is_some_and(Item::is_inline_table);
    let table = inbound(doc)?;
    let list = table.entry("keys").or_insert_with(|| {
        if inline {
            toml_edit::value(Array::new())
        } else {
            Item::ArrayOfTables(ArrayOfTables::new())
        }
    });
    let index = if let Some(array) = list.as_array_of_tables_mut() {
        array.push(Table::new());
        array.len() - 1
    } else {
        let array = list.as_array_mut().ok_or_else(shape)?;
        array.push(InlineTable::new());
        array.len() - 1
    };
    list.get_mut(index)
        .and_then(Item::as_table_like_mut)
        .ok_or_else(shape)
}

fn write(
    table: &mut dyn TableLike,
    old: Option<&KeyConfig>,
    next: &KeyConfig,
) -> Result<(), Error> {
    macro_rules! save {
        ($($name:ident => $default:expr),+ $(,)?) => {$(
            sparse(table, stringify!($name), &next.$name, old.map(|v| &v.$name), &$default)?;
        )+};
    }
    save!(
        key => None,
        key_env => None,
        name => String::new(),
        enabled => true,
        created_at => None,
        expires_at => None,
        allowed_models => Vec::new(),
        ip_whitelist => Vec::new(),
        redirects => Vec::new(),
        transforms => Vec::new(),
        media_policy => Default::default(),
        downstream_wire => Default::default(),
        reasoning_envelope => None,
        portable_reasoning => false,
        responses_ws_mode => None,
    );
    Ok(())
}

pub(crate) fn issue(name: String, now: Timestamp) -> KeyConfig {
    KeyConfig {
        key: Some(format!("sk-{}", uuid::Uuid::new_v4().simple())),
        name,
        enabled: true,
        created_at: Some(now),
        ..Default::default()
    }
}

pub(crate) fn requested(mut body: CreateApiKeyRequest) -> Result<KeyConfig, Error> {
    let now = Timestamp::now();
    let expires_at = body
        .expires_in_days
        .map(|d| timestamps::expires_after_days(now, d))
        .transpose()
        .map_err(invalid)?;
    lower_legacy_transform_rules(
        &mut body.transforms,
        &mut body.media_policy,
        &mut body.downstream_wire,
        &mut body.capability_overrides,
    )
    .map_err(invalid)?;
    validate_api_key_policies(Some(&body.media_policy), &body.capability_overrides)
        .map_err(invalid)?;
    Ok(KeyConfig {
        expires_at,
        allowed_models: canonicalize_group_ids(&body.model_limits),
        ip_whitelist: canonicalize_ip_whitelist(&body.ip_whitelist).map_err(invalid)?,
        redirects: body.model_redirects,
        transforms: body.transforms,
        media_policy: body.media_policy,
        downstream_wire: body.downstream_wire,
        reasoning_envelope: Some(body.reasoning_envelope_enabled),
        responses_ws_mode: Some(body.responses_ws_mode),
        ..issue(body.name, now)
    })
}

pub(crate) fn create(
    doc: &mut DocumentMut,
    v: &View,
    mut key: KeyConfig,
) -> Result<Expected, Error> {
    let table = inbound(doc)?;
    let mut next = Requested::from(&v.keys);
    if next.rows.is_empty()
        && next.require_key.is_none()
        && v.service
            .listen
            .parse::<SocketAddr>()
            .is_ok_and(|addr| addr.ip().is_loopback())
    {
        set_field(table, "require_key", false);
        next.require_key = Some(false);
    }
    key.reasoning_envelope = key
        .reasoning_envelope
        .filter(|b| *b != v.keys.reasoning.unwrap_or(true));
    key.responses_ws_mode = key.responses_ws_mode.filter(|m| *m != v.keys.ws_mode);
    write(append(doc)?, None, &key)?;
    next.rows.push(Arc::new(key));
    Ok(Expected::Keys(next))
}

fn apply(keys: &Keys, key: &mut KeyConfig, mut body: UpdateApiKeyRequest) -> Result<(), Error> {
    lower_legacy_update(
        &mut body.transforms,
        &mut body.media_policy,
        &mut body.downstream_wire,
        &mut body.capability_overrides,
    )
    .map_err(invalid)?;
    validate_api_key_policies(
        body.media_policy.as_ref(),
        body.capability_overrides.as_deref().unwrap_or_default(),
    )
    .map_err(invalid)?;
    if let Some(expires) = body.expires_at {
        key.expires_at = expires
            .as_deref()
            .map(timestamps::parse)
            .transpose()
            .map_err(|_| invalid("expires_at must be a valid RFC3339 timestamp"))?;
    }
    if let Some(models) = body.model_limits
        && models != key.allowed_models
    {
        key.allowed_models = canonicalize_group_ids(&models);
    }
    if let Some(ips) = body.ip_whitelist
        && ips != key.ip_whitelist
    {
        key.ip_whitelist = canonicalize_ip_whitelist(&ips).map_err(invalid)?;
    }
    if let Some(enabled) = body.reasoning_envelope_enabled {
        let default = keys.reasoning.unwrap_or(true);
        if enabled != key.reasoning_envelope.unwrap_or(default) {
            key.reasoning_envelope = (enabled != default).then_some(enabled);
        }
    }
    if let Some(mode) = body.responses_ws_mode
        && mode != key.responses_ws_mode.unwrap_or(keys.ws_mode)
    {
        key.responses_ws_mode = (mode != keys.ws_mode).then_some(mode);
    }
    if let Some(value) = body.name {
        key.name = value;
    }
    key.enabled = body.enabled.unwrap_or(key.enabled);
    if let Some(value) = body.model_redirects {
        key.redirects = value;
    }
    if let Some(value) = body.transforms {
        key.transforms = value;
    }
    if let Some(value) = body.downstream_wire {
        key.downstream_wire = value;
    }
    if let Some(value) = body.media_policy {
        key.media_policy = value;
    }
    Ok(())
}

// The comment after a comma belongs to the preceding key, but toml_edit
// attaches it to the following value (or the array's trailing whitespace).
fn take_short(table: &mut dyn TableLike, at: usize) -> Result<Value, Error> {
    let array = table
        .get_mut("api_keys")
        .and_then(Item::as_array_mut)
        .ok_or_else(shape)?;
    let mut key = array.remove(at);
    let (previous, leading) = split_comments(
        key.decor()
            .prefix()
            .and_then(|p| p.as_str())
            .unwrap_or_default(),
    );
    let leading = leading.to_owned();
    let after = array.get(at).map_or_else(
        || array.trailing().as_str(),
        |v| v.decor().prefix().and_then(|p| p.as_str()),
    );
    let (inline, following) = split_comments(after.unwrap_or_default());
    let remainder = format!("{previous}{following}");
    if let Some(next) = array.get_mut(at) {
        next.decor_mut().set_prefix(remainder);
    } else {
        array.set_trailing(remainder);
    }
    if array.is_empty()
        && !array
            .decor()
            .suffix()
            .and_then(|s| s.as_str())
            .is_some_and(|s| s.contains('#'))
    {
        table.remove("api_keys");
    }
    if !inline.is_empty() {
        key.decor_mut().set_suffix(inline);
    }
    key.decor_mut().set_prefix(leading);
    Ok(key)
}

pub(crate) fn update(
    doc: &mut DocumentMut,
    v: &View,
    id: &str,
    body: UpdateApiKeyRequest,
) -> Result<Expected, Error> {
    let i = v
        .keys
        .rows
        .iter()
        .position(|k| k.id() == id)
        .ok_or_else(missing_key)?;
    let mut next = Requested::from(&v.keys);
    let old = &v.keys.rows[i].config;
    let mut key = (**old).clone();
    apply(&v.keys, &mut key, body)?;
    if key == **old {
        return Ok(Expected::Keys(next));
    }
    let table = inbound(doc)?;
    if i < next.short {
        let mut raw = take_short(table, i)?;
        let row = append(doc)?;
        let prefix = raw
            .decor()
            .prefix()
            .and_then(|p| p.as_str())
            .filter(|s| s.contains('#'))
            .map(str::to_owned);
        raw.decor_mut().set_prefix(" ");
        row.insert("key", Item::Value(raw));
        if let Some(prefix) = prefix {
            row.key_mut("key")
                .ok_or_else(shape)?
                .leaf_decor_mut()
                .set_prefix(prefix);
        }
        write(row, Some(old), &key)?;
        next.short -= 1;
        next.rows.remove(i);
        next.rows.push(Arc::new(key));
    } else {
        let row = table
            .get_mut("keys")
            .and_then(|list| list.get_mut(i - next.short))
            .and_then(Item::as_table_like_mut)
            .ok_or_else(shape)?;
        write(row, Some(old), &key)?;
        next.rows[i] = Arc::new(key);
    }
    Ok(Expected::Keys(next))
}

pub(crate) fn remove(doc: &mut DocumentMut, v: &View, ids: &[String]) -> Result<Expected, Error> {
    let ids: HashSet<_> = ids.iter().map(String::as_str).collect();
    let mut next = Requested::from(&v.keys);
    for (i, key) in v.keys.rows.iter().enumerate().rev() {
        if !ids.contains(key.id()) {
            continue;
        }
        let table = inbound(doc)?;
        next.rows.remove(i);
        if i < next.short {
            take_short(table, i)?;
            next.short -= 1;
        } else {
            let list = table.get_mut("keys").ok_or_else(shape)?;
            if let Some(array) = list.as_array_of_tables_mut() {
                array.remove(i - next.short);
            } else {
                list.as_array_mut()
                    .ok_or_else(shape)?
                    .remove(i - next.short);
            }
        }
    }
    Ok(Expected::Keys(next))
}

pub(crate) fn access(doc: &mut DocumentMut, v: &View, required: bool) -> Result<Expected, Error> {
    let mut next = Requested::from(&v.keys);
    if required != v.keys.required() {
        set_field(inbound(doc)?, "require_key", required);
        next.require_key = Some(required);
    }
    Ok(Expected::Keys(next))
}
