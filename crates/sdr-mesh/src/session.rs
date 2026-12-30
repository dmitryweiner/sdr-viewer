//! One connection's talk with the node, without the socket: what to send
//! first, and the bytes that come back turned into updates.

use prost::Message;

use crate::frame::{self, Deframer};
use crate::lora::{self, Radio};
use crate::proto::config::device_config::Role;
use crate::proto::{self, PortNum, from_radio, mesh_packet, to_radio};
use crate::update::{
    Content, DeviceMetrics, LocalStats, MeshUpdate, Node, NodeUser, Packet, Payload, Position,
    Ready, Sent,
};

/// What the node kept for a client that was not connected comes right
/// after its configuration. A queue status has no time of its own, so
/// those of the first seconds after it are dropped: the node keeps two.
const KEPT_S: u64 = 2;

/// What the node has told so far in this connection.
#[derive(Debug)]
pub struct Session {
    /// Our request's number, which the node gives back when it is done.
    config_id: u32,
    deframer: Deframer,
    me: Option<u32>,
    firmware: String,
    lora: Option<proto::config::LoRaConfig>,
    channels: Vec<(u32, String)>,
    /// When the node said it was done, by the app's clock.
    ready_at: Option<u64>,
}

impl Session {
    pub fn new(config_id: u32) -> Self {
        Session {
            config_id,
            deframer: Deframer::default(),
            me: None,
            firmware: String::new(),
            lora: None,
            channels: Vec::new(),
            ready_at: None,
        }
    }

    /// The first thing to send: a request for the node's configuration
    /// and database, then the packets it hears.
    pub fn hello(&self) -> Vec<u8> {
        to_radio(to_radio::PayloadVariant::WantConfigId(self.config_id))
    }

    /// Sent now and then, so that the node keeps the connection.
    pub fn heartbeat() -> Vec<u8> {
        to_radio(to_radio::PayloadVariant::Heartbeat(
            proto::Heartbeat::default(),
        ))
    }

    /// The updates in `bytes`, which reached the app at `now` (Unix
    /// seconds: the time of a packet the node does not date). A message
    /// that does not decode is skipped.
    pub fn on_bytes(&mut self, bytes: &[u8], now: u64) -> Vec<MeshUpdate> {
        let messages = self.deframer.push(bytes);
        let decoded = messages
            .iter()
            .filter_map(|message| proto::FromRadio::decode(&message[..]).ok());
        decoded
            .filter_map(|message| self.on_message(message.payload_variant?, now))
            .collect()
    }

    fn on_message(&mut self, payload: from_radio::PayloadVariant, now: u64) -> Option<MeshUpdate> {
        use from_radio::PayloadVariant::*;
        match payload {
            MyInfo(info) => self.me = Some(info.my_node_num),
            NodeInfo(info) => return Some(MeshUpdate::Node(node(info))),
            Metadata(metadata) => self.firmware = metadata.firmware_version,
            Config(config) => {
                if let Some(proto::config::PayloadVariant::Lora(lora)) = config.payload_variant {
                    self.lora = Some(lora);
                }
            }
            Channel(channel) => self.on_channel(channel),
            ConfigCompleteId(id) if id == self.config_id => {
                self.ready_at = Some(now);
                return Some(MeshUpdate::Ready(self.ready()?));
            }
            // Without a packet's number it answers a heartbeat; a result
            // other than 0 is a packet that was not queued.
            QueueStatus(status) if status.mesh_packet_id != 0 && status.res == 0 => {
                let ready = self.ready_at?;
                return (now >= ready + KEPT_S).then_some(MeshUpdate::Sent(Sent {
                    at: now,
                    id: status.mesh_packet_id,
                }));
            }
            Packet(packet) => {
                return Some(MeshUpdate::Packet(self::packet(packet, now, self.me)));
            }
            _ => {}
        }
        None
    }

    fn on_channel(&mut self, channel: proto::Channel) {
        use proto::channel::Role as ChannelRole;
        let role = ChannelRole::try_from(channel.role).unwrap_or(ChannelRole::Disabled);
        let index = u32::try_from(channel.index).unwrap_or(0);
        self.channels.retain(|&(i, _)| i != index);
        if role == ChannelRole::Disabled {
            return;
        }
        let name = channel.settings.map(|s| s.name).unwrap_or_default();
        let entry = (index, name);
        if role == ChannelRole::Primary {
            self.channels.insert(0, entry);
        } else {
            self.channels.push(entry);
        }
    }

