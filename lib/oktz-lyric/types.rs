use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AlignedLine {
    pub text: String,
    pub chars: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Alignment {
    pub lang: Option<String>,
    pub lines: Vec<AlignedLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Word {
    pub text: String,
    pub s: f64,
    pub e: f64,
    pub line_id: usize,
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CaptionLine {
    pub id: usize,
    pub tokens: Vec<String>,
}
