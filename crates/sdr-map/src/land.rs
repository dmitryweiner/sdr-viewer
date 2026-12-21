//! Which pixels of a view are land: the rings in sight filled row by row,
//! even-odd, so a lake in the land is water again.

use std::sync::Mutex;

use crate::data::World;
use crate::view::View;

/// Land or not, a pixel each, row by row from the top left.
pub fn land(world: &World, view: &View) -> Vec<bool> {
    let (width, height) = (view.width, view.height);
    let mut crossings: Vec<Vec<f64>> = vec![Vec::new(); height];
    let (west, south, east, north) = view.bounds();
    for ring in &world.rings {
        let (w, s, e, n) = ring.bounds;
        if f64::from(e) < west
            || f64::from(w) > east
            || f64::from(n) < south
            || f64::from(s) > north
        {
            continue;
        }
        let pixels: Vec<(f64, f64)> = (ring.points.iter())
            .map(|&(lon, lat)| view.pixel_of(f64::from(lon), f64::from(lat)))
            .collect();
        let Some(&last) = pixels.last() else { continue };
        let mut from = last;
        for &to in &pixels {
            cross(from, to, &mut crossings);
            from = to;
        }
    }
    let mut filled = vec![false; width * height];
    for (row, xs) in crossings.iter_mut().enumerate() {
        xs.sort_by(f64::total_cmp);
        for [from, to] in xs.as_chunks::<2>().0 {
            // The pixels whose middle is between the two.
            let first = (from - 0.5).ceil().max(0.0) as usize;
            let last = (to - 0.5).ceil().clamp(0.0, width as f64) as usize;
            if first < last {
                filled[row * width + first..row * width + last].fill(true);
            }
        }
    }
    filled
}

/// Where an edge crosses the middles of the rows it spans.
fn cross((x0, y0): (f64, f64), (x1, y1): (f64, f64), crossings: &mut [Vec<f64>]) {
    if y0 == y1 {
        return;
    }
    let (top, bottom) = (y0.min(y1), y0.max(y1));
    // Rows whose middle (row + 0.5) is in [top, bottom).
    let first = (top - 0.5).ceil().max(0.0);
    let last = ((bottom - 0.5).ceil()).min(crossings.len() as f64);
    let mut row = first;
    while row < last {
        let y = row + 0.5;
        let x = x0 + (x1 - x0) * (y - y0) / (y1 - y0);
        crossings[row as usize].push(x);
        row += 1.0;
    }
}

/// The last land worked out, again while the view is the same: the map
/// is drawn ten times a second and its sources move now and then.
#[derive(Debug, Default)]
pub struct LandCache(Mutex<Option<(View, Vec<bool>)>>);

/// A copy starts empty: it is only a cache.
impl Clone for LandCache {
    fn clone(&self) -> Self {
        LandCache::default()
    }
}

impl LandCache {
    pub fn land(&self, world: &World, view: &View) -> Vec<bool> {
        let mut kept = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((seen, land)) = kept.as_ref()
            && seen == view
        {
            return land.clone();
        }
        let made = land(world, view);
        *kept = Some((*view, made.clone()));
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{parse, tests::packed, world};
    use sdr_gps::Place;

    fn at(latitude: f64, longitude: f64) -> Place {
        Place {
            latitude,
            longitude,
        }
    }

    fn shown(land: &[bool], width: usize) -> Vec<String> {
        land.chunks(width)
            .map(|row| row.iter().map(|&on| if on { '#' } else { '.' }).collect())
            .collect()
    }

    #[test]
    fn a_ring_is_filled_and_a_ring_inside_it_is_water() {
        // A degree a pixel, ten across and six down, around 0, 0.
        let view = View {
            center: at(0.0, 0.0),
            metres_per_pixel: crate::view::METRES_PER_DEGREE,
            width: 10,
            height: 6,
        };
        let island: &[(f64, f64)] = &[(-3.0, 2.0), (3.0, 2.0), (3.0, -2.0), (-3.0, -2.0)];
        let lake: &[(f64, f64)] = &[(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];
        let world = parse(&packed(&[island, lake], &[])).unwrap();
        assert_eq!(
            shown(&land(&world, &view), 10),
            [
                "..........",
                "..######..",
                "..##..##..",
                "..##..##..",
                "..######..",
                "..........",
            ]
        );
    }

    #[test]
    fn land_beyond_the_view_still_fills_it() {
        let view = View {
            center: at(0.0, 0.0),
            metres_per_pixel: crate::view::METRES_PER_DEGREE,
            width: 4,
            height: 2,
        };
        let big: &[(f64, f64)] = &[(-50.0, 50.0), (0.0, 50.0), (0.0, -50.0), (-50.0, -50.0)];
        let world = parse(&packed(&[big], &[])).unwrap();
        assert_eq!(shown(&land(&world, &view), 4), ["##..", "##.."]);
    }

    #[test]
    fn the_world_compiled_in_tells_land_from_sea() {
        let is_land = |latitude, longitude| {
            let view = View {
                center: at(latitude, longitude),
                metres_per_pixel: 100.0,
                width: 2,
                height: 2,
            };
            land(world(), &view).iter().all(|&on| on)
        };
        assert!(is_land(48.85, 2.35), "a city inland");
        assert!(is_land(23.0, 10.0), "a desert");
        assert!(is_land(-25.0, 134.0), "the middle of a continent");
        assert!(!is_land(35.0, 18.0), "the middle of a sea");
        assert!(!is_land(0.0, -150.0), "the middle of an ocean");
        assert!(!is_land(42.0, 51.0), "a lake as big as a sea");
    }

    /// `cargo test --release -p sdr-map -- --ignored --nocapture bench_`
    #[test]
    #[ignore]
    fn bench_land() {
        let _ = world();
        for (what, latitude, longitude, across_m) in [
            ("the world", 0.0, 0.0, 40_000_000.0),
            ("a continent", 50.0, 10.0, 3_000_000.0),
            ("a coast, 200 km", 32.8, 35.0, 200_000.0),
            ("a town, 2 km", 32.8, 35.0, 2_000.0),
        ] {
            let view = View {
                center: at(latitude, longitude),
                metres_per_pixel: across_m / 160.0,
                width: 160,
                height: 80,
            };
            let start = std::time::Instant::now();
            let rounds = 20;
            for _ in 0..rounds {
                std::hint::black_box(land(world(), &view));
            }
            let ms = start.elapsed().as_secs_f64() * 1e3 / f64::from(rounds);
            // Ten a second, were the land not kept while the view stays.
            println!("{what}: {ms:.2} ms a 160×80 map, {ms:.1}% of a core at ten a second");
        }
        let start = std::time::Instant::now();
        std::hint::black_box(crate::data::parse(super::super::data::WORLD_BYTES));
        let ms = start.elapsed().as_secs_f64() * 1e3;
        println!("reading the world: {ms:.0} ms, once (as if 100% of a core for it)");
    }

    #[test]
    fn the_same_view_is_not_worked_out_again() {
        let cache = LandCache::default();
        let view = View {
            center: at(48.85, 2.35),
            metres_per_pixel: 1000.0,
            width: 40,
            height: 20,
        };
        let first = cache.land(world(), &view);
        assert_eq!(cache.land(world(), &view), first);
        assert!(first.iter().all(|&on| on));
    }
}
