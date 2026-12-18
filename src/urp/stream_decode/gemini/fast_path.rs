//! Zero-allocation fast-path deserializer for plain Gemini SSE text delta frames.

use super::super::CowStr;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::borrow::Cow;
use std::fmt;

pub(super) struct FastGeminiTextDelta<'a> {
    pub(super) candidate_index: u64,
    pub(super) text: Cow<'a, str>,
    pub(super) model_version: Option<Cow<'a, str>>,
}

struct FastTextPart<'a>(Cow<'a, str>);
impl<'de: 'a, 'a> de::Deserialize<'de> for FastTextPart<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastTextPart<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("plain text part")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut text: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    if key == "text" {
                        let s = map.next_value::<CowStr<'de>>()?.0;
                        if s.is_empty() {
                            return Err(de::Error::custom("empty text"));
                        }
                        text = Some(s);
                    } else {
                        return Err(de::Error::custom("fallback"));
                    }
                }
                match text {
                    Some(t) => Ok(FastTextPart(t)),
                    None => Err(de::Error::custom("missing text")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

struct FastPartsSeq<'a>(Cow<'a, str>);
impl<'de: 'a, 'a> de::Deserialize<'de> for FastPartsSeq<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastPartsSeq<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("single-element parts array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let Some(first) = seq.next_element::<FastTextPart<'de>>()? else {
                    return Err(de::Error::custom("empty parts"));
                };
                if seq.next_element::<IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("multiple parts"));
                }
                Ok(FastPartsSeq(first.0))
            }
        }
        d.deserialize_seq(V)
    }
}

struct FastContentObj<'a>(Cow<'a, str>);
impl<'de: 'a, 'a> de::Deserialize<'de> for FastContentObj<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastContentObj<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("gemini content object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut text: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "parts" => text = Some(map.next_value::<FastPartsSeq<'de>>()?.0),
                        "role" => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                        _ => return Err(de::Error::custom("fallback")),
                    }
                }
                match text {
                    Some(t) => Ok(FastContentObj(t)),
                    None => Err(de::Error::custom("missing parts")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

struct FastCandidateObj<'a> {
    index: u64,
    text: Cow<'a, str>,
}
impl<'de: 'a, 'a> de::Deserialize<'de> for FastCandidateObj<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastCandidateObj<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("gemini candidate object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut index = 0u64;
                let mut text: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "index" => index = map.next_value::<u64>()?,
                        "content" => text = Some(map.next_value::<FastContentObj<'de>>()?.0),
                        _ => return Err(de::Error::custom("fallback")),
                    }
                }
                match text {
                    Some(text) => Ok(FastCandidateObj { index, text }),
                    None => Err(de::Error::custom("missing content")),
                }
            }
        }
        d.deserialize_map(V)
    }
}

struct FastCandidatesSeq<'a>(FastCandidateObj<'a>);
impl<'de: 'a, 'a> de::Deserialize<'de> for FastCandidatesSeq<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastCandidatesSeq<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("single-element candidates array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let Some(first) = seq.next_element::<FastCandidateObj<'de>>()? else {
                    return Err(de::Error::custom("empty candidates"));
                };
                if seq.next_element::<IgnoredAny>()?.is_some() {
                    return Err(de::Error::custom("multiple candidates"));
                }
                Ok(FastCandidatesSeq(first))
            }
        }
        d.deserialize_seq(V)
    }
}

impl<'de: 'a, 'a> de::Deserialize<'de> for FastGeminiTextDelta<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FastGeminiTextDelta<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("gemini text delta frame")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut candidate: Option<FastCandidateObj<'de>> = None;
                let mut model_version: Option<Cow<'de, str>> = None;
                while let Some(key) = map.next_key::<&'de str>()? {
                    match key {
                        "candidates" => {
                            candidate = Some(map.next_value::<FastCandidatesSeq<'de>>()?.0);
                        }
                        "modelVersion" => {
                            model_version = Some(map.next_value::<CowStr<'de>>()?.0);
                        }
                        "responseId" => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                        _ => return Err(de::Error::custom("fallback")),
                    }
                }
                match candidate {
                    Some(c) => Ok(FastGeminiTextDelta {
                        candidate_index: c.index,
                        text: c.text,
                        model_version,
                    }),
                    None => Err(de::Error::custom("missing candidates")),
                }
            }
        }
        d.deserialize_map(V)
    }
}
