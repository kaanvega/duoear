//! Default output device management (Windows only; a no-op elsewhere).
//!
//! While a session runs with `manage_default_device`, the sink is made the
//! default render endpoint for the Console and Multimedia roles (Communications
//! is left alone), and the previous defaults are put back on stop, but only for
//! roles where the default is still the sink (a choice the user made meanwhile
//! wins).
//!
//! Crash safety: the endpoint ids to restore are written to `default_device.txt`
//! in the settings directory BEFORE switching and the file is removed after
//! restoring. If the program died while switched, the next start finds the file
//! and, if the sink is still the default, restores to the recorded ids instead of
//! recording the sink itself.
//!
//! Windows has no public API for setting the default endpoint, so this uses the
//! well-known undocumented `IPolicyConfig` COM interface (CLSID
//! {870af99c-171d-4f9e-af0d-e63df40c2bc9}, IID {f8679f50-850a-41cf-9c72-430f290290c8}),
//! declared by hand as a raw vtable (see `imp`).

/// Endpoint ids to restore, per role.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Remembered {
    pub console: Option<String>,
    pub multimedia: Option<String>,
}

impl Remembered {
    pub fn is_empty(&self) -> bool {
        self.console.is_none() && self.multimedia.is_none()
    }

    pub fn parse(text: &str) -> Self {
        let mut r = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "console" => r.console = Some(value.into()),
                "multimedia" => r.multimedia = Some(value.into()),
                _ => {}
            }
        }
        r
    }

    pub fn to_text(&self) -> String {
        let mut s = String::new();
        if let Some(id) = &self.console {
            s += &format!("console={id}\n");
        }
        if let Some(id) = &self.multimedia {
            s += &format!("multimedia={id}\n");
        }
        s
    }
}

/// What to do for one role when engaging.
#[derive(Debug, Clone, PartialEq)]
pub struct RolePlan {
    /// Endpoint id to restore later (None: nothing to restore for this role).
    pub remember: Option<String>,
    /// Whether the sink must be set as the default for this role.
    pub switch: bool,
}

/// Decides how to treat one role at engage time.
///
/// `current` is the current default id, `sink` the sink's id and `saved` the id
/// left in the state file by an earlier run that did not get to restore.
pub fn plan_engage(current: Option<&str>, sink: &str, saved: Option<&str>) -> RolePlan {
    // A record that names the sink itself is useless (restoring to the sink).
    let saved = saved.filter(|s| *s != sink);
    match current {
        // Already switched: either by a crashed earlier run (keep its record, do
        // not overwrite it with the sink's own id) or by the user (nothing to restore).
        Some(c) if c == sink => RolePlan { remember: saved.map(Into::into), switch: false },
        // The user's default differs: the old record, if any, is stale.
        Some(c) => RolePlan { remember: Some(c.into()), switch: true },
        None => RolePlan { remember: None, switch: true },
    }
}

/// The id to set back for one role when restoring, or None to leave it alone.
pub fn plan_restore(current: Option<&str>, sink: &str, remembered: Option<&str>) -> Option<String> {
    match current {
        Some(c) if c == sink => remembered.map(Into::into),
        _ => None,
    }
}

#[cfg(windows)]
fn state_path() -> Option<std::path::PathBuf> {
    Some(crate::settings::data_dir()?.join("default_device.txt"))
}

