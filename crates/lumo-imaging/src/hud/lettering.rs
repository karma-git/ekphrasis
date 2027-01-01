//! Use the same embedded Cyrillic/Latin face on every platform, including headless builds.

use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, OutlineCurve};
use tiny_skia::{Path, PathBuilder, Transform};

static FONT: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../assets/fonts/OpenSans-CondBold.ttf"))
        .expect("bundled Open Sans Condensed Bold")
});

/// Trace text as paths so the black stroke follows all contours, including counters.
pub(super) fn outline(text: &str, cap_height: f32) -> Option<Path> {
    let font = &*FONT;
    let cap = font.outline(font.glyph_id('H'))?.bounds.height().abs();
    let mut path = PathBuilder::new();
    let mut x = 0.;
    let mut previous = None;
    for ch in text.trim().chars().flat_map(char::to_uppercase) {
        let id = font.glyph_id(ch);
        if let Some(last) = previous {
            x += font.kern_unscaled(last, id);
        }
        if let Some(outline) = font.outline(id) {
            let mut last_point = None;
            for curve in outline.curves {
                use OutlineCurve::{Cubic, Line, Quad};
                let start = match curve {
                    Line(p, _) | Quad(p, ..) | Cubic(p, ..) => p,
                };
                if last_point != Some(start) {
                    if last_point.is_some() {
                        path.close();
                    }
                    path.move_to(x + start.x, -start.y);
                }
                last_point = Some(match curve {
                    Line(_, end) => {
                        path.line_to(x + end.x, -end.y);
                        end
                    }
                    Quad(_, a, end) => {
                        path.quad_to(x + a.x, -a.y, x + end.x, -end.y);
                        end
                    }
                    Cubic(_, a, b, end) => {
                        path.cubic_to(x + a.x, -a.y, x + b.x, -b.y, x + end.x, -end.y);
                        end
                    }
                });
            }
            path.close();
        }
        x += font.h_advance_unscaled(id) + cap * 0.035;
        previous = Some(id);
    }
    let factor = cap_height / cap;
    path.finish()?
        .transform(Transform::from_scale(factor, factor))
}
