//! The native JSON object behind a typed value, with the typed values taken out.
//!
//! A decoder reads an object through [`Reader`]. A member it takes leaves a hole. A member it
//! does not take, or cannot represent, stays in place, so forgetting a member never loses it.
//! [`Layout::fill`] puts the current typed values back into the holes. A hole without a value is
//! omitted, so a value that a transform deleted cannot return.

use super::forward::remove_value;
use super::{Protocol, Shape};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::fmt;
use std::sync::Arc;

/// A layout and the protocol that wrote it.
#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
pub struct Native {
    origin: Protocol,
    /// The shape of the node that owns the layout. Absent for any other owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shape: Option<Shape>,
    layout: Layout,
}

impl Native {
    /// The layout of anything but a node. For a node, see [`Node::with_native`](super::Node::with_native).
    pub fn new(origin: Protocol, layout: Layout) -> Self {
        Self {
            origin,
            shape: None,
            layout,
        }
    }

    pub(super) fn of_node(origin: Protocol, shape: Shape, layout: Layout) -> Self {
        Self {
            origin,
            shape: Some(shape),
            layout,
        }
    }

    pub(super) fn node_layout(&self, reader: Protocol, shape: Shape) -> Option<&Layout> {
        (self.origin == reader && self.shape == Some(shape)).then_some(&self.layout)
    }

    pub(super) fn into_node_layout(self, reader: Protocol, shape: Shape) -> Option<Layout> {
        (self.origin == reader && self.shape == Some(shape)).then_some(self.layout)
    }

    pub fn origin(&self) -> Protocol {
        self.origin
    }

    /// The layout, for the codec of the protocol that wrote it. Any other codec gets `None`:
    /// semantics that a second protocol needs belong in a typed field. The layout of a node is
    /// only available from [`Node::layout`](super::Node::layout).
    pub fn layout(&self, reader: Protocol) -> Option<&Layout> {
        (self.origin == reader && self.shape.is_none()).then_some(&self.layout)
    }

    /// Like [`Native::layout`], for an encoder that fills it.
    pub fn into_layout(self, reader: Protocol) -> Option<Layout> {
        (self.origin == reader && self.shape.is_none()).then_some(self.layout)
    }

    /// Every value that URP does not represent, by its path such as `thinking.block_binding`. An
    /// explicit `null` or `[]` asks for nothing and is left out.
    pub fn unknown(&self) -> Vec<(String, &Value)> {
        let mut found = Vec::new();
        self.layout.unknown("", &mut found);
        found
    }

    /// Removes every value that URP does not represent and `keep` refuses, for a provider that
    /// speaks the protocol but rejects members of another vendor. `keep` also sees each explicit
    /// `null`. An object that this empties is omitted, unlike an object that arrived empty.
    pub fn retain_unknown(&mut self, mut keep: impl FnMut(&str, &mut Value) -> bool) {
        self.layout.retain_unknown("", &mut keep);
    }

    /// Removes one value that URP does not represent, also from inside a larger one. Returns
    /// whether it was there.
    pub fn remove_unknown(&mut self, path: &str) -> bool {
        self.layout.remove_unknown(path)
    }
}

/// The members of one native object, in wire order.
#[derive(Debug, Clone, Default, PartialEq, Hash)]
pub struct Layout {
    members: Members,
}

// Flat typed layouts have no mutable extras. A bookmark, retry and prepared
// prefix can share their field names and spellings without sharing user data.
#[derive(Clone, PartialEq, Hash)]
enum Members {
    Typed(Arc<[(String, Slot)]>),
    Mixed(Vec<(String, Slot)>),
}

impl Default for Members {
    fn default() -> Self {
        Self::Mixed(Vec::new())
    }
}

