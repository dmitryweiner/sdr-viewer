//! The Meshtastic pulse's state: the nodes `meshtasticd` knows and the
//! packets heard from each in the last day, of this run and kept by
//! earlier ones (and what the node handed this app alone), on a time axis
//! of the wall clock
//! (Unix seconds) whose columns begin on whole minutes (or whatever a
//! column stands for), so that the whole pulse steps at once; when the app
//! was listening; the order, what is shown, the selection and the time
//! scale. No drawing here.

use std::collections::{HashMap, VecDeque};

use crate::axis::TimeAxis;
use crate::map::{Kind, MapView, Marker, Motion};

use sdr_gps::Place;
use sdr_mesh::update::{
    Content, DeviceMetrics, LocalStats, MeshUpdate, Node, NodeUser, Packet, Position, Ready,
};

/// The scale the pulse opens with, of `axis::SCALES`: a node speaks
/// every few minutes.
const FIRST_SCALE: usize = 2;

/// A node is active when it was heard in the last so many seconds: a
/// node that is on tells its position every 15 minutes, by default.
pub const ACTIVE_S: u64 = 15 * 60;

/// How far back each node's packets are kept.
pub const HISTORY_S: u64 = 24 * 3600;

/// And at most so many of them.
const MAX_TICKS: usize = 10_000;

/// The texts the feed keeps, the newest.
pub const MAX_TEXTS: usize = 200;

/// The numbers of the node's last packets sent, so that one told twice
/// (queued, then its copy) is one.
const SENT_IDS: usize = 32;

/// The connection to `meshtasticd`.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// Not asked for: the app was started without `--mesh`.
    Off,
    Connecting(String),
    Connected,
    /// Gone, or never there, and why; the client tries again, and the link
    /// stays lost until one of its tries succeeds.
    Lost(String),
}

/// The order of the nodes after the node itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    /// The last heard first.
    #[default]
    Heard,
    /// The fewest hops first, the unknown last.
    Hops,
}

/// One node of the pulse.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeRow {
    pub num: u32,
    pub user: Option<NodeUser>,
    /// When it was last heard, by the node's database or a packet since.
    pub last_heard: Option<u64>,
    /// Of the last packet heard from it.
    pub snr: Option<f32>,
    pub rssi: Option<i32>,
    pub hops: Option<u32>,
    /// Its last packet, heard or for this app only.
    pub last: Option<Packet>,
    /// When its packets heard arrived, oldest first.
    times: VecDeque<u64>,
    /// When the node handed this app what it made for its clients alone
    /// (`Packet::app_only`): no packet heard, never on the air.
    app_only_times: VecDeque<u64>,
    /// When the node itself queued packets of its own for the air, or
    /// handed over a copy of one; the numbers of the last of them.
    sent_times: VecDeque<u64>,
    sent_ids: VecDeque<u32>,
    pub last_sent: Option<u64>,
    /// The node's own count of what it sent, the last time it told it.
    pub tx_count: Option<TxCount>,
    /// Where it last told it was, and its last device metrics, each with
    /// when it told it, if known.
    pub position: Option<(Position, Option<u64>)>,
    pub device: Option<(DeviceMetrics, Option<u64>)>,
}

/// What earlier runs kept, as the pulse takes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct History {
    /// The node they listened to last.
    pub me: Option<u32>,
    /// When they listened.
    pub listened: Vec<(u64, u64)>,
    /// The texts of the days before, for the feed alone, the oldest first.
    pub texts: Vec<Packet>,
    /// The packets of the last day and the node's own queued, the oldest
    /// first.
    pub told: Vec<MeshUpdate>,
    /// When the user last erased the nodes.
    pub erased: Option<u64>,
}

/// What the node counts of its own transmissions, in its local stats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TxCount {
    /// When it counted, and when it had started: Unix seconds.
    pub at: u64,
    pub started: u64,
    /// Packets sent on the air since it started, acknowledgements too.
    pub since_start: u32,
    /// How many since its count before, and when that was: none before a
    /// second count, nor after it started again.
    pub since_last: Option<(u32, u64)>,
    uptime_s: u32,
}

impl NodeRow {
    fn new(num: u32) -> Self {
        NodeRow {
            num,
            user: None,
            last_heard: None,
            snr: None,
            rssi: None,
            hops: None,
            last: None,
            times: VecDeque::new(),
            app_only_times: VecDeque::new(),
            sent_times: VecDeque::new(),
            sent_ids: VecDeque::new(),
            last_sent: None,
            tx_count: None,
            position: None,
            device: None,
        }
    }

    /// A packet the node itself sent: one, however often it is told.
    fn note_sent(&mut self, at: u64, id: u32) {
        if self.sent_ids.contains(&id) {
            return;
        }
        if self.sent_ids.len() == SENT_IDS {
            self.sent_ids.pop_front();
        }
        self.sent_ids.push_back(id);
        keep(&mut self.sent_times, at);
        self.last_sent = self.last_sent.max(Some(at));
    }

    fn count_tx(&mut self, at: u64, stats: LocalStats) {
        let since_last = self
            .tx_count
            .filter(|count| stats.uptime_s > count.uptime_s && stats.sent >= count.since_start)
            .map(|count| (stats.sent - count.since_start, count.at));
        self.tx_count = Some(TxCount {
            at,
            started: at.saturating_sub(u64::from(stats.uptime_s)),
            since_start: stats.sent,
            since_last,
            uptime_s: stats.uptime_s,
        });
    }

    /// "!bfb54553" when it has not told its own id.
    pub fn id(&self) -> String {
        self.user
            .as_ref()
            .map_or_else(|| format!("!{:08x}", self.num), |user| user.id.clone())
    }
}

#[derive(Debug, Clone)]
pub struct MeshView {
    pub link: Link,
    /// What the node told when it was last connected.
    pub ready: Option<Ready>,
    /// The node's own number: told by it, or by what earlier runs kept.
    me: Option<u32>,
    /// Whether what it tells is kept in the database.
    pub kept: bool,
    /// The command that starts `meshtasticd`, when it is this machine's:
    /// told while it does not answer.
    pub starter: Option<String>,
    nodes: Vec<NodeRow>,
    /// Who the nodes are that were erased: a node heard again has its name.
    names: HashMap<u32, NodeUser>,
    /// When the user last erased the nodes: one heard only before is no row.
    erased: Option<u64>,
    /// The texts heard, the oldest first.
    texts: VecDeque<Packet>,
    /// When the app was connected: from each `Ready` to the next loss.
    listened: Vec<(u64, Option<u64>)>,
    order: Order,
    active_only: bool,
    /// The list was started afresh then: nothing before it is shown.
    since: Option<u64>,
    selected: Option<u32>,
    axis: TimeAxis,
    /// Where we are, by the GPS: the distances are from here.
    here: Option<Place>,
    /// The nodes on a map (`v`) in place of the list.
    pub map: MapView,
}

/// A node's position this recent is bright on the map: one that is on
/// tells it every 15 minutes, by default.
const FRESH_S: u64 = 15 * 60;

