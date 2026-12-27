pub mod config;
pub mod env;
pub mod error;
pub mod i18n;
pub mod logging;

use std::sync::OnceLock;

static MEMORY_PURGER: OnceLock<fn()> = OnceLock::new();

pub fn set_memory_purger(f: fn()) {
    let _ = MEMORY_PURGER.set(f);
}

pub fn purge_memory() {
    if let Some(f) = MEMORY_PURGER.get() {
        f();
    }
}
