use super::{
    RequestLogFilters, RequestLogView, SeaValue, ascii_folded_like_pattern,
    ascii_folded_sql_expression, normalize_request_log_filter, validate_request_log_model_filter,
};
use chrono::{DateTime, Utc};
use std::fmt::Write;

fn trigram_candidate(term: &str) -> bool {
    term.chars().nth(2).is_some() && !term.contains('\0')
}

fn fts_literal(term: &str) -> String {
    format!(r#""{}""#, term.replace('"', r#""""#))
}

pub(super) fn append_request_log_filters(
    sql: &mut String,
    values: &mut Vec<SeaValue>,
    postgres: bool,
    view: RequestLogView,
    filters: RequestLogFilters<'_>,
) -> Result<(), String> {
    let mut idx = values.len() + 1;
    let mut fts = Vec::new();
    if let Some(model) = normalize_request_log_filter(filters.model) {
        validate_request_log_model_filter(Some(model))?;
        let models: Vec<_> = model
            .split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .collect();
        if !models.is_empty() {
            let column = ascii_folded_sql_expression("rl.model", postgres);
            if !postgres && models.iter().all(|m| trigram_candidate(m)) {
                let terms = models.iter().map(|m| fts_literal(m)).collect::<Vec<_>>();
                fts.push(format!("model : ({})", terms.join(" OR ")));
            }
            sql.push_str(" AND (");
            for (i, term) in models.into_iter().enumerate() {
                if i != 0 {
                    sql.push_str(" OR ");
                }
                write!(sql, "{column} LIKE ${idx} ESCAPE '\\'").unwrap();
                values.push(ascii_folded_like_pattern(term).into());
                idx += 1;
            }
            sql.push(')');
        }
    }
    for (column, value) in [
        ("status", filters.status),
        ("api_key_id", filters.api_key_id),
        ("channel_id", filters.channel_id),
    ] {
        if let Some(value) = normalize_request_log_filter(value) {
            write!(sql, " AND rl.{column} = ${idx}").unwrap();
            values.push(value.into());
            idx += 1;
        }
    }
    if let Some(username) = normalize_request_log_filter(filters.username) {
        write!(sql, " AND (rl.user_id IN (SELECT id FROM users WHERE username = ${idx}) OR rl.request_kind = 'active_probe_connectivity')").unwrap();
        values.push(username.into());
        idx += 1;
    }
    if let Some(exact) = filters.exact {
        exact.append(sql, values, &mut idx, postgres)?;
    }
    for term in filters.search.into_iter().flat_map(str::split_whitespace) {
        // The PostgreSQL indexes separate fields with U+0001. A literal
        // separator requires a field-by-field comparison instead.
        if postgres && !term.contains('\x01') {
            let text = r#"LOWER((coalesce(rl.model,'')||chr(1)||coalesce(rl.upstream_model,'')||chr(1)||coalesce(rl.request_id,'')||chr(1)||coalesce(rl.request_ip,'')) COLLATE "C")"#;
            if term.chars().nth(2).is_some() {
                write!(sql, " AND {text} LIKE ${idx} ESCAPE '\\'").unwrap();
                values.push(ascii_folded_like_pattern(term).into());
            } else {
                write!(sql, " AND strpos({text}, ${idx}) > 0").unwrap();
                if view == RequestLogView::Page {
                    write!(sql, " AND monoize_log_short_terms(rl.model, rl.upstream_model, rl.request_id, rl.request_ip) @> ARRAY[${idx}::text]").unwrap();
                }
                values.push(term.to_ascii_lowercase().into());
            }
        } else {
            if !postgres && trigram_candidate(term) {
                fts.push(fts_literal(term));
            }
            sql.push_str(" AND (");
            for (i, field) in [
                "rl.model",
                "rl.upstream_model",
                "rl.request_id",
                "rl.request_ip",
            ]
            .into_iter()
            .enumerate()
            {
                if i != 0 {
                    sql.push_str(" OR ");
                }
                let column = ascii_folded_sql_expression(field, postgres);
                write!(sql, "{column} LIKE ${idx} ESCAPE '\\'").unwrap();
            }
            sql.push(')');
            values.push(ascii_folded_like_pattern(term).into());
        }
        idx += 1;
    }
    // Intersect posting lists inside FTS instead of materializing up to nine
    // rowid sets. LIKE remains authoritative for ASCII folding and escapes.
    if !fts.is_empty() {
        write!(
            sql,
            " AND rl.rowid IN (SELECT rowid FROM log_text WHERE log_text MATCH ${idx})"
        )
        .unwrap();
        values.push(fts.join(" AND ").into());
    }
    Ok(())
}

#[derive(PartialEq)]
pub(super) struct TimeBounds {
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
}

impl TimeBounds {
    pub(super) fn parse(filters: RequestLogFilters<'_>) -> Result<Self, String> {
        let parse = |value: &str| {
            DateTime::parse_from_rfc3339(value)
                .map(|date| date.to_utc())
                .map_err(|e| e.to_string())
        };
        Ok(Self {
            from: filters.time_from.map(parse).transpose()?,
            to: filters.time_to.map(parse).transpose()?,
        })
    }

    pub(super) fn filtered(&self) -> bool {
        self.from.is_some() || self.to.is_some()
    }

    pub(super) fn append(&self, sql: &mut String, values: &mut Vec<SeaValue>, legacy: bool) {
        let column = if legacy {
            sql.push_str(" AND rl.created_at_unix_ms IS NULL");
            "rl.created_at"
        } else {
            "rl.created_at_unix_ms"
        };
        for (op, bound) in [(">=", self.from), ("<", self.to)] {
            if let Some(bound) = bound {
                values.push(if legacy {
                    bound.to_rfc3339().into()
                } else {
                    bound.timestamp_millis().into()
                });
                write!(sql, " AND {column} {op} ${}", values.len()).unwrap();
            }
        }
    }
}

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