impl fmt::Debug for Members {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl Members {
    fn as_slice(&self) -> &[(String, Slot)] {
        match self {
            Self::Typed(fields) => fields,
            Self::Mixed(fields) => fields,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    /// A value that no typed field holds: an unknown member, an explicit `null`, or a known
    /// member with a value that URP cannot represent.
    Raw(Value),
    /// A typed field holds the value.
    Typed(Spelling),
    /// An object that belongs to one typed value, such as `thinking`. Without that value it is
    /// gone, along with its unknown members.
    Object(Layout),
    /// An object that only groups members of its parent, such as `stream_options`. It keeps its
    /// unknown members when none of the typed ones are set.
    Group(Layout),
    /// An array with typed values somewhere inside it.
    List(Vec<Slot>),
    /// A raw value that the gateway removed. The mark tells an emptied object from `{}`.
    Removed,
}

/// How the native object wrote a value that a typed field now holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spelling {
    #[default]
    Plain,
    /// An array, where the protocol also accepts a bare value.
    List,
    /// A native token, such as `end_turn`. It applies only while it still decodes to the
    /// current typed value. It never holds text, arguments or media.
    Token(String),
    Base64 {
        url_safe: bool,
        padded: bool,
    },
    /// A count of output tokens that leaves out the reasoning tokens.
    WithoutReasoning,
}

impl Layout {
    fn from_members(fields: Vec<(String, Slot)>) -> Self {
        let members = if !fields.is_empty()
            && fields
                .iter()
                .all(|(_, slot)| matches!(slot, Slot::Typed(_)))
        {
            Members::Typed(fields.into())
        } else {
            Members::Mixed(fields)
        };
        Self { members }
    }

    pub fn is_empty(&self) -> bool {
        self.members.as_slice().is_empty()
    }

    pub fn get(&self, key: &str) -> Option<&Slot> {
        self.members
            .as_slice()
            .iter()
            .find_map(|(name, slot)| (name == key).then_some(slot))
    }

    /// The layout of a nested object.
    pub fn nested(&self, key: &str) -> Option<&Layout> {
        match self.get(key)? {
            Slot::Object(layout) | Slot::Group(layout) => Some(layout),
            _ => None,
        }
    }

    /// Whether the native object had a value here that a typed field now holds.
    pub fn is_typed(&self, key: &str) -> bool {
        self.get(key).is_some_and(Slot::is_typed)
    }

    /// The native tokens of a list, in order. See [`Layout::token`].
    pub fn tokens(&self, key: &str) -> impl Iterator<Item = &str> {
        let slots = match self.get(key) {
            Some(Slot::List(slots)) => slots.as_slice(),
            _ => &[],
        };
        slots.iter().filter_map(|slot| match slot {
            Slot::Typed(Spelling::Token(token)) => Some(token.as_str()),
            _ => None,
        })
    }

    /// How a member was written, except for a token, which may no longer fit the typed value.
    pub fn spelling(&self, key: &str) -> Option<&Spelling> {
        match self.get(key)? {
            Slot::Typed(Spelling::Token(_)) => None,
            Slot::Typed(spelling) => Some(spelling),
            _ => None,
        }
    }

    /// The native token of a member. `fits` decodes it and compares the result with the current
    /// typed value.
    pub fn token(&self, key: &str, fits: impl FnOnce(&str) -> bool) -> Option<&str> {
        match self.get(key)? {
            Slot::Typed(Spelling::Token(token)) => fits(token).then_some(token),
            _ => None,
        }
    }

