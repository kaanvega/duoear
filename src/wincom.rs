//! Windows-only COM helpers shared by the default-device and endpoint-volume
//! code. Everything here is a thin wrapper over MMDevice API calls.

use crate::{t, tf};
use windows::core::PWSTR;
use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Media::Audio::{
    eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Variant::VT_LPWSTR;

/// Keeps COM initialised on the current thread for as long as it lives.
///
/// Single-threaded apartment is requested because that is what cpal does on its
/// own threads (it lazily calls `CoInitializeEx(COINIT_APARTMENTTHREADED)` the
/// first time it touches a device). Initialising with the same mode first makes
/// cpal's later call a harmless nested init (S_FALSE). If the thread was already
/// put into another apartment mode by someone else (RPC_E_CHANGED_MODE) COM is
/// still usable through marshalling, and we must not call `CoUninitialize`.
pub struct ComGuard {
    owned: bool,
}

impl ComGuard {
    pub fn new() -> Self {
        // SAFETY: plain COM initialisation; balanced by Drop when it succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self { owned: hr.is_ok() && hr != RPC_E_CHANGED_MODE }
    }
}

impl Default for ComGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: pairs with the successful CoInitializeEx in `new`.
            unsafe { CoUninitialize() };
        }
    }
}

pub fn enumerator() -> Result<IMMDeviceEnumerator, String> {
    // SAFETY: standard COM activation of the system device enumerator.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|e| tf!("MMDeviceEnumerator açılamadı: {e}", "could not open MMDeviceEnumerator: {e}"))
}

pub fn device_id(dev: &IMMDevice) -> Result<String, String> {
    // SAFETY: GetId returns a CoTaskMem string we own and must free.
    unsafe {
        let id: PWSTR = dev.GetId().map_err(|e| tf!("uç nokta kimliği okunamadı: {e}", "could not read the endpoint id: {e}"))?;
        let s = id.to_string().map_err(|e| tf!("uç nokta kimliği geçersiz: {e}", "invalid endpoint id: {e}"));
        CoTaskMemFree(Some(id.0 as *const _));
        s
    }
}

/// The endpoint's friendly name, the same string cpal reports as the device name.
pub fn friendly_name(dev: &IMMDevice) -> Result<String, String> {
    // SAFETY: mirrors cpal's own implementation of Device::name.
    unsafe {
        let store = dev
            .OpenPropertyStore(STGM_READ)
            .map_err(|e| tf!("özellik deposu açılamadı: {e}", "could not open the property store: {e}"))?;
        let mut value = store
            .GetValue(&DEVPKEY_Device_FriendlyName as *const _ as *const _)
            .map_err(|e| tf!("cihaz adı okunamadı: {e}", "could not read the device name: {e}"))?;
        let raw = &value.as_raw().Anonymous.Anonymous;
        if raw.vt != VT_LPWSTR.0 {
            let _ = PropVariantClear(&mut value);
            return Err(t!("cihaz adı beklenmeyen türde", "the device name has an unexpected type").into());
        }
        let ptr = *(&raw.Anonymous as *const _ as *const *const u16);
        if ptr.is_null() {
            let _ = PropVariantClear(&mut value);
            return Err(t!("cihaz adı boş işaretçi", "the device name is a null pointer").into());
        }
        let mut len = 0;
        while *ptr.offset(len) != 0 {
            len += 1;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len as usize));
        let _ = PropVariantClear(&mut value);
        Ok(name)
    }
}

/// Finds an active render endpoint by its exact friendly name.
pub fn find_render_device(name: &str) -> Result<Option<IMMDevice>, String> {
    let en = enumerator()?;
    // SAFETY: enumeration of active render endpoints.
    unsafe {
        let coll = en
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| tf!("cihazlar listelenemedi: {e}", "could not list the devices: {e}"))?;
        let count = coll.GetCount().map_err(|e| tf!("cihaz sayısı okunamadı: {e}", "could not count the devices: {e}"))?;
        for i in 0..count {
            let Ok(dev) = coll.Item(i) else { continue };
            if friendly_name(&dev).is_ok_and(|n| n == name) {
                return Ok(Some(dev));
            }
        }
    }
    Ok(None)
}

/// True when an active render endpoint with this id exists.
pub fn render_id_exists(id: &str) -> Result<bool, String> {
    let en = enumerator()?;
    // SAFETY: enumeration of active render endpoints.
    unsafe {
        let coll = en
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .map_err(|e| tf!("cihazlar listelenemedi: {e}", "could not list the devices: {e}"))?;
        let count = coll.GetCount().map_err(|e| tf!("cihaz sayısı okunamadı: {e}", "could not count the devices: {e}"))?;
        for i in 0..count {
            let Ok(dev) = coll.Item(i) else { continue };
            if device_id(&dev).is_ok_and(|d| d == id) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
