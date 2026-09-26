use crate::error::UpdaterError;
use std::path::{Path, PathBuf};

pub struct VersionedInstall {
    pub component: String,
    pub version: String,
    pub root: PathBuf,
}

pub struct InstalledVersion {
    pub path: PathBuf,
    pub current_symlink: PathBuf,
}

fn component_dir(root: &Path, component: &str) -> PathBuf {
    root.join("versions").join(component)
}

pub fn current_version(root: &Path, component: &str) -> Result<Option<PathBuf>, UpdaterError> {
    let symlink_path = component_dir(root, component).join("current");
    match std::fs::read_link(&symlink_path) {
        Ok(target) => {
            let resolved = if target.is_absolute() {
                target
            } else {
                match symlink_path.parent() {
                    Some(parent) => parent.join(&target),
                    None => target,
                }
            };
            Ok(Some(resolved))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(UpdaterError::Io(e)),
    }
}
