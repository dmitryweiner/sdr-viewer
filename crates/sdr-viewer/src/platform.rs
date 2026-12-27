//! What differs by the system the app runs on: what to tell the user to
//! do. The system is a value given to the code, so that every system's
//! words are tested on any.

use sdr_rtl::OpenError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Mac,
    Linux,
}

impl System {
    /// The one this build is for.
    pub fn here() -> System {
        if cfg!(target_os = "macos") {
            System::Mac
        } else {
            System::Linux
        }
    }

    /// Why the receiver did not open, and what to do about it.
    pub fn no_receiver(self, why: &OpenError) -> String {
        let hint = match (why, self) {
            (OpenError::Absent, System::Mac) => {
                "is it plugged in? `ioreg -p IOUSB` lists what is on USB"
            }
            (OpenError::Absent, System::Linux) => {
                "is it powered and on the bus? `lsusb` lists it as 0bda:2838"
            }
            (OpenError::Busy, System::Mac) => {
                "is another program receiving with it? One at a time can"
            }
            (OpenError::Busy, System::Linux) => {
                "is another program receiving with it, or the kernel's DVB driver \
                 holding it? `sudo modprobe -r dvb_usb_rtl28xxu` lets it go"
            }
            (OpenError::Denied, System::Linux) => {
                "a udev rule lets a user open it: see the README's Install"
            }
            (OpenError::Denied, System::Mac) | (OpenError::Other(_), _) => {
                return format!("cannot open the RTL-SDR: {why}");
            }
        };
        format!("cannot open the RTL-SDR: {why} ({hint})")
    }

    /// How to get a player of sound.
    pub fn player_hint(self) -> &'static str {
        match self {
            System::Mac => "`brew install sox` brings one",
            System::Linux => "alsa-utils has aplay, sox has play",
        }
    }

    /// The command that starts this machine's `meshtasticd`, where there
    /// is one: it runs on Linux.
    pub fn start_meshtasticd(self) -> Option<&'static str> {
        match self {
            System::Mac => None,
            System::Linux => Some("sudo systemctl start meshtasticd"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::SourceError;

    #[test]
    fn a_receiver_that_is_not_there_is_looked_for_with_the_systems_own_tool() {
        assert_eq!(
            System::Mac.no_receiver(&OpenError::Absent),
            "cannot open the RTL-SDR: none is connected \
             (is it plugged in? `ioreg -p IOUSB` lists what is on USB)"
        );
        assert_eq!(
            System::Linux.no_receiver(&OpenError::Absent),
            "cannot open the RTL-SDR: none is connected \
             (is it powered and on the bus? `lsusb` lists it as 0bda:2838)"
        );
    }

    #[test]
    fn a_receiver_in_use_is_not_told_as_missing() {
        let mac = System::Mac.no_receiver(&OpenError::Busy);
        assert!(mac.contains("it is in use (is another program"), "{mac}");
        assert!(
            !mac.contains("modprobe") && !mac.contains("plugged"),
            "{mac}"
        );
        // On Linux it may be the kernel that holds it.
        let linux = System::Linux.no_receiver(&OpenError::Busy);
        assert!(linux.contains("modprobe -r dvb_usb_rtl28xxu"), "{linux}");
    }

    #[test]
    fn another_reason_is_told_without_a_guess() {
        let why = OpenError::Other(SourceError::Unsupported("that"));
        for system in [System::Mac, System::Linux] {
            assert_eq!(
                system.no_receiver(&why),
                "cannot open the RTL-SDR: not supported: that"
            );
        }
    }

    #[test]
    fn a_mac_is_not_told_of_what_only_linux_has() {
        assert!(System::Mac.player_hint().contains("brew"));
        assert!(!System::Mac.player_hint().contains("alsa"));
        assert_eq!(System::Mac.start_meshtasticd(), None);
        assert!(System::Linux.start_meshtasticd().is_some());
    }
}
