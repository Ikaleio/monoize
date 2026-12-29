//! Writes messages, which requests and responses share.

use super::controls;
use super::message::role_of;
use super::parts::{self, Position};
use super::{
    EXTRA, Form, ORIGIN, calls, citations, is_aggregator, put_signature, thoughts, tools,
    unsupported,
};
use crate::urp::{
    BuiltinTool, CacheBreakpoint, ConfigUpdate, Kind, Layout, Losses, Media, MediaUse, Medium,
    Message, Node, Owner, Protocol, Role, Sealed, Spelling, Text, TokenLogprob, ToolChange,
    ToolEntry, Unsupported,
    codec::value::{Object, Put},
    codec::{seal, write_opaque},
};
use serde_json::{Map, Value, json};

/// Token scores, which stand next to the message.
#[derive(Default)]
pub(super) struct Scores {
    pub content: Vec<TokenLogprob>,
    pub refusal: Vec<TokenLogprob>,
    pub reasoning: Vec<TokenLogprob>,
}

impl Scores {
    pub fn is_empty(&self) -> bool {
        self.content.is_empty() && self.refusal.is_empty() && self.reasoning.is_empty()
    }
}

pub(super) struct Written {
    pub object: Object,
    pub scores: Scores,
}

/// Collects the nodes of one message by the member that holds them.
pub(super) struct Draft<'a, 'l> {
    form: &'a Form<'a>,
    losses: &'l mut Losses,
    role: Role,
    layout: Layout,
    content: Vec<Part>,
    /// The last part ends in a Markdown image, and the text after it belongs to the same string.
    glued: bool,
    /// Characters of content so far, where the citations of the next text start.
    length: u64,
    thoughts: Vec<Node>,
    refusal: Option<String>,
    images: Vec<Value>,
    calls: Vec<Value>,
    annotations: Vec<Value>,
    signature: Option<String>,
    scores: Scores,
    /// All other members.
    object: Object,
}

enum Part {
    /// Text without anything else, which can become a bare string.
    Words(String),
    Object(Value),
}

/// Writes one message around the members in `object`. `None` when nothing of it is left.
pub(super) fn message(
    message: Message,
    role: Role,
    nodes: Vec<Node>,
    mut object: Object,
    form: &Form<'_>,
    losses: &mut Losses,
) -> Result<Option<Written>, Unsupported> {
    let Message {
        id,
        place: _,
        phase,
        until_next_user,
        cache,
        native,
    } = message;
    let layout = native
        .and_then(|native| native.into_layout(ORIGIN))
        .unwrap_or_default();
    let native = !layout.is_empty();
    let name = layout.token("role", |name| role_of(name) == role);
    object.put("role", name.unwrap_or(role.as_str()));
    object.put_some("id", id.filter(|_| native));
    if native || form.is_client() {
        object.put_some("phase", phase.as_ref().map(|phase| phase.as_str()));
    } else if phase.is_some() {
        losses.add(Owner::Message, None, "phase");
    }
    if until_next_user {
        losses.add(Owner::Message, None, "until_next_user");
    }
    if let Some(cache) = cache
        && !form.put_marker(&cache, &layout, &mut object)
    {
        losses.add(Owner::Message, None, "cache");
    }
    let mut draft = Draft {
        form,
        losses,
        role,
        layout,
        content: Vec::new(),
        glued: false,
        length: 0,
        thoughts: Vec::new(),
        refusal: None,
        images: Vec::new(),
        calls: Vec::new(),
        annotations: Vec::new(),
        signature: None,
        scores: Scores::default(),
        object,
    };
    let mut empty = false;
    for node in nodes {
        empty |= node.kind == Kind::Empty;
        draft.push(node)?;
    }
    Ok(draft.finish(empty))
}

/// What a subagent says is not part of the answer.
pub(super) fn is_from_subagent(node: &Node) -> bool {
    node.agent.as_deref().is_some_and(|agent| agent != "/root")
}

