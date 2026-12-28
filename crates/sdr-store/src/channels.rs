//! The channels file: TOML the user may edit, one `[[channel]]` each.
//! The app only ever adds to its end; what is there — the user's names,
//! order and comments — is never rewritten.

use std::fmt::Write;
use std::path::Path;

use sdr_decode::listen::Mode;
use sdr_detect::Channel;
use toml::{Table, Value};

/// What a new file begins with.
pub const HEADER: &str = "\
# SDR Viewer's channels: the rows of the channel strip (screen 2).
#
# A channel is made here by itself when a signal is told to be one that can
# be listened to. The file is yours to edit while the app is not running —
# it only adds new channels to the end and writes `mode` into those it made,
# and reads the file when it starts:
#
#   [[channel]]
#   name = \"LPD 17\"      # optional; without it the row shows the frequency
#   freq_mhz = 433.475   # the centre
#   width_khz = 12.5
#   mode = \"NFM\"         # optional: NFM, AM, WFM, USB, LSB or CW
#   hide = true          # optional: no row, and no new channel made there
#
# Removing a channel only lets it be made again; hide it instead.
# X pressed twice on the channel strip removes from this file the channels
# of the band received then that have neither a name nor `hide` and no
# signal on at that moment: give a name to what is to stay.
";

/// The channels of a file's text, in its order.
pub fn parse(text: &str) -> Result<Vec<Channel>, String> {
    let table: Table = toml::from_str(text).map_err(|err| err.to_string())?;
    let entries = match table.get("channel") {
        None => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err("`channel` must be written as [[channel]] tables".into()),
    };
    let channels = entries.iter().enumerate().map(|(index, entry)| {
        let wrap = |what: String| format!("channel {}: {what}", index + 1);
        let Value::Table(entry) = entry else {
            return Err(wrap("not a table".into()));
        };
        let number = |key: &str| match entry.get(key) {
            Some(Value::Float(value)) if *value > 0.0 && value.is_finite() => Ok(*value),
            Some(Value::Integer(value)) if *value > 0 => Ok(*value as f64),
            Some(_) => Err(wrap(format!("{key} must be a number above 0"))),
            None => Err(wrap(format!("{key} is missing"))),
        };
        let name = match entry.get("name") {
            None => None,
            Some(Value::String(name)) => Some(name.clone()).filter(|name| !name.is_empty()),
            Some(_) => return Err(wrap("name must be a string".into())),
        };
        let hidden = match entry.get("hide") {
            None => false,
            Some(Value::Boolean(hide)) => *hide,
            Some(_) => return Err(wrap("hide must be true or false".into())),
        };
        let mode = match entry.get("mode") {
            None => None,
            Some(value) => Some(
                (value.as_str().and_then(Mode::named))
                    .ok_or_else(|| wrap("mode must be NFM, AM, WFM, USB, LSB or CW".into()))?,
            ),
        };
        Ok(Channel {
            name,
            center_hz: number("freq_mhz")? * 1e6,
            width_hz: number("width_khz")? * 1e3,
            hidden,
            mode,
        })
    });
    channels.collect()
}

