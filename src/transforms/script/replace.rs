//! Replaces fixed texts in words that arrive in pieces.

/// What to find, and what to write in its place.
pub struct Replacer(Vec<(String, String)>);

impl Replacer {
    pub fn new(mut pairs: Vec<(String, String)>) -> Self {
        pairs.retain(|(find, _)| !find.is_empty());
        // The longest text wins where several begin at one place.
        pairs.sort_by_key(|(find, _)| std::cmp::Reverse(find.len()));
        Self(pairs)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Replaces in `held` and `chunk` together. An end that could still become a match goes to
    /// `held`, unless nothing follows. Returns whether anything was replaced.
    pub fn apply(&self, held: &mut String, chunk: &mut String, is_last: bool) -> bool {
        held.push_str(chunk);
        let words = std::mem::take(held);
        chunk.clear();
        let mut replaced = false;
        let mut rest = words.as_str();
        while let Some(first) = rest.chars().next() {
            let begins =
                |(find, _): &&(String, String)| find.len() > rest.len() && find.starts_with(rest);
            if !is_last && self.0.iter().any(|pair| begins(&pair)) {
                held.push_str(rest);
                break;
            }
            let step = match self.0.iter().find(|(find, _)| rest.starts_with(find)) {
                Some((find, with)) => {
                    chunk.push_str(with);
                    replaced = true;
                    find.len()
                }
                None => {
                    chunk.push(first);
                    first.len_utf8()
                }
            };
            rest = &rest[step..];
        }
        replaced
    }
}