impl Draft<'_, '_> {
    fn push(&mut self, mut node: Node) -> Result<(), Unsupported> {
        if self.form.is_client() && is_from_subagent(&node) {
            self.losses.add(Owner::Node, None, "agent");
            return Ok(());
        }
        // Google puts it next to the content, where its other clients look for it.
        if self.form.is_client()
            && node.is_lone_state()
            && let Some(sealed) = node.take_lone_state(Protocol::Gemini)
        {
            let signature = self.write_signature(sealed, &Layout::default(), false);
            self.signature = signature.or(self.signature.take());
            return Ok(());
        }
        let content_thought = |layout: &Layout| layout.is_typed("thinking");
        match &node.kind {
            Kind::Reasoning(_) if !node.layout(ORIGIN).is_some_and(content_thought) => {
                if let Kind::Reasoning(reasoning) = &mut node.kind {
                    self.scores.reasoning.append(&mut reasoning.logprobs);
                }
                self.thoughts.push(node);
                return Ok(());
            }
            Kind::BuiltinCall(_) if node.layout(ORIGIN).is_some() => {
                self.thoughts.push(node);
                return Ok(());
            }
            Kind::ToolCall(_) if calls::is_function_call(&node) => {
                let layout = node.take_layout(ORIGIN);
                if let Kind::ToolCall(call) = node.kind {
                    let call = calls::write_function_call(call, layout, self.losses);
                    self.object.put("function_call", call);
                }
                return Ok(());
            }
            _ => {}
        }
        let layout = node.take_layout(ORIGIN);
        let Node {
            id,
            msg: _,
            role: _,
            agent,
            cache,
            signature,
            kind,
            native: _,
        } = node;
        if agent.is_some() {
            self.losses.add(Owner::Node, None, "agent");
        }
        let is_call = matches!(kind, Kind::ToolCall(_));
        let signature =
            signature.and_then(|signature| self.write_signature(signature, &layout, is_call));
        match kind {
            Kind::Text(text) => {
                self.signature = signature.or(self.signature.take());
                let text = self.take_text(text);
                self.push_text(text, cache, layout);
            }
            Kind::Refusal(refusal) => {
                self.scores.refusal.extend(refusal.logprobs);
                if layout.is_typed("refusal") {
                    let part = json!({"type": "refusal", "refusal": refusal.text});
                    self.push_part(part, layout);
                } else {
                    self.refusal.get_or_insert_default().push_str(&refusal.text);
                }
            }
            Kind::Reasoning(reasoning) => {
                let part = parts::thinking(reasoning, self.form, self.losses);
                self.content
                    .push(Part::Object(Value::Object(layout.fill(part))));
            }
            Kind::Media(media) if self.is_speech(&media.medium, &layout) => {
                let audio = parts::speech(*media, id)?;
                self.object.put("audio", Value::Object(layout.fill(audio)));
            }
            Kind::Media(media) => self.push_media(*media, cache, signature, layout)?,
            Kind::ToolCall(call) => {
                if cache.is_some() {
                    self.losses.add(Owner::Node, None, "cache");
                }
                let mut object = Map::new();
                if let Some(signature) = &signature {
                    match self.form.signature_path() {
                        Some(path) => path.write(&mut object, signature.as_str().into()),
                        None => put_signature(signature, &mut object),
                    }
                }
                let call = calls::write(call, object, layout, self.losses);
                self.calls.push(call);
            }
            Kind::ConfigUpdate(update) => self.push_update(*update),
            Kind::Opaque(opaque) if opaque.origin == ORIGIN && opaque.name == calls::CALLS => {
                self.calls.push(write_opaque(opaque, cache.as_ref()));
            }
            Kind::Opaque(opaque) if opaque.origin == ORIGIN => {
                let part = write_opaque(opaque, cache.as_ref());
                self.content.push(Part::Object(part));
            }
            Kind::Opaque(opaque) if opaque.notice => {
                self.losses
                    .add(Owner::Node, Some(opaque.origin), opaque.name);
            }
            Kind::Opaque(_) => return Err(unsupported("a native item of another protocol")),
            Kind::BuiltinCall(call) => self.push_trace(&call.tool)?,
            Kind::BuiltinResult(result) => self.push_trace(&result.tool)?,
            Kind::Compaction(compaction) => match compaction.summary {
                Some(summary) => self.push_text(summary, cache, layout),
                None if self.form.is_client() => self.losses.add(Owner::Node, None, "compaction"),
                None => return Err(unsupported("an encrypted summary")),
            },
            Kind::Empty => {}
            Kind::ToolResult(_) => return Err(unsupported("a tool result in a message")),
        }
        Ok(())
    }

