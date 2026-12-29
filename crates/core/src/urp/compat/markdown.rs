//! Images that stand in a text as Markdown, such as `![a boat](https://example.org/boat.png)`.

use crate::payload;
use crate::transforms::TransformError;
use crate::transforms::output::{Opening, OutputRule, Pieces, Verdict, Words};
use crate::urp::{
    Generated, Kind, Media, MediaUse, Medium, Node, Role, Source, Text,
    codec::media::{data_url, split_data_url},
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::borrow::Cow;
use std::collections::HashMap;
use std::io;

type Outcome<T> = Result<T, TransformError>;

/// Which addresses count as an image. Anything else stays text, because only the sender can open
/// it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Addresses {
    /// `data:` URLs.
    Inline,
    /// Those, and the ones of the web.
    Public,
}

/// Cuts a complete text at its images. `None` when it has none.
pub(super) fn cut(text: &str, addresses: Addresses, purpose: MediaUse) -> Option<Pieces> {
    let mut pieces = Pieces::default();
    let mut found = false;
    let mut add = |mut media: Box<Media>| {
        found = true;
        media.purpose = purpose;
        // Only Markdown has a place for the description of an image.
        media.title.take_if(|_| purpose != MediaUse::Markdown);
        Kind::Media(media)
    };
    let held = read_all(text, addresses, &mut add, &mut pieces);
    pieces.text(text[held..].to_owned());
    found.then_some(pieces)
}

/// Hands out the texts and images of `text`, and returns where the end starts that more text can
/// turn into an image.
fn read_all(
    text: &str,
    addresses: Addresses,
    image: &mut dyn FnMut(Box<Media>) -> Kind,
    pieces: &mut Pieces,
) -> usize {
    let mut start = 0;
    let mut from = 0;
    while let Some(found) = text[from..].find('!') {
        let at = from + found;
        match read(&text[at..], addresses) {
            Reading::Image(length, media) => {
                pieces.text(text[start..at].to_owned());
                start = at + length;
                from = start;
                pieces.leave_out(&text[at..start]);
                pieces.node(Node::new(Role::Assistant, image(media)));
            }
            Reading::None(length) => from = at + length,
            Reading::Undecided => {
                pieces.text(text[start..at].to_owned());
                return at;
            }
        }
    }
    pieces.text(text[start..].to_owned());
    text.len()
}

enum Reading {
    Image(usize, Box<Media>),
    /// So many bytes are no image.
    None(usize),
    Undecided,
}

/// Reads the image at the start of a text that begins with `!`. A line break ends the description
/// and any space ends the address, so that an ordinary text is not held back for long.
fn read(text: &str, addresses: Addresses) -> Reading {
    let Some(rest) = text.strip_prefix("![") else {
        return match text.len() {
            1 => Reading::Undecided,
            _ => Reading::None(1),
        };
    };
    let Some(end) = rest.find([']', '\n']) else {
        return Reading::Undecided;
    };
    let (label, rest) = rest.split_at(end);
    let label_end = "![".len() + end + 1;
    let address = match rest.strip_prefix("](") {
        Some(address) => address,
        None if rest == "]" => return Reading::Undecided,
        None => return Reading::None(label_end),
    };
    let Some(length) = address.find(ends_address) else {
        return match can_become_source(address, addresses) {
            true => Reading::Undecided,
            false => Reading::None(label_end),
        };
    };
    let whole = label_end + 1 + length + 1;
    let source = match address[length..].starts_with(')') {
        true => source(&address[..length], addresses),
        false => None,
    };
    match source {
        Some((source, media_type)) => Reading::Image(
            whole,
            Box::new(Media {
                medium: Medium::Image,
                source,
                media_type,
                filename: None,
                title: (!label.is_empty()).then(|| label.to_owned()),
                context: None,
                detail: None,
                purpose: MediaUse::Content,
                generated: None,
                thought: false,
            }),
        ),
        None => Reading::None(whole),
    }
}

fn ends_address(letter: char) -> bool {
    letter == ')' || letter.is_ascii_whitespace()
}

const DATA: &str = "data:image/";
const WEB: [&str; 2] = ["https://", "http://"];

fn can_become_source(start: &str, addresses: Addresses) -> bool {
    let web = WEB.iter().filter(|_| addresses == Addresses::Public);
    std::iter::once(&DATA)
        .chain(web)
        .any(|scheme| scheme.starts_with(start) || start.starts_with(scheme))
}

fn source(address: &str, addresses: Addresses) -> Option<(Source, Option<String>)> {
    if address.starts_with(DATA) {
        let (media_type, data) = split_data_url(address.to_owned()).ok()?;
        return Some((Source::Inline { data }, media_type));
    }
    let is_public = WEB.iter().any(|scheme| address.starts_with(scheme));
    let url = address.to_owned();
    (is_public && addresses == Addresses::Public).then_some((Source::Url { url }, None))
}

/// Turns the images in the answer into media.
#[derive(Default)]
pub(super) struct ReadImages {
    held: HashMap<u32, Held>,
}

