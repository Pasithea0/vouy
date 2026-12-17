use crate::{app::VouyApp, preview};
use gpui::Context;
use std::time::Duration;

#[derive(Default)]
pub struct Dictation {
    pub active: bool,
    pub error: Option<String>,
    pub levels: Vec<u8>,
    generation: u64,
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
            let speech = if latest.has_error || latest.text.is_empty() {
                &state.speech
            } else {
                &latest.text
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
                            app.dictation.speech = voice.text;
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
