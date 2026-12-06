//! Shared case-sensitive glob matching for model patterns.
//!
//! Semantics (spec: `urp-transform-system.spec.md` TF-4a and
//! `monoize-upstream-routing.spec.md` api_type_overrides): matching is
//! case-sensitive and anchored to the full value; `*` matches any sequence of
//! zero or more characters; `?` matches exactly one character; every other
//! character matches only itself. Both wildcards match any Unicode scalar
//! value, including newline.
//!
//! This replaces per-call `Regex::new` translation on the routing and stream
//! hot paths: the two-pointer backtracking scan is allocation-free and never
//! compiles a regular expression.

/// Returns true when `value` matches the anchored, case-sensitive glob
/// `pattern` (`*` = any sequence, `?` = exactly one character).
pub fn case_sensitive_glob_match(mut pattern: &str, mut value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let mut star = None;
    while let Some(c) = value.chars().next() {
        match pattern.chars().next() {
            Some('*') => {
                pattern = &pattern[1..];
                star = Some((pattern, value));
            }
            Some(p) if p == '?' || p == c => {
                pattern = &pattern[p.len_utf8()..];
                value = &value[c.len_utf8()..];
            }
            _ => {
                let Some((after_star, remaining)) = star else {
                    return false;
                };
                let Some(first) = remaining.chars().next() else {
                    return false;
                };
                value = &remaining[first.len_utf8()..];
                pattern = after_star;
                star = Some((pattern, value));
            }
        }
    }
    pattern.bytes().all(|byte| byte == b'*')
}
