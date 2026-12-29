//! Keeps a long text once, however many captures contain it. An agent sends its whole conversation
//! again with every step, and all the pictures in it.
//!
//! `shared/` has one file per text, named by the digest. A capture does not depend on that file: it
//! has a directory of its own with hard links to its texts. So the file system counts the users. A
//! deleted capture can never take a text away from another one, and a crash leaves no wrong count.

use memchr::{memchr, memchr2, memmem};
use monoize_core::payload;
use serde::Deserialize;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

/// Ends the name of the directory with the texts of a capture.
pub(super) const TEXTS: &str = ".texts";
/// A shorter text is not worth a file, which takes a block of the disk at least. Agents also repeat
/// many texts that are little longer, such as encrypted reasoning.
const MIN_BYTES: usize = 4 * 1024;
const LEVEL: i32 = 3;

// The writer puts the kind first into every line.
const BLOB: &[u8] = br#"{"k":"blob""#;
/// The lines whose body can repeat what an earlier request had.
const BODIES: [&[u8]; 2] = [br#"{"k":"client_request""#, br#"{"k":"call""#];
/// More than what stands before the text in the line of a blob.
const BLOB_HEAD: usize = 256;
const IS_SHARED: &[u8] = br#","shared":true}"#;
const IS_OMITTED: &[u8] = br#","omitted":true}"#;

pub(super) struct SharedTexts {
    dir: PathBuf,
    /// What the shared files take together. [`sweep`](Self::sweep) corrects it.
    bytes: AtomicI64,
}

impl SharedTexts {
    pub(super) fn new(dump_dir: &Path) -> Self {
        Self {
            dir: dump_dir.join("shared"),
            bytes: AtomicI64::new(0),
        }
    }

    pub(super) fn bytes(&self) -> i64 {
        self.bytes.load(Relaxed).max(0)
    }

    /// Prepares to move the long texts out of a capture. An earlier try can have left some behind.
    pub(super) fn mover(&self, capture: &Path) -> io::Result<Mover<'_>> {
        let dir = texts_dir(capture);
        match fs::remove_dir_all(&dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::create_dir_all(&self.dir)?;
        Ok(Mover {
            shared: self,
            dir,
            moved: HashSet::new(),
            unshared_bytes: 0,
        })
    }

    /// Links a text to `own`, and stores it when no capture has it yet. Returns how many bytes `own`
    /// takes without being shared.
    fn keep(&self, name: &str, text: &[&[u8]], own: &Path) -> io::Result<u64> {
        let shared = self.dir.join(name);
        if fs::hard_link(&shared, own).is_ok() {
            return Ok(0);
        }
        let mut encoder = zstd::Encoder::new(File::create_new(own)?, LEVEL)?;
        let size: usize = text.iter().map(|part| part.len()).sum();
        encoder.set_pledged_src_size(Some(size as u64))?;
        for part in text {
            encoder.write_all(part)?;
        }
        let file = encoder.finish()?;
        // A power failure must not leave a broken file that all later captures would link to.
        file.sync_all()?;
        let size = file.metadata()?.len();
        // The number of links to one file is limited. From then on, captures share this newer copy.
        let _ = fs::remove_file(&shared);
        if fs::hard_link(own, &shared).is_err() {
            // Not every file system has links.
            return Ok(size);
        }
        self.bytes.fetch_add(size as i64, Relaxed);
        Ok(0)
    }

    /// Deletes a capture and returns how many bytes that freed.
    pub(super) fn delete(&self, capture: &Path) -> io::Result<u64> {
        let dir = texts_dir(capture);
        let mut freed = 0;
        for text in files(&dir)? {
            let size = text.metadata()?.len();
            fs::remove_file(text.path())?;
            let shared = self.dir.join(text.file_name());
            match links(&shared) {
                // Whoever links to it at this very moment keeps the text all the same.
                Ok(1) => {
                    fs::remove_file(&shared)?;
                    self.bytes.fetch_sub(size as i64, Relaxed);
                    freed += size;
                }
                Ok(_) => {}
                Err(_) => freed += size,
            }
        }
        freed += fs::metadata(capture).map_or(0, |file| file.len());
        for removed in [fs::remove_dir(&dir), fs::remove_file(capture)] {
            match removed {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(freed)
    }

    /// Deletes the texts that a crash left without a user, and measures the others.
    pub(super) fn sweep(&self) -> io::Result<()> {
        let mut bytes = 0;
        for text in files(&self.dir)? {
            match links(&text.path()) {
                Ok(1) => fs::remove_file(text.path())?,
                Ok(_) => bytes += text.metadata()?.len() as i64,
                // Deleted in the meantime.
                Err(_) => {}
            }
        }
        self.bytes.store(bytes, Relaxed);
        Ok(())
    }
}

/// Moves the long texts out of the lines of one capture.
pub(super) struct Mover<'a> {
    shared: &'a SharedTexts,
    dir: PathBuf,
    moved: HashSet<String>,
    /// The size of the texts that could not be shared.
    pub(super) unshared_bytes: u64,
}

impl Mover<'_> {
    /// Writes a line without its long texts.
    pub(super) fn write(&mut self, line: &[u8], out: &mut impl Write) -> io::Result<()> {
        if line.starts_with(BLOB) {
            return self.write_blob(line, out);
        }
        if !BODIES.iter().any(|kind| line.starts_with(kind)) {
            return out.write_all(line);
        }
        let mut short = Vec::new();
        let mut copied = 0;
        for string in long_strings(line) {
            let string_start = string.start;
            let Some((header, id, bytes)) = identify(&line[string.clone()]) else {
                continue;
            };
            let text = string_start + header..string.end;
            short.extend_from_slice(&line[copied..text.start]);
            short.extend_from_slice(format!("{}{id}~", payload::PREFIX).as_bytes());
            copied = text.end;
            if !self.moved.contains(&id) {
                write!(out, r#"{{"k":"blob","id":"{id}","bytes":{bytes}"#)?;
                out.write_all(IS_SHARED)?;
                out.write_all(b"\n")?;
                self.keep(id, &[b"\"", &line[text], b"\""])?;
            }
        }
        out.write_all(&short)?;
        out.write_all(&line[copied..])
    }

    /// The gateway already keeps the long texts of a large request apart.
    fn write_blob(&mut self, line: &[u8], out: &mut impl Write) -> io::Result<()> {
        let start = &line[..line.len().min(BLOB_HEAD)];
        let head = [br#","text":"#, br#","json":"#]
            .iter()
            .find_map(|member| Some((memmem::find(start, *member)?, member.len())));
        // Without a text it was too large, and without an end a crash cut the line.
        let (Some((head, member)), Some(whole)) = (head, line.strip_suffix(b"}\n")) else {
            return out.write_all(line);
        };
        let (head, text) = (&line[..head], &whole[head + member..]);
        let id = match blob_id(head) {
            Some(id) if text.len() >= MIN_BYTES => id,
            _ => return out.write_all(line),
        };
        if self.moved.contains(&id) {
            return Ok(());
        }
        out.write_all(head)?;
        out.write_all(IS_SHARED)?;
        out.write_all(b"\n")?;
        self.keep(id, &[text])
    }

    fn keep(&mut self, id: String, text: &[&[u8]]) -> io::Result<()> {
        if self.moved.is_empty() {
            fs::create_dir(&self.dir)?;
        }
        let name = file_name(&id);
        self.unshared_bytes += self.shared.keep(&name, text, &self.dir.join(&name))?;
        self.moved.insert(id);
        Ok(())
    }
}

/// The long strings in a JSON text that are no names of members, without their quotes.
fn long_strings(json: &[u8]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(quote) = memchr(b'"', &json[at..]) {
        let start = at + quote + 1;
        let mut end = start;
        loop {
            let rest = json.get(end..).unwrap_or_default();
            // A crash can cut the last line.
            let Some(next) = memchr2(b'"', b'\\', rest) else {
                return found;
            };
            end += next;
            if json[end] == b'"' {
                break;
            }
            end += 2;
        }
        at = end + 1;
        if end - start >= MIN_BYTES && json.get(at) != Some(&b':') {
            found.push(start..end);
        }
    }
    found
}

/// Where the text in a string starts, its digest and its size. A picture has the same digest with
/// and without the header of a data URL, as in [`payload`].
fn identify(string: &[u8]) -> Option<(usize, String, usize)> {
    // The reader does not look for references inside of a text.
    if payload::contains_prefix(string) {
        return None;
    }
    let header = payload::data_url_header_len(string);
    let text = &string[header..];
    let digest = |text: &[u8]| {
        let digest = ring::digest::digest(&ring::digest::SHA256, text);
        (header, hex::encode(digest), text.len())
    };
    if memchr(b'\\', text).is_none() {
        return Some(digest(text));
    }
    let quoted = [b"\"", text, b"\""].concat();
    let text: String = serde_json::from_slice(&quoted).ok()?;
    Some(digest(text.as_bytes()))
}

/// Reads the id from the line of a blob, as far as `head` goes.
fn blob_id(head: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Head {
        id: String,
    }
    let head: Head = serde_json::from_slice(&[head, b"}"].concat()).ok()?;
    Some(head.id)
}

/// Undoes what the [`Mover`] did to a line.
pub(super) fn restore(line: Vec<u8>, texts: &Path) -> Vec<u8> {
    let head = line.strip_suffix(IS_SHARED);
    let Some(head) = head.filter(|head| head.starts_with(BLOB)) else {
        return line;
    };
    let read = |id: String| zstd::decode_all(File::open(texts.join(file_name(&id)))?);
    let text = match blob_id(head).map(read) {
        Some(Ok(text)) => text,
        // The rest of the capture is still worth reading.
        _ => return [head, IS_OMITTED].concat(),
    };
    let member: &[u8] = match text.first() {
        Some(b'"') => br#","text":"#,
        _ => br#","json":"#,
    };
    [head, member, &text, b"}"].concat()
}

fn file_name(id: &str) -> String {
    format!("{id}.zst")
}

/// The directory with the texts of a capture, whose file name starts with its id.
pub(super) fn texts_dir(capture: &Path) -> PathBuf {
    let name = capture.file_name().unwrap_or_default().to_string_lossy();
    let id = name.split('.').next().unwrap_or_default();
    capture.with_file_name(format!("{id}{TEXTS}"))
}

/// What a capture takes together with its texts, also those that others share.
pub(super) fn size_with_texts(capture: &Path) -> io::Result<u64> {
    let mut size = fs::metadata(capture)?.len();
    for text in files(&texts_dir(capture))? {
        size += text.metadata()?.len();
    }
    Ok(size)
}

/// Nothing when the directory does not exist.
fn files(dir: &Path) -> io::Result<Vec<fs::DirEntry>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

#[cfg(not(windows))]
fn links(path: &Path) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(fs::metadata(path)?.nlink())
}

#[cfg(windows)]
fn links(path: &Path) -> io::Result<u64> {
    let file = winapi_util::Handle::from_path(path)?;
    Ok(winapi_util::file::information(&file)?.number_of_links())
}
