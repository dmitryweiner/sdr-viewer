//! APRS: the radio amateurs' packets of 144.800 MHz (IARU region 1),
//! AX.25 at 1200 baud in AFSK over FM, read by direwolf. The app narrows
//! the band to 24 kS/s around the channel, demodulates FM (`Fm`) and
//! writes the sound to direwolf's standard input as 16-bit samples;
//! direwolf writes each packet, as monitored and as a line of its log,
//! decoded, to its standard output at once (`Lines`). It tells no place
//! in the samples: a packet's time is when it came.

use serde_json::{Map, Number, Value};

use sdr_core::Iq;

use crate::{Message, rtl433};

/// The program, found on the `PATH`.
pub const PROGRAM: &str = "direwolf";

/// What is told when it is not installed.
pub const MISSING: &str = "direwolf is not installed: sudo apt install direwolf";

/// The model its messages are of.
pub const MODEL: &str = "APRS";

/// The channel.
pub const FREQ_HZ: f64 = 144.8e6;

/// The rate of the sound it is handed.
pub const RATE: u32 = 24_000;

/// Room on either side of the channel's middle the window needs.
const HALF_WIDTH_HZ: f64 = 8e3;

/// The share of the band's width either side of its middle a window is
/// in: the receiver's filter falls off towards the edges.
const HEARD: f64 = 0.4;

/// The deviation that is full scale in the sound written: an APRS
/// station's ±3 kHz is half of it.
const DEVIATION_HZ: f32 = 6_000.0;

/// How fast the receiver's offset at the middle of the band is followed:
/// over a second, much longer than a packet.
const OFFSET_FOLLOWS: f32 = 1.0 / RATE as f32;

/// Whether a band holds the channel at a rate the sound's is a part of.
pub fn hears(center_hz: f64, rate: u32) -> bool {
    rate >= RATE
        && rate.is_multiple_of(RATE)
        && (FREQ_HZ - center_hz).abs() + HALF_WIDTH_HZ <= HEARD * f64::from(rate)
}

/// How many of the band's samples make one of the sound's.
pub fn decimation(rate: u32) -> usize {
    (rate / RATE) as usize
}

/// Its configuration: sound from its standard input and none out, no
/// network ports, and its log — each packet decoded, as CSV — on its
/// standard output.
pub const CONFIG: &str = "ADEVICE - null\nAGWPORT 0\nKISSPORT 0\nLOGFILE /dev/stdout\n";

/// Its arguments, its configuration in the file `config`: the sound's
/// rate, no colours, no lines of audio levels or of descriptions, no
/// audio statistics.
pub fn args(config: &str) -> Vec<String> {
    let rate = RATE.to_string();
    ["-c", config, "-r", &rate, "-t", "0", "-q", "hd", "-a", "0"]
        .map(String::from)
        .into()
}

/// FM demodulation of the narrowed channel into the sound direwolf
/// takes: the receiver's offset let go first (a band centred on the
/// channel has its spike there), then the phase's step a sample.
#[derive(Debug, Clone, Default)]
pub struct Fm {
    offset: Iq,
    last: Iq,
}

impl Fm {
    /// Appends the sound of `samples` to `out`, 16-bit little-endian.
    pub fn push(&mut self, samples: &[Iq], out: &mut Vec<u8>) {
        let scale = RATE as f32 / (std::f32::consts::TAU * DEVIATION_HZ);
        for &sample in samples {
            self.offset += (sample - self.offset) * OFFSET_FOLLOWS;
            let sample = sample - self.offset;
            let step = (sample * self.last.conj()).arg();
            self.last = sample;
            let value = (step * scale).clamp(-1.0, 1.0) * 32767.0;
            out.extend_from_slice(&(value.round() as i16).to_le_bytes());
        }
    }
}

/// direwolf's lines, read one by one: a packet as monitored
/// (`[0.3] SOURCE>DEST,PATH:information`), then its log line; the two
/// make a message.
#[derive(Debug, Clone, Default)]
pub struct Lines {
    /// The last packet monitored: its source and path.
    monitored: Option<(String, String)>,
}

/// The log's columns, as direwolf names them in its first line.
const COLUMNS: [&str; 22] = [
    "chan",
    "utime",
    "isotime",
    "source",
    "heard",
    "level",
    "error",
    "dti",
    "name",
    "symbol",
    "latitude",
    "longitude",
    "speed",
    "course",
    "altitude",
    "frequency",
    "offset",
    "tone",
    "system",
    "status",
    "telemetry",
    "comment",
];

