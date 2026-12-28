//! What the app tells the user to do, by the system it runs on
//! ([`System`]).

use sdr_core::System;
use sdr_rtl::OpenError;

/// Why the receiver did not open, and what to do about it.
pub fn no_receiver(system: System, why: &OpenError) -> String {
    let hint = match (why, system) {
        (OpenError::Absent, System::Mac) => {
            "is it plugged in? `ioreg -p IOUSB` lists what is on USB"
        }
        (OpenError::Absent, System::Linux) => {
            "is it powered and on the bus? `lsusb` lists it as 0bda:2838"
        }
        (OpenError::Absent, System::Windows) => {
            "is it plugged in? The Device Manager lists it as RTL2838 or Bulk-In, Interface"
        }
        (OpenError::Busy, _) => "is another program receiving with it? One at a time can",
        (OpenError::Driver, _) => "Zadig gives it that driver, once: see the README's Install",
        (OpenError::Slow, System::Mac | System::Windows) => "try another port, or without the hub",
        (OpenError::Slow, System::Linux) => {
            "try another port, or without the hub; on the uConsole \
             scripts/sdr-viewer-rx.sh switches its hub"
        }
        (OpenError::Denied, System::Linux) => {
            "a udev rule lets a user open it: see the README's Install"
        }
        (OpenError::Denied, System::Mac | System::Windows) | (OpenError::Other(_), _) => {
            return format!("cannot open the RTL-SDR: {why}");
        }
    };
    let demo = match why {
        OpenError::Absent => "; --demo runs without one",
        _ => "",
    };
    format!("cannot open the RTL-SDR: {why} ({hint}){demo}")
}

/// How to get a player of sound; Windows needs none.
#[cfg(any(not(windows), test))]
pub fn player_hint(system: System) -> &'static str {
    match system {
        System::Mac => "`brew install sox` brings one",
        System::Linux => "alsa-utils has aplay, sox has play",
        System::Windows => "Windows plays by itself",
    }
}

/// The command that starts this machine's `meshtasticd`, where there
/// is one: it runs on Linux.
pub fn start_meshtasticd(system: System) -> Option<&'static str> {
    match system {
        System::Mac | System::Windows => None,
        System::Linux => Some("sudo systemctl start meshtasticd"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdr_core::SourceError;

    #[test]
    fn a_receiver_that_is_not_there_is_looked_for_with_the_systems_own_tool() {
        assert_eq!(
            no_receiver(System::Mac, &OpenError::Absent),
            "cannot open the RTL-SDR: none is connected \
             (is it plugged in? `ioreg -p IOUSB` lists what is on USB); --demo runs without one"
        );
        assert_eq!(
            no_receiver(System::Linux, &OpenError::Absent),
            "cannot open the RTL-SDR: none is connected \
             (is it powered and on the bus? `lsusb` lists it as 0bda:2838); --demo runs without one"
        );
    }

    #[test]
    fn on_windows_a_receiver_without_winusb_is_told_of_zadig() {
        let told = no_receiver(System::Windows, &OpenError::Driver);
        assert!(told.contains("WinUSB") && told.contains("Zadig"), "{told}");
        let absent = no_receiver(System::Windows, &OpenError::Absent);
        assert!(absent.contains("Device Manager"), "{absent}");
        for why in [OpenError::Absent, OpenError::Slow, OpenError::Denied] {
            let told = no_receiver(System::Windows, &why);
            for other in ["lsusb", "ioreg", "udev", "uConsole"] {
                assert!(!told.contains(other), "{told}");
            }
        }
        assert_eq!(start_meshtasticd(System::Windows), None);
        assert!(!player_hint(System::Windows).contains("brew"));
    }

    #[test]
    fn a_receiver_on_a_slow_port_is_told_what_to_do_where_it_is() {
        let mac = no_receiver(System::Mac, &OpenError::Slow);
        assert!(
            mac.contains("too slow for its samples (try another port"),
            "{mac}"
        );
        assert!(!mac.contains("uConsole"), "{mac}");
        let linux = no_receiver(System::Linux, &OpenError::Slow);
        assert!(linux.contains("sdr-viewer-rx.sh"), "{linux}");
    }

    #[test]
    fn without_a_receiver_the_demo_is_offered() {
        for system in [System::Mac, System::Linux, System::Windows] {
            let told = no_receiver(system, &OpenError::Absent);
            assert!(told.ends_with("; --demo runs without one"), "{told}");
        }
        assert!(!no_receiver(System::Mac, &OpenError::Busy).contains("--demo"));
    }

    #[test]
    fn a_receiver_in_use_is_not_told_as_missing() {
        let mac = no_receiver(System::Mac, &OpenError::Busy);
        assert!(mac.contains("it is in use (is another program"), "{mac}");
        assert!(
            !mac.contains("modprobe") && !mac.contains("plugged"),
            "{mac}"
        );
        // The kernel's driver is no reason on Linux: it is detached.
        assert_eq!(no_receiver(System::Linux, &OpenError::Busy), mac);
    }

    #[test]
    fn another_reason_is_told_without_a_guess() {
        let why = OpenError::Other(SourceError::Unsupported("that"));
        for system in [System::Mac, System::Linux, System::Windows] {
            assert_eq!(
                no_receiver(system, &why),
                "cannot open the RTL-SDR: not supported: that"
            );
        }
    }

    #[test]
    fn a_mac_is_not_told_of_what_only_linux_has() {
        assert!(player_hint(System::Mac).contains("brew"));
        assert!(!player_hint(System::Mac).contains("alsa"));
        assert_eq!(start_meshtasticd(System::Mac), None);
        assert!(start_meshtasticd(System::Linux).is_some());
    }
}
