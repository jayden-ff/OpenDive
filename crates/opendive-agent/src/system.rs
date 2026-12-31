//! What the computer itself can do: sound, brightness, light or dark, the lock and timers.

use anyhow::{Result, anyhow, bail};
use serde_json::Value;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

type Notify = Box<dyn Fn(&str) + Send + Sync>;
static NOTIFY: OnceLock<Notify> = OnceLock::new();
/// Goes up when all running timers are cancelled.
static CANCELLED: AtomicU64 = AtomicU64::new(0);
static RUNNING: AtomicU64 = AtomicU64::new(0);

/// How a finished timer is shown. Without it a message box appears.
pub fn on_timer(notify: impl Fn(&str) + Send + Sync + 'static) {
    let _ = NOTIFY.set(Box::new(notify));
}

pub(crate) async fn run(args: &Value) -> Result<String> {
    let level = || args["level"].as_u64().map(|l| l.min(100) as u8).ok_or_else(|| anyhow!("'level' must be 0 to 100"));
    match args["action"].as_str().unwrap_or("") {
        "volume" => {
            let level = match args["change"].as_i64() {
                Some(by) => (i64::from(platform::sound()?.0) + by.clamp(-100, 100)).clamp(0, 100) as u8,
                None => level()?,
            };
            platform::volume(level)?;
            Ok(format!("Volume {level} %"))
        }
        "mute" => {
            let on = args["on"].as_bool().unwrap_or(true);
            platform::mute(on)?;
            Ok(if on { "Sound off" } else { "Sound on" }.into())
        }
        "brightness" => {
            let change = args["change"].as_i64();
            let level = if change.is_none() { Some(level()?) } else { None };
            let now = tokio::task::spawn_blocking(move || platform::brightness(level, change.unwrap_or(0).clamp(-100, 100))).await??;
            Ok(format!("Brightness {now} %"))
        }
        "theme" => {
            let dark = args["dark"].as_bool().ok_or_else(|| anyhow!("'dark' must be true or false"))?;
            platform::theme(dark)?;
            Ok(if dark { "Dark mode on" } else { "Dark mode off" }.into())
        }
        "battery" => match platform::battery() {
            Some((level, true)) => Ok(format!("{level} %, charging")),
            Some((level, false)) => Ok(format!("{level} %")),
            None => bail!("this computer has no battery"),
        },
        "lock" => platform::lock().map(|()| "Locked".into()),
        "recycle_bin" => platform::recycle_bin().map(|()| "Opened the recycle bin".into()),
        "timer" if args["cancel"].as_bool() == Some(true) => {
            CANCELLED.fetch_add(1, Ordering::SeqCst);
            Ok(match RUNNING.swap(0, Ordering::SeqCst) { 0 => "No timer was running".into(), n => format!("Stopped {n} timer(s)") })
        }
        "timer" => {
            let seconds = args["seconds"].as_u64().filter(|s| (1..=86_400).contains(s)).ok_or_else(|| anyhow!("'seconds' must be 1 to 86400"))?;
            timer(Duration::from_secs(seconds), args["label"].as_str().unwrap_or("").trim().to_string());
            Ok(format!("Timer: {}", spoken(seconds)))
        }
        other => bail!("unknown system action '{other}' (volume, mute, brightness, theme, lock, recycle_bin, battery, timer)"),
    }
}

/// The arguments that bring back what `args` is about to change.
pub(crate) fn earlier(args: &Value) -> Option<Value> {
    use serde_json::json;
    match args["action"].as_str()? {
        "volume" => platform::sound().ok().map(|(level, _)| json!({"action": "volume", "level": level})),
        "mute" => platform::sound().ok().map(|(_, muted)| json!({"action": "mute", "on": muted})),
        "theme" => platform::is_dark().map(|dark| json!({"action": "theme", "dark": dark})),
        "brightness" => args["change"].as_i64().map(|by| json!({"action": "brightness", "change": -by})),
        "timer" if args["cancel"] != true => Some(json!({"action": "timer", "cancel": true})),
        _ => None,
    }
}

fn spoken(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    [(h, "h"), (m, "min"), (s, "s")].iter().filter(|(n, _)| *n > 0).map(|(n, u)| format!("{n} {u}")).collect::<Vec<_>>().join(" ")
}

fn timer(length: Duration, label: String) {
    let generation = CANCELLED.load(Ordering::SeqCst);
    RUNNING.fetch_add(1, Ordering::SeqCst);
    let said = if label.is_empty() { format!("⏰ {}", spoken(length.as_secs())) } else { format!("⏰ {label}") };
    std::thread::spawn(move || {
        std::thread::sleep(length);
        if CANCELLED.load(Ordering::SeqCst) != generation {
            return;
        }
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        platform::ring();
        match NOTIFY.get() {
            Some(notify) => notify(&said),
            None => platform::message(&said),
        }
    });
}

