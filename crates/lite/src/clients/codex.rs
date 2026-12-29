use super::{Gateway, body, formatted, invalid};
use crate::edit::Error;
use monoize_control::ClientConnection;
use toml_edit::{DocumentMut, InlineTable, Item, Table, Value, value};

const PROVIDER: &str = "model_provider";
const PROVIDERS: &str = "model_providers";
const TOKEN: &str = "experimental_bearer_token";
const CATALOG: &str = "model_catalog_url";
const FIELDS: [&str; 4] = ["base_url", TOKEN, CATALOG, "name"];

fn parse(source: &str) -> Result<DocumentMut, Error> {
    let text = body(source);
    let doc = text.parse::<DocumentMut>().map_err(|e| {
        let pos = e.span().map(|s| s.start).unwrap_or_default();
        let line = text.as_bytes()[..pos]
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
            + 1;
        invalid(&format!("Fix config.toml at line {line}: {}.", e.message()))
    })?;
    if doc.get(PROVIDERS).is_some_and(|p| !p.is_table_like()) {
        return Err(invalid("Use a table for model_providers in config.toml."));
    }
    Ok(doc)
}

pub(super) fn connect(source: &str, gateway: &Gateway<'_>, model: &str) -> Result<String, Error> {
    let mut doc = parse(source)?;
    // Current Codex rejects the legacy selector at startup. Keep the named profiles.
    doc.remove("profile");
    let parent = doc.entry(PROVIDERS).or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    // Do not inherit another provider's headers or credentials, even if it shares our name.
    let mut id = "monoize".to_owned();
    let mut i = 1;
    while parent.get(&id).is_some() {
        i += 1;
        id = format!("monoize-{i}");
    }
    let mut provider = InlineTable::new();
    provider.insert("name", "Monoize".into());
    provider.insert("base_url", format!("{}/v1", gateway.base_url).into());
    provider.insert(TOKEN, gateway.token().into());
    provider.insert(CATALOG, format!("{}/v1/models", gateway.base_url).into());
    if let Some(inline) = parent.as_inline_table_mut() {
        inline.insert(&id, Value::InlineTable(provider));
    } else {
        parent[&id] = Item::Table(provider.into_table());
    }
    for (key, text) in [("model", model), (PROVIDER, &id)] {
        if let Some(item) = doc.get_mut(key) {
            let old = item
                .as_value_mut()
                .ok_or_else(|| invalid(&format!("Use a string for {key} in config.toml.")))?;
            let mut new = Value::from(text);
            *new.decor_mut() = old.decor().clone();
            *old = new;
        } else {
            doc[key] = value(text);
        }
    }
    Ok(formatted(source, doc.to_string()))
}

pub(super) fn state(
    source: &str,
    written: Option<&str>,
    gateway: Option<&Gateway<'_>>,
) -> Result<ClientConnection, Error> {
    let doc = parse(source)?;
    let Some(written) = written else {
        return Ok(ClientConnection::Disconnected);
    };
    let Some(id) = doc.get(PROVIDER).and_then(Item::as_str) else {
        return Ok(ClientConnection::Changed);
    };
    let Some(provider) = doc.get(PROVIDERS).and_then(|p| p.get(id)) else {
        return Ok(ClientConnection::Changed);
    };
    let field = |key: &str| provider.get(key).and_then(Item::as_str);
    if gateway.is_some_and(|gw| {
        field(TOKEN) != Some(gw.token())
            || field("base_url") != Some(&format!("{}/v1", gw.base_url))
    }) {
        return Ok(ClientConnection::Changed);
    }
    let model = doc.get("model").and_then(Item::as_str);
    if source != written {
        let last = parse(written)?;
        // The manual setup guide uses env_key. A user switching to it owns their provider.
        if doc.contains_key("profile")
            || provider.get("env_key").is_some()
            || provider.get("auth").is_some()
            || Some(id) != last[PROVIDER].as_str()
            || model != last["model"].as_str()
            || FIELDS
                .iter()
                .any(|key| field(key) != last[PROVIDERS][id][key].as_str())
        {
            return Ok(ClientConnection::Changed);
        }
    }
    Ok(ClientConnection::Connected {
        model: model.unwrap_or_default().into(),
        small_model: None,
    })
}

pub(super) fn restore(
    source: &str,
    written: &str,
    original: Option<&str>,
) -> Result<Option<String>, Error> {
    let mut doc = parse(source)?;
    let last = parse(written)?;
    let mut before = parse(original.unwrap_or_default())?;
    let mut changed = false;
    for key in ["model", PROVIDER, "profile"] {
        let ours = match last.get(key) {
            Some(v) => {
                doc.get(key).and_then(Item::as_str) == v.as_str()
                    && before.get(key).and_then(Item::as_str) != v.as_str()
            }
            None => !doc.contains_key(key) && before.contains_key(key),
        };
        if !ours {
            continue;
        }
        if let Some(value) = before.remove(key) {
            doc[key] = value;
        } else {
            doc.remove(key);
        }
        changed = true;
    }
    let id = last[PROVIDER].as_str().unwrap();
    if let Some(providers) = doc.get_mut(PROVIDERS).and_then(Item::as_table_like_mut)
        && let Some(provider) = providers.get_mut(id).and_then(Item::as_table_like_mut)
    {
        // A provider with user additions still requires a name to load.
        for key in FIELDS {
            if key == "name" && provider.len() > 1 {
                continue;
            }
            if provider.get(key).and_then(Item::as_str) == last[PROVIDERS][id][key].as_str() {
                provider.remove(key);
                changed = true;
            }
        }
        if provider.is_empty() {
            providers.remove(id);
        }
    }
    if !changed {
        return Ok(Some(source.into()));
    }
    let text = doc.to_string();
    Ok((original.is_some() || !text.trim().is_empty()).then(|| formatted(source, text)))
}
