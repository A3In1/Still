//! The city nearest to a photo, looked up offline. Data: GeoNames (CC BY 4.0), packed into
//! `places.bin` by `scripts/pack_places.mjs`, which documents the layout.
use std::io::Read;
use std::sync::LazyLock;

struct Places {
    /// Degrees, sorted by latitude; `label` is the two-letter country code followed by the name.
    at: Vec<(f64, f64)>,
    label: Vec<&'static str>,
}

static PLACES: LazyLock<Places> = LazyLock::new(|| {
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(include_bytes!("places.bin").as_slice()).read_to_end(&mut raw).expect("places.bin is valid");
    let raw: &'static [u8] = raw.leak(); // kept for the life of the app
    let (count, rest) = raw.split_at(4);
    let n = u32::from_le_bytes(count.try_into().unwrap()) as usize;
    let int = |block: usize, i: usize| i32::from_le_bytes(std::array::from_fn(|k| rest[(block * 4 + k) * n + i]));
    let mut lat = 0;
    let at = (0..n)
        .map(|i| {
            lat += int(0, i);
            (lat as f64 / 1e5, int(1, i) as f64 / 1e5)
        })
        .collect();
    let label = std::str::from_utf8(&rest[8 * n..]).expect("places.bin is valid").split('\n').collect();
    Places { at, label }
});

/// Name and two-letter country code of the closest city.
pub fn nearest(lat: f64, lng: f64) -> (&'static str, &'static str) {
    let places = &*PLACES;
    let point = |(lat, lng): (f64, f64)| {
        let (lat, lng) = (lat.to_radians(), lng.to_radians());
        [lat.cos() * lng.cos(), lat.cos() * lng.sin(), lat.sin()]
    };
    let here = point((lat, lng));
    // Walk outwards from this latitude; a city further away in latitude alone than the best so far
    // cannot be closer (squared straight-line distances on a unit sphere).
    let start = places.at.partition_point(|p| p.0 < lat);
    let (mut best, mut found) = (f64::INFINITY, 0);
    let mut closer = |i: usize| {
        if (2. * ((places.at[i].0 - lat).to_radians() / 2.).sin()).powi(2) > best {
            return false;
        }
        let p = point(places.at[i]);
        let distance = (0..3).map(|k| (p[k] - here[k]).powi(2)).sum::<f64>();
        if distance < best {
            (best, found) = (distance, i);
        }
        true
    };
    let (mut up, mut down) = (start..places.at.len(), (0..start).rev());
    let (mut north, mut south) = (true, true);
    while north || south {
        north = north && up.next().is_some_and(&mut closer);
        south = south && down.next().is_some_and(&mut closer);
    }
    let label = places.label[found];
    (&label[2..], &label[..2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_nearest_city() {
        assert_eq!(PLACES.at.len(), PLACES.label.len());
        for (at, want) in [
            // The checks reverse_geocoder, which this replaced, shipped with.
            ((40.7831, -73.9712), ("Manhattan", "US")),
            ((44.962786, -93.344722), ("Saint Louis Park", "US")),
            ((44.894519, -93.308702), ("Richfield", "US")),
            ((44.887055, -93.334204), ("Edina", "US")),
        ] {
            assert_eq!(nearest(at.0, at.1), want);
        }
        // Across the date line, at a pole and with nonsense coordinates.
        assert_eq!(nearest(-16.8, -179.99), nearest(-16.8, 180.01));
        nearest(90., 0.);
        nearest(f64::NAN, f64::INFINITY);
    }

    #[test]
    fn matches_a_search_of_every_city() {
        let point = |lat: f64, lng: f64| [lat.cos() * lng.cos(), lat.cos() * lng.sin(), lat.sin()];
        for i in 0..200 {
            let (lat, lng) = ((i * 37 % 179) as f64 - 89.3, (i * 101 % 359) as f64 - 179.4);
            let here = point(lat.to_radians(), lng.to_radians());
            let distance = |&(a, b): &(f64, f64)| {
                let p = point(a.to_radians(), b.to_radians());
                (0..3).map(|k| (p[k] - here[k]).powi(2)).sum::<f64>()
            };
            let best = (0..PLACES.at.len()).min_by(|&a, &b| distance(&PLACES.at[a]).total_cmp(&distance(&PLACES.at[b]))).unwrap();
            let label = PLACES.label[best];
            assert_eq!(nearest(lat, lng), (&label[2..], &label[..2]), "{lat},{lng}");
        }
    }
}
