//! Windows clipboard (plain text) via arboard; the change counter is the system clipboard
//! sequence number, polled by server.rs like the macOS pasteboard change count.

use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

/// Changes every time any app writes to the clipboard.
pub fn change_count() -> i64 {
    unsafe { GetClipboardSequenceNumber() as i64 }
}

pub fn get_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

pub fn set_text(text: &str) {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = c.set_text(text.to_owned());
    }
}
