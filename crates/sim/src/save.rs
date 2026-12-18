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
pub const SAVE_VERSION: u32 = 2;

/// Deflate level. The fastest, which costs a little size: zlib's default
/// level 6 takes six times as long for a file 15% smaller.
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
    let mut city: City =
        rmp_serde::from_slice(&packed).map_err(|e| LoadError::Corrupt(e.to_string()))?;
    // Saves from before schooling was kept: everyone brought theirs
    // from the region.
    let known = city.population.p_education.len();
    if known != city.population.person_count() {
        city.population
            .p_education
            .truncate(known.min(city.population.person_count()));
        let seed = city.seed;
        city.population
            .educate_from(known.min(city.population.person_count()), seed);
    }
    Ok(city)
}

/// [`City::terrain`] in a save: generated land as how it was generated
/// (its grid without heights), hand-made land in full. Older saves that
/// list every height load as they are.
pub(crate) mod compact_terrain {
    use crate::Terrain;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize)]
    struct Compact<'a> {
        origin: [f32; 2],
        cell_m: f32,
        nx: usize,
        ny: usize,
        ground: &'a [f32],
        water: &'a [f32],
        source: Option<lc_network::terrain::TerrainSource>,
    }

    pub fn serialize<S: Serializer>(t: &Option<Terrain>, s: S) -> Result<S::Ok, S::Error> {
        let Some(t) = t else {
            return s.serialize_none();
        };
        // Only land that comes out the same when generated again is left
        // to be generated.
        let regenerable = t
            .regenerate()
            .is_some_and(|g| g.ground == t.ground && g.water == t.water);
        let (ground, water): (&[f32], &[f32]) = if regenerable {
            (&[], &[])
        } else {
            (&t.ground, &t.water)
        };
        s.serialize_some(&Compact {
            origin: t.origin,
            cell_m: t.cell_m,
            nx: t.nx,
            ny: t.ny,
            ground,
            water,
            source: t.source,
        })
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Terrain>, D::Error> {
        let Some(mut t) = Option::<Terrain>::deserialize(d)? else {
            return Ok(None);
        };
        if t.ground.is_empty() {
            let g = t
                .regenerate()
                .ok_or_else(|| serde::de::Error::custom("land with neither heights nor a seed"))?;
            if (g.nx, g.ny) != (t.nx, t.ny) {
                return Err(serde::de::Error::custom(
                    "generated land does not fit its grid",
                ));
            }
            t = g;
        }
        Ok(Some(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::sandbox_town;
    use crate::Terrain;

    /// Everything a day leaves behind that the next days build on, in a
    /// form two cities can be compared by.
    fn fingerprint(c: &City) -> String {
        let s = c.last_day.as_ref();
        format!(
            "day {} now {} households {} people {} buildings {:?} car_weights {:?} stats {:?} plans {:?}",
            c.day(),
            c.now,
            c.population.household_count(),
            c.population.person_count(),
            c.land
                .buildings
                .iter()
                .map(|b| (b.parcel, b.floors, b.built_day))
                .collect::<Vec<_>>(),
            c.car_weights,
            s.map(|s| (s.car_trips, s.mean_car_minutes, &s.link_volume)),
            c.population.p_plan,
        )
    }

    #[test]
    fn saves_from_before_schooling_load_with_schooling() {
        let mut city = sandbox_town(5);
        city.grow_day(0.1);
        city.population.p_education.clear();
        let loaded = load(&save(&city, "")).expect("loads");
        let pop = &loaded.population;
        assert_eq!(pop.p_education.len(), pop.person_count());
        // Everyone brought their schooling from the region, as on arrival.
        for p in 0..pop.person_count() {
            let (age, e) = (pop.p_age[p], pop.p_education[p]);
            assert_eq!(age < 14, e == lc_agents::Education::None, "{age} {e:?}");
        }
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

        // Working today out again to show it changes nothing that follows.
        assert!(loaded.replay_today());
        assert!(loaded.last_drive.is_some() && loaded.last_foot.is_some());
        // The same day, though planned with what drivers learned from it.
        assert!(!loaded.trips.is_empty());
        assert_eq!(fingerprint(&loaded), fingerprint(&city));

        for _ in 0..3 {
            city.live_day(0.1);
            loaded.live_day(0.1);
            assert_eq!(fingerprint(&loaded), fingerprint(&city));
            assert_eq!(loaded.trips, city.trips);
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
        // The land is stored as its seed, not its heights.
        let bytes = save(&city, "");
        let mut by_hand = load(&bytes).unwrap();
        by_hand.terrain.as_mut().unwrap().source = None;
        let heights = 4 * city.terrain.as_ref().unwrap().ground.len();
        assert!(save(&by_hand, "").len() > bytes.len() + heights / 4);
        // Today's traffic is not saved, but can be worked out again.
        assert!(loaded.last_drive.is_none());
        assert!(loaded.replay_today());
        // Some car is on the road during the morning peak.
        let drive = loaded.last_drive.as_ref().unwrap();
        assert!((0..12).any(|i| !drive.cars_at(7 * 3_600_000 + i * 600_000).is_empty()));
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
    fn hand_made_land_is_saved_in_full() {
        let terrain = Terrain::from_fn([0.0, 0.0], 1_000.0, 25.0, |[x, y]| {
            (x * 0.01, if y < 100.0 { 2.0 } else { 0.0 })
        });
        let city = City::blank_on(2, 100, terrain.clone());
        assert_eq!(load(&save(&city, "")).unwrap().terrain, Some(terrain));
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
