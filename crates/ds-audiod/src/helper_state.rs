//! What the root helper decides, without XPC (see `ds5_shared.h` for the protocol).
//!
//! Two kinds of peer, one active each (the latest to say hello): the HAL plug-in and the App.
//! The plug-in's IO becomes leases for the App; the App's Bluetooth controller becomes presence
//! for the plug-in; the App alone holds the link rhythm. Everything the App or the plug-in
//! started ends when it goes away.
//!
//! Ported from upstream `Sources/AudioHelperCore/HelperState.swift`, minus the removed
//! peer-to-peer radio (AWDL) pause. Pure logic: no Darwin imports, unit-tested on all hosts.

#![allow(dead_code)]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Tell the App which of the plug-in's clients need the microphone / speaker.
    Lease { app: i32, mic: bool, speaker: bool },
    /// Tell the plug-in whether the App currently holds a Bluetooth DualSense.
    Presence { plugin: i32, connected: bool },
    /// Hold or release the 7.5 ms Bluetooth link rhythm.
    Link { fast: bool },
    /// The peer is replaced; cancel its connection.
    Cancel(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    MicStart,
    MicStop,
    SpeakerStart,
    SpeakerStop,
}

impl Request {
    pub fn parse(op: &str) -> Option<Self> {
        match op {
            "mic_start" => Some(Self::MicStart),
            "mic_stop" => Some(Self::MicStop),
            "speaker_start" => Some(Self::SpeakerStart),
            "speaker_stop" => Some(Self::SpeakerStop),
            _ => None,
        }
    }
}

pub const OK: i32 = 0;
pub const NO_DEVICE: i32 = -1;
pub const IO: i32 = -3;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HelperState {
    plugin: Option<i32>,
    app: Option<i32>,
    mic: bool,
    speaker: bool,
    bluetooth: bool,
    fast: bool,
}