    fn push_media(
        &mut self,
        media: Media,
        cache: Option<CacheBreakpoint>,
        signature: Option<String>,
        layout: Layout,
    ) -> Result<(), Unsupported> {
        if media.purpose == MediaUse::Markdown {
            let text = parts::markdown(media)?;
            self.glued = matches!(self.content.last(), Some(Part::Words(_)));
            self.push_text(text, None, Layout::default());
            self.glued = true;
            return Ok(());
        }
        let image = self.role == Role::Assistant && media.medium == Medium::Image;
        let position = self.position(!layout.is_empty(), image);
        let mut object = Map::new();
        if let Some(cache) = cache
            && !self.form.put_marker(&cache, &layout, &mut object)
        {
            self.losses.add(Owner::Node, None, "cache");
        }
        if let Some(signature) = &signature {
            put_signature(signature, &mut object);
        }
        let written = parts::media(media, layout, object, position, self.form)?;
        let in_content = !self.layout.is_typed("images")
            && self.layout.spelling("content") == Some(&Spelling::List);
        if image && !in_content {
            self.images.extend(written);
        } else {
            self.content.extend(written.into_iter().map(Part::Object));
        }
        Ok(())
    }

    /// The trace of a provider tool has no place here. The answer around it stays.
    fn push_trace(&mut self, tool: &BuiltinTool) -> Result<(), Unsupported> {
        if !self.form.is_client() && *tool != BuiltinTool::WebSearch {
            return Err(unsupported("a call of a provider tool"));
        }
        self.losses.add(Owner::Node, None, tool.as_str());
        Ok(())
    }

    fn position(&self, native: bool, image: bool) -> Position {
        match self.role {
            _ if native => Position::Native,
            _ if image && self.form.is_client() => Position::Native,
            Role::User => Position::User,
            Role::Assistant if image && is_aggregator(self.form.dialect) => Position::Native,
            Role::Assistant => Position::Answer,
            Role::Tool => Position::ToolResult,
            _ => Position::Instructions,
        }
    }

    fn is_speech(&self, medium: &Medium, layout: &Layout) -> bool {
        *medium == Medium::Audio && self.role == Role::Assistant && !layout.is_typed("input_audio")
    }

    fn take_text(&mut self, text: Text) -> String {
        let Text {
            text,
            citations,
            logprobs,
        } = text;
        self.scores.content.extend(logprobs);
        if citations.is_empty() && !self.form.is_client() {
            return text;
        }
        let length = text.chars().count() as u64;
        // An upstream takes back only the annotations that it wrote itself.
        let known = self.form.is_client() || self.layout.is_typed("annotations");
        for citation in citations {
            let written = citations::write(citation, self.length, length);
            match written.filter(|_| known) {
                Some(citation) => self.annotations.push(citation),
                None => self.losses.add(Owner::Node, None, "citations"),
            }
        }
        self.length += length;
        text
    }

    fn push_text(&mut self, text: String, cache: Option<CacheBreakpoint>, layout: Layout) {
        let glued = std::mem::take(&mut self.glued);
        let mut object = Map::new();
        if let Some(cache) = cache
            && !self.form.put_marker(&cache, &layout, &mut object)
        {
            self.losses.add(Owner::Node, None, "cache");
        }
        if layout.is_empty() && object.is_empty() {
            match self.content.last_mut() {
                Some(Part::Words(words)) if glued => words.push_str(&text),
                _ => self.content.push(Part::Words(text)),
            }
            return;
        }
        object.put("type", layout.token("type", |_| true).unwrap_or("text"));
        object.put("text", text);
        self.content
            .push(Part::Object(Value::Object(layout.fill(object))));
    }

    fn push_part(&mut self, part: Value, layout: Layout) {
        if let Value::Object(object) = part {
            self.content
                .push(Part::Object(Value::Object(layout.fill(object))));
        }
    }

