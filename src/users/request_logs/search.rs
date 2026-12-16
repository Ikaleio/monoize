use super::SeaValue;
use std::fmt::Write;

/// Exact predicates in addition to the text, model and time filters.
#[derive(Debug, Default, serde::Deserialize)]
pub struct RequestLogSearch {
    pub request_id: Option<String>,
    pub session_id: Option<String>,
    /// A pasted UUID can identify either a Monoize request or a downstream session.
    pub trace_id: Option<String>,
    pub usage: Option<String>,
}

const COUNTS: [(&str, &str); 7] = [
    ("input", "rl.input_tokens"),
    ("output", "rl.output_tokens"),
    ("read", "rl.cache_read_tokens"),
    ("write", "rl.cache_creation_tokens"),
    ("reason", "rl.reasoning_tokens"),
    ("tokens", "rl.input_tokens + rl.output_tokens"),
    (
        "uncached",
        "CASE WHEN rl.input_tokens IS NOT NULL THEN CASE WHEN rl.input_tokens > COALESCE(rl.cache_read_tokens,0) + COALESCE(rl.cache_creation_tokens,0) THEN rl.input_tokens - COALESCE(rl.cache_read_tokens,0) - COALESCE(rl.cache_creation_tokens,0) ELSE 0 END END",
    ),
];

fn usage_terms(text: &str) -> impl Iterator<Item = Option<(&str, i64)>> {
    text.split(',').enumerate().map(|(index, item)| {
        let (name, value) = item.split_once(':')?;
        let count = value.parse::<i64>().ok()?;
        if index >= 8 || !(0..=9_007_199_254_740_991).contains(&count) {
            return None;
        }
        let expr = if name == "any" {
            "any"
        } else {
            COUNTS.iter().find(|(field, _)| *field == name)?.1
        };
        Some((expr, count))
    })
}

impl RequestLogSearch {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self
            .request_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 512 || id.chars().any(char::is_control))
        {
            return Err("request_id");
        }
        if self
            .session_id
            .as_ref()
            .is_some_and(|id| crate::client_sessions::normalize(id).is_none())
        {
            return Err("session_id");
        }
        if self
            .trace_id
            .as_ref()
            .is_some_and(|id| id.len() != 36 || uuid::Uuid::try_parse(id).is_err())
        {
            return Err("trace_id");
        }
        if self
            .usage
            .as_deref()
            .is_some_and(|usage| usage_terms(usage).any(|item| item.is_none()))
        {
            return Err("usage");
        }
        Ok(())
    }

    pub(super) fn append(
        &self,
        sql: &mut String,
        values: &mut Vec<SeaValue>,
        idx: &mut usize,
        postgres: bool,
    ) -> Result<(), String> {
        let mut bind = |value: SeaValue| {
            let n = *idx;
            values.push(value);
            *idx += 1;
            n
        };
        let mut session = |id: &str, any: bool| -> Result<(), String> {
            let normalized = crate::client_sessions::normalize(id).ok_or("invalid session ID")?;
            sql.push_str(" AND (");
            if any {
                let n = bind(id.into());
                write!(sql, "rl.request_id = ${n} OR ").unwrap();
                if id != normalized {
                    let n = bind(normalized.clone().into());
                    write!(sql, "rl.request_id = ${n} OR ").unwrap();
                }
            }
            let n = bind(normalized.into());
            if postgres {
                write!(sql, "(rl.session_ids_json IS NOT NULL AND rl.session_ids_json::jsonb @> jsonb_build_array(${n}::text))").unwrap();
            } else {
                write!(
                    sql,
                    "rl.id IN (SELECT log_id FROM request_log_sessions WHERE session_id = ${n})"
                )
                .unwrap();
            }
            sql.push(')');
            Ok(())
        };
        if let Some(id) = &self.session_id {
            session(id, false)?;
        }
        if let Some(id) = &self.trace_id {
            session(id, true)?;
        }
        if let Some(id) = self.request_id.as_deref() {
            let n = bind(id.into());
            if let Some(canonical) = id.strip_prefix("req_") {
                let m = bind(canonical.into());
                write!(sql, " AND rl.request_id IN (${n},${m})").unwrap();
            } else {
                write!(sql, " AND rl.request_id = ${n}").unwrap();
            }
        }
        if let Some(usage) = &self.usage {
            for term in usage_terms(usage) {
                let (expr, count) = term.ok_or("invalid token filter")?;
                let n = bind(count.into());
                if postgres {
                    // Use the same indexed expression for bare numbers and scoped counts.
                    let fields = COUNTS.map(|(_, s)| s).join(",");
                    write!(sql, " AND ARRAY[{fields}] @> ARRAY[${n}::bigint]").unwrap();
                } else if expr == "any" {
                    // A union lets SQLite use one expression index per field even with ORDER BY.
                    let candidates = COUNTS
                        .map(|(_, s)| {
                            format!(
                                "SELECT rowid FROM request_logs WHERE ({}) = ${n}",
                                s.replace("rl.", "")
                            )
                        })
                        .join(" UNION ALL ");
                    write!(sql, " AND rl.rowid IN ({candidates})").unwrap();
                }
                if expr != "any" {
                    write!(sql, " AND ({expr}) = ${n}").unwrap();
                }
            }
        }
        Ok(())
    }
}