#[cfg(windows)]
mod platform {
    use anyhow::{Context, Result, bail};
    use std::os::windows::process::CommandExt;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW};
    use windows::Win32::System::Shutdown::LockWorkStation;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, MB_ICONINFORMATION, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    use windows::core::{HSTRING, w};

    fn endpoint() -> Result<IAudioEndpointVolume> {
        unsafe {
            // Already set up on this thread is fine too.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let speaker = all.GetDefaultAudioEndpoint(eRender, eConsole).context("no speaker found")?;
            Ok(speaker.Activate(CLSCTX_ALL, None)?)
        }
    }

    pub fn volume(level: u8) -> Result<()> {
        let speaker = endpoint()?;
        unsafe {
            speaker.SetMasterVolumeLevelScalar(level as f32 / 100., std::ptr::null())?;
            speaker.SetMute(level == 0, std::ptr::null())?;
        }
        Ok(())
    }

    /// The volume in percent, and whether it is muted.
    pub fn sound() -> Result<(u8, bool)> {
        let speaker = endpoint()?;
        unsafe { Ok(((speaker.GetMasterVolumeLevelScalar()? * 100.).round() as u8, speaker.GetMute()?.as_bool())) }
    }

    /// In percent, and whether it is plugged in.
    pub fn battery() -> Option<(u8, bool)> {
        let mut now = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
        unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut now) }.ok()?;
        (now.BatteryLifePercent <= 100).then_some((now.BatteryLifePercent, now.ACLineStatus == 1))
    }

    pub fn is_dark() -> Option<bool> {
        let (mut light, mut size) = (0u32, 4u32);
        unsafe {
            RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD, None, Some(std::ptr::from_mut(&mut light).cast()), Some(&mut size)).ok().ok()?;
        }
        Some(light == 0)
    }

    pub fn mute(on: bool) -> Result<()> {
        unsafe { endpoint()?.SetMute(on, std::ptr::null())? };
        Ok(())
    }

    /// Only built-in displays can be dimmed this way.
    pub fn brightness(level: Option<u8>, change: i64) -> Result<u8> {
        let target = level.map_or(format!("[Math]::Max(5,[Math]::Min(100,$now+({change})))"), |l| l.to_string());
        let script = format!(
            "$ErrorActionPreference='Stop'; $now=(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness | Select-Object -First 1).CurrentBrightness; \
             $to={target}; Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods | \
             Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=[uint32]0; Brightness=[byte]$to}} | Out-Null; $to");
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(0x0800_0000) // no console window
            .output()?;
        let text = String::from_utf8_lossy(&out.stdout);
        match text.trim().parse() {
            Ok(now) if out.status.success() => Ok(now),
            _ => bail!("the brightness of this display cannot be changed"),
        }
    }

    pub fn theme(dark: bool) -> Result<()> {
        let light: u32 = (!dark).into();
        for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
            unsafe {
                RegSetKeyValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), &HSTRING::from(name),
                    REG_DWORD.0, Some(std::ptr::from_ref(&light).cast()), 4).ok()?;
            }
        }
        let what = HSTRING::from("ImmersiveColorSet");
        unsafe {
            SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 150, None);
        }
        Ok(())
    }

    pub fn lock() -> Result<()> {
        unsafe { LockWorkStation()? };
        Ok(())
    }

    pub fn recycle_bin() -> Result<()> {
        std::process::Command::new("explorer.exe").arg("shell:RecycleBinFolder").spawn()?;
        Ok(())
    }

    pub fn ring() {
        std::thread::spawn(|| for _ in 0..3 {
            unsafe { let _ = MessageBeep(MB_ICONINFORMATION); }
            std::thread::sleep(std::time::Duration::from_millis(900));
        });
    }

    pub fn message(text: &str) {
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("OpenDive"), MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND) };
    }
}

#[cfg(not(windows))]
mod platform {
    use anyhow::{Result, bail};

    fn missing<T>() -> Result<T> {
        bail!("this is only available on Windows so far")
    }
    pub fn volume(_: u8) -> Result<()> { missing() }
    pub fn mute(_: bool) -> Result<()> { missing() }
    pub fn sound() -> Result<(u8, bool)> { missing() }
    pub fn is_dark() -> Option<bool> { None }
    pub fn battery() -> Option<(u8, bool)> { None }
    pub fn brightness(_: Option<u8>, _: i64) -> Result<u8> { missing() }
    pub fn theme(_: bool) -> Result<()> { missing() }
    pub fn lock() -> Result<()> { missing() }
    pub fn recycle_bin() -> Result<()> { missing() }
    pub fn ring() {}
    pub fn message(text: &str) { println!("{text}"); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    #[tokio::test]
    async fn timers_ring_once_and_can_be_stopped() {
        static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
        on_timer(|t| HEARD.lock().unwrap().push(t.into()));
        run(&json!({"action": "timer", "seconds": 1, "label": "pizza"})).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1300)).await;
        assert_eq!(*HEARD.lock().unwrap(), ["⏰ pizza"]);
        assert_eq!(run(&json!({"action": "timer", "seconds": 1})).await.unwrap(), "Timer: 1 s");
        assert_eq!(run(&json!({"action": "timer", "cancel": true})).await.unwrap(), "Stopped 1 timer(s)");
        tokio::time::sleep(Duration::from_millis(1300)).await;
        assert_eq!(HEARD.lock().unwrap().len(), 1);
        assert!(run(&json!({"action": "timer", "seconds": 0})).await.is_err());
        assert!(run(&json!({"action": "format"})).await.is_err());
        assert_eq!(spoken(5400), "1 h 30 min");
    }
}
