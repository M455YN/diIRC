//! Notifications of the system. `clicked` is called when the user clicks one, from another thread.

use std::path::Path;

/// Shows a notification without sound; Luna plays its own.
#[cfg(windows)]
pub fn show(title: &str, text: &str, _tag: &str, dir: &Path, clicked: impl FnOnce() + Send + 'static) -> Result<(), String> {
    use std::sync::Once;
    use tauri_winrt_notification::Toast;

    const APP: &str = "diIRC.Luna";
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| register(APP, dir));

    let mut clicked = Some(clicked);
    let toast = Toast::new(APP).title(title).text1(text).sound(None).on_activated(move |_| {
        if let Some(clicked) = clicked.take() {
            clicked();
        }
        Ok(())
    });
    toast.show().map_err(|error| error.to_string())
}

/// Tells Windows the name and icon to show; it ignores notifications of apps it does not know.
#[cfg(windows)]
fn register(app: &str, dir: &Path) {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegSetKeyValueW(root: isize, key: *const u16, name: *const u16, kind: u32, data: *const u16, size: u32) -> i32;
    }
    const CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    const TEXT: u32 = 1;
    let icon = dir.join("icon.png");
    let _ = std::fs::write(&icon, include_bytes!("../assets/icon-64.png"));
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(&format!("Software\\Classes\\AppUserModelId\\{app}"));
    for (name, value) in [("DisplayName", "Luna IRC"), ("IconUri", &icon.to_string_lossy())] {
        let (name, value) = (wide(name), wide(value));
        // SAFETY: all strings end with a zero and outlive the call; the size is in bytes.
        unsafe { RegSetKeyValueW(CURRENT_USER, key.as_ptr(), name.as_ptr(), TEXT, value.as_ptr(), value.len() as u32 * 2) };
    }
}

/// Shows a notification and waits until it is clicked or closed.
#[cfg(not(windows))]
pub fn show(title: &str, text: &str, tag: &str, _dir: &Path, clicked: impl FnOnce() + Send + 'static) -> Result<(), String> {
    // The text may contain markup.
    let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let send = |extra: &[&str]| {
        // A newer notification of the same conversation replaces the older one.
        let hint = format!("--hint=string:x-canonical-private-synchronous:{tag}");
        let mut command = std::process::Command::new("notify-send");
        command.args(["--app-name=Luna IRC", "--expire-time=6000", &hint]).args(extra).args(["--", title, &text]);
        command.output().map_err(|error| format!("notify-send: {error}"))
    };
    let output = send(&["--action=default=Open"])?;
    if !output.status.success() {
        // Before version 0.8 there were no actions.
        let output = send(&[])?;
        return if output.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&output.stderr).trim().to_string()) };
    }
    if String::from_utf8_lossy(&output.stdout).contains("default") {
        clicked();
    }
    Ok(())
}
