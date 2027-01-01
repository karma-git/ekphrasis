//! The browser's "ops" JSON: parsing, limits and the Russian description (port of `tools.parse_ops`).
//!
//! ```json
//! {"rotate": 90.0, "flip_h": false, "flip_v": false,
//!  "crop": {"x": .1, "y": 0, "w": .8, "h": 1, "aspect": 1.0},
//!  "max_side": 2048, "adj": {"exposure": .3, "contrast": 10}}
//! ```
//! Order: flip → rotate (canvas grows) → crop → resize → light and colour.

use lumo_core::{Error, Result};
use serde_json::{json, Map, Value};

/// Slider key, min, max, label, unit — same as `ADJ_RANGES`.
pub const ADJ_RANGES: [(&str, f64, f64, &str, &str); 8] = [
    ("exposure", -2.0, 2.0, "Экспозиция", " EV"),
    ("contrast", -100.0, 100.0, "Контраст", ""),
    ("highlights", -100.0, 100.0, "Света", ""),
    ("shadows", -100.0, 100.0, "Тени", ""),
    ("temperature", -100.0, 100.0, "Температура", ""),
    ("tint", -100.0, 100.0, "Оттенок", ""),
    ("saturation", -100.0, 100.0, "Насыщенность", ""),
    ("vibrance", -100.0, 100.0, "Сочность", ""),
];

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Exact w/h chosen in the UI (avoids 895×896 for 1:1).
    pub aspect: Option<f64>,
}

/// Slider values in input order (the order matters for the description).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Adj(pub Vec<(String, f64)>);