    /// Everything told, once the node has said it is done.
    fn ready(&self) -> Option<Ready> {
        let primary = self.channels.first().map_or("", |(_, name)| name.as_str());
        let radio: Option<Radio> = self.lora.as_ref().map(|lora| lora::radio(lora, primary));
        let preset = radio.as_ref().map_or("", |radio| radio.preset.as_str());
        let channels = self.channels.iter().map(|(index, name)| {
            let name = if name.is_empty() { preset } else { name };
            (*index, name.to_string())
        });
        Some(Ready {
            me: self.me?,
            firmware: self.firmware.clone(),
            channels: channels.collect(),
            radio,
        })
    }
}

fn node(info: proto::NodeInfo) -> Node {
    Node {
        num: info.num,
        user: info.user.map(user),
        last_heard: (info.last_heard != 0).then_some(u64::from(info.last_heard)),
        snr: (info.snr != 0.0).then_some(info.snr),
        hops_away: info.hops_away,
        via_mqtt: info.via_mqtt,
        position: info.position.and_then(position),
        device: info.device_metrics.map(device),
    }
}

/// None when it tells no place.
fn position(position: proto::Position) -> Option<Position> {
    let (latitude, longitude) = position.latitude_i.zip(position.longitude_i)?;
    if (latitude, longitude) == (0, 0) {
        return None;
    }
    // The firmware keeps the top bits of each coordinate (in 1e-7 degrees)
    // and moves it to the middle of the cell they leave: half a cell off at
    // most, a degree of latitude being some 111 km. Firmware before 2.3
    // tells 0: exact.
    let bits = position.precision_bits;
    let within_m = (1..32).contains(&bits).then(|| {
        let cell_degrees = f64::from(1u32 << (32 - bits)) / 1e7;
        cell_degrees * 111_320.0 / 2.0
    });
    Some(Position {
        latitude: f64::from(latitude) / 1e7,
        longitude: f64::from(longitude) / 1e7,
        altitude_m: position.altitude,
        // The protocol's file does not tell their units; the firmware's
        // GPS.cpp and the phones' applications send km/h and 1e-5 degrees.
        speed_km_h: position.ground_speed.map(f64::from),
        course_deg: (position.ground_track)
            .map(|track| f64::from(track) / 1e5)
            .filter(|degrees| *degrees < 360.0),
        within_m,
    })
}

fn device(metrics: proto::DeviceMetrics) -> DeviceMetrics {
    DeviceMetrics {
        battery: metrics.battery_level,
        voltage: metrics.voltage,
        channel_utilization: metrics.channel_utilization,
        air_util_tx: metrics.air_util_tx,
    }
}

fn user(user: proto::User) -> NodeUser {
    let hw_model = proto::HardwareModel::try_from(user.hw_model)
        .map_or_else(|_| user.hw_model.to_string(), |m| m.as_str_name().into());
    let role = Role::try_from(user.role)
        .map_or_else(|_| user.role.to_string(), |r| r.as_str_name().into());
    NodeUser {
        id: user.id,
        long_name: user.long_name,
        short_name: user.short_name,
        hw_model,
        role,
    }
}

/// `me`: the node's own number, once it has told it.
fn packet(packet: proto::MeshPacket, received: u64, me: Option<u32>) -> Packet {
    let (content, payload) = match packet.payload_variant {
        Some(mesh_packet::PayloadVariant::Decoded(data)) => {
            let payload = Payload {
                port: data.portnum,
                data: data.encode_to_vec(),
            };
            (content(data), Some(payload))
        }
        _ => (Content::Encrypted, None),
    };
    let hops = (packet.hop_start > 0).then(|| packet.hop_start.saturating_sub(packet.hop_limit));
    // The node's time of hearing it: a packet kept for a client that was
    // not connected arrives long after.
    let received = match packet.rx_time {
        0 => received,
        heard => u64::from(heard),
    };
    Packet {
        received,
        from: packet.from,
        to: packet.to,
        channel: packet.channel,
        id: packet.id,
        snr: packet.rx_snr,
        rssi: packet.rx_rssi,
        hops,
        hop_start: packet.hop_start,
        relay: (packet.relay_node & 0xff) as u8,
        via_mqtt: packet.via_mqtt,
        app_only: Some(packet.from) == me && packet.hop_start == 0,
        content,
        payload,
    }
}

