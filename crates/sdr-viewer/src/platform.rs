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
        (OpenError::Busy, System::Mac) => "is another program receiving with it? One at a time can",
        (OpenError::Busy, System::Linux) => {
            "is another program receiving with it, or the kernel's DVB driver \
             holding it? `sudo modprobe -r dvb_usb_rtl28xxu` lets it go"
        }
        (OpenError::Slow, System::Mac) => "try another port, or without the hub",
        (OpenError::Slow, System::Linux) => {
            "try another port, or without the hub; on the uConsole \
             scripts/sdr-viewer-rx.sh switches its hub"
        }
        (OpenError::Denied, System::Linux) => {
            "a udev rule lets a user open it: see the README's Install"
        }
        (OpenError::Denied, System::Mac) | (OpenError::Other(_), _) => {
            return format!("cannot open the RTL-SDR: {why}");
        }
    };
    let demo = match why {
        OpenError::Absent => "; --demo runs without one",
        _ => "",
    };
    format!("cannot open the RTL-SDR: {why} ({hint}){demo}")
}

/// How to get a player of sound.
pub fn player_hint(system: System) -> &'static str {
    match system {
        System::Mac => "`brew install sox` brings one",
        System::Linux => "alsa-utils has aplay, sox has play",
    }
}

/// The command that starts this machine's `meshtasticd`, where there
/// is one: it runs on Linux.
pub fn start_meshtasticd(system: System) -> Option<&'static str> {
    match system {
        System::Mac => None,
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
        for system in [System::Mac, System::Linux] {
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
        // On Linux it may be the kernel that holds it.
        let linux = no_receiver(System::Linux, &OpenError::Busy);
        assert!(linux.contains("modprobe -r dvb_usb_rtl28xxu"), "{linux}");
    }

    #[test]
    fn another_reason_is_told_without_a_guess() {
        let why = OpenError::Other(SourceError::Unsupported("that"));
        for system in [System::Mac, System::Linux] {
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
