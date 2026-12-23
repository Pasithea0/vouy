//! Furs and clothes. A look is one of the ready characters, or parts joined by
//! '+': a fur, then what it wears, such as "fur-pink+crown+scarf". Each part is
//! its own rendered layer and `sprite::Clip` stacks them, so anything goes with
//! anything.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement, SharedString, Window, div, prelude::*, px};

use crate::i18n::tr;
use crate::theme::Theme;

/// The characters that came first, and the parts each one is made of.
const READY: [(&str, &str); 7] = [
    ("vouy", "fur-ink"),
    ("scout", "fur-orange+goggles"),
    ("maker", "fur-blue+headphones"),
    ("critic", "fur-snow+glasses"),
    ("tester", "fur-lime+antenna"),
    ("writer", "fur-red+beret"),
    ("keeper", "fur-violet+cap"),
];

/// Whole characters to start from, by look and name.
pub const CAST: [(&str, &str); 13] = [
    ("vouy", "Vouy"),
    ("scout", "Scout"),
    ("maker", "Maker"),
    ("critic", "Critic"),
    ("tester", "Tester"),
    ("writer", "Writer"),
    ("keeper", "Keeper"),
    ("fur-gold+bowtie+monocle+tophat", "Duke"),
    ("fur-teal+cape+wizard", "Merlin"),
    ("fur-pink+scarf+flower", "Rosie"),
    ("fur-cocoa+scarf+beanie", "Biscuit"),
    ("fur-mint+medal+shoes+shades", "Ace"),
    ("fur-violet+cape+crown", "Queenie"),
];

pub fn name(look: &str) -> Option<&'static str> {
    CAST.iter().find(|(l, _)| *l == look).map(|(_, n)| *n)
}

const FURS: [(&str, &str, u32); 12] = [
    ("fur-ink", "Midnight", 0x232a3a),
    ("fur-blue", "Blue", 0x2f7fd8),
    ("fur-teal", "Teal", 0x1d9f8c),
    ("fur-mint", "Mint", 0x9cc9b0),
    ("fur-lime", "Lime", 0x9dbb35),
    ("fur-gold", "Gold", 0xd9a326),
    ("fur-orange", "Orange", 0xe0812c),
    ("fur-red", "Red", 0xc42e55),
    ("fur-pink", "Pink", 0xe58db0),
    ("fur-violet", "Violet", 0x7060cf),
    ("fur-cocoa", "Cocoa", 0x7a4a2a),
    ("fur-snow", "Snow", 0xc9c5bf),
];

/// One piece per slot, drawn in this order: what is behind comes first.
const SLOTS: [(&str, &[(&str, &str)]); 4] = [
    ("Neck", &[("cape", "Cape"), ("medal", "Medal"), ("bowtie", "Bow tie"), ("scarf", "Scarf")]),
    ("Feet", &[("shoes", "Sneakers"), ("boots", "Rain boots")]),
    ("Face", &[("glasses", "Glasses"), ("shades", "Sunglasses"), ("monocle", "Monocle")]),
    (
        "Head",
        &[
            ("beanie", "Beanie"),
            ("cap", "Cap"),
            ("beret", "Beret"),
            ("crown", "Crown"),
            ("wizard", "Wizard hat"),
            ("tophat", "Top hat"),
            ("party", "Party hat"),
            ("headphones", "Headphones"),
            ("goggles", "Goggles"),
            ("antenna", "Antenna"),
            ("bow", "Bow"),
            ("flower", "Flower"),
        ],
    ),
];

/// A look taken apart: its fur, and what it wears in each slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Outfit {
    fur: &'static str,
    worn: [Option<&'static str>; SLOTS.len()],
}

impl Outfit {
    fn of(look: &str) -> Option<Self> {
        let parts = READY.iter().find(|(n, _)| *n == look).map_or(look, |(_, p)| p);
        let mut parts = parts.split('+');
        let fur = parts.next()?;
        let fur = FURS.iter().find(|(n, ..)| *n == fur)?.0;
        let mut worn = [None; SLOTS.len()];
        for p in parts {
            let (slot, name) = SLOTS.iter().enumerate().find_map(|(i, (_, all))| all.iter().find(|(n, _)| *n == p).map(|(n, _)| (i, *n)))?;
            if worn[slot].replace(name).is_some() {
                return None;
            }
        }
        Some(Self { fur, worn })
    }

