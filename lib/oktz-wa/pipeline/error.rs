//! Error pipeline.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineError {
    /// `Reply` tidak membawa sumber media sama sekali — `media: None` di
    /// `Reply::Image` / `Reply::Sticker` (`oktz-plugin-api/src/registry.rs`).
    /// Reported, bukan di-drop diam-diam.
    MediaSourceMissing {
        variant: &'static str,
    },
    /// Sumber media ada tapi gagal jadi byte / gagal upload.
    Media(String),
    /// `Reply::Mutate` mencapai [`render_reply`] tanpa lewat
    /// `Reply::into_parts` dulu — mutasi store tidak ditulis, jadi
    /// pesan yang dikirim akan mengklaim sesuatu yang tidak terjadi.
    UnappliedMutation {
        count: usize,
    },
    /// Varian `Reply` yang tidak punya jalur render pesan.
    Unsupported(String),
    Other(String),
}

impl fmt::Display for PipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MediaSourceMissing { variant } => write!(
                f,
                "Reply::{variant} tidak punya sumber media — `media: None`, jadi tidak \
                 ada byte yang bisa di-upload. Pesan TIDAK dikirim."
            ),
            Self::Media(m) => write!(f, "{m}"),
            Self::Unsupported(m) => write!(f, "{m}"),
            Self::UnappliedMutation { count } => write!(
                f,
                "Reply::Mutate dengan {count} mutasi mencapai render_reply tanpa ditulis ke \
                 store dulu. Pesan TIDAK dikirim — mengirimpesan 'tersimpan' tanpa \
                 write = berbohong ke user."
            ),
            Self::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for PipelineError {}