/// An end that can be the start of an image.
#[derive(Default)]
struct Held {
    text: String,
    /// The address began. The data of an image comes in many chunks, and only its end matters.
    in_address: bool,
}

impl OutputRule for ReadImages {
    fn open(&mut self, _: u32, opening: &Opening<'_>) -> Outcome<Verdict> {
        Ok(match (opening.kind, opening.role) {
            ("text", Role::Assistant) => Verdict::Split,
            _ => Verdict::Keep,
        })
    }

    fn split(&mut self, at: Words, chunk: String, pieces: &mut Pieces) -> Outcome<()> {
        let held = self.held.entry(at.node).or_default();
        if held.text.is_empty() && !chunk.contains('!') {
            pieces.text(chunk);
            return Ok(());
        }
        held.text.push_str(&chunk);
        if held.in_address && !chunk.contains(ends_address) {
            return Ok(());
        }
        let mut image = |mut media: Box<Media>| {
            media.generated = Some(Generated::default());
            media.title = None;
            Kind::Media(media)
        };
        let decided = read_all(&held.text, Addresses::Public, &mut image, pieces);
        held.text.drain(..decided);
        held.in_address = held.text.contains("](");
        Ok(())
    }

    fn split_rest(&mut self, node: u32, pieces: &mut Pieces) -> Outcome<()> {
        if let Some(held) = self.held.remove(&node) {
            pieces.text(held.text);
        }
        Ok(())
    }
}

/// Writes the images of the answer as Markdown, for a client that only shows text.
pub(super) struct WriteImages {
    pub template: Option<String>,
}

impl OutputRule for WriteImages {
    fn open(&mut self, _: u32, opening: &Opening<'_>) -> Outcome<Verdict> {
        Ok(match (opening.kind, opening.name) {
            // A call of the image tool ends as an image.
            ("image", _) | ("builtin_call", Some("image_generation")) => Verdict::Hold,
            _ => Verdict::Keep,
        })
    }

    fn whole(&mut self, node: &mut Node) -> Outcome<bool> {
        if let Kind::Media(media) = &node.kind
            && let Some(text) = self.write(media)?
        {
            node.kind = Kind::Text(Text {
                text,
                ..Text::default()
            });
            node.id = None;
            node.signature = None;
        }
        Ok(true)
    }
}

impl WriteImages {
    /// `None` for an image that the client cannot open, or that is no part of the answer.
    fn write(&self, media: &Media) -> Outcome<Option<String>> {
        if media.medium != Medium::Image || media.thought {
            return Ok(None);
        }
        let media_type = media.media_type.as_deref();
        let (url, data) = match &media.source {
            Source::Url { url } => (url.as_str(), ""),
            Source::Inline { data } => ("", data.as_str()),
            Source::File { .. } | Source::Text { .. } | Source::Blocks { .. } => {
                return Ok(None);
            }
        };
        let address = || match data {
            "" => Cow::Borrowed(url),
            data => Cow::Owned(data_url(media_type, data.to_owned())),
        };
        if let Some(template) = &self.template {
            let has_address = template.contains("{{src");
            let address = if has_address { address() } else { "".into() };
            let media_type = media_type.filter(|_| url.is_empty()).unwrap_or_default();
            let values = [
                ("src", &*address),
                ("url", url),
                ("media_type", media_type),
                ("data", data),
            ];
            let text = fill(template, &values);
            return text.map(Some).map_err(|error| {
                TransformError::Apply(format!("cannot read a generated image: {error}"))
            });
        }
        let generated = media.generated.as_ref();
        let prompt = generated.and_then(|generated| generated.revised_prompt.as_deref());
        let mut text = String::new();
        if let Some(prompt) = prompt.filter(|prompt| !prompt.is_empty()) {
            text.push_str("\n\n");
            text.push_str(prompt);
        }
        text.push_str("\n\n![image](");
        text.push_str(&address());
        text.push(')');
        Ok(Some(text))
    }
}

/// Fills `{{name}}` and `{{name_urlencoded}}` in one pass, so that a value never becomes a name.
fn fill(template: &str, values: &[(&str, &str)]) -> io::Result<String> {
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once("{{") {
        text.push_str(before);
        let known = after.split_once("}}").and_then(|(name, after)| {
            let (plain, is_encoded) = match name.strip_suffix("_urlencoded") {
                Some(plain) => (plain, true),
                None => (name, false),
            };
            let (_, value) = values.iter().find(|(known, _)| *known == plain)?;
            Some((*value, is_encoded, after))
        });
        rest = match known {
            Some((value, true, after)) => {
                payload::read_utf8_chunks(payload::text_reader(value)?, |chunk| {
                    text.extend(utf8_percent_encode(chunk, NON_ALPHANUMERIC));
                    Ok(())
                })?;
                after
            }
            Some((value, false, after)) => {
                text.push_str(value);
                after
            }
            None => {
                text.push_str("{{");
                after
            }
        };
    }
    text.push_str(rest);
    Ok(text)
}
