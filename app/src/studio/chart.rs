//! A small bar or line chart of one column, drawn straight onto the window.

use gpui::{App, Bounds, PathBuilder, Pixels, SharedString, TextAlign, TextRun, Window, fill, point, px, size};

use super::formula;
use crate::theme::Theme;

/// Round numbers that cover `lo..=hi` in about `n` steps.
pub fn ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let (lo, hi) = (lo.min(hi), hi.max(lo));
    let span = if hi - lo > 0. { hi - lo } else { hi.abs().max(1.) };
    let raw = span / n.max(1) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1., 2., 5., 10.].into_iter().map(|m| m * mag).find(|s| *s >= raw * 0.999).unwrap_or(mag * 10.);
    let from = (lo / step).floor() as i64;
    let to = (hi / step).ceil().max(from as f64 + 1.) as i64;
    (from..=to).take(32).map(|i| i as f64 * step).collect()
}

/// Keeps the highest and lowest point of each slice, so a long line keeps its
/// peaks at any width.
pub fn thin(points: &[f64], slots: usize) -> Vec<usize> {
    if points.len() <= slots * 2 || slots == 0 {
        return (0..points.len()).collect();
    }
    let mut out = Vec::with_capacity(slots * 2);
    for s in 0..slots {
        let (a, b) = (s * points.len() / slots, (s + 1) * points.len() / slots);
        let lo = (a..b).min_by(|x, y| points[*x].total_cmp(&points[*y]));
        let hi = (a..b).max_by(|x, y| points[*x].total_cmp(&points[*y]));
        let (Some(lo), Some(hi)) = (lo, hi) else { continue };
        out.push(lo.min(hi));
        if lo != hi {
            out.push(lo.max(hi));
        }
    }
    out
}

pub fn short(n: f64) -> String {
    let a = n.abs();
    for (at, unit) in [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e4, "K")] {
        if a >= at {
            let by = if unit == "K" { 1e3 } else { at };
            return format!("{}{unit}", formula::show((n / by * 10.).round() / 10.));
        }
    }
    formula::show((n * 1e4).round() / 1e4)
}

pub const LEFT: f32 = 46.;
const FOOT: f32 = 20.;
const TOP: f32 = 8.;
const SLOT: f32 = 9.;

pub struct Chart {
    pub values: Vec<f64>,
    pub line: bool,
}

impl Chart {
    /// How many points this width can show. A line shows them all.
    pub fn fits(&self, width: f32) -> usize {
        if self.line { self.values.len() } else { self.values.len().min(((width - LEFT - 10.) / SLOT).max(1.) as usize) }
    }

    fn slot(&self, width: f32) -> f32 {
        let n = self.fits(width).max(1) as f32;
        (width - LEFT - 10.) / if self.line { (n - 1.).max(1.) } else { n }
    }

    /// The point under `x`, measured from the chart's left edge.
    pub fn at(&self, x: f32, width: f32) -> Option<usize> {
        let n = self.fits(width);
        if n == 0 || x < LEFT - 6. || x > width {
            return None;
        }
        let i = (x - LEFT).max(0.) / self.slot(width);
        Some((if self.line { i.round() } else { i.floor() } as usize).min(n - 1))
    }