impl Lines {
    /// The message a line completes, if it does.
    pub fn read(&mut self, line: &str) -> Option<Message> {
        let line = line.trim_end();
        if let Some(monitored) = monitored(line) {
            self.monitored = Some(monitored);
            return None;
        }
        let row = csv(line);
        let logged = row.len() == COLUMNS.len()
            && row[0].parse::<u32>().is_ok()
            && row[1].parse::<u64>().is_ok();
        if !logged {
            return None;
        }
        let column = |name: &str| {
            let at = COLUMNS.iter().position(|column| *column == name)?;
            let value = row[at].trim();
            (!value.is_empty()).then_some(value)
        };
        let source = column("source")?;
        let path = self
            .monitored
            .take()
            .filter(|(monitored, _)| monitored == source)
            .map(|(_, path)| path);
        let number = |name: &str| column(name).and_then(|value| value.parse::<f64>().ok());
        let rounded = |value: f64, places: i32| {
            let scale = 10f64.powi(places);
            Number::from_f64((value * scale).round() / scale).map(Value::Number)
        };
        // An object's or an item's name is not its sender's.
        let id = column("name").unwrap_or(source);
        let system = column("system").filter(|system| !system.starts_with("Internal error"));
        let told = [
            ("from", (id != source).then(|| Value::from(source))),
            (
                "speed_km_h",
                number("speed").and_then(|kt| rounded(kt * 1.852, 1)),
            ),
            (
                "course_deg",
                number("course").and_then(|deg| rounded(deg, 0)),
            ),
            ("altitude_m", number("altitude").and_then(|m| rounded(m, 0))),
            ("status", column("status").map(Value::from)),
            ("comment", column("comment").map(Value::from)),
            ("system", system.map(Value::from)),
            (
                "relayed_by",
                column("heard")
                    .filter(|heard| *heard != source)
                    .map(Value::from),
            ),
            (
                "path",
                path.filter(|path| !path.is_empty()).map(Value::from),
            ),
            (
                "latitude",
                number("latitude").and_then(|deg| rounded(deg, 5)),
            ),
            (
                "longitude",
                number("longitude").and_then(|deg| rounded(deg, 5)),
            ),
        ];
        let mut said = Map::new();
        said.insert("model".into(), Value::from(MODEL));
        said.insert("id".into(), Value::from(id));
        for (name, value) in told {
            if let Some(value) = value {
                said.insert(name.into(), value);
            }
        }
        said.insert("freq".into(), Value::from(FREQ_HZ / 1e6));
        rtl433::parse(&Value::Object(said).to_string()).map(|(_, message)| message)
    }
}

/// A packet as direwolf monitors it: its source and its path, the
/// digipeaters' calls after the destination.
fn monitored(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('[')?;
    let (_, packet) = rest.split_once("] ")?;
    let (header, _) = packet.split_once(':')?;
    let (source, to) = header.split_once('>')?;
    let path = to.split(',').skip(1).collect::<Vec<_>>().join(",");
    Some((source.to_string(), path))
}

