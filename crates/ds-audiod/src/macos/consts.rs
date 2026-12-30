//! Names shared by the App, the LaunchDaemon, the HAL plug-in and the helper.

/// The main App bundle identifier.
pub const APP_BUNDLE_ID: &str = "com.hanyd.ds-control";

/// Root daemon label and Mach service. Must equal `DS5_HELPER_MACH_SERVICE` in
/// `Drivers/BluetoothAudio/shared/include/ds5_shared.h`; checked at daemon start.
pub const MACH_SERVICE: &str = "com.hanyd.ds-control.audio";
pub const DAEMON_LABEL: &str = MACH_SERVICE;

pub const PRIVILEGED_HELPER_DIR: &str = "/Library/PrivilegedHelperTools";
pub const HELPER_PATH: &str = "/Library/PrivilegedHelperTools/com.hanyd.ds-control.audiod";
/// Code-signing identifier expected on the installed helper binary.
pub const HELPER_SIGNING_ID: &str = "com.hanyd.ds-control.audiod";
pub const LAUNCH_DAEMON_DIR: &str = "/Library/LaunchDaemons";
pub const PLIST_PATH: &str = "/Library/LaunchDaemons/com.hanyd.ds-control.audio.plist";

pub const HAL_DIR: &str = "/Library/Audio/Plug-Ins/HAL";
pub const PLUGIN_NAME: &str = "DSControlNextAudio.driver";
pub const PLUGIN_PATH: &str = "/Library/Audio/Plug-Ins/HAL/DSControlNextAudio.driver";
pub const PLUGIN_BUNDLE_ID: &str = "com.hanyd.ds-control.audio.driver";
pub const BUNDLED_PLUGIN_REL: &str = "Contents/Library/Audio/DSControlNextAudio.driver";

pub const DEFAULT_APP_PATH: &str = "/Applications/DS Control.app";
