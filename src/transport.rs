//! How an output is attached: wired, classic Bluetooth (A2DP), the hands-free
//! telephone profile or Bluetooth LE Audio. It matters because a paired device
//! that supports both is EITHER classic OR LE Audio at any time (never both),
//! the two have very different latency, and only for classic Bluetooth does the
//! session need to ask the Bluetooth API whether the link is up (see
//! `bluetooth`); for LE Audio, Windows itself marks the endpoint unavailable.
//!
//! The decision is a pure function ([`classify`]) over facts read from Windows.
//! Other platforms know nothing and report an empty list.

use crate::t;
use std::fmt;
use std::time::{Duration, Instant};

/// How long one answer is reused while the set of outputs stays the same.
const REQUERY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Wired,
    /// Classic Bluetooth music profile (A2DP).
    Classic,
    /// The Bluetooth telephone profile.
    HandsFree,
    LeAudio,
    /// Bluetooth, but the kind is unknown.
    Bluetooth,
}

impl fmt::Display for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Transport::Wired => t!("Kablolu", "Wired"),
            Transport::Classic => t!("Bluetooth (klasik)", "Bluetooth (classic)"),
            Transport::HandsFree => t!("Bluetooth (eller serbest)", "Bluetooth (hands-free)"),
            Transport::LeAudio => "Bluetooth LE Audio",
            Transport::Bluetooth => "Bluetooth",
        })
    }
}

/// One Bluetooth device node (instance id starting with `BTH`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevNode {
    pub instance_id: String,
    /// Container id as a number: all nodes of one physical device share it.
    pub container: u128,
    /// The node is there right now (not just remembered).
    pub present: bool,
}

/// What is known about one render endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EndpointFacts {
    /// The bus that enumerated the endpoint (`USB`, `BTHENUM`, ...).
    pub enumerator: String,
    pub container: Option<u128>,
    /// Bluetooth device nodes of the machine; only needed when the enumerator
    /// does not decide (see [`decided_by_enumerator`]).
    pub nodes: Vec<DevNode>,
}

/// Whether the classic Bluetooth link state says anything about an output with
/// this transport. Not for LE Audio: a dual-mode device can show its classic
/// link as down while it streams over LE, and Windows drops a lost LE endpoint
/// itself. When the kind is unknown it could be LE, and silencing a working
/// output is worse than missing a lost link. An unanswered lookup (`None`)
/// leaves the check on, as on every version before transports were known.
pub fn uses_classic_link(transport: Option<Transport>) -> bool {
    !matches!(transport, Some(Transport::LeAudio | Transport::Bluetooth))
}

/// The container id Windows uses for everything built into the computer,
/// {00000000-0000-0000-FFFF-FFFFFFFFFFFF}.
const THIS_MACHINE: u128 = 0xFFFF_FFFF_FFFF_FFFF;
/// Device node of the classic music sink service (A2DP, UUID 0x110B), lowercase.
const A2DP_NODE: &str = "bthenum\\{0000110b-";

/// The transport, when the enumerator alone settles it. The enumerator of an LE
/// Audio endpoint is not documented; the `BTHLE` prefix is only the obvious
/// case, anything else goes through the container.
pub fn decided_by_enumerator(enumerator: &str) -> Option<Transport> {
    let e = enumerator.to_ascii_uppercase();
    match e.as_str() {
        "BTHENUM" => Some(Transport::Classic),
        "BTHHFENUM" => Some(Transport::HandsFree),
        _ if e.starts_with("BTHLE") => Some(Transport::LeAudio),
        _ => None,
    }
}

/// Classifies one endpoint. Vendor sideband drivers expose Bluetooth audio under
/// their own enumerator, so otherwise the Bluetooth device nodes that share the
/// endpoint's container decide.
pub fn classify(facts: &EndpointFacts) -> Transport {
    if let Some(t) = decided_by_enumerator(&facts.enumerator) {
        return t;
    }
    let Some(container) = facts.container.filter(|c| *c != 0 && *c != THIS_MACHINE) else {
        return Transport::Wired;
    };
    let ids: Vec<(String, bool)> = facts
        .nodes
        .iter()
        .filter(|n| n.container == container)
        .map(|n| (n.instance_id.to_ascii_lowercase(), n.present))
        .collect();
    if ids.is_empty() {
        return Transport::Wired;
    }
    let a2dp = ids.iter().any(|(id, present)| *present && id.starts_with(A2DP_NODE));
    let le = ids.iter().any(|(id, _)| id.starts_with("bthle"));
    match (a2dp, le) {
        (true, false) => Transport::Classic,
        (false, true) => Transport::LeAudio,
        // Both on one device: nothing says which of the two is in use.
        _ => Transport::Bluetooth,
    }
}

