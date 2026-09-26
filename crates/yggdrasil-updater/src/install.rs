use std::path::PathBuf;

pub struct VersionedInstall {
    pub component: String,
    pub version: String,
    pub root: PathBuf,
}

pub struct InstalledVersion {
    pub path: PathBuf,
    pub current_symlink: PathBuf,
}