/// A line of CSV: fields by commas, a quoted one's commas and doubled
/// quotes its own.
fn csv(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let field = fields.last_mut().expect("never empty");
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            c => field.push(c),
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As direwolf 1.7 wrote them on the device for a packet of
    /// `gen_packets` (2026-12-04).
    const MONITORED: &str =
        "[0.3] 4X1TST-9>APRS,WIDE1-1,WIDE2-1:!3249.00N/03459.00E>088/036/A=000120 test car<0x0a>";
    const LOGGED: &str = r#"0,1796392400,2026-12-04T13:53:20Z,4X1TST-9,4X1TST-9,50(14/14),0,!,4X1TST-9,/>,32.816667,34.983333,36.0,88.0,36.6,,,,"Generic, (obsolete. Digis should use APNxxx instead)",,, test car"#;
    const HEADER: &str = "chan,utime,isotime,source,heard,level,error,dti,name,symbol,latitude,longitude,speed,course,altitude,frequency,offset,tone,system,status,telemetry,comment";

    fn field<'a>(message: &'a Message, name: &str) -> Option<&'a str> {
        let found = message.fields.iter().find(|(field, _)| field == name);
        found.map(|(_, value)| value.as_str())
    }

    #[test]
    fn a_band_hears_the_channel_with_room_at_a_part_of_its_rate() {
        assert!(hears(144.8e6, 2_400_000));
        assert!(hears(145.5e6, 2_400_000));
        assert!(!hears(145.8e6, 2_400_000));
        assert!(!hears(144.8e6, 2_048_000));
        assert!(hears(144.8e6, 1_008_000));
        assert_eq!(decimation(2_400_000), 100);
    }

    #[test]
    fn direwolf_is_given_sound_on_stdin_and_writes_its_log_on_stdout() {
        assert_eq!(
            args("/tmp/dw.conf").join(" "),
            "-c /tmp/dw.conf -r 24000 -t 0 -q hd -a 0"
        );
        assert!(CONFIG.contains("ADEVICE - null\n"));
        assert!(CONFIG.contains("LOGFILE /dev/stdout\n"));
        assert!(CONFIG.contains("AGWPORT 0\nKISSPORT 0\n"));
    }

    #[test]
    fn a_packet_monitored_and_logged_is_a_message() {
        let mut lines = Lines::default();
        assert!(lines.read(MONITORED).is_none());
        assert!(lines.read(HEADER).is_none());
        let message = lines.read(LOGGED).unwrap();
        assert_eq!(message.device.model, "APRS");
        assert_eq!(message.device.id.as_deref(), Some("4X1TST-9"));
        assert_eq!(message.freq_hz, Some(144.8e6));
        assert!(!message.placed);
        assert_eq!(field(&message, "path"), Some("WIDE1-1,WIDE2-1"));
        assert_eq!(field(&message, "speed_km_h"), Some("66.7"));
        assert_eq!(field(&message, "course_deg"), Some("88"));
        assert_eq!(field(&message, "altitude_m"), Some("37"));
        assert_eq!(field(&message, "comment"), Some("test car"));
        assert_eq!(field(&message, "latitude"), Some("32.81667"));
        assert_eq!(field(&message, "longitude"), Some("34.98333"));
        let system = "Generic, (obsolete. Digis should use APNxxx instead)";
        assert_eq!(field(&message, "system"), Some(system));
        assert_eq!(field(&message, "from"), None);
        assert_eq!(field(&message, "relayed_by"), None);
    }

    #[test]
    fn an_object_is_known_by_its_name_and_a_relayed_packet_by_its_relay() {
        let mut lines = Lines::default();
        let object = r#"0,1796392400,2026-12-04T13:53:20Z,4X4ABC,4X4DIG-1,30(10/9),0,;,HAIFA-RPT,/r,32.8,35.0,,,,145.3000,-600,T091,"Internal error - UNKNOWN vendor/model",,,R-12A"#;
        let message = lines.read(object).unwrap();
        assert_eq!(message.device.id.as_deref(), Some("HAIFA-RPT"));
        assert_eq!(field(&message, "from"), Some("4X4ABC"));
        assert_eq!(field(&message, "relayed_by"), Some("4X4DIG-1"));
        assert_eq!(field(&message, "system"), None);
        // Logged without a packet monitored of its source: no path.
        assert_eq!(field(&message, "path"), None);
    }

    #[test]
    fn a_status_report_has_no_place() {
        let mut lines = Lines::default();
        lines.read("[0.2] 4X1TST-9>APRS,WIDE1-1:>on the road<0x0a>");
        let status = r#"0,1796392400,2026-12-04T13:53:20Z,4X1TST-9,4X1TST-9,50(14/14),0,>,4X1TST-9,/ ,,,,,,,,,"DireWolf, WB2OSZ",,,on the road"#;
        let message = lines.read(status).unwrap();
        assert_eq!(field(&message, "comment"), Some("on the road"));
        assert_eq!(field(&message, "path"), Some("WIDE1-1"));
        assert_eq!(field(&message, "latitude"), None);
    }

    #[test]
    fn csv_keeps_a_quoted_field_whole() {
        assert_eq!(csv(r#"a,"b, c",,"d ""e""""#), ["a", "b, c", "", r#"d "e""#]);
    }

    #[test]
    fn fm_is_the_frequency_of_the_channel_without_the_receivers_offset() {
        let mut fm = Fm::default();
        // 1 kHz above the middle, with the receiver's offset beside it.
        let samples: Vec<Iq> = (0..10 * RATE as usize)
            .map(|n| {
                let phase = std::f32::consts::TAU * 1000.0 * n as f32 / RATE as f32;
                Iq::from_polar(0.5, phase) + Iq::new(0.2, -0.1)
            })
            .collect();
        let mut sound = Vec::new();
        fm.push(&samples, &mut sound);
        assert_eq!(sound.len(), samples.len() * 2);
        let last = i16::from_le_bytes([sound[sound.len() - 2], sound[sound.len() - 1]]);
        // 1 kHz of 6 kHz full scale.
        assert!((f32::from(last) - 32767.0 / 6.0).abs() < 30.0, "{last}");
    }
}