    /// Google binds a signature to a part. A client can always bring it back. An upstream gets it
    /// only when its own object had one, or when the operator named a member for calls.
    fn write_signature(
        &mut self,
        signature: Sealed,
        layout: &Layout,
        is_call: bool,
    ) -> Option<String> {
        if self.form.is_client() {
            return seal::close(signature, Protocol::Gemini, self.form.issuer);
        }
        let known = layout.is_typed(EXTRA)
            || self.layout.is_typed(EXTRA)
            || (is_call && self.form.signature_path().is_some());
        if known && signature.origin == Protocol::Gemini {
            return Some(signature.value);
        }
        self.losses.add(Owner::Node, None, "signature");
        None
    }

    fn push_update(&mut self, update: ConfigUpdate) {
        let ConfigUpdate {
            tools,
            reasoning,
            response_format,
            turn_only,
        } = update;
        for (present, path) in [
            (response_format.is_some(), "response_format"),
            (turn_only, "turn_only"),
        ] {
            if present {
                self.losses.add(Owner::Node, None, path);
            }
        }
        if let Some(reasoning) = reasoning {
            let empty = Layout::default();
            let update = self.layout.nested("configuration_update");
            let layout = update.unwrap_or(&empty);
            let mut object = Map::new();
            controls::write_back(reasoning, layout, &mut object);
            self.object.put("configuration_update", object);
        }
        let entries = match tools {
            Some(ToolChange::Edit { add, remove }) => {
                if !remove.is_empty() {
                    self.losses.add(Owner::Node, None, "tools.remove");
                }
                add
            }
            Some(ToolChange::Replace { tools }) => {
                self.losses.add(Owner::Node, None, "tools.replace");
                tools
            }
            None => return,
        };
        let mut written = Vec::with_capacity(entries.len());
        for entry in entries {
            match entry {
                ToolEntry::Define(tool) => {
                    written.extend(tools::write(*tool, self.form, self.losses));
                }
                ToolEntry::Enable(_) => self.losses.add(Owner::Node, None, "tools.enable"),
            }
        }
        self.object.put("tools", written);
    }

    fn finish(mut self, empty: bool) -> Option<Written> {
        let thoughts = std::mem::take(&mut self.thoughts);
        let base = self.object.len();
        thoughts::write(
            thoughts,
            &self.layout,
            self.form,
            &mut self.object,
            self.losses,
        );
        let nothing = self.object.len() == base
            && base <= 1
            && self.content.is_empty()
            && self.refusal.is_none()
            && self.calls.is_empty()
            && self.images.is_empty();
        if nothing && !empty && !self.form.is_client() {
            return None;
        }
        let content = std::mem::take(&mut self.content);
        let content = self.write_content(content);
        let Self {
            form,
            layout,
            refusal,
            images,
            calls,
            annotations,
            signature,
            scores,
            mut object,
            ..
        } = self;
        object.put_some("content", content);
        // The provider always has this member in an answer.
        if form.is_client() && layout.is_empty() {
            object.put("refusal", Value::Null);
        }
        object.put_some("refusal", refusal);
        for (key, list) in [
            ("images", images),
            (calls::CALLS, calls),
            ("annotations", annotations),
        ] {
            if !list.is_empty() {
                object.put(key, list);
            }
        }
        if let Some(signature) = &signature {
            put_signature(signature, &mut object);
        }
        Some(Written {
            object: layout.fill(object),
            scores,
        })
    }

    /// `None` keeps what the native object had. An answer without words says `null`.
    fn write_content(&self, content: Vec<Part>) -> Option<Value> {
        if content.is_empty() {
            let native = !self.layout.is_empty() && !self.layout.is_typed("content");
            let silent = self.role == Role::Assistant;
            return (!native).then(|| if silent { Value::Null } else { "".into() });
        }
        let list = self.layout.spelling("content") == Some(&Spelling::List);
        let words = content.iter().all(|part| matches!(part, Part::Words(_)));
        if words && !list && (content.len() == 1 || self.form.is_client()) {
            let mut texts = content.into_iter().map(|part| match part {
                Part::Words(text) => text,
                Part::Object(_) => String::new(),
            });
            let mut text = texts.next().unwrap_or_default();
            texts.for_each(|more| text.push_str(&more));
            return Some(text.into());
        }
        let parts = content.into_iter().map(|part| match part {
            Part::Words(text) => json!({"type": "text", "text": text}),
            Part::Object(part) => part,
        });
        Some(Value::Array(parts.collect()))
    }
}
