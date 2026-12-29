//! Conservative defaults for discovery when neither the operator nor models.dev has data.
//! These are not generation overrides (in particular, not a request for max output tokens).

use super::{ParsedModelId, ResolvedModelCapabilities};

#[derive(Default)]
pub(crate) struct Discovery {
    pub context: Option<i64>,
    pub input: Option<i64>,
    output: Option<i64>,
    pub predates_thinking: bool,
    pub working: Option<i64>,
    pub image: bool,
    pub original_detail: bool,
    pub verbosity: bool,
}

impl Discovery {
    pub(crate) fn output_limit(&self, caps: &ResolvedModelCapabilities) -> Option<i64> {
        caps.default_max_tokens
            .filter(|_| caps.declared.output)
            .and_then(|n| i64::try_from(n).ok())
            .or(self.output)
    }
}

impl ParsedModelId {
    /// Offline defaults for familiar families; never apply a vendor's limit just because the
    /// channel happens to speak its protocol.
    pub(crate) fn discovery(&self) -> Discovery {
        let mut info = Discovery::default();
        let Some(version) = self.version else {
            info.image = self.canonical.starts_with("gpt-4o");
            return info;
        };
        match self.family.as_str() {
            "gpt" if version >= (5, 0) => {
                info.image = true;
                info.verbosity = true;
                info.original_detail = version >= (5, 4);
                if ((5, 4)..=(6, 3)).contains(&version)
                    && !self.tags.iter().any(|tag| {
                        matches!(tag.as_str(), "mini" | "nano")
                            || (version.0 == 5 && tag == "cyber")
                    })
                {
                    info.context = Some(1_050_000);
                    info.input = Some(922_000);
                    info.output = Some(128_000);
                    info.working = Some(272_000);
                }
            }
            "gemini-pro" | "gemini-flash" | "gemini-flash-lite" if version >= (2, 5) => {
                info.image = true;
                info.context = Some(1_048_576);
                info.output = Some(65_536);
                // Pro has a context price step. A client may still opt into the full window.
                info.working = (self.family == "gemini-pro").then_some(200_000);
            }
            family if family.starts_with("claude-") && version >= (3, 0) => {
                info.image = true;
                info.context = Some(if version >= (4, 6) {
                    1_000_000
                } else {
                    200_000
                });
                // The legacy budget wire rule covers earlier models too, but extended
                // thinking first shipped with 3.7.
                info.predates_thinking = version < (3, 7);
            }
            _ => {}
        }
        info
    }
}
