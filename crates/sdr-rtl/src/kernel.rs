//! The Linux kernel's own driver for the receiver: `dvb_usb_rtl28xxu`
//! takes an RTL2832U as a TV tuner when it is plugged in, and while it
//! holds the receiver the app cannot open it. Whoever may open the
//! receiver may detach that driver, without root; the kernel takes the
//! receiver again when it is plugged in anew.

use std::path::Path;

/// The driver to detach. Never another: while a program receives, its
/// interface is held by `usbfs`, and the same request would throw the
/// program out.
const DVB: &str = "dvb_usb_rtl28xxu";

/// Which driver holds the receiver's interface 0; `device` is its
/// directory in sysfs (`/sys/bus/usb/devices/2-7`).
fn holder(device: &Path) -> Option<String> {
    let name = device.file_name()?.to_str()?;
    let driver = device.join(format!("{name}:1.0")).join("driver");
    let link = std::fs::read_link(driver).ok()?;
    Some(link.file_name()?.to_str()?.to_string())
}

/// Whether the kernel's DVB driver holds it.
pub fn is_tv_tuner(device: &Path) -> bool {
    holder(device).as_deref() == Some(DVB)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_the_kernel_s_dvb_driver_is_to_be_detached() {
        let root = std::env::temp_dir().join(format!("sdr-rtl-sysfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // As the kernel links it: 2-7/2-7:1.0/driver -> .../drivers/NAME.
        let held_by = |device: &str, driver: Option<&str>| {
            let device = root.join(device);
            let interface = device.join(format!("{}:1.0", device.file_name().unwrap().display()));
            std::fs::create_dir_all(&interface).unwrap();
            if let Some(driver) = driver {
                let to = format!("../../../../bus/usb/drivers/{driver}");
                symlink(to, interface.join("driver")).unwrap();
            }
            is_tv_tuner(&device)
        };
        assert!(held_by("2-7", Some("dvb_usb_rtl28xxu")));
        // Another program receives with it.
        assert!(!held_by("2-8", Some("usbfs")));
        // Nobody has it; behind a hub.
        assert!(!held_by("1-1.4", None));
        assert!(!is_tv_tuner(&root.join("gone")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