    /// A ready character keeps its own name, so its original picture is used.
    fn look(&self) -> String {
        let mut out = self.fur.to_string();
        for w in self.worn.iter().flatten() {
            out.push('+');
            out.push_str(w);
        }
        READY.iter().find(|(_, p)| *p == out).map_or(out, |(n, _)| n.to_string())
    }

    fn with(mut self, slot: usize, piece: Option<&'static str>) -> String {
        self.worn[slot] = piece;
        self.look()
    }
}

pub fn valid(look: &str) -> bool {
    Outfit::of(look).is_some()
}

/// A mixed look for someone who wants a surprise. `seed` picks it.
pub fn surprise(mut seed: u64) -> String {
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut o = Outfit { fur: FURS[next(FURS.len())].0, worn: [None; SLOTS.len()] };
    for (i, (_, all)) in SLOTS.iter().enumerate() {
        // Always something on the head, the rest about half the time.
        if i == SLOTS.len() - 1 || next(2) == 0 {
            o.worn[i] = Some(all[next(all.len())].0);
        }
    }
    o.look()
}

/// What Vouy wears on the home screen.
pub fn home_look() -> String {
    crate::db::pref("home_look").and_then(|v| v.as_str().filter(|l| valid(l)).map(str::to_string)).unwrap_or_else(|| "vouy".into())
}

pub fn home_shown() -> bool {
    crate::db::pref("home_vouy").and_then(|v| v.as_bool()).unwrap_or(true)
}

/// The hello a look opens with. Only the original Vouy has a wave.
fn hello(look: &str) -> String {
    if look == "vouy" {
        return "vouy-wave".into();
    }
    // A ready character without a happy clip of its own borrows its parts' one.
    let own = format!("{look}-happy");
    match READY.iter().find(|(n, _)| *n == look) {
        Some((_, parts)) if !crate::sprite::Clip::exists(&own) => format!("{parts}-happy"),
        _ => own,
    }
}

/// Vouy on the home screen, dressed the way it was left.
pub fn home(size: f32) -> crate::sprite::Sprite {
    let look = home_look();
    crate::sprite::sprite("home-vouy", hello(&look), size).once_then(format!("{look}-idle"))
}

