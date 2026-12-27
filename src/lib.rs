//! DuoEar backend: plays PC audio on a wired headphone (A) and a Bluetooth
//! hearing aid (B) at the same time, in sync.
//!
//! The entry point is [`Session`]: it owns a dedicated audio thread, keeps the
//! devices healthy (hot-plug, reconnect) and exposes live controls through
//! [`engine::Ctl`]. Front ends (the console binary `duoear-cli`, a future tray
//! GUI) only start a session, poll its status and adjust the controls.

pub mod bluetooth;
pub mod bridge;
pub mod default_device;
pub mod engine;
pub mod i18n;
pub mod session;
pub mod settings;
pub mod transport;

#[cfg(windows)]
pub mod endpoint_volume;
#[cfg(windows)]
pub mod wasapi_out;
#[cfg(windows)]
pub mod wincom;

pub use engine::Ctl;
pub use i18n::Language;
pub use session::{
    list_output_devices, DeviceState, DeviceStatus, Session, SessionConfig, Status,
};
pub use settings::{Profile, Settings};
pub use transport::Transport;

#[cfg(target_os = "macos")]
pub const DEFAULT_SRC: &str = "BlackHole";
#[cfg(target_os = "macos")]
pub const DEFAULT_A: &str = "External Headphones";
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_SRC: &str = "Realtek Digital Output";
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_A: &str = "EarPods";
pub const DEFAULT_B: &str = "Phonak";
