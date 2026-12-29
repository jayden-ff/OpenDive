//! Keeps animations in step with the screen.
//!
//! Windows timers and timed waits fire about every 15.6 ms, or only every second time, so a picture
//! made for them stutters on any screen. The compositor knows when the next picture is due.

/// Waits until the screen takes the next picture. Returns false where that can't be known, so the
/// caller keeps its own time. Blocks for one refresh at most, so never call it on the input path.
#[cfg(windows)]
pub fn wait_for_screen() -> bool {
    use std::time::{Duration, Instant};
    let started = Instant::now();
    if unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }.is_err() {
        return false;
    }
    // Some virtual machines and remote sessions answer at once. That must not become a busy loop.
    if started.elapsed() < Duration::from_micros(300) {
        std::thread::sleep(Duration::from_millis(4));
    }
    true
}

#[cfg(not(windows))]
pub fn wait_for_screen() -> bool {
    false
}