    /// The first of several names for one field that the native object used.
    pub fn name_of<'a>(&self, names: &[&'a str]) -> Option<&'a str> {
        names.iter().copied().find(|name| self.get(name).is_some())
    }

    /// Whether an encoder that writes `keys` in this order needs no layout to repeat the object.
    pub fn is_canonical(&self, keys: &[&str]) -> bool {
        let mut keys = keys.iter();
        self.members.as_slice().iter().all(|(name, slot)| {
            matches!(slot, Slot::Typed(Spelling::Plain)) && keys.any(|key| key == name)
        })
    }

    /// Rebuilds the native object around the current typed values. A typed value replaces a raw
    /// one of the same name, and typed values without a hole follow in their own order.
    ///
    /// A [`Slot::Object`] that is absent from `typed` was deleted. An encoder therefore writes an
    /// object for every typed struct that is present, also when none of its own members are set. A
    /// list keeps the elements that URP does not represent, also when it is absent from `typed`.
    pub fn fill(self, typed: Map<String, Value>) -> Map<String, Value> {
        self.fill_with(typed, true)
    }

    /// Like [`Layout::fill`], for a stream frame that reports only some members of a typed value,
    /// such as cumulative usage. A typed value without a hole is left out.
    pub fn fill_reported(self, typed: Map<String, Value>) -> Map<String, Value> {
        self.fill_with(typed, false)
    }

    fn fill_with(self, mut typed: Map<String, Value>, append: bool) -> Map<String, Value> {
        let fields = self.members.as_slice();
        if append && fields.is_empty() {
            return typed;
        }
        if matches!(self.members, Members::Typed(_))
            && fields.iter().map(|(k, _)| k).eq(typed.keys())
        {
            return typed;
        }
        let mut object = Map::with_capacity(fields.len().max(typed.len()));
        match self.members {
            Members::Typed(fields) => {
                for (key, _) in fields.iter() {
                    if let Some((name, value)) = typed.shift_remove_entry(key) {
                        object.insert(name, value);
                    }
                }
            }
            Members::Mixed(fields) => {
                for (key, slot) in fields {
                    let value = typed.shift_remove(&key);
                    if let Some(value) = slot.fill(value, append) {
                        object.insert(key, value);
                    }
                }
            }
        }
        if append {
            object.extend(typed);
        }
        object
    }

    fn unknown<'a>(&'a self, path: &str, found: &mut Vec<(String, &'a Value)>) {
        let Members::Mixed(fields) = &self.members else {
            return;
        };
        for (key, slot) in fields {
            slot.unknown(path, key, found);
        }
    }

    fn retain_unknown(&mut self, path: &str, keep: &mut impl FnMut(&str, &mut Value) -> bool) {
        let Members::Mixed(fields) = &mut self.members else {
            return;
        };
        for (key, slot) in fields {
            slot.retain_unknown(path, key, keep);
        }
    }

    fn remove_unknown(&mut self, path: &str) -> bool {
        let (key, rest) = match path.split_once('.') {
            Some((key, rest)) => (key, Some(rest)),
            None => (path, None),
        };
        let Members::Mixed(fields) = &mut self.members else {
            return false;
        };
        let slot = fields
            .iter_mut()
            .find_map(|(name, slot)| (name == key).then_some(slot));
        match (slot, rest) {
            (Some(slot @ Slot::Raw(_)), None) => {
                *slot = Slot::Removed;
                true
            }
            (Some(Slot::Raw(value)), Some(rest)) => remove_value(value, rest),
            (Some(Slot::Object(layout) | Slot::Group(layout)), Some(rest)) => {
                layout.remove_unknown(rest)
            }
            _ => false,
        }
    }
}

fn member_path(parent: &str, key: impl fmt::Display) -> String {
    match parent {
        "" => key.to_string(),
        parent => format!("{parent}.{key}"),
    }
}

impl Slot {
    fn unknown<'a>(
        &'a self,
        parent: &str,
        key: impl fmt::Display,
        found: &mut Vec<(String, &'a Value)>,
    ) {
        match self {
            Self::Raw(Value::Null) | Self::Typed(_) | Self::Removed => {}
            Self::Raw(Value::Array(items)) if items.is_empty() => {}
            Self::Raw(value) => found.push((member_path(parent, key), value)),
            Self::Object(layout) | Self::Group(layout) => {
                layout.unknown(&member_path(parent, key), found)
            }
            Self::List(slots) => {
                let path = member_path(parent, key);
                for (index, slot) in slots.iter().enumerate() {
                    slot.unknown(&path, index, found);
                }
            }
        }
    }

    fn retain_unknown(
        &mut self,
        parent: &str,
        key: impl fmt::Display,
        keep: &mut impl FnMut(&str, &mut Value) -> bool,
    ) {
        match self {
            Self::Typed(_) | Self::Removed => {}
            Self::Raw(value) => {
                if !keep(&member_path(parent, key), value) {
                    *self = Self::Removed;
                }
            }
            Self::Object(layout) | Self::Group(layout) => {
                layout.retain_unknown(&member_path(parent, key), keep)
            }
            Self::List(slots) => {
                let path = member_path(parent, key);
                for (index, slot) in slots.iter_mut().enumerate() {
                    slot.retain_unknown(&path, index, keep);
                }
            }
        }
    }