/// `text` with those of `new` added to its end whose centre is in no
/// channel of the text, and how many that was; one that is told what it
/// carries, also when it is in one that is not, which the app made. The
/// text itself is left as it is, byte for byte.
pub fn append(text: &str, new: &[Channel]) -> Result<(String, usize), String> {
    let there = parse(text)?;
    let mut out = text.to_string();
    let mut added = 0;
    for channel in new {
        let covered = |old: &Channel| {
            old.contains(channel.center_hz) && (channel.mode.is_none() || !old.unsettled())
        };
        if there.iter().any(covered) {
            continue;
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        let _ = writeln!(out, "\n[[channel]]");
        if let Some(name) = &channel.name {
            let _ = writeln!(out, "name = {}", Value::String(name.clone()));
        }
        // Hertz as whole numbers first, so 433.475 MHz is not written as
        // 433.47499999999997.
        let _ = writeln!(out, "freq_mhz = {:?}", channel.center_hz.round() / 1e6);
        let _ = writeln!(out, "width_khz = {:?}", channel.width_hz.round() / 1e3);
        if let Some(mode) = channel.mode {
            let _ = writeln!(out, "mode = \"{}\"", mode.name());
        }
        if channel.hidden {
            let _ = writeln!(out, "hide = true");
        }
        added += 1;
    }
    // What goes to the disk must read back.
    parse(&out)?;
    Ok((out, added))
}

/// `text` without its channels of the band `low_hz..=high_hz` that have
/// neither a name nor `hide` — those the app made and the user did not
/// take for their own — but for those at the centres of `keep`; and how
/// many went. Everything else stays byte for byte; the comment lines
/// that end a removed channel stay too, as they are most likely about
/// the next one.
pub fn forget_made(
    text: &str,
    (low_hz, high_hz): (f64, f64),
    keep: &[Channel],
) -> Result<(String, usize), String> {
    parse(text)?;
    let (out, removed) = without(text, |table| {
        Ok(is_header_of(table[0], "channel")
            && parse(&table.concat())?.first().is_some_and(|channel| {
                // A centre comes back from the file a hair off.
                let stays = |kept: &Channel| (kept.center_hz - channel.center_hz).abs() < 1.0;
                (low_hz..=high_hz).contains(&channel.center_hz)
                    && channel.name.is_none()
                    && !channel.hidden
                    && !keep.iter().any(stays)
            }))
    })?;
    parse(&out)?;
    Ok((out, removed))
}

/// `text` with `mode` written into its channels at `center_hz` that have
/// neither a name nor `hide`, and how many that was. Everything else stays
/// byte for byte.
pub fn set_mode(text: &str, center_hz: f64, mode: Mode) -> Result<(String, usize), String> {
    parse(text)?;
    let mut out = String::new();
    let mut changed = 0;
    for table in tables(text) {
        let channels = match is_header_of(table[0], "channel") {
            true => parse(&table.concat())?,
            false => Vec::new(),
        };
        let told = channels.first().is_some_and(|channel| {
            (channel.center_hz - center_hz).abs() < 1.0
                && channel.name.is_none()
                && !channel.hidden
                && channel.mode != Some(mode)
        });
        if told {
            changed += 1;
            out += &with_key(&table, "mode", &format!("\"{}\"", mode.name()));
        } else {
            out.extend(table.iter().copied());
        }
    }
    parse(&out)?;
    Ok((out, changed))
}

/// A table with `key = value`: the value it has is replaced, or a line is
/// added after its last key.
pub(crate) fn with_key(table: &[&str], key: &str, value: &str) -> String {
    let is_it = |line: &&str| {
        let of = line.split_once('=').map(|(of, _)| of.trim());
        !blank_or_comment(line) && of == Some(key)
    };
    if let Some(at) = table.iter().position(|line| is_it(line)) {
        let (of, old) = table[at].split_once('=').expect("a key's line");
        let rest = old.trim_start();
        let spaces = &old[..old.len() - rest.len()];
        // It reads, so it is a string on one line or a bare word.
        let quote = rest.chars().next().filter(|first| "\"'".contains(*first));
        let end = match quote {
            Some(quote) => rest[1..].find(quote).map(|end| end + 2),
            None => rest.find(|c: char| c.is_whitespace() || c == '#'),
        };
        let after = &rest[end.unwrap_or(rest.len())..];
        let line = format!("{of}={spaces}{value}{after}");
        return [&table[..at], &[line.as_str()], &table[at + 1..]]
            .concat()
            .concat();
    }
    // Before the blank and comment lines that end it.
    let tail = (table.iter().rev())
        .take_while(|line| blank_or_comment(line))
        .count();
    let (keys, tail) = table.split_at(table.len() - tail);
    let mut out = keys.concat();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    let _ = writeln!(out, "{key} = {value}");
    out + &tail.concat()
}

/// The tables of a TOML text: each its header line and the lines up to
/// the next header, with their ends. What comes before the first header
/// is the first.
pub(crate) fn tables(text: &str) -> Vec<Vec<&str>> {
    let is_header = |line: &str| line.trim_start().starts_with('[');
    let mut tables: Vec<Vec<&str>> = Vec::new();
    for line in text.split_inclusive('\n') {
        match tables.last_mut() {
            Some(table) if !is_header(line) => table.push(line),
            _ => tables.push(vec![line]),
        }
    }
    tables
}

/// Whether `line` heads a table of the array `name`: `[[name]]`, spaced
/// or with a comment after it as may be.
pub(crate) fn is_header_of(line: &str, name: &str) -> bool {
    let code = line.split('#').next().unwrap_or_default();
    code.split_whitespace().collect::<String>() == format!("[[{name}]]")
}

/// Whether `line` is blank or a comment.
pub(crate) fn blank_or_comment(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#')
}

/// `text` without the tables `gone` says go, and how many went.
/// Everything else stays byte for byte; the comment lines that end a
/// removed table stay too, as they are most likely about the next one.
pub(crate) fn without(
    text: &str,
    mut gone: impl FnMut(&[&str]) -> Result<bool, String>,
) -> Result<(String, usize), String> {
    let mut out = String::new();
    let mut removed = 0;
    for table in tables(text) {
        if gone(&table)? {
            removed += 1;
            let tail = (table.iter().rev())
                .take_while(|line| blank_or_comment(line))
                .count();
            let comments = table[table.len() - tail..].iter();
            out.extend(comments.filter(|line| !line.trim().is_empty()).copied());
        } else {
            out.extend(table.iter().copied());
        }
    }
    // Blank lines that stood between the removed tables.
    let out = match removed {
        0 => out,
        _ => format!("{}\n", out.trim_end()),
    };
    Ok((out, removed))
}

/// Replaces the file at `path` in one step, so it is never half written.
pub(crate) fn replace(path: &Path, text: &str) -> Result<(), String> {
    let io = |err: std::io::Error| err.to_string();
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(".part");
    std::fs::write(&partial, text).map_err(io)?;
    std::fs::rename(&partial, path).map_err(io)
}

/// Removes from the file at `path` the channels of `band` the app made
/// (see [`forget_made`]); no file is nothing to do.
pub fn forget(path: &Path, band: (f64, f64), keep: &[Channel]) -> Result<usize, String> {
    change(path, |text| forget_made(text, band, keep))
}

/// Writes into the file at `path` how the channel the app made at
/// `center_hz` is listened to (see [`set_mode`]).
pub fn tell(path: &Path, center_hz: f64, mode: Mode) -> Result<usize, String> {
    change(path, |text| set_mode(text, center_hz, mode))
}

/// Carries `edit` out on the file at `path` as it is on the disk now; no
/// file is nothing to do. The new text replaces the old in one step.
pub(crate) fn change(
    path: &Path,
    edit: impl FnOnce(&str) -> Result<(String, usize), String>,
) -> Result<usize, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err.to_string()),
    };
    let (text, changed) = edit(&text)?;
    if changed > 0 {
        replace(path, &text)?;
    }
    Ok(changed)
}

