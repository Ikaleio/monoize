//! Both names of a member. ProtoJSON accepts `topP` and `top_p` alike.
//!
//! The codec asks for the camel case name. The layout keeps the one that the client used, and
//! [`fill`] writes that one again.

use crate::urp::{Layout, Reader, Slot, codec::value::Object};
use serde_json::Value;
use std::borrow::Cow;

pub(super) fn snake_case(name: &str) -> Cow<'_, str> {
    if !name.bytes().any(|letter| letter.is_ascii_uppercase()) {
        return Cow::Borrowed(name);
    }
    let mut snake = String::with_capacity(name.len() + 4);
    for letter in name.chars() {
        if letter.is_ascii_uppercase() {
            snake.push('_');
        }
        snake.push(letter.to_ascii_lowercase());
    }
    Cow::Owned(snake)
}

pub(super) trait ProtoNames {
    fn has(&self, name: &str) -> bool;

    /// The name that the object uses for `member`, or `member` itself when it has none.
    fn name(&self, member: &'static str) -> Cow<'static, str> {
        if !self.has(member) {
            let snake = snake_case(member);
            if self.has(&snake) {
                return snake;
            }
        }
        Cow::Borrowed(member)
    }
}

impl ProtoNames for Reader {
    fn has(&self, name: &str) -> bool {
        self.peek(name).is_some()
    }
}

impl ProtoNames for Layout {
    fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
}

/// [`Layout::fill`] for typed members in camel case.
pub(super) fn fill(layout: Layout, mut typed: Object) -> Object {
    use_names(&mut typed, &layout);
    layout.fill(typed)
}

fn use_names(typed: &mut Object, layout: &Layout) {
    if layout.is_empty() {
        return;
    }
    let renamed: Vec<(String, String)> = typed
        .keys()
        .filter(|name| !layout.has(name))
        .filter_map(|name| {
            let snake = snake_case(name);
            layout
                .has(&snake)
                .then(|| (name.clone(), snake.into_owned()))
        })
        .collect();
    for (name, snake) in renamed {
        if let Some(value) = typed.shift_remove(&name) {
            typed.insert(snake, value);
        }
    }
    for (name, value) in typed {
        match (value, layout.get(name)) {
            (Value::Object(members), Some(Slot::Object(nested) | Slot::Group(nested))) => {
                use_names(members, nested);
            }
            (Value::Array(items), Some(Slot::List(slots))) => {
                let typed = slots.iter().filter(|slot| !matches!(slot, Slot::Raw(_)));
                for (item, slot) in items.iter_mut().zip(typed) {
                    if let (Value::Object(members), Slot::Object(nested)) = (item, slot) {
                        use_names(members, nested);
                    }
                }
            }
            _ => {}
        }
    }
}
