use super::{Gateway, body, formatted, invalid};
use crate::edit::Error;
use monoize_control::ClientConnection;
use serde::Serialize;
use serde_json::{Map, Serializer, Value, json, ser::PrettyFormatter};

type Settings = Map<String, Value>;
const URL: &str = "ANTHROPIC_BASE_URL";
const TOKEN: &str = "ANTHROPIC_AUTH_TOKEN";
const MODEL: &str = "ANTHROPIC_MODEL";
const SMALL: &str = "ANTHROPIC_DEFAULT_HAIKU_MODEL";
const HELPER: &str = "apiKeyHelper";
const HEADERS: &str = "ANTHROPIC_CUSTOM_HEADERS";
const KEY: &str = "ANTHROPIC_API_KEY";
const DISCOVERY: &str = "CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY";
const MANAGED: [&str; 7] = [URL, TOKEN, MODEL, SMALL, KEY, DISCOVERY, HELPER];

fn parse(source: &str) -> Result<Settings, Error> {
    let text = body(source);
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let settings: Settings =
        serde_json::from_str(&text).map_err(|e| invalid(&format!("Fix settings.json: {e}.")))?;
    if settings.get("env").is_some_and(|env| !env.is_object()) {
        return Err(invalid("Use a JSON object for env in settings.json."));
    }
    Ok(settings)
}

fn render(source: &str, settings: &Settings) -> String {
    let indent = source
        .lines()
        .find_map(|line| {
            let n = line.len() - line.trim_start().len();
            (n > 0).then_some(&line.as_bytes()[..n])
        })
        .unwrap_or(b"  ");
    let mut bytes = Vec::new();
    let mut serializer =
        Serializer::with_formatter(&mut bytes, PrettyFormatter::with_indent(indent));
    settings.serialize(&mut serializer).expect("JSON settings");
    if source.ends_with('\n') {
        bytes.push(b'\n');
    }
    formatted(source, String::from_utf8(bytes).expect("JSON is UTF-8"))
}

fn credential(line: &str) -> bool {
    line.split_once(':').is_some_and(|(name, _)| {
        let name = name.trim();
        name.eq_ignore_ascii_case("authorization") || name.eq_ignore_ascii_case("x-api-key")
    })
}

fn get<'a>(doc: &'a Settings, key: &str) -> Option<&'a Value> {
    if key == HELPER {
        doc.get(key)
    } else {
        doc.get("env")?.get(key)
    }
}

fn env(doc: &mut Settings) -> &mut Settings {
    doc.entry("env")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .unwrap()
}

pub(super) fn connect(
    source: &str,
    gateway: &Gateway<'_>,
    model: &str,
    small: Option<&str>,
) -> Result<String, Error> {
    let mut doc = parse(source)?;
    // Claude sends x-api-key alongside a bearer token. Mask shell exports and disable
    // the user's helper rather than forwarding a second credential to the gateway.
    if let Some(helper) = doc.get_mut(HELPER) {
        *helper = "".into();
    }
    let vars = env(&mut doc);
    let small = small
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(model);
    for (key, value) in [
        (URL, gateway.base_url),
        (TOKEN, gateway.token()),
        (KEY, ""),
        (MODEL, model),
        (SMALL, small),
        (DISCOVERY, "1"),
    ] {
        vars.insert(key.into(), value.into());
    }
    if let Some(Value::String(headers)) = vars.get_mut(HEADERS)
        && headers.lines().any(credential)
    {
        *headers = headers
            .split_inclusive('\n')
            .filter(|s| !credential(s))
            .collect();
    }
    Ok(render(source, &doc))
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
    let value = |key| get(&doc, key).and_then(Value::as_str);
    if gateway.is_some_and(|gw| value(URL) != Some(gw.base_url) || value(TOKEN) != Some(gw.token()))
        || value(HEADERS).is_some_and(|s| s.lines().any(credential))
    {
        return Ok(ClientConnection::Changed);
    }
    if source != written {
        let expected = parse(written)?;
        if MANAGED.iter().any(|k| get(&doc, k) != get(&expected, k)) {
            return Ok(ClientConnection::Changed);
        }
    }
    let model = value(MODEL).unwrap_or_default();
    let small_model = value(SMALL).filter(|&s| s != model).map(str::to_owned);
    Ok(ClientConnection::Connected {
        model: model.into(),
        small_model,
    })
}

pub(super) fn restore(
    source: &str,
    written: &str,
    original: Option<&str>,
) -> Result<Option<String>, Error> {
    let mut doc = parse(source)?;
    let last = parse(written)?;
    let before = parse(original.unwrap_or_default())?;
    let mut changed = false;
    for key in MANAGED.into_iter().chain([HEADERS]) {
        let old = get(&before, key);
        if old == get(&last, key) || get(&doc, key) != get(&last, key) {
            continue;
        }
        let map = if key == HELPER {
            &mut doc
        } else {
            env(&mut doc)
        };
        if let Some(old) = old {
            map.insert(key.into(), old.clone());
        } else {
            map.shift_remove(key);
        }
        changed = true;
    }
    if !changed {
        return Ok(Some(source.into()));
    }
    if !before.contains_key("env")
        && doc
            .get("env")
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty)
    {
        doc.shift_remove("env");
    }
    Ok((original.is_some() || !doc.is_empty()).then(|| render(source, &doc)))
}
