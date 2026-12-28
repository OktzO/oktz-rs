#[derive(Debug, Clone, PartialEq)]
pub struct SceneGroup {
    pub kind: String,
    pub groups: Vec<usize>,
}

pub const AM_PATTERN: &[&str] = &[
    "kinetic",
    "highlight",
    "blue3d",
    "polaroid",
    "post",
    "search",
    "paper",
    "bottle",
    "plain",
];
pub const MP_ORDER: &[&str] = &[
    "orbit", "punch", "turn", "photo", "card", "tunnel", "stack", "flip", "strip", "film", "echo",
];

fn am_images(kind: &str) -> usize {
    match kind {
        "polaroid" => 1,
        "post" => 2,
        "search" => 2,
        _ => 0,
    }
}

fn mp_images(kind: &str) -> usize {
    match kind {
        "photo" => 1,
        "card" => 2,
        "film" => 3,
        _ => 0,
    }
}

pub fn arrange_am(starts: &[f64]) -> Vec<SceneGroup> {
    let n = starts.len();
    let mut scenes = Vec::new();
    let mut i = 0usize;
    while i < n {
        let k = scenes.len();
        let left = n - i;
        let tail = if n > 3 { 2 } else { 1 };
        let kind = if n > 1 && left <= tail {
            "plain"
        } else if n <= 3 && k == 1 {
            "polaroid"
        } else {
            AM_PATTERN[k % AM_PATTERN.len()]
        };
        let mut groups = vec![i];
        i += 1;
        if kind != "plain" {
            let min_dur = match kind {
                "search" => 4.6,
                "post" => 3.0,
                _ => 0.8,
            };
            while n - i > tail && groups.len() < 4 && starts[i] - starts[groups[0]] < min_dur {
                groups.push(i);
                i += 1;
            }
        }
        scenes.push(SceneGroup {
            kind: kind.to_string(),
            groups,
        });
    }
    scenes
}

pub fn slots_for_am(starts: &[f64]) -> usize {
    if starts.is_empty() {
        return 1;
    }
    let count: usize = arrange_am(starts).iter().map(|s| am_images(&s.kind)).sum();
    count.clamp(1, 10)
}

pub fn arrange_mp(starts: &[f64], end: Option<f64>) -> Vec<SceneGroup> {
    let n = starts.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![SceneGroup {
            kind: "orbit".into(),
            groups: vec![0],
        }];
    }
    let order: Vec<&str> = if n <= 3 {
        vec!["orbit", "photo"]
    } else {
        MP_ORDER.to_vec()
    };
    let end = end.unwrap_or_else(|| starts[n - 1] + 4.0);
    let share = (end - starts[0]) / (MP_ORDER.len() as f64 + 1.0);
    let mut scenes = Vec::new();
    let mut i = 0usize;
    while i < n - 1 && scenes.len() < order.len() {
        let kind = order[scenes.len()];
        let last = scenes.len() == order.len() - 1;
        let mut groups = vec![i];
        i += 1;
        let min_dur: f64 = match kind {
            "orbit" => 2.2,
            "punch" => 1.6,
            "turn" => 2.6,
            "photo" => 1.8,
            "card" => 3.2,
            "tunnel" => 1.8,
            "stack" => 1.8,
            "flip" => 1.8,
            "strip" => 1.8,
            "film" => 2.4,
            "echo" => 1.4,
            _ => 0.8,
        };
        while i < n - 1 && (last || starts[i] - starts[groups[0]] < min_dur.max(share)) {
            groups.push(i);
            i += 1;
        }
        scenes.push(SceneGroup {
            kind: kind.to_string(),
            groups,
        });
    }
    let mut tail = Vec::new();
    while i < n {
        tail.push(i);
        i += 1;
    }
    scenes.push(SceneGroup {
        kind: "type".into(),
        groups: tail,
    });
    scenes
}

pub fn slots_for_mp(starts: &[f64], end: Option<f64>) -> usize {
    if starts.is_empty() {
        return 1;
    }
    let count: usize = arrange_mp(starts, end)
        .iter()
        .map(|s| mp_images(&s.kind))
        .sum();
    count.clamp(1, 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn am_arrange_and_slots() {
        let starts = [0.0, 2.0, 4.0, 6.0, 8.0];
        let s = arrange_am(&starts);
        assert_eq!(s[0].kind, "kinetic");
        assert!(s.last().unwrap().kind == "plain" || s.len() > 1);
        assert!(slots_for_am(&starts) >= 1);
        assert_eq!(slots_for_am(&[]), 1);
    }

    #[test]
    fn mp_arrange_single_and_three() {
        assert_eq!(arrange_mp(&[1.0], None)[0].kind, "orbit");
        let starts = [0.0, 3.0, 6.0];
        let s = arrange_mp(&starts, Some(12.0));
        assert_eq!(s[0].kind, "orbit");
        assert_eq!(s[1].kind, "photo");
        assert_eq!(s.last().unwrap().kind, "type");
        assert!(slots_for_mp(&starts, Some(10.0)) >= 1);
    }
}
