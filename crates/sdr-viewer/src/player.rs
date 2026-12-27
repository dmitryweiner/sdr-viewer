//! The programs that play sound: ALSA's `aplay`, or sox's `play` where
//! there is none (a Mac has no `aplay`). A player's process is given the
//! sound on its standard input.

use std::io;
use std::process::{Child, Command, Stdio};

use sdr_core::System;

use crate::platform::player_hint;

/// A player: its program and its arguments.
pub type Choice<'a> = (&'static str, &'a [&'a str]);

/// Starts the first of `players` that is installed, its stderr to
/// `stderr`; what is wrong when none starts.
pub fn start(
    players: &[Choice],
    stderr: fn() -> Stdio,
    system: System,
) -> Result<(&'static str, Child), String> {
    for (program, args) in players {
        let started = Command::new(program)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(stderr())
            .spawn();
        match started {
            Ok(child) => return Ok((program, child)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(format!("{program} does not start ({err})")),
        }
    }
    let names: Vec<&str> = players.iter().map(|(program, _)| *program).collect();
    Err(format!(
        "no player is installed, neither {}: {}",
        names.join(" nor "),
        player_hint(system)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const ABSENT: Choice = ("sdr-viewer-no-such-player", &[]);

    #[test]
    fn the_first_player_installed_gets_the_sound() {
        let players = [ABSENT, ("sh", &["-c", "test $(wc -c) -eq 5"]), ABSENT];
        let (program, mut child) = start(&players, Stdio::null, System::Mac).unwrap();
        assert_eq!(program, "sh");
        child.stdin.take().unwrap().write_all(b"sound").unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn without_a_player_the_system_s_way_to_get_one_is_told() {
        let absent = [("no-such-aplay", &[][..]), ("no-such-play", &[][..])];
        assert_eq!(
            start(&absent, Stdio::null, System::Mac).unwrap_err(),
            "no player is installed, neither no-such-aplay nor no-such-play: \
             `brew install sox` brings one"
        );
        let linux = start(&absent, Stdio::null, System::Linux).unwrap_err();
        assert!(
            linux.ends_with(": alsa-utils has aplay, sox has play"),
            "{linux}"
        );
    }
}
