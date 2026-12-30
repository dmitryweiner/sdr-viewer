//! What the client tells the interface, in plain types: nothing of the
//! protobuf messages leaves this crate.

use crate::lora::Radio;

/// The node number of "everyone".
pub const BROADCAST: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq)]
pub enum MeshUpdate {
    /// Connecting to this address, at the start or again.
    Connecting(String),
    /// The node has told all about itself: its number, firmware, radio and
    /// channels, after the nodes of its database.
    Ready(Ready),
    /// A node of the node's database, as it was when we connected.
    Node(Node),
    /// A packet the node heard.
    Packet(Packet),
    /// The node has queued a packet of its own for the air: what it tells
    /// of itself, its replies. Its acknowledgements go without a word.
    Sent(Sent),
    /// The connection is gone, and why; it is tried again.
    Lost(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ready {
    /// The node's own number.
    pub me: u32,
    pub firmware: String,
    pub radio: Option<Radio>,
    /// The channels in use, by index, the primary first; an empty name is
    /// the preset's.
    pub channels: Vec<(u32, String)>,
}

/// Who a node is, as it tells it in its node info.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeUser {
    /// "!015b8900".
    pub id: String,
    pub long_name: String,
    pub short_name: String,
    /// "PORTDUINO", "HELTEC_V3"; "UNSET" when not told.
    pub hw_model: String,
    /// "CLIENT", "ROUTER".
    pub role: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub num: u32,
    pub user: Option<NodeUser>,
    /// When the node last heard it, Unix seconds by the node's clock.
    pub last_heard: Option<u64>,
    /// Of the last packet heard from it.
    pub snr: Option<f32>,
    pub hops_away: Option<u32>,
    pub via_mqtt: bool,
    /// Where it last told it was, and its last device metrics.
    pub position: Option<Position>,
    pub device: Option<DeviceMetrics>,
}

/// Where a node is, as it tells it.
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    /// Degrees, north and east positive.
    pub latitude: f64,
    pub longitude: f64,
    /// Metres above sea level.
    pub altitude_m: Option<i32>,
    /// How fast it moves, km/h, and where to, degrees from north.
    pub speed_km_h: Option<f64>,
    pub course_deg: Option<f64>,
    /// How far from where it is it may be: a node rounds its position on
    /// purpose before it sends it on a channel. None when it is exact.
    pub within_m: Option<f64>,
}

/// What a node tells of itself every so often.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceMetrics {
    /// Percent; over 100 when it is powered from outside.
    pub battery: Option<u32>,
    pub voltage: Option<f32>,
    /// How busy the channel is, percent of the time: every node's
    /// transmissions it hears, and noise.
    pub channel_utilization: Option<f32>,
    /// Its own transmissions, percent of the time in the last hour.
    pub air_util_tx: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Packet {
    /// When the node heard it, Unix seconds by the node's clock; when it
    /// reached the app, by the app's, if the node does not tell.
    pub received: u64,
    pub from: u32,
    /// A node, or `BROADCAST`.
    pub to: u32,
    /// The channel's index if the node could read it, its hash if not.
    pub channel: u32,
    pub id: u32,
    /// Of the last hop; 0 when not measured.
    pub snr: f32,
    pub rssi: i32,
    /// Hops it took, when the sender said how many it may take.
    pub hops: Option<u32>,
    /// The hops it was sent with (`hop_start`); 0 from older firmware.
    pub hop_start: u32,
    /// The last byte of the number of the node that relayed it to us; 0
    /// when not known.
    pub relay: u8,
    pub via_mqtt: bool,
    /// The node made it for its clients alone and never sent it on the
    /// air: its device telemetry every minute, its local stats every 15
    /// (firmware 2.7.26, `DeviceTelemetry.cpp`). Told by the hops it
    /// starts with, which the node sets on what it transmits only.
    pub app_only: bool,
    pub content: Content,
    /// What it carried as the node decrypted it; none when the node had
    /// no key.
    pub payload: Option<Payload>,
}

/// A packet's decrypted payload, as it is kept: the content is read from
/// it again (`session::read`).
#[derive(Debug, Clone, PartialEq)]
pub struct Payload {
    /// The port it is for (Meshtastic's `PortNum`).
    pub port: i32,
    /// Meshtastic's `Data` message, encoded again: the port, the bytes for
    /// it, and what it answers or reacts to.
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    /// When the app was told, Unix seconds by the app's clock: the node
    /// does not date it.
    pub at: u64,
    /// The packet's number: a copy of the packet may follow.
    pub id: u32,
}

/// What the node counts of itself, for its clients alone, every 15
/// minutes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalStats {
    /// Packets it has sent on the air since it started, acknowledgements
    /// and relays too.
    pub sent: u32,
    /// Seconds since it started.
    pub uptime_s: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    /// On a channel the node has no key for.
    Encrypted,
    /// A node telling who it is.
    User(NodeUser),
    /// The node's own counts.
    LocalStats(LocalStats),
    /// A text message (or a reaction to one: its emoji).
    Text(String),
    Position(Position),
    /// Telemetry of the device: battery and airtime.
    Device(DeviceMetrics),
    /// Anything else, by its port: the number and a short name ("text
    /// message", "telemetry", "position").
    Other {
        port: i32,
        name: String,
    },
}
