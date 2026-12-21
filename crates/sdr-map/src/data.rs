//! The world compiled in: Natural Earth's 1:10m land and populated
//! places (public domain), as `scripts/make-map.py` packs them —
//! rings of points as zigzag varints of 1e-4 degrees, then the cities.

use std::sync::OnceLock;

const MAGIC: &[u8] = b"SDRMAP\x01";
const SCALE: f64 = 10_000.0;

pub(crate) static WORLD_BYTES: &[u8] = include_bytes!("../data/world.map");

/// A ring of the land's outline (or of a lake in it): longitude and
/// latitude in degrees, the last point joined to the first.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    pub points: Vec<(f32, f32)>,
    /// Its bounds: west, south, east, north.
    pub bounds: (f32, f32, f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct City {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub people: u32,
    pub capital: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct World {
    pub rings: Vec<Ring>,
    /// The most people first.
    pub cities: Vec<City>,
}

/// The world compiled in, read once.
pub fn world() -> &'static World {
    static READ: OnceLock<World> = OnceLock::new();
    READ.get_or_init(|| parse(WORLD_BYTES).expect("the map compiled in is whole"))
}

/// The packed world, or None when it is not whole.
pub fn parse(bytes: &[u8]) -> Option<World> {
    let mut read = Reader {
        bytes: bytes.strip_prefix(MAGIC)?,
    };
    let count = read.varint()?;
    let mut rings = Vec::with_capacity(count.min(1 << 16) as usize);
    for _ in 0..count {
        let len = read.varint()?;
        let mut points = Vec::with_capacity(len.min(1 << 20) as usize);
        let (mut lon, mut lat) = (0i64, 0i64);
        let mut bounds = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for _ in 0..len {
            lon += read.zigzag()?;
            lat += read.zigzag()?;
            let point = ((lon as f64 / SCALE) as f32, (lat as f64 / SCALE) as f32);
            bounds = (
                bounds.0.min(point.0),
                bounds.1.min(point.1),
                bounds.2.max(point.0),
                bounds.3.max(point.1),
            );
            points.push(point);
        }
        rings.push(Ring { points, bounds });
    }
    let count = read.varint()?;
    let mut cities = Vec::with_capacity(count.min(1 << 16) as usize);
    for _ in 0..count {
        let longitude = read.zigzag()? as f64 / SCALE;
        let latitude = read.zigzag()? as f64 / SCALE;
        let people = u32::try_from(read.varint()?).ok()?;
        let capital = read.byte()? == 1;
        let len = usize::try_from(read.varint()?).ok()?;
        let name = String::from_utf8(read.take(len)?.to_vec()).ok()?;
        cities.push(City {
            name,
            latitude,
            longitude,
            people,
            capital,
        });
    }
    read.bytes.is_empty().then_some(World { rings, cities })
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.bytes.split_first()?;
        self.bytes = rest;
        Some(first)
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(len)?;
        self.bytes = rest;
        Some(taken)
    }

    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn zigzag(&mut self) -> Option<i64> {
        let value = self.varint()?;
        Some((value >> 1) as i64 ^ -((value & 1) as i64))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn varint(mut value: u64, out: &mut Vec<u8>) {
        loop {
            let byte = (value & 0x7F) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    fn zigzag(value: i64, out: &mut Vec<u8>) {
        varint(((value << 1) ^ (value >> 63)) as u64, out);
    }

    /// A world packed as the script packs one: rings of degrees, and
    /// cities (name, latitude, longitude, people).
    pub(crate) fn packed(rings: &[&[(f64, f64)]], cities: &[(&str, f64, f64, u32)]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        varint(rings.len() as u64, &mut out);
        for ring in rings {
            varint(ring.len() as u64, &mut out);
            let mut last = (0, 0);
            for &(lon, lat) in *ring {
                let point = ((lon * SCALE).round() as i64, (lat * SCALE).round() as i64);
                zigzag(point.0 - last.0, &mut out);
                zigzag(point.1 - last.1, &mut out);
                last = point;
            }
        }
        varint(cities.len() as u64, &mut out);
        for &(name, latitude, longitude, people) in cities {
            zigzag((longitude * SCALE).round() as i64, &mut out);
            zigzag((latitude * SCALE).round() as i64, &mut out);
            varint(u64::from(people), &mut out);
            out.push(0);
            varint(name.len() as u64, &mut out);
            out.extend(name.as_bytes());
        }
        out
    }

    #[test]
    fn a_packed_world_is_read_back_with_its_rings_bounds_and_cities() {
        let bytes = packed(
            &[&[(-1.5, 2.0), (3.25, 2.0), (3.25, -7.0001)]],
            &[("Tel", 32.08, 34.78, 450_000)],
        );
        let world = parse(&bytes).unwrap();
        assert_eq!(world.rings.len(), 1);
        assert_eq!(
            world.rings[0].points,
            [(-1.5, 2.0), (3.25, 2.0), (3.25, -7.0001)]
        );
        assert_eq!(world.rings[0].bounds, (-1.5, -7.0001, 3.25, 2.0));
        assert_eq!(world.cities[0].name, "Tel");
        assert_eq!(world.cities[0].people, 450_000);
        assert!((world.cities[0].latitude - 32.08).abs() < 1e-9);
        // Anything cut short, or more after the end, is no world.
        assert_eq!(parse(&bytes[..bytes.len() - 1]), None);
        assert_eq!(parse(&[bytes.as_slice(), &[0]].concat()), None);
        assert_eq!(parse(b"SDRMAP\x02"), None);
    }

    #[test]
    fn the_world_compiled_in_has_the_land_and_the_cities() {
        let world = world();
        assert!(world.rings.len() > 9000, "{}", world.rings.len());
        assert!(world.cities.len() > 4000, "{}", world.cities.len());
        let people: Vec<u32> = world.cities.iter().map(|city| city.people).collect();
        assert!(people.is_sorted_by(|a, b| a >= b), "the most people first");
        assert!(world.cities.iter().any(|city| city.capital));
    }
}
