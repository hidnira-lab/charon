//! The bundled city table (GeoNames, packed by v2): turns a position into a city
//! and a country without asking anyone.

use flate2::read::GzDecoder;
use std::io::Read;

struct City {
    /// Degrees.
    lat: f64,
    lon: f64,
    country: String,
    /// Thousands.
    population: u16,
    name: String,
}

/// A bigger city this close wins over a nearer village, in km.
const WITHIN: f64 = 30.0;
/// Further than this from every city, there is no answer.
const GIVE_UP: f64 = 150.0;

/// `CCTY`, a version, the count, then per city: latitude and longitude in
/// hundredths of a degree, country, population, name length and name.
fn parse(gz: &[u8]) -> Option<Vec<City>> {
    let mut b = Vec::new();
    GzDecoder::new(gz).take(8 << 20).read_to_end(&mut b).ok()?;
    if b.get(..5)? != b"CCTY\x01" {
        return None;
    }
    let count = u32::from_be_bytes(b.get(5..9)?.try_into().ok()?);
    let mut rest = &b[9..];
    let mut out = Vec::new();
    for _ in 0..count {
        let (head, tail) = rest.split_at_checked(9)?;
        let (name, tail) = tail.split_at_checked(usize::from(head[8]))?;
        let number = |i: usize| i16::from_be_bytes([head[i], head[i + 1]]);
        out.push(City {
            lat: f64::from(number(0)) / 100.0,
            lon: f64::from(number(2)) / 100.0,
            country: std::str::from_utf8(&head[4..6]).ok()?.to_owned(),
            population: u16::from_be_bytes([head[6], head[7]]),
            name: std::str::from_utf8(name).ok()?.to_owned(),
        });
        rest = tail;
    }
    Some(out)
}

fn km(lat: f64, lon: f64, city: &City) -> f64 {
    let (a, b) = (lat.to_radians(), city.lat.to_radians());
    let north = (b - a) / 2.0;
    let east = (city.lon - lon).to_radians() / 2.0;
    let h = north.sin().powi(2) + a.cos() * b.cos() * east.sin().powi(2);
    2.0 * 6371.0 * h.sqrt().asin()
}

/// The city and country code for a position.
pub fn nearest(lat: f64, lon: f64) -> Option<(String, String)> {
    let table = parse(include_bytes!("../assets/geo/cities.bin.gz"))?;
    let near: Vec<(f64, &City)> = table.iter().map(|c| (km(lat, lon, c), c)).collect();
    let big = near
        .iter()
        .filter(|(d, _)| *d <= WITHIN)
        .max_by_key(|(_, c)| c.population);
    let closest = || {
        near.iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(d, _)| *d <= GIVE_UP)
    };
    big.or_else(closest)
        .map(|(_, c)| (c.name.clone(), c.country.clone()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_a_capital_and_nothing_in_the_ocean() {
        let (city, country) = super::nearest(59.91, 10.75).unwrap();
        assert_eq!((city.as_str(), country.as_str()), ("Oslo", "NO"));
        assert_eq!(super::nearest(-40.0, -120.0), None);
    }
}
