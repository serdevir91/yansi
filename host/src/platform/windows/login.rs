//! "Start at login" via the per-user Run key:
//! HKCU\Software\Microsoft\Windows\CurrentVersion\Run, value "Yansi Host".

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Yansi Host";

pub fn enabled() -> bool {
    let (key, val) = (HSTRING::from(RUN_KEY), HSTRING::from(VALUE));
    let mut size = 0u32;
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(val.as_ptr()), RRF_RT_REG_SZ, None, None, Some(&mut size))
    };
    rc.is_ok()
}

/// Start this exe hidden in the tray at the next login.
pub fn enable() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let cmd = format!("\"{}\" --background", exe.display());
    let data: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
    let (key, val) = (HSTRING::from(RUN_KEY), HSTRING::from(VALUE));
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(val.as_ptr()),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * 2) as u32,
        )
    };
    rc.ok().map_err(std::io::Error::other)
}

pub fn disable() -> std::io::Result<()> {
    if !enabled() {
        return Ok(());
    }
    let (key, val) = (HSTRING::from(RUN_KEY), HSTRING::from(VALUE));
    let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(val.as_ptr())) };
    rc.ok().map_err(std::io::Error::other)
}