    fn fill(self, typed: Option<Value>, append: bool) -> Option<Value> {
        let fill_object = |layout: Layout, typed| {
            let was_empty = layout.is_empty();
            let object = layout.fill_with(typed, append);
            // An object that lost all of its members was deleted. `{}` on the wire was not.
            (was_empty || !object.is_empty()).then_some(Value::Object(object))
        };
        match (self, typed) {
            (Self::Raw(raw), typed) => Some(typed.unwrap_or(raw)),
            (Self::Typed(_) | Self::Removed, typed) => typed,
            (Self::Object(layout) | Self::Group(layout), Some(Value::Object(typed))) => {
                fill_object(layout, typed)
            }
            (Self::Group(layout), None) => fill_object(layout, Map::new()),
            (Self::List(slots), typed @ (None | Some(Value::Array(_)))) => {
                let typed = match typed {
                    Some(Value::Array(typed)) => typed,
                    _ => Vec::new(),
                };
                let was_empty = slots.is_empty();
                // After an insertion or a deletion nobody knows which element a slot was for, and
                // its unknown members must not move to a neighbor.
                let in_place = typed.len() == slots.iter().filter(|slot| slot.is_typed()).count();
                let mut typed = typed.into_iter();
                let mut list = Vec::with_capacity(slots.len().max(typed.len()));
                for slot in slots {
                    match slot {
                        Self::Raw(raw) => list.push(raw),
                        Self::Removed => {}
                        slot if in_place => {
                            list.extend(typed.next().and_then(|item| slot.fill(Some(item), append)))
                        }
                        _ => list.extend(typed.next()),
                    }
                }
                list.extend(typed);
                (was_empty || !list.is_empty()).then_some(Value::Array(list))
            }
            (Self::Object(_) | Self::Group(_) | Self::List(_), typed) => typed,
        }
    }

    fn is_typed(&self) -> bool {
        !matches!(self, Self::Raw(_) | Self::Removed)
    }
}

/// Takes typed values out of one native object.
///
/// What stays behind counts as a control, which another protocol may lose. A decoder therefore
/// keeps conversation content that it cannot read as an [`Opaque`](super::Opaque) node.
#[derive(Debug)]
pub struct Reader {
    members: Vec<(String, Slot)>,
}

impl Reader {
    pub fn new(object: Map<String, Value>) -> Self {
        Self {
            members: object
                .into_iter()
                .map(|(key, value)| (key, Slot::Raw(value)))
                .collect(),
        }
    }

    /// A member that is still in place. A decoder looks at the members it cannot do without before
    /// it takes anything, and keeps the whole object as an opaque node when one is unreadable. A
    /// default in its place would overwrite the native value on the way out.
    pub fn peek(&self, key: &str) -> Option<&Value> {
        self.members.iter().find_map(|(name, slot)| match slot {
            Slot::Raw(value) if name == key => Some(value),
            _ => None,
        })
    }

    /// The object as it arrived, for an opaque node. `None` when a member was already taken.
    pub fn into_object(self) -> Option<Map<String, Value>> {
        self.members
            .into_iter()
            .map(|(key, slot)| match slot {
                Slot::Raw(value) => Some((key, value)),
                _ => None,
            })
            .collect()
    }

    /// Takes one member. `parse` returns the value unchanged when URP cannot represent it, and
    /// the member then stays in the layout. That includes a value the typed field cannot tell from
    /// absence, such as `[]` for a list.
    #[must_use = "a taken value that no typed field gets is lost"]
    pub fn take<T>(
        &mut self,
        key: &str,
        parse: impl FnOnce(Value) -> Result<T, Value>,
    ) -> Option<T> {
        self.take_slot(key, |value| {
            parse(value).map(|typed| (typed, Slot::Typed(Spelling::Plain)))
        })
    }

