//! Kontrol proses host untuk plugin owner (restart/stop).

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAction {
    Restart,
    Stop,
}

pub trait ProcessControl: Send + Sync + fmt::Debug {
    fn request(&self, action: ProcessAction) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct ProcessUnavailable;

impl ProcessControl for ProcessUnavailable {
    fn request(&self, _action: ProcessAction) -> Result<(), String> {
        Err("kontrol proses tidak tersedia".into())
    }
}
