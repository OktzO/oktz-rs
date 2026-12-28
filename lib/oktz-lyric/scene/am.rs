#[derive(Debug, Clone, Default)]
pub struct AmPlan { pub duration: f64 }
pub struct AmRenderer;
impl AmRenderer { pub fn new(_p: AmPlan, _i: Vec<crate::images::PreparedImage>, _f: crate::scene::FontSet, _w: u32, _h: u32, _fps: u32) -> Result<Self, String> { Ok(Self) } }
