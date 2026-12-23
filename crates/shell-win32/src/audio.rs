//! Core Audio render-endpoint controller.
//!
//! COM notification callbacks only `PostMessageW(WM_APP_AUDIO_CHANGED)` to the hidden
//! Win32 message window; all endpoint access happens on the backend thread.

use core::ffi::c_void;
use shell_state::{AudioState, DiagnosticEvent, ErrorCode};
use smol_str::SmolStr;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows_core::{PCWSTR, implement};

/// Custom window message posted by audio callbacks to wake the backend thread.
pub const WM_APP_AUDIO_CHANGED: u32 = WM_APP + 1;
/// `wparam` for endpoint volume / mute updates.
pub const AUDIO_EVENT_VOLUME_CHANGED: usize = 1;
/// `wparam` for default device / device state changes.
pub const AUDIO_EVENT_DEVICE_CHANGED: usize = 2;

fn post_audio_event(notify_hwnd: usize, event: usize) {
    if notify_hwnd == 0 {
        return;
    }
    let hwnd = HWND(notify_hwnd as *mut c_void);
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_APP_AUDIO_CHANGED, WPARAM(event), LPARAM(0));
    }
}

/// `IMMNotificationClient` implementation that only forwards a message id.
#[implement(IMMNotificationClient)]
struct AudioNotificationClient {
    notify_hwnd: usize,
}

