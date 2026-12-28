#[derive(Debug, Clone, Default)]
pub struct MpPlan { pub duration: f64 }
pub struct MpRenderer;
impl MpRenderer { pub fn new(_p: MpPlan, _i: Vec<crate::images::PreparedImage>, _f: crate::scene::FontSet, _w: u32, _h: u32, _fps: u32) -> Result<Self, String> { Ok(Self) } }
