//! Corrects the patches of a model that writes them without a grammar.

use std::collections::VecDeque;
use std::ops::Range;

const USAGE: &str = "Existing files: `*** Update File: path` with `@@` hunks. Unchanged hunk lines start with one space. `-` deletes. `+` inserts. Do not copy an unchanged line as both `-` and `+`. A hunk whose `-` lines and `+` lines are identical is a no-op. Do not rewrite an existing file as `*** Add File`. Example insert:\n*** Begin Patch\n*** Update File: path/file.py\n@@\n class Terminal:\n     host: str\n+    password: str | None = None\n*** End Patch";

/// The description of the string that holds the patch.
pub(super) const DOCUMENT: &str = "The entire apply_patch document. First line must be exactly `*** Begin Patch`. Last line must be exactly `*** End Patch`. New files use `*** Add File: path` and each content line starts with `+`. Existing files use `*** Update File: path` with `@@` hunks: unchanged lines start with one space, `-` deletes, `+` inserts. Do not copy an unchanged line as both `-` and `+`. Do not rewrite an existing file as Add File.";

/// Adds what the lost grammar would have told the model.
pub(super) fn describe(description: Option<String>) -> String {
    match description {
        Some(text) if text.contains(USAGE) => text,
        Some(text) => format!("{text}\n\n{USAGE}"),
        None => USAGE.to_owned(),
    }
}

#[derive(Default, PartialEq, Eq)]
enum Section {
    #[default]
    Other,
    AddFile,
    UpdateFile,
}

/// Reads a patch in pieces. What it hands out is final, so it only holds back a line that can still
/// be a directive, and a hunk that can still turn out to change nothing.
#[derive(Default)]
pub(super) struct PatchNormalizer {
    /// Whether it is clear that no `<invoke>` element is around the patch.
    has_begun: bool,
    /// The current line. Its first `sent` bytes are out.
    line: String,
    sent: usize,
    section: Section,
    /// The `*** Update File` line until a change of that file is out.
    update_header: String,
    hunk: Option<HeldHunk>,
}

impl PatchNormalizer {
    pub fn push(&mut self, fragment: &str) -> String {
        let mut out = String::with_capacity(fragment.len());
        if self.has_begun {
            self.push_lines(fragment, &mut out);
            return out;
        }
        self.line.push_str(fragment);
        let start = self.line.trim_start();
        if !start.starts_with("<invoke") && !"<invoke".starts_with(start) {
            self.has_begun = true;
            let start = std::mem::take(&mut self.line);
            self.push_lines(&start, &mut out);
        }
        out
    }

    /// Hands out what is left, once the patch is complete.
    pub fn finish(&mut self, out: &mut String) {
        if !self.has_begun {
            self.has_begun = true;
            let document = std::mem::take(&mut self.line);
            self.push_lines(inside_invoke(&document), out);
        }
        if !self.line.is_empty() {
            self.finish_line(out);
        }
        self.settle_hunk(out);
    }

    fn push_lines(&mut self, text: &str, out: &mut String) {
        let mut rest = text;
        while let Some((end, following)) = rest.split_once('\n') {
            self.line.push_str(end);
            if self.line.ends_with('\r') {
                self.line.pop();
            }
            self.finish_line(out);
            rest = following;
        }
        self.line.push_str(rest);
        // A carriage return at the end can belong to a line break.
        let settled = self.line.strip_suffix('\r').unwrap_or(&self.line);
        if self.sent == 0 {
            let can_be_directive = settled
                .trim_start()
                .chars()
                .next()
                .is_none_or(|first| matches!(first, '*' | '@'));
            if can_be_directive || self.hunk.is_some() {
                return;
            }
            if self.section == Section::AddFile && lacks_sign(settled) {
                out.push('+');
            }
        }
        out.push_str(&settled[self.sent..]);
        self.sent = settled.len();
    }

    fn finish_line(&mut self, out: &mut String) {
        let mut line = std::mem::take(&mut self.line);
        match std::mem::take(&mut self.sent) {
            0 => self.push_line(&line, out),
            sent => push_line(out, &line[sent..]),
        }
        line.clear();
        self.line = line;
    }