impl IMMNotificationClient_Impl for AudioNotificationClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _dwnewstate: DEVICE_STATE,
    ) -> windows_core::Result<()> {
        post_audio_event(self.notify_hwnd, AUDIO_EVENT_DEVICE_CHANGED);
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows_core::Result<()> {
        post_audio_event(self.notify_hwnd, AUDIO_EVENT_DEVICE_CHANGED);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows_core::Result<()> {
        post_audio_event(self.notify_hwnd, AUDIO_EVENT_DEVICE_CHANGED);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        _flow: EDataFlow,
        _role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> windows_core::Result<()> {
        post_audio_event(self.notify_hwnd, AUDIO_EVENT_DEVICE_CHANGED);
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _key: &windows::Win32::Foundation::PROPERTYKEY,
    ) -> windows_core::Result<()> {
        Ok(())
    }
}

/// `IAudioEndpointVolumeCallback` implementation that only forwards a message id.
#[implement(IAudioEndpointVolumeCallback)]
struct AudioVolumeCallback {
    notify_hwnd: usize,
}

impl IAudioEndpointVolumeCallback_Impl for AudioVolumeCallback_Impl {
    fn OnNotify(&self, _pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows_core::Result<()> {
        post_audio_event(self.notify_hwnd, AUDIO_EVENT_VOLUME_CHANGED);
        Ok(())
    }
}

/// Owns the default render endpoint and its notification registrations.
pub struct AudioController {
    notify_hwnd: usize,
    enumerator: Option<IMMDeviceEnumerator>,
    notification_client: Option<IMMNotificationClient>,
    endpoint: Option<IAudioEndpointVolume>,
    callback: Option<IAudioEndpointVolumeCallback>,
    state: AudioState,
}

impl AudioController {
    /// Creates the controller, registers the device notification client, and binds the
    /// current default render endpoint.
    ///
    /// The caller must have initialized COM on the calling thread (STA or MTA).
    pub fn new(notify_hwnd: isize) -> (Self, Vec<DiagnosticEvent>) {
        let mut controller = Self {
            notify_hwnd: notify_hwnd as usize,
            enumerator: None,
            notification_client: None,
            endpoint: None,
            callback: None,
            state: AudioState::default(),
        };
        let mut diagnostics = Vec::new();

        let enumerator: IMMDeviceEnumerator =
            match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
                Ok(enumerator) => enumerator,
                Err(error) => {
                    diagnostics.push(DiagnosticEvent::now(
                        ErrorCode::EWin32ComInit,
                        format!("CoCreateInstance(MMDeviceEnumerator) failed: {error}"),
                        "audio",
                    ));
                    return (controller, diagnostics);
                }
            };

        let client: IMMNotificationClient = AudioNotificationClient {
            notify_hwnd: controller.notify_hwnd,
        }
        .into();
        if let Err(error) = unsafe { enumerator.RegisterEndpointNotificationCallback(&client) } {
            diagnostics.push(DiagnosticEvent::now(
                ErrorCode::EWin32AudioEndpoint,
                format!("RegisterEndpointNotificationCallback failed: {error}"),
                "audio",
            ));
        }
        controller.enumerator = Some(enumerator);
        controller.notification_client = Some(client);

        if let Err(reason) = controller.bind_default_endpoint() {
            diagnostics.push(DiagnosticEvent::now(
                ErrorCode::EWin32AudioEndpoint,
                reason,
                "audio",
            ));
        }
        (controller, diagnostics)
    }

    /// Latest cached endpoint state.
    pub fn state(&self) -> AudioState {
        self.state.clone()
    }

    /// Re-binds the default render endpoint after a device notification.
    pub fn refresh_device(&mut self) -> Vec<DiagnosticEvent> {
        match self.bind_default_endpoint() {
            Ok(()) => Vec::new(),
            Err(reason) => vec![DiagnosticEvent::now(
                ErrorCode::EWin32AudioEndpoint,
                reason,
                "audio",
            )],
        }
    }

    /// Refreshes volume and mute state in place on the existing endpoint without tearing
    /// down callbacks or recreating COM interfaces.
    ///
    /// Falls back to a full [`Self::refresh_device`] rebind only when a COM call fails (for
    /// example `AUDCLNT_E_DEVICE_INVALIDATED` after an endpoint is unplugged).
    pub fn refresh_volume(&mut self) -> Vec<DiagnosticEvent> {
        let readings = self
            .endpoint
            .as_ref()
            .map(|endpoint| unsafe { (endpoint.GetMasterVolumeLevelScalar(), endpoint.GetMute()) });
        let Some((volume_result, mute_result)) = readings else {
            return self.refresh_device();
        };
        let (Ok(volume), Ok(muted)) = (volume_result, mute_result) else {
            return self.refresh_device();
        };
        self.state.volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.state.muted = muted.as_bool();
        self.state.available = true;
        Vec::new()
    }

    fn endpoint_error(&self, action: &str) -> DiagnosticEvent {
        DiagnosticEvent::now(
            ErrorCode::EWin32AudioEndpoint,
            format!("Cannot {action}: no active audio render endpoint"),
            "audio",
        )
    }

    /// Sets the master volume (clamped to `0.0..=1.0`).
    pub fn set_volume(&mut self, volume: f32) -> Result<(), DiagnosticEvent> {
        if !volume.is_finite() {
            return Err(DiagnosticEvent::now(
                ErrorCode::EWin32AudioEndpoint,
                "Ignored non-finite volume command",
                "audio",
            ));
        }
        let clamped = volume.clamp(0.0, 1.0);
        let Some(endpoint) = self.endpoint.as_ref() else {
            return Err(self.endpoint_error("set volume"));
        };
        unsafe { endpoint.SetMasterVolumeLevelScalar(clamped, core::ptr::null()) }.map_err(
            |error| {
                DiagnosticEvent::now(
                    ErrorCode::EWin32AudioEndpoint,
                    format!("SetMasterVolumeLevelScalar failed: {error}"),
                    "audio",
                )
            },
        )?;
        self.state.volume = clamped;
        Ok(())
    }

    /// Adjusts the master volume by a relative delta.
    pub fn adjust_volume(&mut self, delta: f32) -> Result<(), DiagnosticEvent> {
        if !delta.is_finite() {
            return Err(DiagnosticEvent::now(
                ErrorCode::EWin32AudioEndpoint,
                "Ignored non-finite volume delta",
                "audio",
            ));
        }
        let target = (self.state.volume + delta).clamp(0.0, 1.0);
        self.set_volume(target)
    }

    /// Toggles master mute.
    pub fn toggle_mute(&mut self) -> Result<(), DiagnosticEvent> {
        let Some(endpoint) = self.endpoint.as_ref() else {
            return Err(self.endpoint_error("toggle mute"));
        };
        let target = !self.state.muted;
        unsafe { endpoint.SetMute(target, core::ptr::null()) }.map_err(|error| {
            DiagnosticEvent::now(
                ErrorCode::EWin32AudioEndpoint,
                format!("SetMute failed: {error}"),
                "audio",
            )
        })?;
        self.state.muted = target;
        Ok(())
    }

    fn release_endpoint(&mut self) {
        if let (Some(endpoint), Some(callback)) = (self.endpoint.take(), self.callback.take()) {
            unsafe {
                let _ = endpoint.UnregisterControlChangeNotify(&callback);
            }
        }
    }

    fn bind_default_endpoint(&mut self) -> Result<(), String> {
        self.release_endpoint();

        let Some(enumerator) = self.enumerator.as_ref() else {
            self.state = AudioState::default();
            return Err("audio endpoint enumerator is unavailable".to_string());
        };
        let device = match unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) } {
            Ok(device) => device,
            Err(error) => {
                self.state = AudioState::default();
                return Err(format!("no active render audio endpoint: {error}"));
            }
        };
        let endpoint: IAudioEndpointVolume = match unsafe { device.Activate(CLSCTX_ALL, None) } {
            Ok(endpoint) => endpoint,
            Err(error) => {
                self.state = AudioState::default();
                return Err(format!("failed to activate endpoint volume: {error}"));
            }
        };
        let callback: IAudioEndpointVolumeCallback = AudioVolumeCallback {
            notify_hwnd: self.notify_hwnd,
        }
        .into();
        if let Err(error) = unsafe { endpoint.RegisterControlChangeNotify(&callback) } {
            tracing::warn!(
                code = %ErrorCode::EWin32AudioEndpoint,
                "RegisterControlChangeNotify failed: {error}"
            );
        }

        let volume = unsafe { endpoint.GetMasterVolumeLevelScalar() }
            .map(|value| {
                if value.is_finite() {
                    value.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0);
        let muted = unsafe { endpoint.GetMute() }
            .map(|value| value.as_bool())
            .unwrap_or(false);

        self.endpoint = Some(endpoint);
        self.callback = Some(callback);
        self.state = AudioState {
            available: true,
            volume,
            muted,
            endpoint_name: SmolStr::new_static("Default Output"),
        };
        Ok(())
    }
}

impl Drop for AudioController {
    fn drop(&mut self) {
        self.release_endpoint();
        if let (Some(enumerator), Some(client)) =
            (self.enumerator.take(), self.notification_client.take())
        {
            unsafe {
                let _ = enumerator.UnregisterEndpointNotificationCallback(&client);
            }
        }
    }
}