impl MeshView {
    /// A view that will hear from `meshtasticd`, or not (`Link::Off`).
    pub fn new(link: Link) -> Self {
        MeshView {
            link,
            ready: None,
            me: None,
            kept: false,
            starter: None,
            nodes: Vec::new(),
            names: HashMap::new(),
            erased: None,
            texts: VecDeque::new(),
            listened: Vec::new(),
            order: Order::default(),
            active_only: false,
            since: None,
            selected: None,
            axis: TimeAxis::new(FIRST_SCALE),
            here: None,
            map: MapView::default(),
        }
    }

    pub fn on_update(&mut self, update: MeshUpdate) {
        match update {
            MeshUpdate::Connecting(_) if matches!(self.link, Link::Lost(_)) => {}
            MeshUpdate::Connecting(addr) => self.link = Link::Connecting(addr),
            MeshUpdate::Ready(ready) => {
                self.link = Link::Connected;
                self.me = Some(ready.me);
                self.row_mut(ready.me);
                self.ready = Some(ready);
                if !matches!(self.listened.last(), Some((_, None))) {
                    self.listened.push((self.axis.now(), None));
                }
            }
            MeshUpdate::Lost(why) => {
                self.link = Link::Lost(why);
                if let Some((_, end @ None)) = self.listened.last_mut() {
                    *end = Some(self.axis.now());
                }
            }
            MeshUpdate::Node(node) => self.on_node(node),
            MeshUpdate::Packet(packet) => self.on_packet(packet),
            MeshUpdate::Sent(sent) => {
                if let Some(me) = self.me {
                    self.row_mut(me).note_sent(sent.at, sent.id);
                }
            }
        }
    }

    /// What earlier runs kept, before the node answers.
    pub fn load_history(&mut self, history: History) {
        self.me = history.me;
        self.erased = history.erased;
        let listened = history.listened.into_iter();
        let listened = listened.map(|(on, off)| (on, Some(off)));
        self.listened.splice(0..0, listened);
        for text in history.texts {
            self.note_text(text);
        }
        for update in history.told {
            self.on_update(update);
        }
    }

    /// The node's own number, once known.
    pub fn me(&self) -> Option<u32> {
        self.me
    }

    /// A node of the database: what was heard here stays, unless the node
    /// heard it since.
    fn on_node(&mut self, node: Node) {
        let before = self
            .erased
            .is_some_and(|erased| node.last_heard.is_none_or(|heard| heard < erased));
        if before && Some(node.num) != self.me {
            // Heard of only before the nodes were erased: its name is kept,
            // for when it is heard again.
            if let Some(user) = node.user {
                match self.nodes.iter_mut().find(|row| row.num == node.num) {
                    Some(row) => row.user = Some(user),
                    None => {
                        self.names.insert(node.num, user);
                    }
                }
            }
            return;
        }
        let row = self.row_mut(node.num);
        if node.user.is_some() {
            row.user = node.user;
        }
        if before {
            // The node itself, before the erasing: only who it is.
            return;
        }
        if row.times.is_empty() || node.last_heard > row.times.back().copied() {
            row.snr = node.snr;
            row.hops = node.hops_away;
        }
        row.last_heard = row.last_heard.max(node.last_heard);
        // The node's database has the last it heard, here or not; if it
        // is what was heard here, that tells when.
        if let Some(position) = node.position
            && row
                .position
                .as_ref()
                .is_none_or(|(ours, _)| *ours != position)
        {
            row.position = Some((position, None));
        }
        if let Some(device) = node.device
            && row.device.as_ref().is_none_or(|(ours, _)| *ours != device)
        {
            row.device = Some((device, None));
        }
    }

    fn on_packet(&mut self, packet: Packet) {
        let own = self.me == Some(packet.from);
        if let Content::Text(_) = &packet.content {
            self.note_text(packet.clone());
        }
        let row = self.row_mut(packet.from);
        let received = packet.received;
        match &packet.content {
            Content::User(user) => row.user = Some(user.clone()),
            Content::Position(position) => newest(&mut row.position, position, received),
            Content::Device(device) => newest(&mut row.device, device, received),
            _ => {}
        }
        if packet.app_only {
            keep(&mut row.app_only_times, packet.received);
            if let Content::LocalStats(stats) = packet.content {
                row.count_tx(packet.received, stats);
            }
        } else if own {
            // A copy of what the node sent: nothing was received.
            row.note_sent(packet.received, packet.id);
        } else {
            row.last_heard = row.last_heard.max(Some(packet.received));
            // Via MQTT nothing is measured.
            if packet.snr != 0.0 || packet.rssi != 0 {
                row.snr = Some(packet.snr);
                row.rssi = Some(packet.rssi);
            }
            if packet.hops.is_some() {
                row.hops = packet.hops;
            }
            keep(&mut row.times, packet.received);
        }
        row.last = Some(packet);
    }

    /// Into the feed in the order heard: what `meshtasticd` kept comes late.
    fn note_text(&mut self, text: Packet) {
        let at = self
            .texts
            .partition_point(|other| other.received <= text.received);
        self.texts.insert(at, text);
        if self.texts.len() > MAX_TEXTS {
            self.texts.pop_front();
        }
    }

    /// The last `count` texts, the oldest first; none from before the list
    /// was started afresh.
    pub fn texts(&self, count: usize) -> Vec<&Packet> {
        let from = self.since.unwrap_or(0);
        let shown: Vec<&Packet> = self
            .texts
            .iter()
            .filter(|text| text.received >= from)
            .collect();
        shown[shown.len().saturating_sub(count)..].to_vec()
    }

    /// The same of the node `num` alone.
    pub fn texts_from(&self, num: u32, count: usize) -> Vec<&Packet> {
        let from = self.since.unwrap_or(0);
        let shown: Vec<&Packet> = self
            .texts
            .iter()
            .filter(|text| text.from == num && text.received >= from)
            .collect();
        shown[shown.len().saturating_sub(count)..].to_vec()
    }

    /// Forgets every node and all that was heard of them, but who they
    /// are: one heard again comes back by its name. The node itself stays,
    /// emptied, and the app listens from now on. Returns how many nodes
    /// there were.
    pub fn erase(&mut self) -> usize {
        let gone = self.nodes.len();
        for row in self.nodes.drain(..) {
            if let Some(user) = row.user {
                self.names.insert(row.num, user);
            }
        }
        if let Some(me) = self.me {
            self.row_mut(me);
        }
        self.texts.clear();
        self.listened.retain(|&(_, off)| off.is_none());
        for (on, _) in &mut self.listened {
            *on = self.axis.now();
        }
        self.erased = Some(self.axis.now());
        self.selected = None;
        gone
    }

    /// When the nodes were last erased.
    pub fn erased(&self) -> Option<u64> {
        self.erased
    }

    /// Where we are, by the GPS, while it has a fix.
    pub fn set_here(&mut self, here: Option<Place>) {
        self.here = here;
    }

