//! Whether the foreground app is playing audio, without reading what it plays.
//!
//! A video keeps its window focused for hours while `GetLastInputInfo` reports
//! an untouched keyboard, so input alone reads a watched video as an empty
//! desk. The platform's own evidence is the render endpoint: Windows keeps one
//! audio session per stream, each with an owning process, a play state and a
//! peak level. This module asks three questions of that data and nothing else:
//!
//!   * is a session on the default render endpoint `Active` — a stream running;
//!   * does it belong to the foreground app — the same process, or the same
//!     executable, because browsers render audio in a child process;
//!   * is its peak above [`MEDIA_PEAK_FLOOR`] — the stream produces sound, so a
//!     muted tab does not claim activity.
//!
//! The audio content is never touched: no device loopback, no stream capture,
//! no window-title guesswork. A silent video is a known false negative, which
//! keeps the signal honest instead of guessed.

use windows::core::Interface;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateActive, AudioSessionStateInactive, IAudioSessionControl2,
    IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use super::windows_capture::{normalize_exe_path, process_image_path, ForegroundWindowSample};

/// Linear peak amplitude below which the endpoint is silent. Roughly -54 dBFS:
/// far under anything audible, far over the metering noise floor.
const MEDIA_PEAK_FLOOR: f32 = 0.002;

/// True when the foreground app itself is rendering audible audio.
///
/// `Err` means the platform could not answer — no render endpoint, COM refused,
/// the audio service restarting. The caller treats that as "no signal" and logs
/// it once: guessing here would attribute time nobody asked for.
pub(super) fn playing_for(sample: &ForegroundWindowSample) -> Result<bool, String> {
    let _apartment = Apartment::enter()?;
    unsafe { playing_for_sample(sample) }
}

unsafe fn playing_for_sample(sample: &ForegroundWindowSample) -> Result<bool, String> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|error| format!("MMDeviceEnumerator: {error}"))?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|error| format!("default render endpoint: {error}"))?;
    let manager: IAudioSessionManager2 = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|error| format!("IAudioSessionManager2: {error}"))?;
    let sessions = manager
        .GetSessionEnumerator()
        .map_err(|error| format!("session enumerator: {error}"))?;
    let count = sessions
        .GetCount()
        .map_err(|error| format!("session count: {error}"))?;

    for index in 0..count {
        let Ok(control) = sessions.GetSession(index) else {
            continue;
        };
        // `Inactive` sessions linger after playback stops, so the state is the
        // first filter and the cheap one.
        let state = control.GetState().unwrap_or(AudioSessionStateInactive);
        if state != AudioSessionStateActive {
            continue;
        }
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        let pid = control2.GetProcessId().unwrap_or(0);
        if pid == 0 || !same_app(pid, sample) {
            continue;
        }
        let Ok(meter) = control.cast::<IAudioMeterInformation>() else {
            continue;
        };
        let Ok(peak) = meter.GetPeakValue() else {
            continue;
        };
        if is_audible(peak) {
            return Ok(true);
        }
    }

    Ok(false)
}

/// A session belongs to the foreground app when it renders in its process or in
/// another process of the same executable.
fn same_app(session_pid: u32, sample: &ForegroundWindowSample) -> bool {
    if session_pid == sample.pid {
        return true;
    }
    process_image_path(session_pid)
        .is_ok_and(|path| normalize_exe_path(&path) == sample.normalized_exe_path)
}

/// A peak that is not a number cannot be heard either, so it stays silent:
/// comparison with `NaN` is false, which lands on the quiet side.
fn is_audible(peak: f32) -> bool {
    peak > MEDIA_PEAK_FLOOR
}

/// COM lifetime for one probe. A blocking thread that asked for another
/// apartment already holds a count, so this pairs with its own `CoUninitialize`.
struct Apartment;

impl Apartment {
    fn enter() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|error| format!("CoInitializeEx: {error}"))?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_or_muted_session_is_not_audible() {
        assert!(!is_audible(0.0));
        assert!(!is_audible(MEDIA_PEAK_FLOOR));
        assert!(!is_audible(MEDIA_PEAK_FLOOR / 2.0));
    }

    #[test]
    fn audible_render_passes_the_floor() {
        assert!(is_audible(MEDIA_PEAK_FLOOR * 2.0));
        assert!(is_audible(1.0));
    }

    #[test]
    fn an_unreadable_peak_stays_quiet() {
        assert!(!is_audible(f32::NAN));
    }
}
