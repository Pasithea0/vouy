use crate::app::VouyApp;
#[cfg(not(any(windows, target_os = "linux")))]
use crate::preview;
#[cfg(windows)]
#[path = "windows_dictation.rs"]
mod preview;
#[cfg(target_os = "linux")]
mod preview {
    use crate::linux_voice as linux;
    pub use linux::{
        clear_transcript as voice_clear_transcript, finish_capture, stop_listening as voice_stop,
        voice_state,
    };
    pub fn voice_start_in(code: &str) -> bool {
        linux::start_dictation(code);
        true
    }
}
use gpui::Context;
use std::time::Duration;

#[derive(Default)]
pub struct Dictation {
    pub active: bool,
    pub error: Option<String>,
    pub levels: Vec<u8>,
    generation: u64,
    finishing: Option<std::time::Instant>,
    speech: String,
    pub(crate) rendered: String,
    language: String,
    selection: std::ops::Range<usize>,
}

impl Dictation {
    fn compose(&self, speech: &str) -> (String, usize) {
        let before = &self.rendered[..self.selection.start];
        let after = &self.rendered[self.selection.end..];
        let mut text = before.to_owned();
        let space = |a: Option<char>, b: Option<char>| {
            matches!((a,b), (Some(x),Some(y)) if x.is_alphanumeric() && y.is_alphanumeric()
                && !matches!(self.language.as_str(), "ja" | "zh" | "zh-TW"))
        };
        if space(before.chars().next_back(), speech.chars().next()) {
            text.push(' ');
        }
        text.push_str(speech);
        let caret = text.len();
        if space(speech.chars().next_back(), after.chars().next()) {
            text.push(' ');
        }
        text.push_str(after);
        (text, caret)
    }
}

impl VouyApp {
    pub fn accept_dictation(&mut self, cx: &mut Context<Self>) {
        #[cfg(any(windows, target_os = "linux"))]
        if self.dictation.active {
            if self.dictation.finishing.is_none() {
                self.dictation.finishing = Some(std::time::Instant::now());
                preview::finish_capture();
            }
            return;
        }
        self.finish_dictation(false, cx);
    }

    pub fn finish_dictation(&mut self, discard: bool, cx: &mut Context<Self>) {
        if !self.dictation.active {
            return;
        }
        let state = std::mem::take(&mut self.dictation);
        self.dictation.generation = state.generation.wrapping_add(1);
        let latest = preview::voice_state();
        preview::voice_stop();
        preview::voice_clear_transcript();
        if !discard && self.input.read(cx).text() == state.rendered {
            let speech = if latest.has_error || latest.text.trim().is_empty() {
                &state.speech
            } else if latest.text.trim().len() >= state.speech.trim().len()
                || latest.text.trim().starts_with(state.speech.trim())
            {
                &latest.text
            } else {
                &state.speech
            };
            if !speech.trim().is_empty() {
                let (text, caret) = state.compose(speech.trim());
                self.input
                    .update(cx, |i, cx| i.set_dictated(text, caret..caret, cx));
            }
        }
        cx.notify();
    }

    pub fn toggle_dictation(&mut self, language: &str, cx: &mut Context<Self>) {
        if self.dictation.active {
            self.finish_dictation(false, cx);
            return;
        }
        if self.glide.hud_open || self.glide.voice_live {
            self.dictation.error = Some("Close Glide before starting dictation.".into());
            cx.notify();
            return;
        }
        let input = self.input.read(cx);
        let original = input.text().to_owned();
        let selection = input.selection();
        let generation = self.dictation.generation.wrapping_add(1);
        self.dictation = Dictation {
            active: true,
            language: language.to_owned(),
            generation,
            rendered: original,
            levels: vec![0; 144],
            selection,
            ..Default::default()
        };
        preview::voice_clear_transcript();
        if !preview::voice_start_in(language) {
            self.finish_dictation(false, cx);
            self.dictation.error = Some("On-device dictation is unavailable.".into());
            return;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let keep = this
                    .update(cx, |app, cx| {
                        if !app.dictation.active || app.dictation.generation != generation {
                            return false;
                        }
                        if app.input.read(cx).text() != app.dictation.rendered {
                            app.finish_dictation(false, cx);
                            return false;
                        }
                        let voice = preview::voice_state();
                        if voice.has_error {
                            app.finish_dictation(false, cx);
                            app.dictation.error = Some(voice.text);
                            return false;
                        }
                        let levels = &mut app.dictation.levels;
                        levels.rotate_left(1);
                        if let Some(last) = levels.last_mut() {
                            *last = (voice.level.clamp(0., 1.).sqrt() * 18.) as u8;
                        }
                        if !voice.text.is_empty() {
                            let next = voice.text.trim();
                            let curr = app.dictation.speech.trim();
                            if curr.is_empty()
                                || next.len() >= curr.len()
                                || next.starts_with(curr)
                            {
                                app.dictation.speech = voice.text;
                            }
                        }
                        if let Some(started) = app.dictation.finishing {
                            if !voice.listening || started.elapsed().as_secs() >= 12 {
                                app.finish_dictation(false, cx);
                                if voice.listening {
                                    app.dictation.error =
                                        Some("Speech recognition timed out.".into());
                                }
                                return false;
                            }
                        }
                        if voice.listening {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }
}