    /// The nodes that told where they are, as the map shows them, in the
    /// list's order; and how many of the list told no place.
    pub fn markers(&self) -> (Vec<Marker>, usize) {
        let rows = self.rows();
        let selected = self.selected_row();
        let now = self.now();
        let markers: Vec<Marker> = (rows.iter().enumerate())
            .filter_map(|(at, row)| {
                let (position, told) = row.position.as_ref()?;
                let when = told.or(row.last_heard)?;
                Some(Marker {
                    place: place(position),
                    label: row
                        .user
                        .as_ref()
                        .map_or_else(|| row.id(), |user| user.short_name.clone()),
                    kind: if Some(row.num) == self.me {
                        Kind::Own
                    } else {
                        Kind::Node
                    },
                    fresh: now.saturating_sub(when) <= FRESH_S,
                    selected: selected == Some(at),
                    motion: (position.speed_km_h.zip(position.course_deg))
                        .and_then(|(km_h, course)| Motion::new(km_h, course)),
                    altitude_m: None,
                    trail: Vec::new(),
                })
            })
            .collect();
        let unplaced = rows.len() - markers.len();
        (markers, unplaced)
    }

    /// Where we are, by the GPS, while it has a fix.
    pub fn here(&self) -> Option<Place> {
        self.here
    }

    /// How far `row` is from us when the GPS has a fix, else from the
    /// node itself when it told where; the node itself is here.
    pub fn distance_m(&self, row: &NodeRow) -> Option<f64> {
        let me = self.me.filter(|&me| me != row.num)?;
        let here = match self.here {
            Some(here) => here,
            None => {
                let node = self.nodes.iter().find(|node| node.num == me)?;
                place(&node.position.as_ref()?.0)
            }
        };
        Some(sdr_gps::distance_m(here, place(&row.position.as_ref()?.0)))
    }

    fn row_mut(&mut self, num: u32) -> &mut NodeRow {
        let at = match self.nodes.iter().position(|node| node.num == num) {
            Some(at) => at,
            None => {
                let mut row = NodeRow::new(num);
                row.user = self.names.get(&num).cloned();
                self.nodes.push(row);
                self.nodes.len() - 1
            }
        };
        &mut self.nodes[at]
    }

    /// The wall clock, Unix seconds: where the pulse's right edge is.
    pub fn set_now(&mut self, now: u64) {
        self.axis.set_now(now);
    }

    pub fn now(&self) -> u64 {
        self.axis.now()
    }

    /// The offset of the local time from UTC, for the clock's marks.
    pub fn set_utc_offset(&mut self, seconds: i32) {
        self.axis.set_utc_offset(seconds);
    }

    /// The pulse's time axis.
    pub fn axis(&self) -> &TimeAxis {
        &self.axis
    }

    /// "14:30": the local time of day at `unix_s`.
    pub fn time_of_day(&self, unix_s: u64) -> String {
        self.axis.time_of_day(unix_s)
    }

    /// The node itself first, then the others that are shown, in the
    /// order chosen.
    pub fn rows(&self) -> Vec<&NodeRow> {
        let me = self.me;
        let from = self.shown_from();
        let mut rows: Vec<&NodeRow> = self
            .nodes
            .iter()
            .filter(|row| {
                Some(row.num) == me
                    || from.is_none_or(|from| row.last_heard.is_some_and(|heard| heard >= from))
            })
            .collect();
        rows.sort_by_key(|row| {
            let own = Some(row.num) == me;
            let hops = match self.order {
                Order::Heard => None,
                Order::Hops => Some(row.hops.unwrap_or(u32::MAX)),
            };
            (!own, hops, std::cmp::Reverse(row.last_heard), row.num)
        });
        rows
    }

    /// Nodes heard before this are not shown, if any are not.
    fn shown_from(&self) -> Option<u64> {
        let active = self
            .active_only
            .then(|| self.axis.now().saturating_sub(ACTIVE_S));
        active.max(self.since)
    }

    /// How many nodes there are, shown or not.
    pub fn known(&self) -> usize {
        self.nodes.len()
    }

    /// Packets heard from `row` per column, `columns` of them up to the
    /// one now is in, the oldest first; none from before the list was
    /// started afresh.
    pub fn cells(&self, row: &NodeRow, columns: usize) -> Vec<u32> {
        self.count(&row.times, columns)
    }

    /// The same of what the node handed this app only.
    pub fn app_only_cells(&self, row: &NodeRow, columns: usize) -> Vec<u32> {
        self.count(&row.app_only_times, columns)
    }

    /// The same of what the node itself sent.
    pub fn sent_cells(&self, row: &NodeRow, columns: usize) -> Vec<u32> {
        self.count(&row.sent_times, columns)
    }

    /// How many packets were heard from `row` in the last day, or since
    /// the list was started afresh (`span_name`).
    pub fn packets(&self, row: &NodeRow) -> usize {
        self.in_span(&row.times)
    }

    /// The same of what the node itself sent.
    pub fn sent(&self, row: &NodeRow) -> usize {
        self.in_span(&row.sent_times)
    }

    /// The same of what the node handed this app only.
    pub fn app_only(&self, row: &NodeRow) -> usize {
        self.in_span(&row.app_only_times)
    }

    /// "in 24 h", or "since 14:30" when the list was started afresh then.
    pub fn span_name(&self) -> String {
        match self.since {
            Some(since) if since >= self.day_ago() => format!("since {}", self.time_of_day(since)),
            _ => "in 24 h".into(),
        }
    }

    fn in_span(&self, times: &VecDeque<u64>) -> usize {
        let from = self.since.unwrap_or(0).max(self.day_ago());
        times
            .iter()
            .filter(|&&time| (from..=self.axis.now()).contains(&time))
            .count()
    }

    fn day_ago(&self) -> u64 {
        self.axis.now().saturating_sub(HISTORY_S)
    }

    fn count(&self, times: &VecDeque<u64>, columns: usize) -> Vec<u32> {
        self.axis.count(times, self.since.unwrap_or(0), columns)
    }

    /// Which of `columns` the app was listening in, for a while at least:
    /// the others hold only what `meshtasticd` kept for it meanwhile, which
    /// is not all it heard, or nothing.
    pub fn listened(&self, columns: usize) -> Vec<bool> {
        let from = self.since.unwrap_or(0);
        (0..columns)
            .map(|column| {
                let (start, end) = self.axis.column_span(column, columns);
                end > from
                    && self
                        .listened
                        .iter()
                        .any(|&(on, off)| on < end && off.unwrap_or(self.axis.now()) >= start)
            })
            .collect()
    }

    /// The clock on the axis: the columns of `columns` that begin on a
    /// round time of day, and that time.
    pub fn marks(&self, columns: usize) -> Vec<(usize, String)> {
        self.axis.marks(columns)
    }

    /// How many nodes a packet was heard from, in the last day or since
    /// the list was started afresh.
    pub fn heard(&self) -> usize {
        let heard = self.nodes.iter().filter(|node| self.packets(node) > 0);
        heard.count()
    }

    pub fn seconds_per_column(&self) -> u64 {
        self.axis.seconds_per_column()
    }

    /// "10 s", "5 m", "1 h": what a column stands for.
    pub fn scale_name(&self) -> String {
        self.axis.scale_name()
    }

    pub fn zoom_in(&mut self) {
        self.axis.zoom_in();
    }

    pub fn zoom_out(&mut self) {
        self.axis.zoom_out();
    }

    pub fn order(&self) -> Order {
        self.order
    }

    pub fn next_order(&mut self) {
        self.order = match self.order {
            Order::Heard => Order::Hops,
            Order::Hops => Order::Heard,
        };
    }

