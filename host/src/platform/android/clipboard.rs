//! Android only lets the app in front read the clipboard, so Kotlin reports copied text while
//! Yansi is open (`changed`). Writing always works.

use super::{call, Op};
use std::sync::Mutex;

static CLIP: Mutex<(i64, String)> = Mutex::new((0, String::new()));

pub fn changed(text: String) {
    let mut c = CLIP.lock().unwrap();
    if c.1 != text {
        *c = (c.0 + 1, text);
    }
}

pub fn change_count() -> i64 {
    CLIP.lock().unwrap().0
}

pub fn get_text() -> Option<String> {
    Some(CLIP.lock().unwrap().1.clone()).filter(|s| !s.is_empty())
}

pub fn set_text(text: &str) {
    changed(text.to_owned());
    call(Op::SetClipboard, 0, 0, 0.0, 0.0, Some(text));
}
