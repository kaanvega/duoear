//! Which output can serve as the sound source without asking: Windows plays
//! into the source and DuoEar records it, so the best one is an output nobody
//! hears. Pure, so it can be tested against real device names.

use crate::bluetooth::{link_state, PairedDevice};
use crate::session::{fold_case, name_matches};
use crate::transport::{transport_of, Transport};

/// Digital outputs, which most computers have and few people connect.
const DIGITAL: [&str; 6] = ["digital output", "s/pdif", "spdif", "optical", "optik", "dijital çıkış"];
/// A digital output that leads to a screen can be heard through its speakers.
const SCREEN: [&str; 5] = ["hdmi", "displayport", "display audio", "nvidia", "amd"];
/// Outputs that lead nowhere but into another program.
const VIRTUAL: [&str; 5] = ["steam streaming speakers", "cable input", "virtual cable", "virtual audio cable", "blackhole"];

/// Whether two ear device texts select the same device (either one selects
/// the other's device, as the session would match them). Empty is no device.
pub fn same_device(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (name_matches(a, b) || name_matches(b, a))
}

/// How sure it is that nobody hears the output `name`: 0 for an S/PDIF or
/// optical output, 1 for a virtual cable, `None` when it may be heard. A
/// Bluetooth or Hands-Free output is never quiet.
pub fn quiet_rank(name: &str, transport: Option<Transport>, paired: &[PairedDevice]) -> Option<u8> {
    let folded = fold_case(name);
    let bluetooth = matches!(
        transport,
        Some(Transport::Classic | Transport::HandsFree | Transport::LeAudio | Transport::Bluetooth)
    ) || link_state(name, paired).is_some();
    if bluetooth || folded.contains("hands-free") {
        return None;
    }
    let says = |words: &[&str]| words.iter().any(|w| folded.contains(w));
    if says(&DIGITAL) && !says(&SCREEN) {
        Some(0)
    } else if says(&VIRTUAL) {
        Some(1)
    } else {
        None
    }
}

/// The output to take as the source: the quietest one that is in no ear
/// (`ears` holds the device texts of every profile), the first listed among
/// equals. `None` when every output may be heard or is taken.
pub fn pick_source<'a>(
    outputs: &'a [String],
    transports: &[(String, Transport)],
    paired: &[PairedDevice],
    ears: &[&str],
) -> Option<&'a str> {
    outputs
        .iter()
        .filter(|name| !ears.iter().any(|ear| same_device(name, ear)))
        .filter_map(|name| quiet_rank(name, transport_of(transports, name), paired).map(|rank| (rank, name)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, name)| name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REALTEK: &str = "Realtek Digital Output (Realtek(R) Audio)";
    const SPDIF_TR: &str = "Dijital Ses (S/PDIF) (High Definition Audio Device)";
    const STEAM: &str = "Hoparlör (Steam Streaming Speakers)";
    const CABLE: &str = "CABLE Input (VB-Audio Virtual Cable)";

    fn rank(name: &str) -> Option<u8> {
        quiet_rank(name, None, &[])
    }

    #[test]
    fn digital_outputs_rank_first_and_virtual_cables_second() {
        for name in [REALTEK, SPDIF_TR, "SPDIF Interface (USB DAC)", "Optical Out (Xonar)", "Optik Çıkış (USB)", "Dijital Çıkış (Realtek(R) Audio)"] {
            assert_eq!(rank(name), Some(0), "{name}");
        }
        for name in [STEAM, CABLE, "Line 1 (Virtual Audio Cable)", "BlackHole 2ch"] {
            assert_eq!(rank(name), Some(1), "{name}");
        }
    }

    #[test]
    fn whatever_may_be_heard_is_not_quiet() {
        for name in [
            "Digital Audio (HDMI) (High Definition Audio Device)",
            "Digital Output (NVIDIA High Definition Audio)",
            "Digital Output (AMD High Definition Audio Device)",
            "Digital Output (DisplayPort)",
            "Digital Output (Intel(R) Display Audio)",
            "VG27AQE5A (NVIDIA High Definition Audio)",
            "Hoparlör (Realtek(R) Audio)",
            "Speakers (USB Audio)",
            "Kulaklık (EarPods)",
            "Voicemeeter Input (VB-Audio Voicemeeter VAIO)",
            "SteelSeries Sonar - Gaming (SteelSeries Sonar Virtual Audio Device)",
        ] {
            assert_eq!(rank(name), None, "{name}");
        }
    }

    #[test]
    fn bluetooth_and_hands_free_are_never_quiet() {
        assert_eq!(rank("Digital Output (Hands-Free AG Audio)"), None);
        for t in [Transport::Classic, Transport::HandsFree, Transport::LeAudio, Transport::Bluetooth] {
            assert_eq!(quiet_rank(REALTEK, Some(t), &[]), None, "{t:?}");
        }
        assert_eq!(quiet_rank(REALTEK, Some(Transport::Wired), &[]), Some(0));
        let paired = [PairedDevice { name: "BT Box".into(), connected: false }];
        assert_eq!(quiet_rank("Optical (BT Box)", None, &paired), None);
    }

    #[test]
    fn the_best_free_quiet_output_is_picked() {
        let list: Vec<String> =
            ["Kulaklık (EarPods)", STEAM, CABLE, SPDIF_TR, REALTEK].map(String::from).into();
        let pick = |ears: &[&str]| pick_source(&list, &[], &[], ears);
        assert_eq!(pick(&[]), Some(SPDIF_TR), "rank first, then list order");
        assert_eq!(pick(&["S/PDIF"]), Some(REALTEK), "an ear's device is not free, matched as the session does");
        assert_eq!(pick(&[SPDIF_TR, REALTEK]), Some(STEAM));
        assert_eq!(pick(&[SPDIF_TR, "Realtek Digital", "steam", CABLE]), None);
        assert_eq!(pick(&["", "  "]), Some(SPDIF_TR), "an empty ear takes nothing");
        assert_eq!(pick_source(&list[..1], &[], &[], &[]), None);
    }
}
