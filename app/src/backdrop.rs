//! The sky behind home and setup: a slow colour horizon with a layer of letters
//! that shimmer and answer the pointer. Open chats stay plain.

use gpui::{AnimationExt, AnyElement, Context, IntoElement, SharedString, div, prelude::*, px};

use crate::app::VouyApp;
use crate::theme::Theme;

#[derive(Default)]
pub(crate) struct GlyphCache {
    key: (usize, usize, usize, i32),
    rows: Vec<(SharedString, f32)>,
}

fn smooth(v: f32) -> f32 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

fn sky(x: f32, y: f32) -> (f32, f32) {
    let radius = (0.50 * x).hypot(1.20 - y);
    let arc = 1.20 - radius;
    let crown = smooth((0.42 - arc) / 0.52);
    let spread = smooth((x.abs() - 0.12) / 0.83);
    let intensity = 0.24 + 0.38 * crown + 0.44 * spread * smooth((0.54 - y) / 0.42);
    let edge = 1. - 0.32 * smooth((x.abs() - 0.65) / 0.35) * smooth(y / 0.48);
    let fade = smooth((0.81 - arc) / 0.60) * smooth((1. - y) / 0.19);
    (intensity, edge * fade)
}

const WAVE_STEPS: usize = 12;

fn wave(x: f32, y: f32, phase: f32) -> f32 {
    let angle = x * 4.5 - phase;
    (0.083 * angle.sin() + 0.022 * (2. * angle + y * 4.).sin()) * smooth((0.87 - y) / 0.32)
}

type Sky = std::sync::Arc<gpui::RenderImage>;
static SKIES: std::sync::Mutex<[Option<Sky>; WAVE_STEPS * 2]> = std::sync::Mutex::new([const { None }; WAVE_STEPS * 2]);

/// Lets go of the sky once no page shows it.
pub(crate) fn release_sky(cx: &mut gpui::App) {
    let kept: Vec<Sky> = SKIES.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().filter_map(Option::take).collect();
    for sky in kept {
        cx.drop_image(sky, None);
    }
}

fn horizon(dark: bool, step: usize) -> Sky {
    let slot = dark as usize + 2 * step;
    if let Some(sky) = &SKIES.lock().unwrap_or_else(|e| e.into_inner())[slot] {
        return sky.clone();
    }
    let sky = draw_horizon(dark, step);
    SKIES.lock().unwrap_or_else(|e| e.into_inner())[slot].get_or_insert(sky).clone()
}

fn draw_horizon(dark: bool, step: usize) -> Sky {
    let palette = [
        [30., 63., 216.],
        [246., 248., 255.],
        [165., 216., 255.],
        [56., 189., 248.],
    ];
    let phase = std::f32::consts::TAU * step as f32 / WAVE_STEPS as f32;
    let pixels = image::RgbaImage::from_fn(560, 280, |i, j| {
        let x = i as f32 / 279.5 - 1.;
        let y = j as f32 / 279.;
        let (value, alpha) = sky(x, y + wave(x, y, phase));
        let alpha = alpha * if (i + j) % 2 == 0 { 1. } else { 0.82 };
        let tone = smooth((value - 0.30) / 0.70) * 3.;
        let k = (tone as usize).min(2);
        let grain = ((i * 137 + j * 379 + i * j * 53) % 97) as f32 / 97. - 0.5;
        let channel = |c: usize| {
            (palette[k][c]
                + (palette[k + 1][c] - palette[k][c]) * (tone - k as f32)
                + grain * 9.) as u8
        };
        image::Rgba([
            channel(2),
            channel(1),
            channel(0),
            (alpha * if dark { 219. } else { 126. }) as u8,
        ])
    });
    std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(pixels)]))
}

