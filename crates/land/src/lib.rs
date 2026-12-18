//! Parcels, buildings, accessibility, land value and developers.
//!
//! There is **no zoning**. A building is a stack of floor space, and each
//! square metre has a use (housing, retail, office, workshop, civic). What
//! gets built where is decided by developers comparing returns, which come
//! from accessibility, demand and the limits that policies set.

pub mod accessibility;
pub mod develop;
pub mod ground;
pub mod lots;
pub mod open_park;
pub mod parcels;

pub use accessibility::{accessibility, reach, reach_from, AccessGraph, AccessParams, NO_PLACE};
pub use develop::{develop, BuildRules, Location, Market, RoundReport};
pub use ground::{Claim, Ground, Holder, Verdict};
pub use lots::{frontage_cover, frontage_lots, Lot, LotParams, StreetSide};
pub use open_park::OpenPark;
pub use parcels::{
    Building, BuildingId, Land, Parcel, ParcelId, Public, Use, LARGE_HOME_M2, PUBLICS, SCHOOLS,
    USES,
};