/// The channels of the file at `path`; none when there is no file yet.
pub fn load(path: &Path) -> Result<Vec<Channel>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err.to_string()),
    }
}

/// Adds `new` to the file at `path` as it is on the disk now (see
/// [`append`]), making the file and its directory if need be. The new
/// text replaces the old in one step, so the file is never half written.
pub fn add(path: &Path, new: &[Channel]) -> Result<usize, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => HEADER.to_string(),
        Err(err) => return Err(err.to_string()),
    };
    let (text, added) = append(&text, new)?;
    if added == 0 {
        return Ok(0);
    }
    replace(path, &text)?;
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(center_hz: f64, width_hz: f64) -> Channel {
        Channel {
            name: None,
            center_hz,
            width_hz,
            hidden: false,
            mode: None,
        }
    }

    const ALL: (f64, f64) = (0.0, f64::INFINITY);

    const MINE: &str = "\
# my channels
[[channel]]
name = \"LPD 17\"   # the gate
freq_mhz = 433.475
width_khz = 12.5

[[channel]]
freq_mhz = 433.92
width_khz = 10
hide = true
";

    #[test]
    fn reads_names_frequencies_widths_and_what_is_hidden() {
        assert_eq!(
            parse(MINE).unwrap(),
            [
                Channel {
                    name: Some("LPD 17".into()),
                    center_hz: 433.475e6,
                    width_hz: 12_500.0,
                    hidden: false,
                    mode: None,
                },
                Channel {
                    name: None,
                    center_hz: 433.92e6,
                    width_hz: 10_000.0,
                    hidden: true,
                    mode: None,
                },
            ]
        );
        assert_eq!(parse("").unwrap(), []);
        assert_eq!(parse(HEADER).unwrap(), []);
        assert_eq!(parse("other = 1\n").unwrap(), []);
    }

    #[test]
    fn what_is_wrong_in_the_file_is_named() {
        let err = |text: &str| parse(text).unwrap_err();
        assert!(
            err("[[channel]\n").contains("line 1"),
            "{}",
            err("[[channel]\n")
        );
        assert_eq!(
            err("[[channel]]\nfreq_mhz = 433\nwidth_khz = 10\n[[channel]]\nwidth_khz = 10\n"),
            "channel 2: freq_mhz is missing"
        );
        assert_eq!(
            err("[[channel]]\nfreq_mhz = \"433M\"\nwidth_khz = 10\n"),
            "channel 1: freq_mhz must be a number above 0"
        );
        assert_eq!(
            err("[[channel]]\nfreq_mhz = 433\nwidth_khz = 0\n"),
            "channel 1: width_khz must be a number above 0"
        );
        assert_eq!(
            err("[[channel]]\nfreq_mhz = 433\nwidth_khz = 1\nname = 7\n"),
            "channel 1: name must be a string"
        );
        assert_eq!(
            err("[[channel]]\nfreq_mhz = 433\nwidth_khz = 1\nhide = 1\n"),
            "channel 1: hide must be true or false"
        );
        assert_eq!(
            err("channel = 5\n"),
            "`channel` must be written as [[channel]] tables"
        );
    }

    #[test]
    fn new_channels_go_to_the_end_and_the_rest_stays_as_it_was() {
        let new = [
            made(433.5e6, 10_000.0),
            // In the user's "LPD 17", and in the hidden one.
            made(433.478e6, 10_000.0),
            made(433.921e6, 10_000.0),
            Channel {
                name: Some("a \"quoted\" name".into()),
                center_hz: 144.8e6,
                width_hz: 180_500.0,
                hidden: true,
                mode: None,
            },
        ];
        let (text, added) = append(MINE, &new).unwrap();
        assert_eq!(added, 2);
        assert!(text.starts_with(MINE));
        assert_eq!(
            &text[MINE.len()..],
            "\n[[channel]]\nfreq_mhz = 433.5\nwidth_khz = 10.0\n\
             \n[[channel]]\nname = 'a \"quoted\" name'\nfreq_mhz = 144.8\n\
             width_khz = 180.5\nhide = true\n"
        );
        let channels = parse(&text).unwrap();
        assert_eq!(channels.len(), 4);
        assert_eq!(channels[2], new[0]);
        assert_eq!(channels[3], new[3]);
        // Nothing new: nothing changes.
        assert_eq!(append(&text, &new).unwrap(), (text.clone(), 0));
        // A file that does not end its last line.
        let (text, _) = append("# mine", &new[..1]).unwrap();
        assert!(text.starts_with("# mine\n\n[[channel]]\n"), "{text}");
    }

    #[test]
    fn a_frequency_is_written_as_a_person_would() {
        for khz in [433_475.0, 433_075.0, 868_300.0, 1_090_000.0, 27_185.0] {
            let (text, _) = append("", &[made(khz * 1e3, 12_500.0)]).unwrap();
            let expected = format!("freq_mhz = {:?}\n", khz / 1e3);
            assert!(text.contains(&expected), "{text}");
            assert!(
                expected.len() <= "freq_mhz = 1090.000\n".len(),
                "{expected}"
            );
            assert_eq!(parse(&text).unwrap()[0].center_hz, khz * 1e3);
        }
    }

    #[test]
    fn a_file_that_does_not_read_is_not_added_to() {
        assert!(append("[[channel]]\nfreq_mhz = 1\n", &[made(433.5e6, 1e4)]).is_err());
    }

    #[test]
    fn a_mode_is_read_written_with_a_new_channel_and_put_into_one_the_app_made() {
        let text = "\
[[channel]]   # made
freq_mhz = 445.962
width_khz = 10.0

# the gate
[[channel]]
name = \"gate\"
freq_mhz = 445.962
width_khz = 10
mode = 'am'   # an old one

[[channel]]
freq_mhz = 124.8
width_khz = 10.0
mode = \"AM\"  # told
";
        let modes = |text: &str| -> Vec<Option<Mode>> {
            let channels = parse(text).unwrap();
            channels.iter().map(|channel| channel.mode).collect()
        };
        assert_eq!(modes(text), [None, Some(Mode::Am), Some(Mode::Am)]);
        let err = parse("[[channel]]\nfreq_mhz = 1\nwidth_khz = 1\nmode = \"DMR\"\n");
        assert_eq!(
            err.unwrap_err(),
            "channel 1: mode must be NFM, AM, WFM, USB, LSB or CW"
        );
        // Into the app's own; the user's is not touched.
        let (told, changed) = set_mode(text, 445.962e6, Mode::Nfm).unwrap();
        assert_eq!(changed, 1);
        assert_eq!(
            told,
            text.replacen(
                "width_khz = 10.0\n",
                "width_khz = 10.0\nmode = \"NFM\"\n",
                1
            )
        );
        // Another in its place, the rest of the line as it was.
        let (told, changed) = set_mode(text, 124.8e6, Mode::Usb).unwrap();
        assert_eq!(changed, 1);
        assert_eq!(told, text.replace("\"AM\"  # told", "\"USB\"  # told"));
        assert_eq!(set_mode(text, 124.8e6, Mode::Am).unwrap(), (text.into(), 0));
        // A new one comes with its mode, into the band of one that is not
        // told, but not of one that is.
        let new = |center_hz| Channel {
            mode: Some(Mode::Nfm),
            ..made(center_hz, 12_500.0)
        };
        let old = "[[channel]]\nfreq_mhz = 433.5\nwidth_khz = 65.0\n";
        let (told, added) = append(old, &[new(433.51e6)]).unwrap();
        assert_eq!(added, 1);
        assert!(
            told.ends_with("freq_mhz = 433.51\nwidth_khz = 12.5\nmode = \"NFM\"\n"),
            "{told}"
        );
        assert_eq!(append(&told, &[new(433.512e6)]).unwrap().1, 0);
    }

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("sdr-viewer-channels-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_is_made_with_its_explanation_and_added_to_as_it_is_on_the_disk() {
        let dir = TempDir::new("add");
        let path = dir.0.join("deep/channels.toml");
        assert_eq!(load(&path).unwrap(), []);
        // Nothing to add: no file is made.
        assert_eq!(add(&path, &[]).unwrap(), 0);
        assert!(!path.exists());
        assert_eq!(add(&path, &[made(433.5e6, 1e4)]).unwrap(), 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(HEADER), "{text}");
        assert_eq!(load(&path).unwrap(), [made(433.5e6, 1e4)]);
        // The user edits it meanwhile: their text stays, ours follows.
        let edited = text.replace("[[channel]]", "[[channel]]\nname = \"gate\"");
        std::fs::write(&path, &edited).unwrap();
        let new = [made(433.5e6, 1e4), made(434.0e6, 1e4)];
        assert_eq!(add(&path, &new).unwrap(), 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&edited), "{text}");
        let channels = load(&path).unwrap();
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0].name.as_deref(), Some("gate"));
        // Nothing is left beside it.
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn only_a_bands_made_channels_are_removed() {
        let text = "\
[[channel]]
freq_mhz = 124.8
width_khz = 10.0

[[channel]]
freq_mhz = 433.5
width_khz = 10.0
";
        let (left, removed) = forget_made(text, (432.72e6, 435.12e6), &[]).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(left, "[[channel]]\nfreq_mhz = 124.8\nwidth_khz = 10.0\n");
    }

    #[test]
    fn the_made_channels_are_removed_and_the_users_text_stays() {
        let text = "\
# my channels

[[channel]]
freq_mhz = 433.2
width_khz = 10.0

[[channel]]
name = \"LPD 17\"   # the gate
freq_mhz = 433.475
width_khz = 12.5

[[channel]]   # made
freq_mhz = 433.5
width_khz = 10.0   # wide enough

# the receiver's own
[[channel]]
freq_mhz = 433.92
width_khz = 10
hide = true

[other]
key = 1

[[channel]]
freq_mhz = 434.0
width_khz = 10.0
";
        let (left, removed) = forget_made(text, ALL, &[]).unwrap();
        assert_eq!(removed, 3);
        assert_eq!(
            left,
            "\
# my channels

[[channel]]
name = \"LPD 17\"   # the gate
freq_mhz = 433.475
width_khz = 12.5

# the receiver's own
[[channel]]
freq_mhz = 433.92
width_khz = 10
hide = true

[other]
key = 1
"
        );
        // Nothing made: not a byte changes.
        assert_eq!(forget_made(&left, ALL, &[]).unwrap(), (left.clone(), 0));
        assert_eq!(forget_made(MINE, ALL, &[]).unwrap(), (MINE.to_string(), 0));
        assert_eq!(forget_made("", ALL, &[]).unwrap(), (String::new(), 0));
        // Only made ones: the explanation stays.
        let (made, _) = append(HEADER, &[made(433.5e6, 1e4), made(434.5e6, 1e4)]).unwrap();
        assert_eq!(
            forget_made(&made, ALL, &[]).unwrap(),
            (HEADER.to_string(), 2)
        );
        // One of them has a signal on: it stays.
        let (left, removed) = forget_made(&made, ALL, &[self::made(434.5e6, 1e4)]).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(parse(&left).unwrap(), [self::made(434.5e6, 1e4)]);
        assert!(forget_made("[[channel]\n", ALL, &[]).is_err());
    }

    #[test]
    fn the_file_forgets_what_was_made_and_can_be_added_to_again() {
        let dir = TempDir::new("forget");
        let path = dir.0.join("channels.toml");
        assert_eq!(forget(&path, ALL, &[]).unwrap(), 0);
        assert!(!path.exists());
        add(&path, &[made(433.5e6, 1e4), made(434.0e6, 1e4)]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let named = text.replacen("\n[[channel]]", "\n[[channel]]\nname = \"gate\"", 1);
        std::fs::write(&path, named).unwrap();
        assert_eq!(forget(&path, ALL, &[]).unwrap(), 1);
        assert_eq!(load(&path).unwrap().len(), 1);
        assert_eq!(forget(&path, ALL, &[]).unwrap(), 0);
        assert_eq!(add(&path, &[made(434.0e6, 1e4)]).unwrap(), 1);
        assert_eq!(load(&path).unwrap().len(), 2);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn a_file_the_user_broke_is_left_alone() {
        let dir = TempDir::new("broken");
        let path = dir.0.join("channels.toml");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(&path, "[[channel]\n").unwrap();
        assert!(load(&path).is_err());
        assert!(add(&path, &[made(433.5e6, 1e4)]).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[[channel]\n");
    }
}