impl VouyApp {
    pub(crate) fn render_dither_backdrop(&mut self, width:f32, height:f32, radii:(gpui::Pixels,gpui::Pixels), cx: &Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let dark = t.canvas.l < 0.5;
        let origin=self.sky_origin.clone();
        let cols=((width+128.)/8.4).ceil().clamp(1.,360.) as usize;
        let h=height*0.90+64.;
        let rows=(h/18.).ceil().clamp(1.,70.) as usize;
        let mut solid = t.canvas;
        solid.a = 1.0;
        let mut clear = t.canvas;
        clear.a = 0.0;
        let elapsed = if self.pixel_active { self.wave_clock.elapsed().as_secs_f64() } else { 0. };
        let interactive = self.sky_hover.is_some_and(|p|p.2.elapsed().as_secs_f32()<0.7)
            || self.sky_wave.is_some_and(|p|p.2.elapsed().as_secs_f32()<1.2);
        let tick = (elapsed * if interactive { 20. } else { 3. }) as usize;
        let cycle = ((elapsed % 9.) as f32 / 9.).rem_euclid(1.);
        let idle_tick = (elapsed * 3.) as i32;
        let phase = (idle_tick % 27) as f32 * std::f32::consts::TAU / 27.;
        let position = cycle * WAVE_STEPS as f32;
        let step = position.floor() as usize % WAVE_STEPS;
        let swell = position.fract();
        let outgoing = (1. - swell) / (1. - swell * if dark {0.64} else {0.39});
        if self.pixel_active {
            // One step ahead, so the next one is ready when the sky reaches it.
            let next = (step + 2) % WAVE_STEPS;
            if self.sky_ahead != Some((dark, next)) {
                self.sky_ahead = Some((dark, next));
                cx.background_executor().spawn(async move { horizon(dark, next); }).detach();
            }
        }
        let glyphs=b" =+xX0S8#@";
        let key=(cols,rows,tick,idle_tick * 2 + interactive as i32);
        if self.glyph_cache.key != key {
        self.glyph_cache.key=key;
        self.glyph_cache.rows=(0..(rows*64).div_ceil(100)).map(|row|{
            let v=(row as f32+0.5)/rows as f32;
            let (_,opacity)=sky(0.,v);
            let opacity=opacity * (0.25+0.75*smooth((v-0.065)/0.11));
            let line=(0..cols).map(|col|{
                let u=(col as f32+0.5)/cols as f32;
                let (value,fade)=sky(2.*u-1.,v + wave(2.*u-1.,v,phase));
                let hash=|seed:usize| {
                    let z=((row*997+col*3719) as u32).wrapping_add((seed as u32).wrapping_mul(773)).wrapping_mul(2654435761);
                    let z=(z^(z>>16)).wrapping_mul(0x7feb352d);
                    ((z^(z>>16))%1000) as f32/1000.
                };
                if v*h-32. < 20. {return ' ';}
                if hash(0)>0.78*fade.sqrt()*smooth((0.53+0.10*(2.*u-1.).powi(2)-v)/0.23){return ' ';}
                let distance=|(a,b,_):(f32,f32,std::time::Instant)| ((u*(width+128.)-64.-a).hypot(v*h-32.-b))/h;
                let hover=self.sky_hover.is_some_and(|p|distance(p)<0.1*(1.-p.2.elapsed().as_secs_f32()/0.7));
                let wave=self.sky_wave.is_some_and(|p|{let age=p.2.elapsed().as_secs_f32();age<1.2 && (distance(p)-age*0.75).abs()<0.075});
                let index=if self.pixel_active && (hover||wave) {1+(hash(tick)*9.) as usize}
                    else {((value*10.+hash(2)*2.4+hash(3)*0.65-1.).round() as usize).min(9)};
                glyphs[index] as char
            }).collect::<String>();
            (SharedString::from(line),opacity)
        }).collect();
        }
        let lines=self.glyph_cache.rows.iter().enumerate().map(|(row,(line,opacity))|
            div().absolute().top(gpui::relative(row as f32/rows as f32)).left_0()
                .opacity(*opacity*if dark {0.39}else{0.24}).child(line.clone()));
        let scene=div().id("pixel-landscape").absolute().top_0().left_0().right_0()
            .h(gpui::relative(0.90)).overflow_hidden()
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|app,e: &gpui::MouseDownEvent,_,_| {
                let pos=e.position-app.sky_origin.get();
                app.sky_wave=Some((pos.x.into(),pos.y.into(),std::time::Instant::now()));
            }))
            .on_mouse_move(cx.listener(|app,e: &gpui::MouseMoveEvent,_,_| {
                let pos=e.position-app.sky_origin.get();
                app.sky_hover=Some((pos.x.into(),pos.y.into(),std::time::Instant::now()));
            }))
            .child(gpui::img(horizon(dark,step)).opacity(outgoing).absolute().inset_0().size_full().rounded_tl(radii.0).rounded_tr(radii.1).object_fit(gpui::ObjectFit::Fill))
            .child(gpui::img(horizon(dark,(step+1)%WAVE_STEPS)).absolute().inset_0().size_full().rounded_tl(radii.0).rounded_tr(radii.1).object_fit(gpui::ObjectFit::Fill).opacity(swell))
            .child(div().absolute().left(px(-64.)).right(px(-64.)).top(px(-32.)).bottom(px(-32.))
                .child(div().absolute().inset_0().font_family("Geist Mono").text_size(px(14.)).line_height(px(18.))
                    .whitespace_nowrap().text_color(gpui::rgb(if dark {0xd6f4ff}else{0x14389c})).children(lines)))
            .child(div().absolute().inset_0().child(gpui::canvas(move |bounds,_,_|origin.set(bounds.origin),|_,_,_,_|{}).size_full()))
            .child(div().absolute().top_0().left_0().right_0().h(px(92.)).rounded_tl(radii.0).rounded_tr(radii.1).bg(gpui::linear_gradient(180.,
                gpui::linear_color_stop(solid.opacity(if dark {0.48} else {0.24}),0.),gpui::linear_color_stop(clear,1.))))
            .child(div().absolute().bottom_0().left_0().right_0().h(gpui::relative(0.29)).bg(gpui::linear_gradient(0., gpui::linear_color_stop(solid, 0.), gpui::linear_color_stop(clear, 1.))));
        if cx.reduce_motion() || crate::config::reduced_motion_enabled() {
            scene.into_any_element()
        } else {
            let veil = div().rounded_tl(radii.0).rounded_tr(radii.1).absolute().inset_0()
                .with_animation(("sky-in",self.backdrop_idx),gpui::Animation::new(std::time::Duration::from_millis(950)),
                    move |d,p| {
                        let edge = 1. - 1.4 * smooth(p);
                        d.opacity(1.-smooth((p-0.62)/0.38)).bg(gpui::linear_gradient(180.,
                            gpui::linear_color_stop(solid,edge.max(0.)),
                            gpui::linear_color_stop(clear,(edge+0.4).clamp(0.01,1.))))
                    });
            scene.child(veil).into_any_element()
        }
    }
}

#[test]
fn wave_loop_is_continuous() {
    for x in [-1.,-0.4,0.,0.4,1.] {
        assert!((wave(x,0.3,0.) - wave(x,0.3,std::f32::consts::TAU)).abs()<0.00001);
        assert_eq!(wave(x,0.95,1.),0.);
    }
}

#[test]
fn horizon_edges() {
    for i in 0..=100 {
        let u = i as f32 / 100.;
        assert_eq!(sky(2. * u - 1., 1.).1, 0.);
        assert!(sky(2. * u - 1., 0.).1 > 0.95);
    }
    assert!(sky(0., 0.28).1 > 0.85);
    assert!(sky(0., 0.60).1 > 0.2);
    assert!(sky(0.8, 0.60).1 > sky(0., 0.60).1);
    assert!(sky(1., 0.28).1 > 0.7);
}