    /// Only the nodes heard in the last `ACTIVE_S`, or all.
    pub fn active_only(&self) -> bool {
        self.active_only
    }

    pub fn toggle_active(&mut self) {
        self.active_only = !self.active_only;
    }

    /// When the list was last started afresh.
    pub fn since(&self) -> Option<u64> {
        self.since
    }

    /// Shows only the nodes heard from now on, and their packets: as if the
    /// app had started now. Nothing is forgotten — names stay known.
    pub fn start_afresh(&mut self) {
        self.since = Some(self.axis.now());
    }

    /// The node that relayed a packet, told by the last byte of its
    /// number: only when one known node alone ends in it.
    pub fn relayed_by(&self, relay: u8) -> Option<&NodeRow> {
        if relay == 0 {
            return None;
        }
        let mut ending = self
            .nodes
            .iter()
            .filter(|node| node.num & 0xff == u32::from(relay));
        let first = ending.next()?;
        ending.next().is_none().then_some(first)
    }

    /// The name of the channel a packet came on: the node's own, or its
    /// hash when the node has no key for it.
    pub fn channel_name(&self, packet: &Packet) -> String {
        if packet.content == Content::Encrypted {
            return format!("hash 0x{:02x}, no key", packet.channel);
        }
        let channels = self
            .ready
            .as_ref()
            .map_or(&[][..], |ready| &ready.channels[..]);
        channels
            .iter()
            .find(|(index, _)| *index == packet.channel)
            .map_or_else(
                || format!("channel {}", packet.channel),
                |(_, name)| name.clone(),
            )
    }

    /// The selected node, while it is shown.
    pub fn selected(&self) -> Option<&NodeRow> {
        let selected = self.selected?;
        self.rows().into_iter().find(|row| row.num == selected)
    }

    pub fn selected_row(&self) -> Option<usize> {
        let selected = self.selected?;
        self.rows().iter().position(|row| row.num == selected)
    }

    /// Moves the selection by rows; it appears on the first row.
    pub fn move_selection(&mut self, by: isize) {
        let rows = self.rows();
        let Some(last) = rows.len().checked_sub(1) else {
            return;
        };
        let row = match self.selected_row() {
            Some(row) => row.saturating_add_signed(by).min(last),
            None => 0,
        };
        self.selected = Some(rows[row].num);
    }

    pub fn release(&mut self) {
        self.selected = None;
    }
}

/// `told` at `at`, unless what is kept was told later.
fn newest<T: Clone>(kept: &mut Option<(T, Option<u64>)>, told: &T, at: u64) {
    if kept
        .as_ref()
        .and_then(|(_, when)| *when)
        .is_none_or(|when| when <= at)
    {
        *kept = Some((told.clone(), Some(at)));
    }
}

/// Where a position is.
fn place(position: &Position) -> Place {
    Place {
        latitude: position.latitude,
        longitude: position.longitude,
    }
}

