//! Windows-only access to a render endpoint's master volume and mute
//! (IAudioEndpointVolume). Must be used on a COM-initialised thread.

use crate::tf;
use crate::wincom;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::System::Com::CLSCTX_ALL;

pub struct EndpointVolume {
    vol: IAudioEndpointVolume,
}

/// One reading of the endpoint's master controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeReading {
    /// Master volume level in dB (0 dB = full scale, negative = quieter).
    pub db: f32,
    /// Master volume scalar, 0.0 to 1.0 (the slider position).
    pub scalar: f32,
    pub muted: bool,
}

impl EndpointVolume {
    /// Opens the endpoint with this exact friendly name.
    pub fn open(name: &str) -> Result<Self, String> {
        let dev = wincom::find_render_device(name)?
            .ok_or_else(|| tf!("cihaz bulunamadı: {name}", "device not found: {name}"))?;
        // SAFETY: activating a documented interface on an MMDevice.
        let vol = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
            .map_err(|e| tf!("uç nokta ses denetimi açılamadı: {e}", "could not open the endpoint volume: {e}"))?;
        Ok(Self { vol })
    }

    pub fn read(&self) -> Result<VolumeReading, String> {
        // SAFETY: simple getters on a live interface.
        unsafe {
            Ok(VolumeReading {
                db: self.vol.GetMasterVolumeLevel().map_err(|e| e.to_string())?,
                scalar: self.vol.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?,
                muted: self.vol.GetMute().map_err(|e| e.to_string())?.as_bool(),
            })
        }
    }

    pub fn muted(&self) -> Result<bool, String> {
        // SAFETY: simple getter on a live interface.
        unsafe { self.vol.GetMute() }.map(|m| m.as_bool()).map_err(|e| e.to_string())
    }

    /// (min dB, max dB, step dB) of the master level.
    pub fn range_db(&self) -> Result<(f32, f32, f32), String> {
        let (mut min, mut max, mut step) = (0.0, 0.0, 0.0);
        // SAFETY: out-pointers are valid for the call.
        unsafe { self.vol.GetVolumeRange(&mut min, &mut max, &mut step) }.map_err(|e| e.to_string())?;
        Ok((min, max, step))
    }

    pub fn set_scalar(&self, scalar: f32) -> Result<(), String> {
        // SAFETY: null event context is allowed.
        unsafe { self.vol.SetMasterVolumeLevelScalar(scalar.clamp(0.0, 1.0), std::ptr::null()) }
            .map_err(|e| e.to_string())
    }

    pub fn set_mute(&self, muted: bool) -> Result<(), String> {
        // SAFETY: null event context is allowed.
        unsafe { self.vol.SetMute(muted, std::ptr::null()) }.map_err(|e| e.to_string())
    }
}