impl HelperState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn plugin(&self) -> Option<i32> {
        self.plugin
    }

    pub fn app(&self) -> Option<i32> {
        self.app
    }

    pub fn mic(&self) -> bool {
        self.mic
    }

    pub fn speaker(&self) -> bool {
        self.speaker
    }

    pub fn bluetooth(&self) -> bool {
        self.bluetooth
    }

    pub fn fast(&self) -> bool {
        self.fast
    }

    /// Whether the App peer has completed hello.
    pub fn app_connected(&self) -> bool {
        self.app.is_some()
    }

    /// Whether the HAL plug-in peer has completed hello.
    pub fn plugin_connected(&self) -> bool {
        self.plugin.is_some()
    }

    /// Whether the active App holds a Bluetooth DualSense.
    pub fn controller_connected(&self) -> bool {
        self.bluetooth
    }

    pub fn mic_lease(&self) -> bool {
        self.mic
    }

    pub fn speaker_lease(&self) -> bool {
        self.speaker
    }

    /// The plug-in's devices exist only while the App holds a Bluetooth controller.
    pub fn connected(&self) -> bool {
        self.app.is_some() && self.bluetooth
    }

    pub fn plugin_hello(&mut self, id: i32) -> Vec<Effect> {
        let mut effects = Vec::new();
        if let Some(old) = self.plugin {
            if old != id {
                effects.push(Effect::Cancel(old));
                effects.extend(self.set_leases(false, false));
            }
        }
        self.plugin = Some(id);
        effects
    }

    pub fn app_hello(&mut self, id: i32) -> Vec<Effect> {
        let mut effects = Vec::new();
        if let Some(old) = self.app {
            if old != id {
                effects.push(Effect::Cancel(old));
                effects.extend(self.app_left());
            }
        }
        self.app = Some(id);
        effects.push(Effect::Lease {
            app: id,
            mic: self.mic,
            speaker: self.speaker,
        });
        effects
    }

    /// A plug-in request: its status and what follows.
    pub fn request(&mut self, request: Request, from: i32) -> (i32, Vec<Effect>) {
        if self.plugin != Some(from) {
            return (IO, Vec::new());
        }
        match request {
            Request::MicStart | Request::SpeakerStart => {
                if !self.connected() {
                    return (NO_DEVICE, Vec::new());
                }
                let effects = if request == Request::MicStart {
                    self.set_leases(true, self.speaker)
                } else {
                    self.set_leases(self.mic, true)
                };
                (OK, effects)
            }
            Request::MicStop => (OK, self.set_leases(false, self.speaker)),
            Request::SpeakerStop => (OK, self.set_leases(self.mic, false)),
        }
    }

    pub fn presence(&mut self, bluetooth: bool, from: i32) -> Vec<Effect> {
        if self.app != Some(from) || bluetooth == self.bluetooth {
            return Vec::new();
        }
        let before = self.connected();
        self.bluetooth = bluetooth;
        let mut effects = Vec::new();
        if !bluetooth {
            effects.extend(self.set_leases(false, false));
        }
        if let Some(plugin) = self.plugin {
            if self.connected() != before {
                effects.push(Effect::Presence {
                    plugin,
                    connected: self.connected(),
                });
            }
        }
        effects
    }

    pub fn link(&mut self, fast: bool, from: i32) -> Vec<Effect> {
        if self.app != Some(from) || fast == self.fast {
            return Vec::new();
        }
        self.fast = fast;
        vec![Effect::Link { fast }]
    }

    /// A peer's connection ended.
    pub fn gone(&mut self, id: i32) -> Vec<Effect> {
        if self.plugin == Some(id) {
            self.plugin = None;
            return self.set_leases(false, false);
        }
        if self.app == Some(id) {
            return self.app_left();
        }
        Vec::new()
    }

    fn app_left(&mut self) -> Vec<Effect> {
        let before = self.connected();
        self.app = None;
        self.bluetooth = false;
        let mut effects = self.set_leases(false, false);
        if self.fast {
            self.fast = false;
            effects.push(Effect::Link { fast: false });
        }
        if let Some(plugin) = self.plugin {
            if before {
                effects.push(Effect::Presence {
                    plugin,
                    connected: false,
                });
            }
        }
        effects
    }

    fn set_leases(&mut self, mic: bool, speaker: bool) -> Vec<Effect> {
        if mic == self.mic && speaker == self.speaker {
            return Vec::new();
        }
        self.mic = mic;
        self.speaker = speaker;
        match self.app {
            Some(app) => vec![Effect::Lease { app, mic, speaker }],
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_exist_only_while_the_app_holds_a_bluetooth_controller() {
        let mut s = HelperState::new();
        assert_eq!(s.plugin_hello(1), vec![]);
        assert_eq!(s.request(Request::MicStart, 1).0, NO_DEVICE);
        assert_eq!(
            s.app_hello(2),
            vec![Effect::Lease {
                app: 2,
                mic: false,
                speaker: false
            }]
        );
        assert_eq!(s.request(Request::MicStart, 1).0, NO_DEVICE);
        assert_eq!(
            s.presence(true, 2),
            vec![Effect::Presence {
                plugin: 1,
                connected: true
            }]
        );
        assert_eq!(s.presence(true, 2), vec![]);
        let (status, effects) = s.request(Request::MicStart, 1);
        assert_eq!(status, OK);
        assert_eq!(
            effects,
            vec![Effect::Lease {
                app: 2,
                mic: true,
                speaker: false
            }]
        );
        assert_eq!(
            s.request(Request::SpeakerStart, 1).1,
            vec![Effect::Lease {
                app: 2,
                mic: true,
                speaker: true
            }]
        );
        assert_eq!(
            s.request(Request::MicStop, 1).1,
            vec![Effect::Lease {
                app: 2,
                mic: false,
                speaker: true
            }]
        );
        // The controller left: leases end and the plug-in hides its devices.
        assert_eq!(
            s.presence(false, 2),
            vec![
                Effect::Lease {
                    app: 2,
                    mic: false,
                    speaker: false
                },
                Effect::Presence {
                    plugin: 1,
                    connected: false
                }
            ]
        );
    }

    #[test]
    fn only_the_active_peers_are_heard() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        assert_eq!(s.presence(true, 9), vec![]);
        assert!(!s.connected());
        assert_eq!(s.request(Request::MicStart, 9).0, IO);
        assert_eq!(s.link(true, 9), vec![]);
    }

    #[test]
    fn the_app_leaving_ends_everything_it_started() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        s.presence(true, 2);
        s.request(Request::MicStart, 1);
        assert_eq!(s.link(true, 2), vec![Effect::Link { fast: true }]);
        assert_eq!(s.link(true, 2), vec![]);
        assert_eq!(
            s.gone(2),
            vec![
                Effect::Link { fast: false },
                Effect::Presence {
                    plugin: 1,
                    connected: false
                }
            ]
        );
        assert!(!s.mic());
        assert!(!s.fast());
        assert_eq!(s.app(), None);
    }

    #[test]
    fn a_new_app_replaces_the_old_one_and_learns_the_leases() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        s.presence(true, 2);
        s.link(true, 2);
        s.request(Request::SpeakerStart, 1);
        assert_eq!(
            s.app_hello(3),
            vec![
                Effect::Cancel(2),
                Effect::Link { fast: false },
                Effect::Presence {
                    plugin: 1,
                    connected: false
                },
                Effect::Lease {
                    app: 3,
                    mic: false,
                    speaker: false
                }
            ]
        );
        assert_eq!(
            s.presence(true, 3),
            vec![Effect::Presence {
                plugin: 1,
                connected: true
            }]
        );
    }

    #[test]
    fn a_new_plugin_drops_the_old_plugins_leases() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        s.presence(true, 2);
        s.request(Request::MicStart, 1);
        assert_eq!(
            s.plugin_hello(4),
            vec![
                Effect::Cancel(1),
                Effect::Lease {
                    app: 2,
                    mic: false,
                    speaker: false
                }
            ]
        );
        assert_eq!(s.request(Request::MicStart, 1).0, IO);
        assert_eq!(s.request(Request::MicStart, 4).0, OK);
        assert_eq!(
            s.gone(4),
            vec![Effect::Lease {
                app: 2,
                mic: false,
                speaker: false
            }]
        );
    }

    #[test]
    fn link_rhythm_is_held_by_the_app_and_released_when_it_leaves() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        assert_eq!(s.link(true, 1), vec![]);
        assert_eq!(s.link(true, 2), vec![Effect::Link { fast: true }]);
        assert_eq!(s.link(true, 2), vec![]);
        assert_eq!(s.link(false, 2), vec![Effect::Link { fast: false }]);
        s.link(true, 2);
        assert_eq!(s.gone(2), vec![Effect::Link { fast: false }]);
        assert!(!s.fast());
        s.app_hello(3);
        s.link(true, 3);
        assert_eq!(
            s.app_hello(4),
            vec![
                Effect::Cancel(3),
                Effect::Link { fast: false },
                Effect::Lease {
                    app: 4,
                    mic: false,
                    speaker: false
                }
            ]
        );
    }

    #[test]
    fn a_new_app_does_not_repeat_leases_that_are_already_off() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        // The old App never reported Bluetooth and never held leases: only cancel + lease for the new one.
        assert_eq!(
            s.app_hello(3),
            vec![
                Effect::Cancel(2),
                Effect::Lease {
                    app: 3,
                    mic: false,
                    speaker: false
                }
            ]
        );
    }

    #[test]
    fn speaker_stop_keeps_the_microphone_lease() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        s.presence(true, 2);
        s.request(Request::SpeakerStart, 1);
        s.request(Request::MicStart, 1);
        assert_eq!(
            s.request(Request::SpeakerStop, 1).1,
            vec![Effect::Lease {
                app: 2,
                mic: true,
                speaker: false
            }]
        );
        // Stopping again is a no-op.
        assert_eq!(s.request(Request::SpeakerStop, 1).1, vec![]);
        // The plug-in going away clears both leases.
        s.request(Request::SpeakerStart, 1);
        assert_eq!(
            s.gone(1),
            vec![Effect::Lease {
                app: 2,
                mic: false,
                speaker: false
            }]
        );
    }

    #[test]
    fn unknown_peer_gone_is_ignored() {
        let mut s = HelperState::new();
        s.plugin_hello(1);
        s.app_hello(2);
        assert_eq!(s.gone(99), vec![]);
        assert_eq!(s.plugin(), Some(1));
        assert_eq!(s.app(), Some(2));
    }

    #[test]
    fn request_op_names_match_the_shared_header() {
        assert_eq!(Request::parse("mic_start"), Some(Request::MicStart));
        assert_eq!(Request::parse("mic_stop"), Some(Request::MicStop));
        assert_eq!(Request::parse("speaker_start"), Some(Request::SpeakerStart));
        assert_eq!(Request::parse("speaker_stop"), Some(Request::SpeakerStop));
        assert_eq!(Request::parse("hello"), None);
        assert_eq!(Request::parse("bogus"), None);
        assert_eq!((OK, NO_DEVICE, IO), (0, -1, -3));
    }
}