/// The port of text messages, which a kept packet is found by.
pub const TEXT_PORT: i32 = PortNum::TextMessageApp as i32;

/// What a kept payload says: what its packet said when it came.
pub fn read(payload: &Payload) -> Content {
    proto::Data::decode(&payload.data[..]).map_or_else(
        |_| Content::Other {
            port: payload.port,
            name: port_name(payload.port),
        },
        content,
    )
}

fn content(data: proto::Data) -> Content {
    if data.portnum == PortNum::NodeinfoApp as i32
        && let Ok(who) = proto::User::decode(&data.payload[..])
    {
        return Content::User(user(who));
    }
    if data.portnum == PortNum::TelemetryApp as i32
        && let Ok(telemetry) = proto::Telemetry::decode(&data.payload[..])
    {
        match telemetry.variant {
            Some(proto::telemetry::Variant::LocalStats(stats)) => {
                return Content::LocalStats(LocalStats {
                    sent: stats.num_packets_tx,
                    uptime_s: stats.uptime_seconds,
                });
            }
            Some(proto::telemetry::Variant::DeviceMetrics(metrics)) => {
                return Content::Device(device(metrics));
            }
            _ => {}
        }
    }
    if data.portnum == PortNum::TextMessageApp as i32 {
        return Content::Text(String::from_utf8_lossy(&data.payload).into_owned());
    }
    if data.portnum == PortNum::PositionApp as i32
        && let Ok(told) = proto::Position::decode(&data.payload[..])
        && let Some(position) = position(told)
    {
        return Content::Position(position);
    }
    Content::Other {
        port: data.portnum,
        name: port_name(data.portnum),
    }
}

/// A port's short name: "text message", "telemetry".
pub fn port_name(port: i32) -> String {
    let Ok(port) = PortNum::try_from(port) else {
        return format!("port {port}");
    };
    let name = port.as_str_name();
    let name = name.strip_suffix("_APP").unwrap_or(name);
    name.to_lowercase().replace('_', " ")
}

