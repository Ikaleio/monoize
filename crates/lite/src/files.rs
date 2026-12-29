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
