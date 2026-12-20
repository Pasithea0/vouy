use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    App, Div, InteractiveElement, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, Stateful,
    StatefulInteractiveElement, Window, point, px,
};

const LINE_PX: f32 = 42.0;
const DAMPING_TAU_SECS: f32 = 0.040; // ~95% settled in ~120ms
const FRAME_MS: u64 = 12;
const STOP_EPSILON: f32 = 0.45;
const MAX_GLIDE_MS: u128 = 320;

#[derive(Default)]
struct SmoothState {
    animating: bool,
    generation: u64,
    target_x: f32,
    target_y: f32,
}

#[derive(Clone)]
pub struct SmoothScroll {
    handle: ScrollHandle,
    state: Arc<Mutex<SmoothState>>,
}

impl SmoothScroll {
    pub fn new(handle: ScrollHandle) -> Self {
        Self {
            handle,
            state: Arc::new(Mutex::new(SmoothState::default())),
        }
    }

    #[allow(dead_code)]
    pub fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    pub fn attach(&self, el: Stateful<Div>) -> Stateful<Div> {
        let controller = self.clone();
        el.track_scroll(&self.handle)
            .on_scroll(move |ev, window, cx| {
                controller.on_scroll(ev, window, cx);
            })
    }

    pub fn on_scroll(&self, ev: &ScrollEvent, window: &mut Window, cx: &mut App) {
        match ev.delta {
            ScrollDelta::Pixels(_) => {
                // Cancel any active wheel glide and let native trackpad momentum pass through.
                if let Ok(mut st) = self.state.lock()
                    && st.animating
                {
                    st.animating = false;
                    st.generation = st.generation.wrapping_add(1);
                }
            }
            ScrollDelta::Lines(lines) => {
                let (dx, dy) = if lines.x == 0.0 && ev.modifiers.shift {
                    (lines.y * LINE_PX, 0.0)
                } else {
                    (lines.x * LINE_PX, lines.y * LINE_PX)
                };
                if dx.abs() < 0.01 && dy.abs() < 0.01 {
                    return;
                }

                let cur = self.handle.offset();
                let max = self.handle.max_offset();
                let min_x = -f32::from(max.x).max(0.0);
                let min_y = -f32::from(max.y).max(0.0);

                let (generation, should_spawn) = {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    let base_x = if st.animating { st.target_x } else { f32::from(cur.x) };
                    let base_y = if st.animating { st.target_y } else { f32::from(cur.y) };
                    st.target_x = (base_x + dx).clamp(min_x, 0.0);
                    st.target_y = (base_y + dy).clamp(min_y, 0.0);
                    let spawn = !st.animating;
                    if spawn {
                        st.animating = true;
                        st.generation = st.generation.wrapping_add(1);
                    }
                    (st.generation, spawn)
                };

                cx.stop_propagation();

                if should_spawn {
                    let handle = self.handle.clone();
                    let state = self.state.clone();
                    window
                        .spawn(cx, async move |cx| {
                            let started = Instant::now();
                            let mut last = started;
                            loop {
                                cx.background_executor()
                                    .timer(Duration::from_millis(FRAME_MS))
                                    .await;
                                let now = Instant::now();
                                let dt = (now - last).as_secs_f32().clamp(0.004, 0.05);
                                last = now;

                                let (target_x, target_y, active) = {
                                    let st = state.lock().unwrap_or_else(|e| e.into_inner());
                                    (st.target_x, st.target_y, st.animating && st.generation == generation)
                                };
                                if !active {
                                    break;
                                }

                                let cur = handle.offset();
                                let cur_x = f32::from(cur.x);
                                let cur_y = f32::from(cur.y);
                                let alpha = 1.0 - (-dt / DAMPING_TAU_SECS).exp();
                                let next_x = cur_x + (target_x - cur_x) * alpha;
                                let next_y = cur_y + (target_y - cur_y) * alpha;

                                let done = (target_x - next_x).abs() < STOP_EPSILON
                                    && (target_y - next_y).abs() < STOP_EPSILON
                                    || started.elapsed().as_millis() >= MAX_GLIDE_MS;

                                let final_pt: Point<Pixels> = if done {
                                    point(px(target_x), px(target_y))
                                } else {
                                    point(px(next_x), px(next_y))
                                };

                                handle.set_offset(final_pt);
                                let refreshed = cx.update(|window, _| window.refresh()).is_ok();
                                if !refreshed || done {
                                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                                    if st.generation == generation {
                                        st.animating = false;
                                    }
                                    break;
                                }
                            }
                        })
                        .detach();
                }
            }
        }
    }
}