fn to_radio(payload: to_radio::PayloadVariant) -> Vec<u8> {
    let message = proto::ToRadio {
        payload_variant: Some(payload),
    };
    frame::encode(&message.encode_to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::config::LoRaConfig;
    use crate::proto::config::lo_ra_config::{ModemPreset, RegionCode};
    use crate::update::BROADCAST;

    fn framed(payload: from_radio::PayloadVariant) -> Vec<u8> {
        let message = proto::FromRadio {
            id: 0,
            payload_variant: Some(payload),
        };
        frame::encode(&message.encode_to_vec())
    }

    fn user(id: &str, long: &str, short: &str) -> proto::User {
        proto::User {
            id: id.into(),
            long_name: long.into(),
            short_name: short.into(),
            hw_model: proto::HardwareModel::HeltecV3 as i32,
            role: Role::Client as i32,
            ..proto::User::default()
        }
    }

    /// What the node sends after `hello`, as the device's meshtasticd did.
    fn config_stream(config_id: u32) -> Vec<u8> {
        use from_radio::PayloadVariant::*;
        let mut stream = framed(MyInfo(proto::MyNodeInfo {
            my_node_num: 0x015b_8900,
            ..proto::MyNodeInfo::default()
        }));
        stream.extend(framed(NodeInfo(proto::NodeInfo {
            num: 0x015b_8900,
            user: Some(user("!015b8900", "Meshtastic 8900", "8900")),
            last_heard: 1_794_726_262,
            ..proto::NodeInfo::default()
        })));
        stream.extend(framed(NodeInfo(proto::NodeInfo {
            num: 0xbfb5_4553,
            last_heard: 1_794_726_000,
            snr: 6.25,
            hops_away: Some(2),
            ..proto::NodeInfo::default()
        })));
        stream.extend(framed(Metadata(proto::DeviceMetadata {
            firmware_version: "2.7.26".into(),
            ..proto::DeviceMetadata::default()
        })));
        stream.extend(framed(Config(proto::Config {
            payload_variant: Some(proto::config::PayloadVariant::Lora(LoRaConfig {
                use_preset: true,
                region: RegionCode::Us as i32,
                modem_preset: ModemPreset::MediumFast as i32,
                channel_num: 70,
                ..LoRaConfig::default()
            })),
        })));
        for (index, name, role) in [(0, "", 1), (1, "Haifa", 2), (2, "", 0)] {
            stream.extend(framed(Channel(proto::Channel {
                index,
                settings: Some(proto::ChannelSettings {
                    name: name.into(),
                    ..proto::ChannelSettings::default()
                }),
                role,
            })));
        }
        stream.extend(framed(ConfigCompleteId(config_id)));
        stream
    }

    #[test]
    fn hello_asks_for_the_configuration_by_its_number() {
        let hello = Session::new(77).hello();
        let message = proto::ToRadio::decode(&hello[4..]).unwrap();
        assert_eq!(
            message.payload_variant,
            Some(to_radio::PayloadVariant::WantConfigId(77))
        );
        let beat = proto::ToRadio::decode(&Session::heartbeat()[4..]).unwrap();
        assert!(matches!(
            beat.payload_variant,
            Some(to_radio::PayloadVariant::Heartbeat(_))
        ));
    }

    #[test]
    fn the_database_comes_first_and_ready_when_the_node_is_done() {
        let mut session = Session::new(77);
        let updates = session.on_bytes(&config_stream(77), 1000);
        let [
            MeshUpdate::Node(me),
            MeshUpdate::Node(other),
            MeshUpdate::Ready(ready),
        ] = &updates[..]
        else {
            panic!("{updates:#?}");
        };
        assert_eq!(me.num, 0x015b_8900);
        let me_user = me.user.as_ref().unwrap();
        assert_eq!(me_user.long_name, "Meshtastic 8900");
        assert_eq!(
            (me_user.hw_model.as_str(), me_user.role.as_str()),
            ("HELTEC_V3", "CLIENT")
        );
        assert_eq!(me.last_heard, Some(1_794_726_262));
        // A node heard of but never heard telling who it is.
        assert_eq!(other.user, None);
        assert_eq!((other.snr, other.hops_away), (Some(6.25), Some(2)));
        assert_eq!(ready.me, 0x015b_8900);
        assert_eq!(ready.firmware, "2.7.26");
        let radio = ready.radio.as_ref().unwrap();
        assert_eq!((radio.slot, radio.frequency_mhz), (Some(70), Some(919.375)));
        // The disabled channel is left out; the primary's empty name is
        // the preset's.
        assert_eq!(
            ready.channels,
            [(0, "MediumFast".to_string()), (1, "Haifa".to_string())]
        );
    }

    #[test]
    fn another_requests_end_is_not_ours() {
        let mut session = Session::new(77);
        let updates = session.on_bytes(&config_stream(78), 1000);
        assert!(!updates.iter().any(|u| matches!(u, MeshUpdate::Ready(_))));
    }

    fn packet(payload: mesh_packet::PayloadVariant) -> proto::MeshPacket {
        proto::MeshPacket {
            from: 0xbfb5_4553,
            to: BROADCAST,
            channel: 0,
            id: 0x1234,
            rx_snr: 6.25,
            rx_rssi: -98,
            hop_start: 7,
            hop_limit: 5,
            relay_node: 0x3a,
            payload_variant: Some(payload),
            ..proto::MeshPacket::default()
        }
    }

    fn data(port: PortNum, payload: Vec<u8>) -> mesh_packet::PayloadVariant {
        mesh_packet::PayloadVariant::Decoded(proto::Data {
            portnum: port as i32,
            payload,
            ..proto::Data::default()
        })
    }

    #[test]
    fn a_packet_tells_its_hops_its_last_hop_and_what_it_is() {
        let mut session = Session::new(77);
        let nodeinfo = user("!bfb54553", "Haifa Gate", "HG1").encode_to_vec();
        let mut stream = framed(from_radio::PayloadVariant::Packet(packet(data(
            PortNum::NodeinfoApp,
            nodeinfo,
        ))));
        stream.extend(framed(from_radio::PayloadVariant::Packet(packet(data(
            PortNum::TelemetryApp,
            vec![1, 2, 3],
        )))));
        // Heard while no client was connected: the node kept it, and its
        // time is the node's.
        let mut queued = packet(data(PortNum::TelemetryApp, vec![]));
        queued.rx_time = 1500;
        stream.extend(framed(from_radio::PayloadVariant::Packet(queued)));
        let mut encrypted = packet(mesh_packet::PayloadVariant::Encrypted(vec![9; 20]));
        encrypted.channel = 0x8b;
        // From firmware that does not tell how many hops it may take.
        encrypted.hop_start = 0;
        stream.extend(framed(from_radio::PayloadVariant::Packet(encrypted)));
        let updates = session.on_bytes(&stream, 2000);
        let packets: Vec<&Packet> = updates
            .iter()
            .map(|u| match u {
                MeshUpdate::Packet(p) => p,
                other => panic!("{other:?}"),
            })
            .collect();
        let first = packets[0];
        assert_eq!(
            (first.received, first.from, first.to),
            (2000, 0xbfb5_4553, BROADCAST)
        );
        assert_eq!((first.snr, first.rssi), (6.25, -98));
        assert_eq!(
            (first.hops, first.hop_start, first.relay),
            (Some(2), 7, 0x3a)
        );
        let Content::User(who) = &first.content else {
            panic!("{first:?}");
        };
        assert_eq!(
            (who.short_name.as_str(), who.long_name.as_str()),
            ("HG1", "Haifa Gate")
        );
        assert_eq!(
            packets[1].content,
            Content::Other {
                port: PortNum::TelemetryApp as i32,
                name: "telemetry".into()
            }
        );
        assert_eq!(packets[2].received, 1500);
        assert_eq!(packets[3].content, Content::Encrypted);
        assert_eq!((packets[3].channel, packets[3].hops), (0x8b, None));
    }

    #[test]
    fn what_the_node_made_for_its_clients_alone_is_told_apart() {
        let mut session = Session::new(77);
        let mut stream = config_stream(77);
        // Its device telemetry of every minute: never sent, so the hop
        // count it starts with was never set.
        let mut minute = packet(data(PortNum::TelemetryApp, vec![]));
        (minute.from, minute.hop_start, minute.hop_limit) = (0x015b_8900, 0, 3);
        (minute.rx_snr, minute.rx_rssi, minute.relay_node) = (0.0, 0, 0);
        // What it sent on the air, handed over too: the hops are set.
        let mut sent = minute.clone();
        sent.hop_start = 3;
        // Another node's, from firmware that does not tell its hops.
        let mut old = packet(data(PortNum::TelemetryApp, vec![]));
        old.hop_start = 0;
        for packet in [minute, sent, old] {
            stream.extend(framed(from_radio::PayloadVariant::Packet(packet)));
        }
        let app_only: Vec<bool> = session
            .on_bytes(&stream, 2000)
            .iter()
            .filter_map(|u| match u {
                MeshUpdate::Packet(p) => Some(p.app_only),
                _ => None,
            })
            .collect();
        assert_eq!(app_only, [true, false, false]);
    }

    fn queue_status(id: u32, res: i32) -> Vec<u8> {
        framed(from_radio::PayloadVariant::QueueStatus(
            proto::QueueStatus {
                res,
                free: 15,
                maxlen: 16,
                mesh_packet_id: id,
            },
        ))
    }

    #[test]
    fn the_node_queueing_a_packet_of_its_own_for_the_air_is_told() {
        let mut session = Session::new(77);
        // Before the node is done telling, nothing is ours.
        assert_eq!(session.on_bytes(&queue_status(0x10, 0), 999), []);
        session.on_bytes(&config_stream(77), 1000);
        // Kept while no client was connected and handed over at once:
        // when it was, nobody knows.
        assert_eq!(session.on_bytes(&queue_status(0x11, 0), 1001), []);
        let mut stream = queue_status(0x22, 0);
        // The answer to a heartbeat, and a packet that could not be queued.
        stream.extend(queue_status(0, 0));
        stream.extend(queue_status(0x33, 32));
        assert_eq!(
            session.on_bytes(&stream, 1060),
            [MeshUpdate::Sent(Sent { at: 1060, id: 0x22 })]
        );
    }

    #[test]
    fn the_nodes_local_stats_count_what_it_sent() {
        let mut session = Session::new(77);
        let stats = proto::Telemetry {
            time: 0,
            variant: Some(proto::telemetry::Variant::LocalStats(proto::LocalStats {
                uptime_seconds: 975,
                num_packets_tx: 3,
                num_packets_rx: 26,
                ..proto::LocalStats::default()
            })),
        };
        let mut minute = packet(data(PortNum::TelemetryApp, stats.encode_to_vec()));
        minute.from = 0x015b_8900;
        let updates = session.on_bytes(&framed(from_radio::PayloadVariant::Packet(minute)), 2000);
        let [MeshUpdate::Packet(packet)] = &updates[..] else {
            panic!("{updates:?}");
        };
        assert_eq!(
            packet.content,
            Content::LocalStats(LocalStats {
                sent: 3,
                uptime_s: 975
            })
        );
    }

    /// Haifa, rounded by the sender to 13 bits.
    fn haifa(precision_bits: u32) -> proto::Position {
        proto::Position {
            latitude_i: Some(327_941_200),
            longitude_i: Some(349_892_000),
            altitude: Some(240),
            time: 1_794_726_000,
            precision_bits,
            ..proto::Position::default()
        }
    }

    #[test]
    fn a_position_tells_the_speed_and_the_course() {
        let told = |ground_speed, ground_track| {
            let told = position(proto::Position {
                ground_speed,
                ground_track,
                ..haifa(32)
            });
            told.map(|told| (told.speed_km_h, told.course_deg))
        };
        assert_eq!(
            told(Some(54), Some(8_825_000)),
            Some((Some(54.0), Some(88.25)))
        );
        assert_eq!(told(Some(54), Some(36_000_000)), Some((Some(54.0), None)));
        assert_eq!(told(None, None), Some((None, None)));
    }

    fn metrics() -> proto::DeviceMetrics {
        proto::DeviceMetrics {
            battery_level: Some(87),
            voltage: Some(4.05),
            channel_utilization: Some(12.25),
            air_util_tx: Some(1.5),
            uptime_seconds: Some(3600),
        }
    }

    #[test]
    fn texts_positions_and_device_metrics_are_read() {
        let mut session = Session::new(77);
        let telemetry = proto::Telemetry {
            time: 0,
            variant: Some(proto::telemetry::Variant::DeviceMetrics(metrics())),
        };
        let mut nowhere = haifa(32);
        (nowhere.latitude_i, nowhere.longitude_i) = (None, None);
        let payloads = [
            data(PortNum::TextMessageApp, "shalom\nall".as_bytes().to_vec()),
            data(PortNum::PositionApp, haifa(13).encode_to_vec()),
            data(PortNum::PositionApp, haifa(32).encode_to_vec()),
            data(PortNum::PositionApp, nowhere.encode_to_vec()),
            data(PortNum::TelemetryApp, telemetry.encode_to_vec()),
        ];
        let stream: Vec<u8> = payloads
            .into_iter()
            .flat_map(|payload| framed(from_radio::PayloadVariant::Packet(packet(payload))))
            .collect();
        let contents: Vec<Content> = session
            .on_bytes(&stream, 2000)
            .into_iter()
            .map(|update| match update {
                MeshUpdate::Packet(packet) => packet.content,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(contents[0], Content::Text("shalom\nall".into()));
        let Content::Position(rounded) = &contents[1] else {
            panic!("{:?}", contents[1]);
        };
        assert_eq!(
            (rounded.latitude, rounded.longitude, rounded.altitude_m),
            (32.79412, 34.9892, Some(240))
        );
        // 13 bits keep a cell some 5.8 km across: 2.9 km off at most.
        let within = rounded.within_m.unwrap();
        assert!((within - 2918.0).abs() < 1.0, "{within}");
        let Content::Position(exact) = &contents[2] else {
            panic!("{:?}", contents[2]);
        };
        assert_eq!(exact.within_m, None);
        // A position without one: only its kind.
        assert_eq!(
            contents[3],
            Content::Other {
                port: PortNum::PositionApp as i32,
                name: "position".into()
            }
        );
        assert_eq!(
            contents[4],
            Content::Device(DeviceMetrics {
                battery: Some(87),
                voltage: Some(4.05),
                channel_utilization: Some(12.25),
                air_util_tx: Some(1.5),
            })
        );
    }

    #[test]
    fn the_nodes_database_tells_where_a_node_is_and_its_battery() {
        let mut session = Session::new(77);
        let info = proto::NodeInfo {
            num: 0xbfb5_4553,
            position: Some(haifa(32)),
            device_metrics: Some(metrics()),
            ..proto::NodeInfo::default()
        };
        let updates = session.on_bytes(&framed(from_radio::PayloadVariant::NodeInfo(info)), 2000);
        let [MeshUpdate::Node(node)] = &updates[..] else {
            panic!("{updates:?}");
        };
        let position = node.position.as_ref().unwrap();
        assert_eq!((position.latitude, position.longitude), (32.79412, 34.9892));
        assert_eq!(node.device.as_ref().unwrap().battery, Some(87));
        // Nothing told is nothing.
        let bare = session.on_bytes(
            &framed(from_radio::PayloadVariant::NodeInfo(proto::NodeInfo {
                num: 1,
                position: Some(proto::Position::default()),
                ..proto::NodeInfo::default()
            })),
            2000,
        );
        let [MeshUpdate::Node(bare)] = &bare[..] else {
            panic!("{bare:?}");
        };
        assert_eq!((&bare.position, &bare.device), (&None, &None));
    }

    #[test]
    fn a_packets_payload_is_kept_whole_and_reads_the_same_again() {
        let mut session = Session::new(77);
        let nodeinfo = user("!bfb54553", "Haifa Gate", "HG1").encode_to_vec();
        let mut decoded = data(PortNum::NodeinfoApp, nodeinfo);
        if let mesh_packet::PayloadVariant::Decoded(data) = &mut decoded {
            data.request_id = 0x99;
        }
        let mut stream = framed(from_radio::PayloadVariant::Packet(packet(decoded)));
        let sealed = packet(mesh_packet::PayloadVariant::Encrypted(vec![9; 20]));
        stream.extend(framed(from_radio::PayloadVariant::Packet(sealed)));
        let updates = session.on_bytes(&stream, 2000);
        let [MeshUpdate::Packet(first), MeshUpdate::Packet(second)] = &updates[..] else {
            panic!("{updates:?}");
        };
        let payload = first.payload.as_ref().expect("decrypted");
        assert_eq!(payload.port, PortNum::NodeinfoApp as i32);
        assert_eq!(
            proto::Data::decode(&payload.data[..]).unwrap().request_id,
            0x99
        );
        assert_eq!(read(payload), first.content);
        assert_eq!(second.payload, None);
        // What no longer decodes is told by its port.
        let broken = Payload {
            port: PortNum::TextMessageApp as i32,
            data: vec![0xff; 3],
        };
        assert_eq!(
            read(&broken),
            Content::Other {
                port: PortNum::TextMessageApp as i32,
                name: "text message".into()
            }
        );
    }

    #[test]
    fn ports_have_short_names_and_unknown_ones_their_number() {
        assert_eq!(port_name(PortNum::TextMessageApp as i32), "text message");
        assert_eq!(port_name(PortNum::NeighborinfoApp as i32), "neighborinfo");
        assert_eq!(port_name(PortNum::AtakPlugin as i32), "atak plugin");
        assert_eq!(port_name(12345), "port 12345");
    }

    #[test]
    fn what_does_not_decode_is_skipped() {
        let mut session = Session::new(77);
        let mut stream = frame::encode(&[0xff; 10]);
        stream.extend(config_stream(77));
        let updates = session.on_bytes(&stream, 1000);
        assert_eq!(updates.len(), 3);
    }
}
