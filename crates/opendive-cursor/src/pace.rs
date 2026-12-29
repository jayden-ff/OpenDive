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

/// Counts the pictures of one surface while it moves. OPENDIVE_FRAMES=1 prints the result each second.
pub struct Meter {
    name: &'static str,
    on: bool,
    since: Option<std::time::Instant>,
    last: Option<std::time::Instant>,
    gaps: Vec<f32>,
}

impl Meter {
    pub fn new(name: &'static str) -> Self {
        Self { name, on: std::env::var_os("OPENDIVE_FRAMES").is_some(), since: None, last: None, gaps: Vec::new() }
    }

    /// A picture was shown.
    pub fn count(&mut self) {
        if !self.on { return; }
        let now = std::time::Instant::now();
        let since = *self.since.get_or_insert(now);
        if let Some(last) = self.last.replace(now) { self.gaps.push((now - last).as_secs_f32() * 1000.); }
        if (now - since).as_secs_f32() >= 1. {
            self.gaps.sort_by(f32::total_cmp);
            let late = self.gaps.iter().filter(|g| **g > 25.).count();
            eprintln!("frames {}: {:.0}/s, middle {:.1} ms, longest {:.1} ms, {late} late", self.name,
                self.gaps.len() as f32 / (now - since).as_secs_f32(), self.gaps[self.gaps.len() / 2], self.gaps[self.gaps.len() - 1]);
            self.since = Some(now);
            self.gaps.clear();
        }
    }

    /// Nothing moves, so the pause until the next picture doesn't count.
    pub fn rest(&mut self) {
        (self.since, self.last) = (None, None);
        self.gaps.clear();
    }
}