    pub fn paint(&self, b: Bounds<Pixels>, hover: Option<usize>, label: impl Fn(usize) -> String, window: &mut Window, cx: &mut App) {
        let t = *Theme::get(cx);
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        let n = self.fits(w);
        if n == 0 || h < 60. || w < 90. {
            return;
        }
        let shown = &self.values[..n];
        let (mut lo, mut hi) = shown.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
        if !self.line {
            // A bar's length is its value, so it always starts at zero.
            (lo, hi) = (lo.min(0.), hi.max(0.));
        }
        let marks = ticks(lo, hi, ((h - FOOT - TOP) / 40.).clamp(2., 5.) as usize);
        let (lo, hi) = (marks[0], marks[marks.len() - 1]);
        let y = |v: f64| TOP + (h - FOOT - TOP) * (1. - ((v - lo) / (hi - lo)) as f32);
        let at = |x: f32, y: f32| b.origin + point(px(x), px(y));
        let font = window.text_style().font();
        let text = |s: String, x: f32, y: f32, align: TextAlign, width: f32, window: &mut Window, cx: &mut App| {
            let s: SharedString = s.replace(['\n', '\r'], " ").into();
            let run = TextRun { len: s.len(), font: font.clone(), color: t.muted, background_color: None, underline: None, strikethrough: None };
            let l = window.text_system().shape_line(s, px(10.5), &[run], None);
            let x = match align {
                TextAlign::Right => x + width - f32::from(l.width()),
                TextAlign::Center => x + (width - f32::from(l.width())) / 2.,
                _ => x,
            };
            let x = x.min(w - f32::from(l.width()) - 2.).max(0.);
            let _ = l.paint(at(x, y), px(14.), TextAlign::Left, None, window, cx);
            x + f32::from(l.width())
        };
        let mut grid = t.line_strong;
        grid.a *= 0.45;
        for m in &marks {
            window.paint_quad(fill(Bounds::new(at(LEFT, y(*m)), size(px(w - LEFT - 10.), px(1.))), if *m == 0. { t.line_strong } else { grid }));
            text(short(*m), 0., y(*m) - 7., TextAlign::Right, LEFT - 8., window, cx);
        }
        let slot = self.slot(w);
        if self.line {
            if let Some(i) = hover {
                window.paint_quad(fill(Bounds::new(at(LEFT + i as f32 * slot, TOP), size(px(1.), px(h - FOOT - TOP))), t.line_strong));
            }
            let mut p = PathBuilder::stroke(px(2.));
            for (k, i) in thin(shown, (w - LEFT) as usize).into_iter().enumerate() {
                let q = at(LEFT + i as f32 * slot, y(shown[i]));
                if k == 0 { p.move_to(q) } else { p.line_to(q) }
            }
            if let Ok(p) = p.build() {
                window.paint_path(p, t.accent);
            }
            if let Some(i) = hover.or((n == 1).then_some(0)) {
                let c = at(LEFT + i as f32 * slot, y(shown[i]));
                window.paint_quad(fill(Bounds::new(c - point(px(6.), px(6.)), size(px(12.), px(12.))), t.canvas).corner_radii(px(6.)));
                window.paint_quad(fill(Bounds::new(c - point(px(4.), px(4.)), size(px(8.), px(8.))), t.accent).corner_radii(px(4.)));
            }
        } else {
            let wide = (slot - 2.).min(24.);
            for (i, v) in shown.iter().enumerate() {
                let (a, z) = (y(v.max(0.)), y(v.min(0.)));
                let mut c = t.accent;
                if hover.is_some_and(|h| h != i) {
                    c.a = 0.45;
                }
                let r = px((wide / 2.).min(4.));
                let zero = px(0.);
                let corners = if *v >= 0. { gpui::Corners { top_left: r, top_right: r, bottom_left: zero, bottom_right: zero } } else { gpui::Corners { top_left: zero, top_right: zero, bottom_left: r, bottom_right: r } };
                window.paint_quad(fill(Bounds::new(at(LEFT + i as f32 * slot + (slot - wide) / 2., a), size(px(wide), px((z - a).max(1.)))), c).corner_radii(corners));
            }
        }
        // As many names as fit without touching.
        let step = ((74. / slot).ceil() as usize).max(1);
        let mut free = 0.;
        for i in (0..n).step_by(step) {
            let mut s = label(i);
            if s.chars().count() > 12 {
                s = s.chars().take(11).collect::<String>() + "…";
            }
            let mid = LEFT + i as f32 * slot + if self.line { 0. } else { slot / 2. };
            if mid - 30. >= free || i == 0 {
                free = text(s, mid - 35., h - FOOT + 5., TextAlign::Center, 70., window, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_round_and_cover_the_data() {
        assert_eq!(ticks(0., 97., 4), [0., 50., 100.]);
        assert_eq!(ticks(-3., 8., 4), [-5., 0., 5., 10.]);
        for (lo, hi) in [(5., 5.), (0., 0.), (-1e-9, 1e-9), (1e14, 3e14)] {
            let t = ticks(lo, hi, 4);
            assert!(t.len() >= 2 && t[0] <= lo && *t.last().unwrap() >= hi, "{lo} {hi} {t:?}");
        }
    }

    #[test]
    fn thinning_keeps_peaks() {
        let mut v = vec![1.; 10_000];
        v[5_003] = 99.;
        v[7_001] = -4.;
        let kept = thin(&v, 50);
        assert!(kept.len() <= 100 && kept.contains(&5_003) && kept.contains(&7_001));
        assert!(kept.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn pointing_finds_the_mark() {
        let c = Chart { values: vec![1.; 4], line: false };
        let w = LEFT + 10. + 400.;
        assert_eq!([c.at(LEFT + 1., w), c.at(LEFT + 399., w), c.at(3., w)], [Some(0), Some(3), None]);
        assert_eq!([short(1234.5), short(12_345.), short(2.5e6)], ["1234.5", "12.3K", "2.5M"]);
    }
}
