//! The values used for parameters with `keep_recent`, to pick them again.

use std::fmt::Debug;

/// Where they are kept, for the parameters of one script. A parameter is told
/// apart by its label and type, as for the values kept across restarts.
pub trait RecentValues: Debug + Send {
    /// What was used, the latest first.
    fn values(&mut self, label: &str, ty: &str) -> Result<Vec<String>, String>;
    /// Says that `value` was used; only the latest `keep` stay.
    fn used(&mut self, label: &str, ty: &str, value: &str, keep: u32) -> Result<(), String>;
    fn forget(&mut self, label: &str, ty: &str, value: &str) -> Result<(), String>;
}

/// Puts `value` first among `values`, of which `keep` stay.
pub fn add(values: &mut Vec<String>, value: &str, keep: u32) {
    values.retain(|v| v != value);
    values.insert(0, value.to_owned());
    values.truncate(keep as usize);
}
