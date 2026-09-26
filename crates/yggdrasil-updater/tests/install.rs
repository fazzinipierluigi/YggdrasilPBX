use std::os::unix::fs::symlink;
use yggdrasil_updater::current_version;

#[test]
fn current_version_is_none_when_symlink_absent() {
    let tmp = tempfile::tempdir().unwrap();

    let result = current_version(tmp.path(), "asterisk").unwrap();

    assert!(result.is_none());
}

#[test]
fn current_version_resolves_the_symlink_target() {
    let tmp = tempfile::tempdir().unwrap();
    let component_dir = tmp.path().join("versions").join("asterisk");
    std::fs::create_dir_all(&component_dir).unwrap();
    let target = component_dir.join("22.0.1");
    std::fs::create_dir_all(&target).unwrap();
    symlink(&target, component_dir.join("current")).unwrap();

    let result = current_version(tmp.path(), "asterisk").unwrap();

    assert_eq!(result, Some(target));
}
