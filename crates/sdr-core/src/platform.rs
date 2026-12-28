//! The system the app runs on, for what differs by it: what to tell the
//! user to do. It is a value given to the code, so that every system's
//! words are tested on any.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Mac,
    Linux,
    Windows,
}

impl System {
    /// The one this build is for.
    pub fn here() -> System {
        if cfg!(target_os = "macos") {
            System::Mac
        } else if cfg!(windows) {
            System::Windows
        } else {
            System::Linux
        }
    }
}