    /// Like [`Reader::take`], for a value whose native spelling the typed field does not keep.
    #[must_use = "a taken value that no typed field gets is lost"]
    pub fn take_spelled<T>(
        &mut self,
        key: &str,
        parse: impl FnOnce(Value) -> Result<(T, Spelling), Value>,
    ) -> Option<T> {
        self.take_slot(key, |value| {
            parse(value).map(|(typed, spelling)| (typed, Slot::Typed(spelling)))
        })
    }

    /// Reads a nested object that belongs to one typed value, which `read` returns. A member of
    /// another type stays in the layout.
    pub fn object<T>(&mut self, key: &str, read: impl FnOnce(&mut Reader) -> T) -> Option<T> {
        self.nested(key, read, Slot::Object)
    }

    /// Reads a nested object that only groups members of its parent.
    pub fn group<T>(&mut self, key: &str, read: impl FnOnce(&mut Reader) -> T) -> Option<T> {
        self.nested(key, read, Slot::Group)
    }

    fn nested<T>(
        &mut self,
        key: &str,
        read: impl FnOnce(&mut Reader) -> T,
        slot: fn(Layout) -> Slot,
    ) -> Option<T> {
        self.take_slot(key, |value| match value {
            Value::Object(object) => {
                let mut reader = Reader::new(object);
                let typed = read(&mut reader);
                Ok((typed, slot(reader.finish())))
            }
            other => Err(other),
        })
    }

    /// Reads an array in which only some elements are typed. `read` returns an element unchanged
    /// when URP cannot represent it. An element type that has a `native` field keeps its layout
    /// there, where it moves along with the element.
    pub fn list<T>(
        &mut self,
        key: &str,
        mut read: impl FnMut(Value) -> Result<(T, Slot), Value>,
    ) -> Option<Vec<T>> {
        self.take_slot(key, |value| match value {
            Value::Array(items) => {
                let mut typed = Vec::with_capacity(items.len());
                let slots = items
                    .into_iter()
                    .map(|item| match read(item) {
                        Ok((value, slot)) => {
                            typed.push(value);
                            slot
                        }
                        Err(raw) => Slot::Raw(raw),
                    })
                    .collect();
                Ok((typed, Slot::List(slots)))
            }
            other => Err(other),
        })
    }

    pub fn finish(self) -> Layout {
        Layout::from_members(self.members)
    }

    /// Like [`Reader::take`], for a value whose layout `parse` builds itself.
    #[must_use = "a taken value that no typed field gets is lost"]
    pub fn take_slot<T>(
        &mut self,
        key: &str,
        parse: impl FnOnce(Value) -> Result<(T, Slot), Value>,
    ) -> Option<T> {
        let slot = self
            .members
            .iter_mut()
            .find_map(|(name, slot)| (name == key).then_some(slot))?;
        let Slot::Raw(value) = slot else {
            return None;
        };
        match parse(value.take()) {
            Ok((typed, taken)) => {
                *slot = taken;
                Some(typed)
            }
            Err(raw) => {
                *slot = Slot::Raw(raw);
                None
            }
        }
    }
}

impl Serialize for Layout {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.members
                .as_slice()
                .iter()
                .map(|(key, slot)| (key, slot)),
        )
    }
}

impl<'de> Deserialize<'de> for Layout {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Members;

        impl<'de> Visitor<'de> for Members {
            type Value = Layout;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a native object layout")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Layout, A::Error> {
                let mut members = Vec::with_capacity(map.size_hint().unwrap_or(0).min(64));
                while let Some(member) = map.next_entry::<String, Slot>()? {
                    members.push(member);
                }
                let mut names: Vec<&str> = members.iter().map(|(key, _)| key.as_str()).collect();
                names.sort_unstable();
                if let Some(pair) = names.windows(2).find(|pair| pair[0] == pair[1]) {
                    return Err(serde::de::Error::custom(format!(
                        "duplicate member {}",
                        pair[0]
                    )));
                }
                Ok(Layout::from_members(members))
            }
        }

        deserializer.deserialize_map(Members)
    }
}
