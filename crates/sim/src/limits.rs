//! What holds a town back: a readout of the limits on its growth, like a
//! city builder's demand meter. Nothing here changes the simulation; it
//! reads the same quantities [`City::grow_day`] acts on.

use crate::{
    City, BARE_CEILING, JAM_DRAW, MAX_JOB_VACANCY, REGION_COLLEGE_SHARE, SERVICE_DRAW, SKILL_DRAW,
};
use lc_land::Use;
use serde::Serialize;

/// A limit on how far a town grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    /// The town holds every firm its draw can bring: only a bigger draw
    /// (transit to the region, a fuller set of services) lifts it.
    Jobs,
    /// Few residents have a degree, so firms that need graduates go
    /// elsewhere.
    SkilledWorkers,
    /// Homes without schools, libraries or clinics within a walk.
    Services,
    /// Jams cost firms time and goods, so fewer settle.
    Traffic,
    /// The city is in debt and has cut back on upkeep and staff.
    Money,
}

impl Limit {
    /// Every limit, in the order the readout lists them.
    pub const ALL: [Limit; 5] = [
        Limit::Jobs,
        Limit::SkilledWorkers,
        Limit::Services,
        Limit::Traffic,
        Limit::Money,
    ];
}

/// How near each limit is to binding, from 0 (binds hard) to 1 (no
/// limit), and which one holds the town back now.
#[derive(Clone, Debug, Serialize)]
pub struct GrowthLimits {
    /// Export jobs the town holds against the most it can hold (see
    /// [`City::base_ceiling`]), as room left: 0 at or past the ceiling.
    pub jobs: f32,
    /// Share of working-age residents with a degree, against the
    /// region's ([`REGION_COLLEGE_SHARE`]), at most 1.
    pub skilled_workers: f32,
    /// How well schools, libraries and clinics within a walk serve the
    /// average home (see [`crate::served`]).
    pub services: f32,
    /// What jams leave of the jobs the town could hold (see
    /// [`City::base_ceiling`]): 1 with no jams.
    pub traffic: f32,
    /// 1 while the city has money in hand; [`BINDS_BELOW`] while it
    /// spends more than it raises; in debt, half of what it has not cut
    /// back.
    pub money: f32,
    /// True while firms still hire or come: the town is filling its jobs
    /// or its export base is below the most it can hold.
    pub growing: bool,
    /// The limit holding the town back now: of skilled workers, services,
    /// traffic and money, the one that costs the town the most export
    /// jobs (see [`City::base_ceiling`]) when it costs at least
    /// [`BINDS_AT`] of those the town was founded with; else jobs.
    pub holding: Limit,
}

/// The money meter of a city that spends more than it raises but still
/// has money in hand: a warning, not yet a limit.
pub const BINDS_BELOW: f32 = 0.9;
/// A limit costing the town at least this share of the export jobs it
/// was founded with holds it back.
pub const BINDS_AT: f32 = 0.05;
/// A town whose export base is within this share of its ceiling has
/// reached it.
pub const AT_CEILING: f32 = 0.97;

impl City {
    /// The limits on the town's growth today (see [`GrowthLimits`]).
    pub fn growth_limits(&self) -> GrowthLimits {
        let loc = self.location();
        let n = self.network.node_count();
        let homes = self.land.units_by_node(Use::Housing, n);
        let units: f32 = homes.iter().sum();
        let services = if units > 0.0 {
            (0..n)
                .map(|i| homes[i] * crate::served(&loc, i))
                .sum::<f32>()
                / units
        } else {
            0.0
        };
        let draw = self.measure_draw(&loc);
        let ceiling = self.base_ceiling(draw);
        let base = self.base_jobs as f32;
        let jobs = if ceiling > 0.0 {
            (1.0 - base / ceiling).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let skilled_workers = (self.college_share() / REGION_COLLEGE_SHARE).min(1.0);
        let traffic = (1.0 - JAM_DRAW * self.jam_delay()).clamp(0.25, 1.0);
        let money = if self.treasury < 0.0 {
            0.5 * (1.0 - self.austerity)
        } else if self.budget().balance() < 0.0 {
            BINDS_BELOW
        } else {
            1.0
        };
        let workers = self
            .population
            .p_work
            .iter()
            .filter(|w| w.is_some())
            .count();
        let wanted: f32 = self.job_demand().iter().sum();
        let openings = wanted - workers as f32;
        let growing = openings > MAX_JOB_VACANCY * wanted || base < AT_CEILING * ceiling;
        // What each limit costs, as a share of the export jobs the town
        // was founded with: the draw it forgoes (after jams), or for
        // jams, the share of the ceiling they take. A town short of the
        // region's graduates is counted as forgoing the draw graduates
        // bring above it ([`SKILL_DRAW`]); a city in debt as losing what
        // a full set of services would draw, since it cuts staff first.
        let jams = traffic;
        let costs = [
            (
                Limit::SkilledWorkers,
                SKILL_DRAW * (REGION_COLLEGE_SHARE - self.college_share()).max(0.0) * jams,
            ),
            (Limit::Services, SERVICE_DRAW * (1.0 - services) * jams),
            (Limit::Traffic, (BARE_CEILING + draw) * (1.0 - jams)),
            (
                Limit::Money,
                if self.treasury < 0.0 {
                    SERVICE_DRAW * (1.0 - money)
                } else {
                    0.0
                },
            ),
        ];
        let holding = costs
            .iter()
            .filter(|(_, cost)| *cost >= BINDS_AT)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(Limit::Jobs, |&(l, _)| l);
        GrowthLimits {
            jobs,
            skilled_workers,
            services,
            traffic,
            money,
            growing,
            holding,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_town_without_services_is_held_back_by_them() {
        let mut c = City::blank(7, crate::SMALL_TOWN_BASE_JOBS);
        for i in 0..=6 {
            let at = -600.0 + i as f32 * 200.0;
            c.draw_street([-600.0, at], [600.0, at], crate::StreetKind::Local);
            c.draw_street([at, -600.0], [at, 600.0], crate::StreetKind::Local);
        }
        for _ in 0..12 {
            c.grow_day(0.1);
        }
        let l = c.growth_limits();
        assert!(l.services < 0.1, "{l:?}");
        assert_eq!(l.holding, Limit::Services, "{l:?}");
        assert_eq!(l.money, 1.0, "{l:?}");
    }
}