    fn push_line(&mut self, line: &str, out: &mut String) {
        let trimmed = line.trim();
        if trimmed == "*** End of File" || trimmed.eq_ignore_ascii_case("*** End of File ***") {
            if self.section == Section::AddFile {
                self.section = Section::Other;
            }
        } else if trimmed.starts_with("***") {
            self.settle_hunk(out);
            self.push_directive(line, trimmed, out);
        } else if trimmed.starts_with("@@") {
            self.settle_hunk(out);
            if self.section == Section::UpdateFile {
                self.hunk = Some(HeldHunk {
                    text: format!("{line}\n"),
                    ..HeldHunk::default()
                });
            } else {
                self.section = Section::Other;
                push_line(out, line);
            }
        } else if let Some(hunk) = &mut self.hunk {
            if !hunk.push(line) {
                self.release_hunk(out);
            }
        } else {
            if self.section == Section::AddFile && lacks_sign(line) {
                out.push('+');
            }
            push_line(out, line);
        }
    }

    fn push_directive(&mut self, line: &str, trimmed: &str, out: &mut String) {
        if trimmed.starts_with("*** Update File") {
            self.section = Section::UpdateFile;
            self.update_header = format!("{line}\n");
            self.hunk = Some(HeldHunk::default());
            return;
        }
        if self.section == Section::UpdateFile && trimmed.starts_with("*** Move to") {
            // A new name changes the file without any hunk.
            out.push_str(&std::mem::take(&mut self.update_header));
            self.hunk = Some(HeldHunk::default());
        } else {
            self.update_header.clear();
            self.section = match trimmed.starts_with("*** Add File") {
                true => Section::AddFile,
                false => Section::Other,
            };
        }
        let marker = ["*** Begin Patch", "*** End Patch"]
            .into_iter()
            .find(|marker| trimmed.starts_with(*marker));
        push_line(out, marker.unwrap_or(line));
    }

    /// Ends the hunk, and drops one that changes nothing.
    fn settle_hunk(&mut self, out: &mut String) {
        if self.hunk.as_ref().is_some_and(HeldHunk::changes_nothing) {
            self.hunk = None;
        } else {
            self.release_hunk(out);
        }
    }

    fn release_hunk(&mut self, out: &mut String) {
        if let Some(hunk) = self.hunk.take()
            && !hunk.text.is_empty()
        {
            out.push_str(&std::mem::take(&mut self.update_header));
            out.push_str(&hunk.text);
        }
    }
}

/// A hunk whose `-` lines equal its `+` lines so far.
#[derive(Default)]
struct HeldHunk {
    text: String,
    /// The lines of one sign that no line of the other sign matched yet, as ranges of `text`.
    unmatched: VecDeque<Range<usize>>,
    has_match: bool,
}

impl HeldHunk {
    /// Adds a line after the `@@` header. Returns `false` once the hunk is a real change.
    fn push(&mut self, line: &str) -> bool {
        let start = self.text.len();
        push_line(&mut self.text, line);
        if !line.starts_with(['+', '-']) {
            return false;
        }
        let first = self.unmatched.front().cloned();
        let other = first.filter(|range| !self.text[range.clone()].starts_with(&line[..1]));
        let Some(other) = other else {
            self.unmatched.push_back(start..start + line.len());
            return true;
        };
        self.has_match = self.text[other][1..] == line[1..];
        self.unmatched.pop_front();
        self.has_match
    }

    fn changes_nothing(&self) -> bool {
        self.has_match && self.unmatched.is_empty()
    }
}

fn push_line(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}

/// Whether a line of a new file lacks the `+` that Codex requires.
fn lacks_sign(line: &str) -> bool {
    !line.trim_start().starts_with(['+', '-', '\\'])
}

/// Some models write their call as an XML element into its own input.
fn inside_invoke(document: &str) -> &str {
    let inside = || {
        let rest = document.trim().strip_prefix("<invoke")?;
        let (_, body) = rest.split_once('>')?;
        Some(
            body.rsplit_once("</invoke>")
                .map_or(body, |(body, _)| body)
                .trim(),
        )
    };
    inside().unwrap_or(document)
}