/// The transport of every active render endpoint, keyed by its friendly name
/// (the string cpal reports). Endpoints that cannot be read are left out, and
/// any failure as a whole gives an empty list, as does every platform other
/// than Windows.
pub fn render_transports() -> Vec<(String, Transport)> {
    #[cfg(windows)]
    {
        imp::render_transports()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Looks a name up in the answer of [`render_transports`].
pub fn transport_of(list: &[(String, Transport)], name: &str) -> Option<Transport> {
    list.iter().find(|(n, _)| n == name).map(|(_, t)| *t)
}

/// Remembers the last answer, so the audio thread only asks Windows again when
/// the set of output names changed or the answer is a few seconds old.
#[derive(Default)]
pub struct TransportCache {
    names: Vec<String>,
    asked: Option<Instant>,
    list: Vec<(String, Transport)>,
}

impl TransportCache {
    pub fn refresh(
        &mut self,
        mut names: Vec<String>,
        now: Instant,
        query: impl FnOnce() -> Vec<(String, Transport)>,
    ) -> &[(String, Transport)] {
        names.sort();
        let fresh = self.asked.is_some_and(|at| now.saturating_duration_since(at) < REQUERY);
        if !fresh || names != self.names {
            self.list = query();
            self.names = names;
            self.asked = Some(now);
        }
        &self.list
    }
}

#[cfg(windows)]
mod imp {
    use super::{classify, decided_by_enumerator, DevNode, EndpointFacts, Transport};
    use crate::wincom::{self, ComGuard};
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_Locate_DevNodeW,
        CM_GETIDLIST_FILTER_NONE, CM_LOCATE_DEVNODE_NORMAL, CM_LOCATE_DEVNODE_PHANTOM, CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::{
        DEVPKEY_Device_ContainerId, DEVPKEY_Device_EnumeratorName, DEVPROPKEY, DEVPROPTYPE,
    };
    use windows::Win32::Media::Audio::{eRender, IMMDevice, DEVICE_STATE_ACTIVE};
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::STGM_READ;
    use windows::Win32::System::Variant::{VT_CLSID, VT_LPWSTR};

    pub fn render_transports() -> Vec<(String, Transport)> {
        // Declared first, so COM outlives every interface used below.
        let _com = ComGuard::new();
        endpoints().unwrap_or_default()
    }

    fn endpoints() -> Option<Vec<(String, Transport)>> {
        let en = wincom::enumerator().ok()?;
        // SAFETY: enumeration of active render endpoints.
        let coll = unsafe { en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }.ok()?;
        // SAFETY: simple getter on a live collection.
        let count = unsafe { coll.GetCount() }.ok()?;
        // Listed at most once, and only if some endpoint needs it.
        let mut nodes: Option<Option<Vec<DevNode>>> = None;
        let mut out = Vec::new();
        for i in 0..count {
            // SAFETY: `i` is below the collection's count.
            let Ok(dev) = (unsafe { coll.Item(i) }) else { continue };
            let Ok(name) = wincom::friendly_name(&dev) else { continue };
            let Some((enumerator, container)) = endpoint_properties(&dev) else { continue };
            let mut facts = EndpointFacts { enumerator, container, nodes: Vec::new() };
            if decided_by_enumerator(&facts.enumerator).is_none() {
                // Without the device nodes the answer is unknown, not "wired".
                let Some(all) = nodes.get_or_insert_with(bluetooth_nodes) else { continue };
                facts.nodes.clone_from(all);
            }
            out.push((name, classify(&facts)));
        }
        Some(out)
    }

    /// The endpoint's enumerator name and container id.
    fn endpoint_properties(dev: &IMMDevice) -> Option<(String, Option<u128>)> {
        // SAFETY: the property keys have the layout of PROPERTYKEY; each value's
        // type tag is checked before its pointer is read, the strings are
        // NUL-terminated, and every value is cleared after copying.
        unsafe {
            let store = dev.OpenPropertyStore(STGM_READ).ok()?;
            let mut value = store.GetValue(&DEVPKEY_Device_EnumeratorName as *const _ as *const _).ok()?;
            let raw = &value.as_raw().Anonymous.Anonymous;
            let mut enumerator = None;
            if raw.vt == VT_LPWSTR.0 {
                let ptr = *(&raw.Anonymous as *const _ as *const *const u16);
                if !ptr.is_null() {
                    enumerator = PCWSTR(ptr).to_string().ok();
                }
            }
            let _ = PropVariantClear(&mut value);

            let mut container = None;
            if let Ok(mut value) = store.GetValue(&DEVPKEY_Device_ContainerId as *const _ as *const _) {
                let raw = &value.as_raw().Anonymous.Anonymous;
                if raw.vt == VT_CLSID.0 {
                    let ptr = *(&raw.Anonymous as *const _ as *const *const GUID);
                    if !ptr.is_null() {
                        container = Some((*ptr).to_u128());
                    }
                }
                let _ = PropVariantClear(&mut value);
            }
            Some((enumerator?, container))
        }
    }

    /// Every Bluetooth device node, remembered ones included. None on failure.
    fn bluetooth_nodes() -> Option<Vec<DevNode>> {
        let mut len = 0u32;
        // SAFETY: a null filter is allowed with FILTER_NONE; `len` is a valid out-pointer.
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR::null(), CM_GETIDLIST_FILTER_NONE) } != CR_SUCCESS {
            return None;
        }
        // Spare room in case a device appears between the two calls.
        let mut buf = vec![0u16; len as usize + 4096];
        // SAFETY: the buffer length is passed along with the buffer.
        if unsafe { CM_Get_Device_ID_ListW(PCWSTR::null(), &mut buf, CM_GETIDLIST_FILTER_NONE) } != CR_SUCCESS {
            return None;
        }
        let nodes = buf
            .split(|&c| c == 0)
            .filter(|id| !id.is_empty())
            .filter_map(|id| {
                let instance_id = String::from_utf16_lossy(id);
                if !instance_id.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("BTH")) {
                    return None;
                }
                let wide: Vec<u16> = id.iter().copied().chain(std::iter::once(0)).collect();
                let mut node = 0u32;
                // SAFETY: `wide` is NUL-terminated and outlives both calls.
                let present =
                    unsafe { CM_Locate_DevNodeW(&mut node, PCWSTR(wide.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) } == CR_SUCCESS;
                if !present
                    // SAFETY: as above; PHANTOM also finds nodes that are not present.
                    && unsafe { CM_Locate_DevNodeW(&mut node, PCWSTR(wide.as_ptr()), CM_LOCATE_DEVNODE_PHANTOM) }
                        != CR_SUCCESS
                {
                    return None;
                }
                let container = node_guid(node, &DEVPKEY_Device_ContainerId)?;
                Some(DevNode { instance_id, container, present })
            })
            .collect();
        Some(nodes)
    }

    fn node_guid(node: u32, key: &DEVPROPKEY) -> Option<u128> {
        let mut kind = DEVPROPTYPE::default();
        let mut guid = GUID::zeroed();
        let mut size = std::mem::size_of::<GUID>() as u32;
        // SAFETY: the buffer is a GUID and `size` holds its length; a property of
        // another size fails the call instead of being truncated into it.
        let r = unsafe {
            CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(&mut guid as *mut GUID as *mut u8), &mut size, 0)
        };
        (r == CR_SUCCESS && size as usize == std::mem::size_of::<GUID>()).then(|| guid.to_u128())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: u128 = 0x1234;
    const A2DP: &str = "BTHENUM\\{0000110B-0000-1000-8000-00805F9B34FB}_VID&0001\\7&1";
    const LE: &str = "BTHLE\\Dev_001122334455\\7&2";
    const LE_SERVICE: &str = "BTHLEDevice\\{0000184e-0000-1000-8000-00805f9b34fb}\\8&3";
    const AVRCP: &str = "BTHENUM\\{0000110E-0000-1000-8000-00805F9B34FB}_VID&0001\\7&4";

    fn node(id: &str, container: u128, present: bool) -> DevNode {
        DevNode { instance_id: id.into(), container, present }
    }

    fn facts(enumerator: &str, container: Option<u128>, nodes: Vec<DevNode>) -> EndpointFacts {
        EndpointFacts { enumerator: enumerator.into(), container, nodes }
    }

    #[test]
    fn bluetooth_enumerators_decide_on_their_own() {
        for (e, t) in [
            ("BTHENUM", Transport::Classic),
            ("bthenum", Transport::Classic),
            ("BTHHFENUM", Transport::HandsFree),
            ("BthHfEnum", Transport::HandsFree),
            ("BTHLE", Transport::LeAudio),
            ("BthLEEnum", Transport::LeAudio),
        ] {
            assert_eq!(classify(&facts(e, None, Vec::new())), t, "{e}");
        }
    }

    #[test]
    fn without_a_bluetooth_node_in_the_container_it_is_wired() {
        let other = vec![node(A2DP, 0x9999, true)];
        for e in ["USB", "HDAUDIO", "ROOT", ""] {
            assert_eq!(classify(&facts(e, Some(BOX), other.clone())), Transport::Wired, "{e}");
        }
        assert_eq!(classify(&facts("USB", None, other)), Transport::Wired);
    }

    #[test]
    fn the_empty_and_this_machine_containers_are_ignored() {
        for c in [0, 0x0000_0000_0000_0000_FFFF_FFFF_FFFF_FFFF] {
            let f = facts("ROOT", Some(c), vec![node(A2DP, c, true)]);
            assert_eq!(classify(&f), Transport::Wired, "{c:x}");
        }
    }

    #[test]
    fn a_vendor_enumerator_is_resolved_through_the_container() {
        let classify_with = |nodes| classify(&facts("INTELAUDIO", Some(BOX), nodes));
        // A present A2DP node wins, even next to LE nodes (dual-mode device).
        assert_eq!(classify_with(vec![node(A2DP, BOX, true)]), Transport::Classic);
        assert_eq!(classify_with(vec![node(LE, BOX, true), node(A2DP, BOX, true)]), Transport::Bluetooth, "either one");
        // The same device switched over: the A2DP node is only remembered.
        assert_eq!(classify_with(vec![node(A2DP, BOX, false), node(LE, BOX, true)]), Transport::LeAudio);
        assert_eq!(classify_with(vec![node(LE_SERVICE, BOX, true)]), Transport::LeAudio);
        // Bluetooth, but neither of the two.
        assert_eq!(classify_with(vec![node(AVRCP, BOX, true)]), Transport::Bluetooth);
        assert_eq!(classify_with(vec![node(A2DP, BOX, false)]), Transport::Bluetooth);
    }

    #[test]
    fn the_classic_link_only_counts_where_it_cannot_mislead() {
        for t in [None, Some(Transport::Classic), Some(Transport::HandsFree), Some(Transport::Wired)] {
            assert!(uses_classic_link(t), "{t:?}");
        }
        for t in [Transport::LeAudio, Transport::Bluetooth] {
            assert!(!uses_classic_link(Some(t)), "{t:?}");
        }
    }

    #[test]
    fn transport_names_are_turkish() {
        assert_eq!(Transport::Wired.to_string(), "Kablolu");
        assert_eq!(Transport::Classic.to_string(), "Bluetooth (klasik)");
        assert_eq!(Transport::HandsFree.to_string(), "Bluetooth (eller serbest)");
        assert_eq!(Transport::LeAudio.to_string(), "Bluetooth LE Audio");
        assert_eq!(Transport::Bluetooth.to_string(), "Bluetooth");
    }

    #[test]
    fn the_cache_asks_again_only_for_new_names_or_an_old_answer() {
        let mut cache = TransportCache::default();
        let start = Instant::now();
        let mut asked = 0;
        let mut ask = |cache: &mut TransportCache, names: &[&str], after: u64| {
            let names = names.iter().map(|n| n.to_string()).collect();
            let list = cache.refresh(names, start + Duration::from_secs(after), || {
                asked += 1;
                vec![("x".to_string(), Transport::Wired)]
            });
            assert_eq!(transport_of(list, "x"), Some(Transport::Wired));
            asked
        };
        assert_eq!(ask(&mut cache, &["x", "y"], 0), 1);
        assert_eq!(ask(&mut cache, &["y", "x"], 1), 1, "order does not matter");
        assert_eq!(ask(&mut cache, &["x"], 2), 2, "a device left");
        assert_eq!(ask(&mut cache, &["x"], 6), 2);
        assert_eq!(ask(&mut cache, &["x"], 7), 3, "5 s later");
    }
}
