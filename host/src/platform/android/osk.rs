//! The phone's on-screen keyboard.

pub fn toggle_async() {
    super::call(super::Op::Osk, 0, 0, 0.0, 0.0, None);
}