#[cfg(windows)]
/// Writes the state file durably and atomically (it is what saves the user's sound after a crash).
fn write_state(r: &Remembered) -> Result<(), String> {
    use crate::{t, tf};
    use std::io::Write;
    let p = state_path().ok_or(t!("ayar klasörü bulunamadı", "settings folder not found"))?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| tf!("ayar klasörü açılamadı: {e}", "could not open the settings folder: {e}"))?;
    }
    let tmp = p.with_extension("txt.tmp");
    let res = (|| -> Result<(), String> {
        let mut f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.write_all(r.to_text().as_bytes()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        f.sync_all().map_err(|e| format!("{}: {e}", tmp.display()))?;
        drop(f);
        std::fs::rename(&tmp, &p).map_err(|e| format!("{}: {e}", p.display()))
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

#[cfg(windows)]
fn read_state() -> Remembered {
    state_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| Remembered::parse(&t))
        .unwrap_or_default()
}

#[cfg(windows)]
fn clear_state() {
    if let Some(p) = state_path() {
        let _ = std::fs::remove_file(p);
    }
}

/// One current default render endpoint, for display and verification.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultOutput {
    pub role: &'static str,
    pub id: String,
    pub name: String,
}

#[cfg(windows)]
pub use imp::{default_outputs, DefaultGuard, SUPPORTED};

#[cfg(not(windows))]
pub use stub::{default_outputs, DefaultGuard, SUPPORTED};

#[cfg(windows)]
mod imp {
    use crate::{t, tf};
    use super::*;
    use crate::wincom::{self, ComGuard};
    use std::ffi::c_void;
    use windows::core::{IUnknown, Interface, GUID, HRESULT, PCWSTR};
    use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, eRender, ERole};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    pub const SUPPORTED: bool = true;

    const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    /// IPolicyConfig vtable (Windows 7 and later layout). Only SetDefaultEndpoint
    /// is called; every other slot is a placeholder that keeps the offsets right.
    /// Order: IUnknown (3), GetMixFormat, GetDeviceFormat, ResetDeviceFormat,
    /// SetDeviceFormat, GetProcessingPeriod, SetProcessingPeriod, GetShareMode,
    /// SetShareMode, GetPropertyValue, SetPropertyValue (10), SetDefaultEndpoint,
    /// SetEndpointVisibility.
    #[repr(C)]
    struct PolicyConfigVtbl {
        iunknown: [*const c_void; 3],
        before_set_default: [*const c_void; 10],
        set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
        set_endpoint_visibility: *const c_void,
    }

    fn set_default_endpoint(id: &str, role: ERole) -> Result<(), String> {
        // SAFETY: the object is created and queried for the documented-by-usage
        // IID, the vtable layout above matches the public reverse-engineered
        // headers, and the wide string outlives the call.
        unsafe {
            let unk: IUnknown = CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
                .map_err(|e| tf!("IPolicyConfig oluşturulamadı: {e}", "could not create IPolicyConfig: {e}"))?;
            let mut raw: *mut c_void = std::ptr::null_mut();
            unk.query(&IID_IPOLICY_CONFIG, &mut raw)
                .ok()
                .map_err(|e| tf!("IPolicyConfig arayüzü alınamadı: {e}", "could not get the IPolicyConfig interface: {e}"))?;
            if raw.is_null() {
                return Err(t!("IPolicyConfig arayüzü boş döndü", "the IPolicyConfig interface came back empty").into());
            }
            // Takes ownership of the reference QueryInterface added; released on drop.
            let policy = IUnknown::from_raw(raw);
            let this = policy.as_raw();
            let vtbl = *(this as *const *const PolicyConfigVtbl);
            let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
            ((*vtbl).set_default_endpoint)(this, PCWSTR(wide.as_ptr()), role)
                .ok()
                .map_err(|e| tf!("varsayılan cihaz ayarlanamadı: {e}", "could not set the default device: {e}"))
        }
    }

    /// Id of the current default render endpoint for `role`, None if there is none.
    fn default_id(role: ERole) -> Option<String> {
        let en = wincom::enumerator().ok()?;
        // SAFETY: plain MMDevice call.
        let dev = unsafe { en.GetDefaultAudioEndpoint(eRender, role) }.ok()?;
        wincom::device_id(&dev).ok()
    }

    pub fn default_outputs() -> Vec<DefaultOutput> {
        let _com = ComGuard::new();
        let mut out = Vec::new();
        for (label, role) in [("Console", eConsole), ("Multimedia", eMultimedia), ("Communications", eCommunications)] {
            let Ok(en) = wincom::enumerator() else { return out };
            // SAFETY: plain MMDevice call.
            let Ok(dev) = (unsafe { en.GetDefaultAudioEndpoint(eRender, role) }) else { continue };
            if let (Ok(id), Ok(name)) = (wincom::device_id(&dev), wincom::friendly_name(&dev)) {
                out.push(DefaultOutput { role: label, id, name });
            }
        }
        out
    }

    /// Holds the "sink is the default" state and undoes it on `restore` / drop.
    #[derive(Debug)]
    pub struct DefaultGuard {
        sink_name: String,
        sink_id: String,
        remembered: Remembered,
    }

    impl DefaultGuard {
        /// Makes `sink_name` (an exact friendly name) the default output.
        /// COM is initialised for the calling thread for the duration of the call.
        pub fn engage(sink_name: &str) -> Result<Self, String> {
            let _com = ComGuard::new();
            let dev = wincom::find_render_device(sink_name)?
                .ok_or_else(|| tf!("yutak cihaz bulunamadı: {sink_name}", "sound source not found: {sink_name}"))?;
            let sink_id = wincom::device_id(&dev)?;

            // A record is only trusted for a device that still exists.
            let mut saved = read_state();
            for slot in [&mut saved.console, &mut saved.multimedia] {
                if let Some(id) = slot.as_deref() {
                    if !wincom::render_id_exists(id).unwrap_or(false) {
                        *slot = None;
                    }
                }
            }

            let cur_console = default_id(eConsole);
            let cur_multi = default_id(eMultimedia);
            let console = plan_engage(cur_console.as_deref(), &sink_id, saved.console.as_deref());
            let multi = plan_engage(cur_multi.as_deref(), &sink_id, saved.multimedia.as_deref());
            let remembered = Remembered { console: console.remember.clone(), multimedia: multi.remember.clone() };

            if !console.switch && !multi.switch {
                if remembered.is_empty() {
                    clear_state();
                }
                return Ok(Self { sink_name: sink_name.into(), sink_id, remembered });
            }

            // Persist before switching (and before constructing the guard, so a
            // write failure cannot run Drop and wipe an existing crash record).
            if remembered.is_empty() {
                clear_state();
            } else {
                write_state(&remembered)?;
            }
            let mut guard = Self { sink_name: sink_name.into(), sink_id: sink_id.clone(), remembered };
            let mut result = Ok(());
            if console.switch {
                result = set_default_endpoint(&sink_id, eConsole);
            }
            if result.is_ok() && multi.switch {
                result = set_default_endpoint(&sink_id, eMultimedia);
            }
            if let Err(e) = result {
                let _ = guard.restore();
                return Err(e);
            }
            Ok(guard)
        }

        pub fn sink_name(&self) -> &str {
            &self.sink_name
        }

        /// Puts the remembered defaults back (per role, only where the sink is
        /// still the default) and clears the crash record once every role is
        /// restored. Safe to call twice.
        pub fn restore(&mut self) -> Result<(), String> {
            let _com = ComGuard::new();
            let mut first_err = None;
            let mut remaining = Remembered::default();
            for (role, remembered, keep_slot) in [
                (eConsole, self.remembered.console.take(), &mut remaining.console),
                (eMultimedia, self.remembered.multimedia.take(), &mut remaining.multimedia),
            ] {
                let current = default_id(role);
                if let Some(id) = plan_restore(current.as_deref(), &self.sink_id, remembered.as_deref()) {
                    if let Err(e) = set_default_endpoint(&id, role) {
                        *keep_slot = Some(id);
                        first_err.get_or_insert(e);
                    }
                }
            }
            if remaining.is_empty() {
                clear_state();
            } else {
                let _ = write_state(&remaining);
            }
            first_err.map_or(Ok(()), Err)
        }
    }

    impl Drop for DefaultGuard {
        fn drop(&mut self) {
            let _ = self.restore();
        }
    }
}

