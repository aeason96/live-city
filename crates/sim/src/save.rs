//! Save files: a whole [`City`] as bytes, and back.
//!
//! A save is everything the city knows, so a loaded city carries on exactly
//! as the saved one would have: same buildings, same households, same
//! trips, day after day. Only caches that are rebuilt on demand (the
//! walking and cycling routers) and the undo history are left out.
//!
//! Layout, all integers little-endian:
//!
//! | Bytes | What |
//! | --- | --- |
//! | 4 | magic `LCSV` |
//! | 4 | format version, [`SAVE_VERSION`] |
//! | 4 | length `n` of the label |
//! | n | label: UTF-8 text the caller chose (the viewer keeps a JSON summary here: name, day, people, clock) |
//! | rest | the city as MessagePack with named fields, deflated |
//!
//! Fields are stored by name, so a save outlives most code changes: a
//! field that is removed is skipped on load, and a field that is added
//! must carry `#[serde(default)]` so older saves still load. A change that
//! cannot be read that way (a renamed field or enum variant, a field whose
//! meaning changed) bumps [`SAVE_VERSION`], and older saves are refused
//! with a clear message rather than loaded wrong.

use crate::City;

/// First bytes of every save file.
pub const MAGIC: &[u8; 4] = b"LCSV";

/// Version of the save format this build writes and reads.
pub const SAVE_VERSION: u32 = 1;

/// Deflate level. The fastest: a 50-day demo town (8,000 people, with the
/// day's traffic for replay) saves to about 3.8 MB in 0.1 s, where zlib's
/// default level 6 takes six times as long for a file 15% smaller.
const LEVEL: u8 = 1;

