use gpui::{Bounds, Hsla, IntoElement, PathBuilder, Pixels, Styled, canvas, point, px};

pub fn ring(fraction: f32, size: f32, track: Hsla, fill: Hsla) -> impl IntoElement {
    let fraction = fraction.clamp(0., 1.);
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let stroke = px(2.);
            let r = bounds.size.width.min(bounds.size.height) / 2. - stroke;
            let c = bounds.center();
            let at = |a: f32| point(c.x + r * a.cos(), c.y + r * a.sin());
            let start = -std::f32::consts::FRAC_PI_2;
            let mut back = PathBuilder::stroke(stroke);
            back.move_to(at(start));
            back.arc_to(point(r, r), px(0.), false, true, at(start + std::f32::consts::PI));
            back.arc_to(point(r, r), px(0.), false, true, at(start + std::f32::consts::TAU - 0.001));
            if let Ok(p) = back.build() {
                window.paint_path(p, track);
            }
            if fraction > 0.005 {
                let end = start + std::f32::consts::TAU * fraction.min(0.999);
                let mut front = PathBuilder::stroke(stroke);
                front.move_to(at(start));
                front.arc_to(point(r, r), px(0.), fraction > 0.5, true, at(end));
                if let Ok(p) = front.build() {
                    window.paint_path(p, fill);
                }
            }
        },
    )
    .size(px(size))
}