type Change = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Fur colours and every piece of clothing, each shown on this character.
pub fn picker(id: impl Into<SharedString>, look: &str, change: Change, cx: &App) -> AnyElement {
    let t = *Theme::get(cx);
    let id: SharedString = id.into();
    let now = Outfit::of(look).unwrap_or(Outfit { fur: "fur-ink", worn: [None; SLOTS.len()] });
    let title = |s: &str| div().text_size(px(12.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(t.muted).child(tr(s));
    let furs = div().flex().flex_wrap().gap(px(4.)).children(FURS.iter().map(|(name, label, color)| {
        let on = now.fur == *name;
        let to = Outfit { fur: name, ..now }.look();
        let change = change.clone();
        div()
            .id(SharedString::from(format!("{id}-{name}")))
            .size(px(38.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .border_2()
            .border_color(if on { t.text } else { gpui::transparent_black() })
            .hover(|s| s.bg(t.hover))
            .tooltip(crate::studio::ui::tip(tr(label)))
            .child(div().size(px(26.)).rounded_full().bg(gpui::rgb(*color)))
            .on_click(move |_, window, cx| change(to.clone(), window, cx))
    }));
    let tile = |key: &str, label: String, face: &str, to: String, on: bool| {
        let change = change.clone();
        let face = crate::sprite::portrait(&format!("{face}-idle"), 128);
        div()
            .id(SharedString::from(format!("{id}-{key}")))
            .w(px(78.))
            .pt(px(2.))
            .pb(px(6.))
            .flex()
            .flex_col()
            .items_center()
            .rounded(px(14.))
            .cursor_pointer()
            .when(on, |d| d.bg(t.selected))
            .when(!on, |d| d.hover(|s| s.bg(t.hover)))
            .child(div().size(px(60.)).children(face.map(|f| gpui::img(f).size_full())))
            .child(div().max_w_full().px(px(4.)).truncate().text_size(px(11.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(if on { t.text } else { t.muted }).child(label))
            .on_click(move |_, window, cx| change(to.clone(), window, cx))
    };
    let surprise_me = {
        let change = change.clone();
        let seed = look.bytes().fold(crate::crew::now_ms(), |a, b| a.wrapping_mul(31).wrapping_add(b as u64));
        div()
            .id(SharedString::from(format!("{id}-surprise")))
            .h(px(30.))
            .px(px(14.))
            .flex()
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .bg(t.selected)
            .hover(|s| s.bg(t.hover))
            .text_size(px(12.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(t.text)
            .child(tr("Surprise me"))
            .on_click(move |_, window, cx| change(surprise(seed), window, cx))
    };
    let cast = div().flex().flex_wrap().gap(px(4.)).children(CAST.iter().map(|(l, n)| tile(l, tr(n), l, l.to_string(), look == *l)));
    let mut out = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(div().flex().flex_col().items_center().child(crate::sprite::sprite(format!("{id}-now"), format!("{look}-idle"), 150.)).child(surprise_me))
        .child(div().flex().flex_col().gap(px(6.)).child(title("Characters")).child(cast))
        .child(div().flex().flex_col().gap(px(6.)).child(title("Fur")).child(furs));
    for (i, (slot, all)) in SLOTS.iter().enumerate().rev() {
        // Shown alone on this fur, so there is a small set of pictures to keep.
        let key = |k: &str| format!("{slot}-{k}");
        let row = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .child(tile(&key("none"), tr("Nothing"), now.fur, now.with(i, None), now.worn[i].is_none()))
            .children(all.iter().map(|(name, label)| tile(&key(name), tr(label), &format!("{}+{name}", now.fur), now.with(i, Some(name)), now.worn[i] == Some(*name))));
        out = out.child(div().flex().flex_col().gap(px(6.)).child(title(slot)).child(row));
    }
    out.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_survive_a_round_trip() {
        for (name, parts) in READY {
            assert_eq!(Outfit::of(parts).unwrap().look(), name);
            assert_eq!(Outfit::of(name).unwrap().look(), name);
        }
        for (look, _) in CAST {
            assert_eq!(Outfit::of(look).unwrap().look(), look);
        }
        let o = Outfit::of("fur-pink+crown+scarf").unwrap();
        assert_eq!(o.look(), "fur-pink+scarf+crown");
        assert_eq!(o.with(3, None), "fur-pink+scarf");
        for bad in ["", "egg", "crown", "fur-pink+egg", "fur-pink+crown+cap", "fur-pink+", "../x"] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn every_piece_has_every_motion_and_lines_up() {
        let pieces = FURS.iter().map(|f| f.0).chain(SLOTS.iter().flat_map(|(_, all)| all.iter().map(|p| p.0)));
        for name in pieces {
            for (action, frames) in [("idle", 24), ("work", 18), ("happy", 18)] {
                let clip = crate::sprite::Clip::load(&format!("{name}-{action}")).unwrap_or_else(|| panic!("no {name}-{action}"));
                assert_eq!(clip.count(), frames, "{name}-{action}");
            }
        }
    }

    #[test]
    fn every_look_can_say_hello() {
        for look in CAST.iter().map(|(l, _)| l.to_string()).chain((0..20).map(surprise)) {
            for clip in [hello(&look), format!("{look}-idle")] {
                assert!(crate::sprite::Clip::load(&clip).is_some(), "{clip}");
            }
        }
    }

    #[test]
    fn surprises_are_real_looks() {
        for seed in 0..200 {
            assert!(valid(&surprise(seed)));
        }
        assert_ne!(surprise(1), surprise(2));
    }
}