#[cfg(not(windows))]
mod stub {
    use super::DefaultOutput;

    pub const SUPPORTED: bool = false;

    pub fn default_outputs() -> Vec<DefaultOutput> {
        Vec::new()
    }

    /// No-op on platforms where the user switches the output by hand.
    #[derive(Debug)]
    pub struct DefaultGuard {
        sink_name: String,
    }

    impl DefaultGuard {
        pub fn engage(sink_name: &str) -> Result<Self, String> {
            Ok(Self { sink_name: sink_name.into() })
        }

        pub fn sink_name(&self) -> &str {
            &self.sink_name
        }

        pub fn restore(&mut self) -> Result<(), String> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SINK: &str = "{sink}";

    #[test]
    fn fresh_start_remembers_current_default_and_switches() {
        let p = plan_engage(Some("{ears}"), SINK, None);
        assert_eq!(p, RolePlan { remember: Some("{ears}".into()), switch: true });
    }

    #[test]
    fn crashed_run_record_is_kept_when_sink_is_still_default() {
        // The sink already is the default and a record exists: do not overwrite
        // the record with the sink's own id.
        let p = plan_engage(Some(SINK), SINK, Some("{ears}"));
        assert_eq!(p, RolePlan { remember: Some("{ears}".into()), switch: false });
    }

    #[test]
    fn stale_record_is_replaced_when_user_changed_default_after_a_crash() {
        let p = plan_engage(Some("{speakers}"), SINK, Some("{ears}"));
        assert_eq!(p, RolePlan { remember: Some("{speakers}".into()), switch: true });
    }

    #[test]
    fn sink_default_without_record_has_nothing_to_restore() {
        let p = plan_engage(Some(SINK), SINK, None);
        assert_eq!(p, RolePlan { remember: None, switch: false });
    }

    #[test]
    fn record_naming_the_sink_is_ignored() {
        let p = plan_engage(Some(SINK), SINK, Some(SINK));
        assert_eq!(p, RolePlan { remember: None, switch: false });
    }

    #[test]
    fn no_current_default_still_switches() {
        let p = plan_engage(None, SINK, None);
        assert_eq!(p, RolePlan { remember: None, switch: true });
    }

    #[test]
    fn restore_only_when_sink_is_still_default() {
        assert_eq!(plan_restore(Some(SINK), SINK, Some("{ears}")), Some("{ears}".into()));
        // The user changed the default meanwhile: leave their choice alone.
        assert_eq!(plan_restore(Some("{speakers}"), SINK, Some("{ears}")), None);
        assert_eq!(plan_restore(None, SINK, Some("{ears}")), None);
        assert_eq!(plan_restore(Some(SINK), SINK, None), None);
    }

    #[test]
    fn state_file_round_trips_and_ignores_garbage() {
        let r = Remembered { console: Some("{0.0.0.00000000}.{abc}".into()), multimedia: Some("{x}".into()) };
        assert_eq!(Remembered::parse(&r.to_text()), r);
        let g = Remembered::parse("junk\nconsole=\nmultimedia= {m} \nother=1\n");
        assert_eq!(g, Remembered { console: None, multimedia: Some("{m}".into()) });
        assert!(Remembered::parse("").is_empty());
    }
}
