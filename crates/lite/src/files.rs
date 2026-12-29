use std::{
    fs, io,
    path::{Path, PathBuf},
};

// Resolve the leaf as well as the directory: replacing a dotfile manager's symlink would
// detach it from the source file. An absent target may belong to a dangling symlink.
pub(super) fn resolve(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(real) => return Ok(real),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = path.parent().ok_or(io::ErrorKind::NotFound)?;
    let target = match fs::read_link(path) {
        Ok(link) => return resolve(&parent.join(link)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => path.file_name().ok_or(error)?,
        Err(error) => return Err(error),
    };
    Ok(resolve(parent)?.join(target))
}

// Normalize before parsing so that restoring CRLF never doubles a carriage return
// inside a multiline TOML value. The journal always holds the untouched bytes.
pub(super) fn body(source: &str) -> std::borrow::Cow<'_, str> {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    if text.contains("\r\n") {
        text.replace("\r\n", "\n").into()
    } else {
        text.into()
    }
}

pub(super) fn formatted(source: &str, mut text: String) -> String {
    if source.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    }
    if source.starts_with('\u{feff}') {
        text.insert(0, '\u{feff}');
    }
    text
}