/// Why a save could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// Not a Live City save at all.
    NotASave,
    /// Written by another version of the format.
    Version(u32),
    /// The file is cut short or damaged.
    Corrupt(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::NotASave => write!(f, "this is not a Live City save file"),
            LoadError::Version(v) if *v > SAVE_VERSION => write!(
                f,
                "this city was saved by a newer version of Live City (save format {v}, this one reads {SAVE_VERSION})"
            ),
            LoadError::Version(v) => write!(
                f,
                "this city was saved by an older version of Live City (save format {v}, this one reads {SAVE_VERSION})"
            ),
            LoadError::Corrupt(why) => write!(f, "the save file is damaged ({why})"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The whole city as save-file bytes, with `label` stored in the clear so
/// it can be read back with [`read_label`] without loading the city.
pub fn save(city: &City, label: &str) -> Vec<u8> {
    let packed = rmp_serde::to_vec_named(city).expect("every city field serializes");
    let body = miniz_oxide::deflate::compress_to_vec(&packed, LEVEL);
    let mut out = Vec::with_capacity(12 + label.len() + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&SAVE_VERSION.to_le_bytes());
    out.extend_from_slice(&(label.len() as u32).to_le_bytes());
    out.extend_from_slice(label.as_bytes());
    out.extend_from_slice(&body);
    out
}

/// Splits a save into its label and compressed body.
fn split(bytes: &[u8]) -> Result<(&str, &[u8]), LoadError> {
    if bytes.len() < 12 || &bytes[..4] != MAGIC {
        return Err(LoadError::NotASave);
    }
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let version = word(4);
    if version != SAVE_VERSION {
        return Err(LoadError::Version(version));
    }
    let n = word(8) as usize;
    let rest = &bytes[12..];
    if rest.len() < n {
        return Err(LoadError::Corrupt("cut short".into()));
    }
    let label = std::str::from_utf8(&rest[..n]).map_err(|e| LoadError::Corrupt(e.to_string()))?;
    Ok((label, &rest[n..]))
}

/// The label stored with a save.
pub fn read_label(bytes: &[u8]) -> Result<String, LoadError> {
    split(bytes).map(|(label, _)| label.to_string())
}

/// The city in a save. It carries on exactly where the saved one was.
pub fn load(bytes: &[u8]) -> Result<City, LoadError> {
    let (_, body) = split(bytes)?;
    let packed = miniz_oxide::inflate::decompress_to_vec(body)
        .map_err(|e| LoadError::Corrupt(format!("{e:?}")))?;
    rmp_serde::from_slice(&packed).map_err(|e| LoadError::Corrupt(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::sandbox_town;

    /// Everything a day leaves behind that the next days build on, in a
    /// form two cities can be compared by.
    fn fingerprint(c: &City) -> String {
        let s = c.last_day.as_ref();
        format!(
            "day {} now {} households {} people {} buildings {:?} trips {} car_weights {:?} stats {:?} budget {:?}",
            c.day(),
            c.now,
            c.population.household_count(),
            c.population.person_count(),
            c.land
                .buildings
                .iter()
                .map(|b| (b.parcel, b.floors, b.built_day))
                .collect::<Vec<_>>(),
            c.trips.len(),
            c.car_weights,
            s.map(|s| (s.car_trips, s.mean_car_minutes, &s.link_volume)),
            c.budget(),
        )
    }

    #[test]
    fn label_round_trips_without_loading_the_city() {
        let city = sandbox_town(3);
        let bytes = save(&city, "{\"name\":\"Riverside\"}");
        assert_eq!(read_label(&bytes).unwrap(), "{\"name\":\"Riverside\"}");
    }

    #[test]
    fn loaded_city_carries_on_exactly_like_the_saved_one() {
        let mut city = sandbox_town(11);
        city.record_drives = true;
        for _ in 0..4 {
            city.grow_day(0.1);
        }
        city.live_day(0.1);
        city.policies.transit_fare = 1.5;
        city.set_signal(5, true);

        let bytes = save(&city, "");
        let mut loaded = load(&bytes).expect("loads");
        assert_eq!(fingerprint(&loaded), fingerprint(&city));
        // Saving the loaded city gives the same bytes: nothing was lost.
        assert_eq!(save(&loaded, ""), bytes);

        for _ in 0..3 {
            city.live_day(0.1);
            loaded.live_day(0.1);
            assert_eq!(fingerprint(&loaded), fingerprint(&city));
        }
    }

    #[test]
    fn drawn_city_on_terrain_round_trips() {
        let mut city = crate::demo::demo_town(5, crate::Landform::RiverValley, 3_000.0, 500.0);
        city.record_drives = true;
        for _ in 0..3 {
            city.grow_day(0.1);
        }
        city.live_day(0.1);
        let mut loaded = load(&save(&city, "")).expect("loads");
        assert_eq!(loaded.terrain, city.terrain);
        assert_eq!(loaded.street_map, city.street_map);
        assert_eq!(loaded.lines, city.lines);
        assert_eq!(loaded.stations, city.stations);
        assert_eq!(loaded.node_heights, city.node_heights);
        // The day's recorded traffic comes along, for the viewer to replay.
        let t = 8 * 3_600_000;
        assert_eq!(
            loaded.last_drive.as_ref().map(|d| d.cars_at(t)),
            city.last_drive.as_ref().map(|d| d.cars_at(t))
        );
        // Edits still work on a loaded city, and give the same streets.
        let n = city.network.node_count() as u32;
        assert_eq!(
            loaded.set_street(0, n.min(1), crate::StreetKind::Avenue),
            city.set_street(0, n.min(1), crate::StreetKind::Avenue)
        );
        city.live_day(0.1);
        loaded.live_day(0.1);
        assert_eq!(fingerprint(&loaded), fingerprint(&city));
    }

    #[test]
    fn bad_files_are_refused_with_a_reason() {
        assert_eq!(load(b"hello world!!").unwrap_err(), LoadError::NotASave);
        let mut bytes = save(&sandbox_town(1), "x");
        bytes[4] = 99;
        assert_eq!(load(&bytes).unwrap_err(), LoadError::Version(99));
        assert!(load(&bytes)
            .unwrap_err()
            .to_string()
            .contains("newer version"));
        let mut cut = save(&sandbox_town(1), "x");
        cut.truncate(cut.len() / 2);
        assert!(matches!(load(&cut), Err(LoadError::Corrupt(_))));
    }
}
