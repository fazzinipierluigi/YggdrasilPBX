use mongodb::bson::DateTime;
use yggdrasil_acl::{Lock, can_override};

fn lock(priority: u8) -> Lock {
    Lock {
        locked_by_priority: priority,
        locked_at: DateTime::now(),
    }
}

#[test]
fn higher_priority_can_override() {
    assert!(can_override(50, &lock(10)));
}

#[test]
fn equal_priority_can_override() {
    assert!(can_override(10, &lock(10)));
}

#[test]
fn lower_priority_cannot_override() {
    assert!(!can_override(5, &lock(10)));
}
