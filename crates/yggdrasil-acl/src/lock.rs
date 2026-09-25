use mongodb::bson::DateTime;

#[derive(Debug, Clone, Copy)]
pub struct Lock {
    pub locked_by_priority: u8,
    pub locked_at: DateTime,
}

pub fn can_override(acting_role_priority: u8, lock: &Lock) -> bool {
    acting_role_priority >= lock.locked_by_priority
}