/// Adds `time` to a row's times, and lets go of what is older than the
/// history or beyond its count.
fn keep(times: &mut VecDeque<u64>, time: u64) {
    times.push_back(time);
    while times.len() > MAX_TICKS || times.front().is_some_and(|&t| t + HISTORY_S < time) {
        times.pop_front();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sdr_mesh::lora::Radio;
    use sdr_mesh::update::{BROADCAST, LocalStats, Sent};

    pub(crate) const ME: u32 = 0x015b_8900;
    pub(crate) const GATE: u32 = 0xbfb5_4553;
    pub(crate) const FAR: u32 = 0x4339_6f6c;

    pub(crate) fn who(num: u32, short: &str, long: &str) -> NodeUser {
        NodeUser {
            id: format!("!{num:08x}"),
            long_name: long.into(),
            short_name: short.into(),
            hw_model: "HELTEC_V3".into(),
            role: "CLIENT".into(),
        }
    }

    pub(crate) fn ready() -> Ready {
        Ready {
            me: ME,
            firmware: "2.7.26".into(),
            radio: Some(Radio {
                region: "US".into(),
                preset: "MediumFast".into(),
                slot: Some(70),
                frequency_mhz: Some(919.375),
            }),
            channels: vec![(0, "MediumFast".into()), (1, "Haifa".into())],
        }
    }

    pub(crate) fn packet(from: u32, received: u64, content: Content) -> Packet {
        Packet {
            received,
            from,
            to: BROADCAST,
            channel: 0,
            id: 1,
            snr: -9.5,
            rssi: -115,
            hops: Some(2),
            hop_start: 5,
            relay: 0x6c,
            via_mqtt: false,
            app_only: false,
            content,
            payload: None,
        }
    }

    /// The node's device telemetry of every minute, as `meshtasticd`
    /// hands it to the app: not received, never sent.
    pub(crate) fn app_only(received: u64) -> Packet {
        let mut minute = packet(ME, received, telemetry());
        (minute.snr, minute.rssi, minute.hops) = (0.0, 0, None);
        (minute.hop_start, minute.relay, minute.app_only) = (0, 0, true);
        minute
    }

    pub(crate) fn telemetry() -> Content {
        Content::Other {
            port: 67,
            name: "telemetry".into(),
        }
    }

    /// The device's node, a gateway heard twice and a far node once,
    /// at 10:00:00 on the wall clock (UTC); the app has listened since
    /// 9:51:40, what came before is what `meshtasticd` kept for it.
    pub(crate) fn view() -> MeshView {
        let mut view = MeshView::new(Link::Connecting("localhost:4403".into()));
        view.set_now(35_500);
        for update in [
            MeshUpdate::Node(Node {
                num: ME,
                user: Some(who(ME, "8900", "Meshtastic 8900")),
                last_heard: Some(36_000),
                snr: None,
                hops_away: None,
                via_mqtt: false,
                position: None,
                device: None,
            }),
            // Heard of before the run, without a name.
            MeshUpdate::Node(Node {
                num: GATE,
                user: None,
                last_heard: Some(30_000),
                snr: Some(-13.25),
                hops_away: Some(3),
                via_mqtt: false,
                position: None,
                device: None,
            }),
            MeshUpdate::Ready(ready()),
            MeshUpdate::Packet(packet(
                GATE,
                35_000,
                Content::User(who(GATE, "HG1", "Haifa Gate")),
            )),
            MeshUpdate::Packet(packet(GATE, 35_950, telemetry())),
            MeshUpdate::Packet(packet(FAR, 33_000, Content::Encrypted)),
        ] {
            view.on_update(update);
        }
        view.set_now(36_000);
        view
    }

    #[test]
    fn the_link_follows_the_client() {
        let mut view = MeshView::new(Link::Off);
        view.on_update(MeshUpdate::Connecting("node:4403".into()));
        assert_eq!(view.link, Link::Connecting("node:4403".into()));
        view.on_update(MeshUpdate::Ready(ready()));
        assert_eq!(view.link, Link::Connected);
        view.on_update(MeshUpdate::Lost("refused".into()));
        assert_eq!(view.link, Link::Lost("refused".into()));
        // What the node told stays while it is away.
        assert_eq!(view.ready, Some(ready()));
    }

    #[test]
    fn nodes_are_the_databases_and_those_heard_since() {
        let view = view();
        let rows = view.rows();
        let nums: Vec<u32> = rows.iter().map(|row| row.num).collect();
        assert_eq!(nums, [ME, GATE, FAR]);
        let gate = rows[1];
        // Its node info named it; its last packet tells the rest.
        assert_eq!(gate.user.as_ref().unwrap().short_name, "HG1");
        assert_eq!((gate.last_heard, view.packets(gate)), (Some(35_950), 2));
        assert_eq!(
            (gate.snr, gate.rssi, gate.hops),
            (Some(-9.5), Some(-115), Some(2))
        );
        assert_eq!(gate.last.as_ref().unwrap().content, telemetry());
        assert_eq!(rows[2].id(), "!43396f6c");
        assert_eq!(view.heard(), 2);
    }

    #[test]
    fn a_new_connections_database_does_not_undo_what_was_heard() {
        let mut view = view();
        view.on_update(MeshUpdate::Node(Node {
            num: GATE,
            user: None,
            last_heard: Some(30_000),
            snr: Some(-13.25),
            hops_away: Some(3),
            via_mqtt: false,
            position: None,
            device: None,
        }));
        let gate = view.rows()[1];
        assert_eq!(gate.user.as_ref().unwrap().short_name, "HG1");
        assert_eq!(
            (gate.last_heard, gate.snr, gate.hops),
            (Some(35_950), Some(-9.5), Some(2))
        );
    }

    #[test]
    fn a_nodes_own_packets_measure_nothing_and_are_never_heard() {
        let mut view = view();
        let mut own = packet(ME, 35_990, telemetry());
        (own.snr, own.rssi, own.hops) = (0.0, 0, Some(0));
        view.on_update(MeshUpdate::Packet(own));
        let me = view.rows()[0];
        assert_eq!((me.snr, me.rssi, me.hops), (None, None, None));
        // A copy of what it sent.
        assert_eq!((view.packets(me), view.sent(me)), (0, 1));
        assert_eq!(me.last_heard, Some(36_000));
        assert_eq!(view.heard(), 2);
    }

    #[test]
    fn what_only_the_app_got_is_no_packet_heard_and_has_marks_of_its_own() {
        let mut view = view();
        // Its device telemetry of 9:58:20 and 9:59:20.
        for at in [35_900, 35_960] {
            view.on_update(MeshUpdate::Packet(app_only(at)));
        }
        let me = view.rows()[0].clone();
        assert_eq!(
            (view.packets(&me), view.sent(&me), view.app_only(&me)),
            (0, 0, 2)
        );
        assert_eq!(view.heard(), 2);
        assert_eq!(view.cells(&me, 20), [0; 20]);
        assert_eq!(view.app_only_cells(&me, 20)[17..], [1, 1, 0]);
        // The card tells it as the last.
        assert!(me.last.as_ref().unwrap().app_only);
        // Started afresh, the app's own go too.
        view.start_afresh();
        assert_eq!(view.app_only_cells(&me, 20), [0; 20]);
    }

    #[test]
    fn what_the_node_sent_is_a_mark_of_its_own_once_a_packet() {
        let mut view = view();
        // Queued at 9:59:30 and its copy right after; then the copy of one
        // whose queue status the app was not told.
        view.on_update(MeshUpdate::Sent(Sent {
            at: 35_970,
            id: 0x77,
        }));
        let mut copy = packet(ME, 35_971, telemetry());
        copy.id = 0x77;
        view.on_update(MeshUpdate::Packet(copy));
        view.on_update(MeshUpdate::Sent(Sent {
            at: 35_972,
            id: 0x77,
        }));
        let mut untold = packet(ME, 35_500, telemetry());
        untold.id = 0x78;
        view.on_update(MeshUpdate::Packet(untold));
        let me = view.rows()[0].clone();
        assert_eq!(
            (view.sent(&me), view.packets(&me), view.app_only(&me)),
            (2, 0, 0)
        );
        assert_eq!(me.last_sent, Some(35_970));
        assert_eq!(view.heard(), 2);
        let cells = view.sent_cells(&me, 20);
        assert_eq!((cells[18], cells[10], cells.iter().sum::<u32>()), (1, 1, 2));
        assert_eq!(view.cells(&me, 20), [0; 20]);
    }

    #[test]
    fn the_nodes_own_count_tells_what_it_sent_since_the_count_before() {
        let mut view = view();
        let stats = |at, sent, uptime_s| {
            let mut minute = app_only(at);
            minute.content = Content::LocalStats(LocalStats { sent, uptime_s });
            MeshUpdate::Packet(minute)
        };
        assert_eq!(view.rows()[0].tx_count, None);
        // Up since 9:30:00, 75 s at 9:31:15: one sent so far.
        view.on_update(stats(34_275, 1, 75));
        let count = view.rows()[0].tx_count.unwrap();
        assert_eq!(
            (count.at, count.started, count.since_start, count.since_last),
            (34_275, 34_200, 1, None)
        );
        view.on_update(stats(35_175, 3, 975));
        let count = view.rows()[0].tx_count.unwrap();
        assert_eq!(
            (count.since_start, count.since_last),
            (3, Some((2, 34_275)))
        );
        // Started again: nothing to compare with.
        view.on_update(stats(35_900, 1, 60));
        let count = view.rows()[0].tx_count.unwrap();
        assert_eq!(
            (count.started, count.since_start, count.since_last),
            (35_840, 1, None)
        );
        assert_eq!(view.app_only(view.rows()[0]), 3);
    }

    #[test]
    fn columns_begin_on_the_clocks_minutes_so_the_pulse_steps_at_once() {
        let mut view = view();
        let gate = view.rows()[1].clone();
        // 9:59:10 is in the minute before 10:00, 9:43:20 17 minutes back.
        let cells = view.cells(&gate, 20);
        assert_eq!(cells.len(), 20);
        assert_eq!(cells[18], 1);
        assert_eq!(cells[2], 1);
        assert_eq!(cells.iter().sum::<u32>(), 2);
        // A second before 10:00 the newer was in the minute of now; until
        // 10:01 nothing moves, then both move together.
        view.set_now(35_999);
        assert_eq!(view.cells(&gate, 20)[19], 1);
        view.set_now(36_059);
        assert_eq!(view.cells(&gate, 20), cells);
        view.set_now(36_060);
        let moved = view.cells(&gate, 20);
        assert_eq!((moved[17], moved[1]), (1, 1));
        view.set_now(36_000);
        view.zoom_out();
        assert_eq!(view.seconds_per_column(), 300);
        assert_eq!(view.scale_name(), "5 m");
        assert_eq!(view.cells(&gate, 20)[15..], [1, 0, 0, 1, 0]);
        for _ in 0..5 {
            view.zoom_out();
        }
        assert_eq!(view.scale_name(), "1 h");
        assert_eq!(view.cells(&gate, 3), [0, 2, 0]);
        for _ in 0..9 {
            view.zoom_in();
        }
        assert_eq!(view.scale_name(), "10 s");
        // 9:59:10 is five columns of ten seconds back.
        assert_eq!(view.cells(&gate, 20)[14], 1);
    }

    #[test]
    fn the_time_before_the_app_listened_is_told_apart() {
        let mut view = view();
        // It listens since 9:51:40: from the minute of 9:51 on.
        let listened = view.listened(20);
        assert_eq!(listened[..10], [false; 10]);
        assert_eq!(listened[10..], [true; 10]);
        // Lost at 9:56:40, back at 9:58:20: the minute of 9:57 was missed.
        view.set_now(35_800);
        view.on_update(MeshUpdate::Lost("closed".into()));
        view.set_now(35_900);
        view.on_update(MeshUpdate::Connecting("localhost:4403".into()));
        view.on_update(MeshUpdate::Ready(ready()));
        view.set_now(36_000);
        let listened = view.listened(20);
        assert_eq!(listened[15..], [true, false, true, true, true]);
    }

    #[test]
    fn a_lost_link_stays_lost_while_trying_again() {
        let mut view = view();
        view.on_update(MeshUpdate::Lost("Connection refused".into()));
        view.on_update(MeshUpdate::Connecting("localhost:4403".into()));
        assert_eq!(view.link, Link::Lost("Connection refused".into()));
        view.on_update(MeshUpdate::Ready(ready()));
        assert_eq!(view.link, Link::Connected);
    }

    #[test]
    fn the_axis_marks_round_times_of_day_far_enough_apart() {
        let mut view = view();
        // A minute a column, 40 of them: 9:21 to 10:00, a mark each 15 m.
        assert_eq!(
            view.marks(40),
            [
                (9, "09:30".to_string()),
                (24, "09:45".to_string()),
                (39, "10:00".to_string())
            ]
        );
        // In the local time.
        view.set_utc_offset(2 * 3600);
        assert_eq!(view.marks(40)[0], (9, "11:30".to_string()));
        assert_eq!(view.time_of_day(36_000), "12:00");
        // Ten seconds a column: a mark each 2 minutes.
        view.zoom_in();
        view.zoom_in();
        let marks: Vec<usize> = view.marks(40).into_iter().map(|(at, _)| at).collect();
        assert_eq!(marks, [3, 15, 27, 39]);
    }

    #[test]
    fn starting_afresh_shows_only_what_is_heard_from_then() {
        let mut view = view();
        view.move_selection(1);
        view.move_selection(1);
        view.start_afresh();
        assert_eq!(view.since(), Some(36_000));
        let nums: Vec<u32> = view.rows().iter().map(|row| row.num).collect();
        assert_eq!(nums, [ME]);
        assert!(view.selected().is_none());
        // The past is not shown, nor listened to.
        assert_eq!(view.listened(20)[18..], [false, true]);
        view.on_update(MeshUpdate::Packet(packet(GATE, 36_020, telemetry())));
        view.set_now(36_030);
        let gate = view.rows()[1].clone();
        assert_eq!(gate.user.as_ref().unwrap().short_name, "HG1");
        assert_eq!(view.cells(&gate, 20).iter().sum::<u32>(), 1);
        // A new connection's database brings back only those heard since.
        for (num, heard) in [(FAR, 30_000), (0x0bad_cafe, 36_025)] {
            view.on_update(MeshUpdate::Node(Node {
                num,
                user: None,
                last_heard: Some(heard),
                snr: None,
                hops_away: Some(1),
                via_mqtt: false,
                position: None,
                device: None,
            }));
        }
        let nums: Vec<u32> = view.rows().iter().map(|row| row.num).collect();
        assert_eq!(nums, [ME, 0x0bad_cafe, GATE]);
        assert_eq!(view.known(), 4);
    }

    #[test]
    fn sorted_by_hops_the_nearest_come_first() {
        const NEAR: u32 = 0x1234_5678;
        const QUIET: u32 = 0x0bad_cafe;
        let mut view = view();
        let mut direct = packet(NEAR, 35_100, telemetry());
        direct.hops = Some(0);
        view.on_update(MeshUpdate::Packet(direct));
        view.on_update(MeshUpdate::Node(Node {
            num: QUIET,
            user: None,
            last_heard: Some(35_990),
            snr: None,
            hops_away: None,
            via_mqtt: false,
            position: None,
            device: None,
        }));
        let nums =
            |view: &MeshView| -> Vec<u32> { view.rows().iter().map(|row| row.num).collect() };
        assert_eq!(view.order(), Order::Heard);
        assert_eq!(nums(&view), [ME, QUIET, GATE, NEAR, FAR]);
        view.next_order();
        assert_eq!(view.order(), Order::Hops);
        // The node itself first still; who knows how far is last.
        assert_eq!(nums(&view), [ME, NEAR, GATE, FAR, QUIET]);
        view.next_order();
        assert_eq!(view.order(), Order::Heard);
    }

    #[test]
    fn the_active_are_the_nodes_heard_in_the_last_15_minutes() {
        let mut view = view();
        view.move_selection(1);
        view.move_selection(isize::MAX);
        assert_eq!(view.selected().map(|row| row.num), Some(FAR));
        view.toggle_active();
        assert!(view.active_only());
        // FAR was heard 50 minutes ago: hidden, and so is its selection.
        let nums: Vec<u32> = view.rows().iter().map(|row| row.num).collect();
        assert_eq!(nums, [ME, GATE]);
        assert!(view.selected().is_none());
        // GATE goes quiet for 15 minutes and more.
        view.set_now(35_950 + ACTIVE_S + 1);
        assert_eq!(view.rows().len(), 1);
        view.toggle_active();
        assert_eq!(view.rows().len(), 3);
    }

    #[test]
    fn a_day_of_packets_is_kept() {
        let mut view = view();
        // A day after the first packet, which goes.
        view.on_update(MeshUpdate::Packet(packet(
            GATE,
            35_001 + HISTORY_S,
            telemetry(),
        )));
        let gate = view.rows()[1].clone();
        assert_eq!(gate.times, [35_950, 35_001 + HISTORY_S]);
        view.set_now(35_001 + HISTORY_S);
        assert_eq!(view.packets(&gate), 2);
    }

    #[test]
    fn counts_are_of_the_last_day_or_since_the_list_was_started_afresh() {
        let mut view = view();
        let gate = view.rows()[1].clone();
        assert_eq!((view.packets(&gate), view.heard()), (2, 2));
        assert_eq!(view.span_name(), "in 24 h");
        // A day after 9:43:20 that packet no longer counts, nor FAR.
        view.set_now(35_000 + HISTORY_S + 1);
        assert_eq!((view.packets(&gate), view.heard()), (1, 1));
        view.set_now(36_000);
        view.start_afresh();
        view.on_update(MeshUpdate::Packet(packet(GATE, 36_020, telemetry())));
        view.set_now(36_030);
        let gate = view.rows()[1].clone();
        assert_eq!((view.packets(&gate), view.heard()), (1, 1));
        assert_eq!(view.span_name(), "since 10:00");
        // Started afresh more than a day ago, it is the day again.
        view.set_now(36_000 + HISTORY_S + 1);
        assert_eq!(view.span_name(), "in 24 h");
    }

    #[test]
    fn what_earlier_runs_kept_is_on_the_pulse_before_the_node_answers() {
        let mut view = MeshView::new(Link::Connecting("localhost:4403".into()));
        view.set_now(36_000);
        // Listened from 9:00 to 9:10 and from 9:40 to 9:45, and was told
        // this then.
        let told = vec![
            MeshUpdate::Packet(packet(
                GATE,
                32_500,
                Content::User(who(GATE, "HG1", "Haifa Gate")),
            )),
            MeshUpdate::Packet(app_only(32_520)),
            MeshUpdate::Sent(Sent {
                at: 32_530,
                id: 0x77,
            }),
            MeshUpdate::Packet(packet(GATE, 34_900, telemetry())),
        ];
        // A text of the week before: in the feed, nowhere else.
        let older = packet(FAR, 3_000, Content::Text("a week ago".into()));
        view.load_history(History {
            me: Some(ME),
            listened: vec![(32_400, 33_000), (34_800, 35_100)],
            texts: vec![older.clone()],
            told,
            erased: None,
        });
        assert_eq!(view.me(), Some(ME));
        assert_eq!(view.texts(5), [&older]);
        let rows: Vec<NodeRow> = view.rows().into_iter().cloned().collect();
        let nums: Vec<u32> = rows.iter().map(|row| row.num).collect();
        assert_eq!(nums, [ME, GATE]);
        let (me, gate) = (&rows[0], &rows[1]);
        assert_eq!(gate.user.as_ref().unwrap().short_name, "HG1");
        assert_eq!((gate.last_heard, view.packets(gate)), (Some(34_900), 2));
        assert_eq!(
            (view.sent(me), view.app_only(me), view.packets(me)),
            (1, 1, 0)
        );
        assert_eq!(view.heard(), 1);
        // A minute a column from 9:41: listened until 9:45.
        let listened = view.listened(20);
        assert_eq!(listened[..5], [true; 5]);
        assert_eq!(listened[5..], [false; 15]);
        assert_eq!(view.cells(gate, 20)[0], 1);
        // Then the node answers, and the app listens again.
        view.on_update(MeshUpdate::Ready(ready()));
        assert_eq!(view.listened(20)[18..], [false, true]);
        assert_eq!(view.rows()[0].num, ME);
    }

    /// Haifa's harbour, and 1 km north of it, give or take.
    pub(crate) fn place(latitude: f64) -> Position {
        Position {
            latitude,
            longitude: 34.99,
            altitude_m: None,
            speed_km_h: None,
            course_deg: None,
            within_m: None,
        }
    }

    fn battery(percent: u32) -> DeviceMetrics {
        DeviceMetrics {
            battery: Some(percent),
            voltage: Some(4.0),
            channel_utilization: Some(12.5),
            air_util_tx: Some(1.25),
        }
    }

    #[test]
    fn where_a_node_is_and_its_battery_are_its_last_told() {
        let mut view = view();
        let told = [
            (35_960, Content::Position(place(32.82))),
            // Kept by meshtasticd and handed over late: older.
            (35_100, Content::Position(place(32.70))),
            (35_970, Content::Device(battery(80))),
        ];
        for (at, content) in told {
            view.on_update(MeshUpdate::Packet(packet(GATE, at, content)));
        }
        // The node's own, handed the app alone.
        let mut minute = app_only(35_980);
        minute.content = Content::Device(battery(101));
        view.on_update(MeshUpdate::Packet(minute));
        let gate = view.rows()[1];
        assert_eq!(gate.position, Some((place(32.82), Some(35_960))));
        assert_eq!(gate.device, Some((battery(80), Some(35_970))));
        assert_eq!(view.rows()[0].device, Some((battery(101), Some(35_980))));
        // A new connection's database: the same is no news, another is
        // newer than anything heard here, and when, nobody says.
        let mut node = Node {
            num: GATE,
            user: None,
            last_heard: Some(30_000),
            snr: None,
            hops_away: None,
            via_mqtt: false,
            position: Some(place(32.82)),
            device: Some(battery(79)),
        };
        view.on_update(MeshUpdate::Node(node.clone()));
        let gate = view.rows()[1];
        assert_eq!(gate.position, Some((place(32.82), Some(35_960))));
        assert_eq!(gate.device, Some((battery(79), None)));
        node.position = None;
        view.on_update(MeshUpdate::Node(node));
        assert!(view.rows()[1].position.is_some());
    }

    #[test]
    fn the_distance_to_a_node_is_from_where_the_node_itself_is() {
        let mut view = view();
        view.on_update(MeshUpdate::Packet(packet(
            GATE,
            35_960,
            Content::Position(place(32.82)),
        )));
        let gate = view.rows()[1].clone();
        // The node itself has told no place yet.
        assert_eq!(view.distance_m(&gate), None);
        let mut own = packet(ME, 35_970, Content::Position(place(32.81)));
        own.hop_start = 3;
        view.on_update(MeshUpdate::Packet(own));
        let distance = view.distance_m(&gate).unwrap();
        assert!((distance - 1_112.0).abs() < 1.0, "{distance}");
        assert_eq!(view.distance_m(view.rows()[0]), None);
    }

    #[test]
    fn with_a_fix_of_our_own_the_distance_is_from_where_we_are() {
        let mut view = view();
        view.on_update(MeshUpdate::Packet(packet(
            GATE,
            35_960,
            Content::Position(place(32.82)),
        )));
        let mut own = packet(ME, 35_970, Content::Position(place(32.70)));
        own.hop_start = 3;
        view.on_update(MeshUpdate::Packet(own));
        view.set_here(Some(Place {
            latitude: 32.81,
            longitude: 34.99,
        }));
        let gate = view.rows()[1].clone();
        let distance = view.distance_m(&gate).unwrap();
        assert!((distance - 1_112.0).abs() < 1.0, "{distance}");
        // The node itself is where we are.
        assert_eq!(view.distance_m(view.rows()[0]), None);
        // Without one, from where the node told it is.
        view.set_here(None);
        let distance = view.distance_m(&gate).unwrap();
        assert!((distance - 13_343.0).abs() < 1.0, "{distance}");
    }

    #[test]
    fn the_nodes_that_told_where_they_are_are_markers_for_the_map() {
        use crate::map::Kind;
        let mut view = view();
        view.set_now(36_000);
        view.on_update(MeshUpdate::Packet(packet(
            GATE,
            35_960,
            Content::Position(place(32.82)),
        )));
        let mut own = packet(ME, 34_000, Content::Position(place(32.81)));
        own.hop_start = 3;
        view.on_update(MeshUpdate::Packet(own));
        let (markers, unplaced) = view.markers();
        let found: Vec<_> = (markers.iter())
            .map(|marker| {
                (
                    marker.label.as_str(),
                    marker.kind,
                    marker.fresh,
                    marker.selected,
                )
            })
            .collect();
        // The node's own position is half an hour old.
        assert_eq!(
            found,
            [
                ("8900", Kind::Own, false, false),
                ("HG1", Kind::Node, true, false)
            ]
        );
        assert_eq!(markers[1].place.latitude, 32.82);
        assert_eq!(markers[1].motion, None);
        assert_eq!(unplaced, view.rows().len() - 2);
        while view.selected().map(|row| row.num) != Some(GATE) {
            view.move_selection(1);
        }
        let (markers, _) = view.markers();
        assert!(markers[1].selected && !markers[0].selected);
    }

    #[test]
    fn texts_are_a_feed_in_the_order_they_were_heard() {
        let mut view = view();
        let text = |from, at, text: &str| packet(from, at, Content::Text(text.into()));
        for packet in [
            text(GATE, 35_970, "second"),
            // Kept by meshtasticd, heard before.
            text(FAR, 35_900, "first"),
            text(GATE, 35_990, "third"),
        ] {
            view.on_update(MeshUpdate::Packet(packet));
        }
        let said = |view: &MeshView, n| -> Vec<String> {
            view.texts(n)
                .iter()
                .map(|packet| match &packet.content {
                    Content::Text(text) => text.clone(),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(said(&view, 5), ["first", "second", "third"]);
        assert_eq!(said(&view, 2), ["second", "third"]);
        // Those of one node.
        let of = |num, count| -> Vec<u64> {
            view.texts_from(num, count)
                .iter()
                .map(|packet| packet.received)
                .collect()
        };
        assert_eq!(of(GATE, 5), [35_970, 35_990]);
        assert_eq!(of(GATE, 1), [35_990]);
        assert!(of(ME, 5).is_empty());
        // Started afresh, the feed is too.
        view.start_afresh();
        assert!(view.texts(5).is_empty());
        assert!(view.texts_from(GATE, 5).is_empty());
        for at in 0..MAX_TEXTS as u64 + 5 {
            view.on_update(MeshUpdate::Packet(text(GATE, 36_000 + at, "more")));
        }
        assert_eq!(view.texts(usize::MAX).len(), MAX_TEXTS);
    }

    #[test]
    fn erasing_forgets_every_node_and_brings_back_only_those_heard_again() {
        let mut view = view();
        view.on_update(MeshUpdate::Packet(packet(
            GATE,
            35_990,
            Content::Text("before".into()),
        )));
        view.move_selection(2);
        assert_eq!(view.erase(), 3);
        assert_eq!(view.erased(), Some(36_000));
        // The node itself stays, emptied.
        let rows: Vec<NodeRow> = view.rows().into_iter().cloned().collect();
        assert_eq!(rows.iter().map(|row| row.num).collect::<Vec<_>>(), [ME]);
        assert_eq!(rows[0].user.as_ref().unwrap().short_name, "8900");
        assert!(rows[0].last.is_none() && rows[0].last_heard.is_none());
        assert!(view.texts(5).is_empty());
        assert_eq!((view.selected(), view.known(), view.heard()), (None, 1, 0));
        // It listens from now on.
        assert_eq!(view.listened(20)[18..], [false, true]);
        // The next connection's database: heard before, no row; heard
        // since, one.
        for (num, heard) in [(GATE, 35_990), (0x0bad_cafe, 36_010)] {
            view.on_update(MeshUpdate::Node(Node {
                num,
                user: None,
                last_heard: Some(heard),
                snr: Some(-3.0),
                hops_away: Some(1),
                via_mqtt: false,
                position: None,
                device: None,
            }));
        }
        let nums: Vec<u32> = view.rows().iter().map(|row| row.num).collect();
        assert_eq!(nums, [ME, 0x0bad_cafe]);
        // Heard again, it is back, by the name it had.
        view.on_update(MeshUpdate::Packet(packet(GATE, 36_020, telemetry())));
        view.set_now(36_030);
        let gate = view.rows()[1].clone();
        assert_eq!(gate.num, GATE);
        assert_eq!(gate.user.as_ref().unwrap().short_name, "HG1");
        assert_eq!(view.packets(&gate), 1);
    }

    #[test]
    fn an_erasing_of_an_earlier_run_still_holds() {
        let mut view = MeshView::new(Link::Connecting("localhost:4403".into()));
        view.set_now(36_000);
        view.load_history(History {
            me: Some(ME),
            erased: Some(35_000),
            ..History::default()
        });
        for (num, heard) in [(GATE, 34_000), (FAR, 35_500)] {
            view.on_update(MeshUpdate::Node(Node {
                num,
                user: None,
                last_heard: Some(heard),
                snr: None,
                hops_away: None,
                via_mqtt: false,
                position: None,
                device: None,
            }));
        }
        let nums: Vec<u32> = view.rows().iter().map(|row| row.num).collect();
        assert_eq!(nums, [FAR]);
        assert_eq!(view.erased(), Some(35_000));
        // The node itself, though heard of only before, is the first row
        // once it answers.
        view.on_update(MeshUpdate::Node(Node {
            num: ME,
            user: Some(who(ME, "8900", "Meshtastic 8900")),
            last_heard: Some(34_000),
            snr: None,
            hops_away: None,
            via_mqtt: false,
            position: None,
            device: None,
        }));
        view.on_update(MeshUpdate::Ready(ready()));
        let first = view.rows()[0];
        assert_eq!(first.num, ME);
        assert_eq!(first.user.as_ref().unwrap().short_name, "8900");
    }

    #[test]
    fn the_nodes_database_is_taken_when_newer_than_what_was_heard_here() {
        let mut view = view();
        view.on_update(MeshUpdate::Node(Node {
            num: GATE,
            user: None,
            last_heard: Some(35_990),
            snr: Some(-3.0),
            hops_away: Some(1),
            via_mqtt: false,
            position: None,
            device: None,
        }));
        let gate = view.rows()[1];
        assert_eq!(
            (gate.last_heard, gate.snr, gate.hops),
            (Some(35_990), Some(-3.0), Some(1))
        );
    }

    #[test]
    fn a_relay_is_named_only_when_one_node_ends_in_its_byte() {
        let mut view = view();
        assert_eq!(view.relayed_by(0x53).map(|row| row.num), Some(GATE));
        assert!(view.relayed_by(0x6c).is_some());
        assert!(view.relayed_by(0x00).is_none());
        view.on_update(MeshUpdate::Packet(packet(0x1111_1153, 35_999, telemetry())));
        assert!(view.relayed_by(0x53).is_none());
    }

    #[test]
    fn a_channel_is_named_by_its_index_or_shown_by_its_hash() {
        let view = view();
        let mut on = packet(GATE, 1, telemetry());
        assert_eq!(view.channel_name(&on), "MediumFast");
        on.channel = 1;
        assert_eq!(view.channel_name(&on), "Haifa");
        on.channel = 5;
        assert_eq!(view.channel_name(&on), "channel 5");
        let mut sealed = packet(FAR, 1, Content::Encrypted);
        sealed.channel = 0x18;
        assert_eq!(view.channel_name(&sealed), "hash 0x18, no key");
    }

    #[test]
    fn the_selection_is_a_node_and_follows_it() {
        let mut view = view();
        view.move_selection(1);
        assert_eq!(view.selected().map(|row| row.num), Some(ME));
        view.move_selection(1);
        assert_eq!(view.selected_row(), Some(1));
        view.move_selection(isize::MAX);
        assert_eq!(view.selected().map(|row| row.num), Some(FAR));
        // FAR is heard now: it moves up, the selection with it.
        view.on_update(MeshUpdate::Packet(packet(FAR, 35_999, telemetry())));
        assert_eq!(view.selected_row(), Some(1));
        view.move_selection(isize::MIN);
        assert_eq!(view.selected_row(), Some(0));
        view.release();
        assert_eq!(view.selected(), None);
    }
}