impl Adj {
    pub fn get(&self, key: &str) -> f64 {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map_or(0.0, |(_, v)| *v)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn from_pairs(pairs: &[(&str, f64)]) -> Self {
        Self(pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect())
    }
    pub fn to_json(&self) -> Value {
        Value::Object(self.0.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ops {
    /// Total clockwise degrees in [0, 360).
    pub rotate: f64,
    pub flip_h: bool,
    pub flip_v: bool,
    pub crop: Option<Crop>,
    pub max_side: Option<u32>,
    pub adj: Adj,
}

fn num(v: Option<&Value>) -> Result<Option<f64>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_f64()),
        Some(Value::Bool(b)) => Ok(Some(f64::from(u8::from(*b)))),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => s
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| Error::BadInput(format!("bad number: {s:?}"))),
        Some(other) => Err(Error::BadInput(format!("bad number: {other}"))),
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Parse a JSON string (empty means no-op).
pub fn parse_ops_str(raw: &str) -> Result<Ops> {
    if raw.trim().is_empty() {
        return parse_ops(&Value::Object(Map::new()));
    }
    let value: Value =
        serde_json::from_str(raw).map_err(|e| Error::BadInput(format!("bad ops json: {e}")))?;
    parse_ops(&value)
}

pub fn parse_ops(raw: &Value) -> Result<Ops> {
    let empty = Map::new();
    let raw = match raw {
        Value::Object(m) => m,
        Value::Null => &empty,
        _ => return Err(Error::BadInput("ops must be an object".into())),
    };
    let mut rotate = num(raw.get("rotate"))?.unwrap_or(0.0).rem_euclid(360.0);
    if rotate.abs() < 1e-6 || (rotate - 360.0).abs() < 1e-6 {
        rotate = 0.0;
    }
    let mut ops = Ops {
        rotate,
        flip_h: truthy(raw.get("flip_h")),
        flip_v: truthy(raw.get("flip_v")),
        ..Ops::default()
    };
    if let Some(Value::Object(c)) = raw.get("crop") {
        let get =
            |k: &str, d: f64| -> Result<f64> { Ok(num(c.get(k))?.unwrap_or(d).clamp(0.0, 1.0)) };
        let (x, y) = (get("x", 0.0)?, get("y", 0.0)?);
        let w = get("w", 1.0)?.min(1.0 - x);
        let h = get("h", 1.0)?.min(1.0 - y);
        let full = x < 1e-4 && y < 1e-4 && w > 0.9999 && h > 0.9999;
        if w > 0.001 && h > 0.001 && !full {
            let aspect = match num(c.get("aspect"))? {
                Some(a) if a != 0.0 => Some(a.clamp(0.05, 20.0)),
                _ => None,
            };
            ops.crop = Some(Crop { x, y, w, h, aspect });
        }
    }
    if let Some(side) = num(raw.get("max_side"))?.filter(|s| *s != 0.0) {
        ops.max_side = Some((side.trunc() as i64).clamp(16, 20000) as u32);
    }
    if let Some(Value::Object(adj)) = raw.get("adj") {
        for (k, v) in adj {
            let Some(&(_, lo, hi, _, _)) = ADJ_RANGES.iter().find(|r| r.0 == k) else {
                continue;
            };
            if let Some(val) = num(Some(v))? {
                let val = val.clamp(lo, hi);
                if val.abs() > 1e-6 {
                    ops.adj.0.push((k.clone(), val));
                }
            }
        }
    }
    Ok(ops)
}

impl Ops {
    pub fn is_noop(&self) -> bool {
        self.rotate == 0.0
            && !self.flip_h
            && !self.flip_v
            && self.crop.is_none()
            && self.max_side.is_none()
            && self.adj.is_empty()
    }

    /// Translate the legacy controls into a normal v3 stack. The canvas op
    /// keeps arbitrary-angle rotation and the editor's exact crop rounding.
    pub fn recipe(&self) -> Value {
        let mut ops = Vec::new();
        if self.flip_h || self.flip_v {
            ops.push(json!({"op":"flip","h":self.flip_h,"v":self.flip_v}));
        }
        if self.crop.is_some() || self.rotate % 90.0 != 0.0 {
            ops.push(json!({"op":"canvas","degrees":self.rotate,"crop":self.crop}));
        } else if self.rotate != 0.0 {
            ops.push(json!({"op":"rotate","degrees":self.rotate}));
        }
        if let Some(side) = self.max_side {
            ops.push(json!({"op":"resize","max_side":side}));
        }
        if !self.adj.is_empty() {
            let mut adjust = self.adj.to_json();
            adjust["op"] = json!("adjust");
            ops.push(adjust);
        }
        json!({"version": crate::recipe::RECIPE_VERSION, "ops": ops})
    }

    /// Same JSON shape as Python's parsed ops; stored as the version's `ops` field.
    pub fn to_json(&self) -> Value {
        let crop = self.crop.map_or(Value::Null, |c| {
            let mut m = json!({"x": c.x, "y": c.y, "w": c.w, "h": c.h});
            if let Some(a) = c.aspect {
                m["aspect"] = json!(a);
            }
            m
        });
        json!({
            "rotate": self.rotate,
            "flip_h": self.flip_h,
            "flip_v": self.flip_v,
            "crop": crop,
            "max_side": self.max_side,
            "adj": self.adj.to_json(),
        })
    }

    /// Human/Codex-readable summary; becomes the version's prompt (and so part of styles).
    pub fn describe(&self, out_size: (u32, u32)) -> String {
        let mut parts = Vec::new();
        if self.flip_h {
            parts.push("отражение по горизонтали".to_owned());
        }
        if self.flip_v {
            parts.push("отражение по вертикали".to_owned());
        }
        if self.rotate != 0.0 {
            let r = if self.rotate <= 180.0 {
                self.rotate
            } else {
                self.rotate - 360.0
            };
            parts.push(format!("поворот {}°", py_fixed_signed(r, 1)).replace(".0°", "°"));
        }
        if let Some(c) = self.crop {
            parts.push(format!(
                "кроп {}%×{}% кадра",
                py_fixed(c.w * 100.0, 0),
                py_fixed(c.h * 100.0, 0)
            ));
        }
        if let Some(side) = self.max_side {
            parts.push(format!("уменьшить до {side} px по длинной стороне"));
        }
        for (k, v) in &self.adj.0 {
            let &(_, _, _, label, unit) = ADJ_RANGES.iter().find(|r| r.0 == k).expect("known key");
            let label = label.to_lowercase();
            if k == "exposure" {
                parts.push(format!("{label} {}{unit}", py_fixed_signed(*v, 2)));
            } else {
                parts.push(format!("{label} {}", py_fixed_signed(*v, 0)));
            }
        }
        format!(
            "Ручная правка: {} → {}×{}",
            parts.join(" · "),
            out_size.0,
            out_size.1
        )
    }
}

/// Python `f"{v:.{digits}f}"`: both round the exact binary value and both keep `-0`.
pub fn py_fixed(v: f64, digits: usize) -> String {
    format!("{v:.digits$}")
}

/// Python `f"{v:+.{digits}f}"`.
pub fn py_fixed_signed(v: f64, digits: usize) -> String {
    let s = py_fixed(v, digits);
    if s.starts_with('-') {
        s
    } else {
        format!("+{s}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_clamps() {
        let ops = parse_ops(&json!({
            "rotate": -90, "flip_h": 1,
            "crop": {"x": 0.5, "y": -1, "w": 0.9, "h": 2, "aspect": 100},
            "max_side": 5.9,
            "adj": {"exposure": 3, "contrast": "", "bogus": 5, "tint": 0, "shadows": "-20"}
        }))
        .unwrap();
        assert_eq!(ops.rotate, 270.0);
        assert!(ops.flip_h && !ops.flip_v);
        assert_eq!(
            ops.crop,
            Some(Crop {
                x: 0.5,
                y: 0.0,
                w: 0.5,
                h: 1.0,
                aspect: Some(20.0)
            })
        );
        assert_eq!(ops.max_side, Some(16));
        assert_eq!(
            ops.adj,
            Adj::from_pairs(&[("exposure", 2.0), ("shadows", -20.0)])
        );
    }

    #[test]
    fn noop_and_full_crop() {
        assert!(parse_ops_str("").unwrap().is_noop());
        let ops =
            parse_ops(&json!({"rotate": 360, "crop": {"x": 0, "y": 0, "w": 1, "h": 1}})).unwrap();
        assert!(ops.is_noop());
        assert!(parse_ops_str("[1]").is_err());
        assert!(parse_ops_str("{").is_err());
    }

    #[test]
    fn describes_like_python() {
        let ops = parse_ops(&json!({
            "rotate": 348, "flip_v": true, "crop": {"x": 0, "y": 0, "w": 0.7, "h": 0.705},
            "max_side": 2048, "adj": {"exposure": 0.3, "contrast": 10}
        }))
        .unwrap();
        assert_eq!(
            ops.describe((10, 20)),
            "Ручная правка: отражение по вертикали · поворот -12° · кроп 70%×70% кадра \
             · уменьшить до 2048 px по длинной стороне · экспозиция +0.30 EV · контраст +10 → 10×20"
        );
        let r = parse_ops(&json!({"rotate": 7.5})).unwrap();
        assert_eq!(r.describe((1, 1)), "Ручная правка: поворот +7.5° → 1×1");
    }

    #[test]
    fn json_shape_matches_python() {
        let ops = parse_ops(&json!({"rotate": 90, "adj": {"tint": 5}})).unwrap();
        assert_eq!(
            ops.to_json(),
            json!({"rotate": 90.0, "flip_h": false, "flip_v": false, "crop": null,
                   "max_side": null, "adj": {"tint": 5.0}})
        );
    }
}
