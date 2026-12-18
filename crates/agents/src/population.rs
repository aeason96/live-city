//! Households and persons in column-oriented storage.

use crate::plan::{generate_day, ActivityKind, DayPlan, PlanInputs};
use lc_network::rng::Rng;
use lc_network::NodeId;

pub type HouseholdId = u32;
pub type PersonId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Role {
    Child,
    Student,
    Worker,
    /// Working age, not employed.
    AtHome,
    Retired,
}

/// A row view of one household.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Household {
    pub home: NodeId,
    /// Yearly income in city currency units.
    pub income: f32,
    pub cars: u8,
}

/// A row view of one person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Person {
    pub household: HouseholdId,
    pub age: u8,
    pub role: Role,
    pub work: Option<NodeId>,
    pub school: Option<NodeId>,
}

/// The highest rung of schooling a person has finished.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum Education {
    /// Not yet through primary school.
    #[default]
    None,
    /// Finished primary school (at 14).
    Primary,
    /// Finished high school (at 18).
    HighSchool,
    /// Finished college (at 22).
    College,
}

impl Education {
    /// Yearly pay of a full-time worker who stopped at this rung: those
    /// with more schooling fill better-paid jobs.
    pub fn wage(self) -> f32 {
        match self {
            Education::None => 22_000.0,
            Education::Primary => 28_000.0,
            Education::HighSchool => 40_000.0,
            Education::College => 62_000.0,
        }
    }

    pub const ALL: [Education; 4] = [
        Education::None,
        Education::Primary,
        Education::HighSchool,
        Education::College,
    ];
}

/// Everyone in the city, stored column by column.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Population {
    pub hh_home: Vec<NodeId>,
    pub hh_income: Vec<f32>,
    pub hh_cars: Vec<u8>,

    pub p_household: Vec<HouseholdId>,
    pub p_age: Vec<u8>,
    pub p_role: Vec<Role>,
    pub p_work: Vec<Option<NodeId>>,
    pub p_school: Vec<Option<NodeId>>,
    pub p_plan: Vec<DayPlan>,
    /// Works in another town, reached by the road out of town at its
    /// `p_work` node.
    pub p_away: Vec<bool>,
    /// The highest school each person has finished. Saves from before it
    /// existed are filled in on loading ([`Population::educate_from`]).
    #[serde(default)]
    pub p_education: Vec<Education>,
}

impl Population {
    pub fn household_count(&self) -> usize {
        self.hh_home.len()
    }

    pub fn person_count(&self) -> usize {
        self.p_household.len()
    }

    pub fn household(&self, h: HouseholdId) -> Household {
        let i = h as usize;
        Household {
            home: self.hh_home[i],
            income: self.hh_income[i],
            cars: self.hh_cars[i],
        }
    }

    pub fn person(&self, p: PersonId) -> Person {
        let i = p as usize;
        Person {
            household: self.p_household[i],
            age: self.p_age[i],
            role: self.p_role[i],
            work: self.p_work[i],
            school: self.p_school[i],
        }
    }

    fn push_household(&mut self, h: Household) -> HouseholdId {
        self.hh_home.push(h.home);
        self.hh_income.push(h.income);
        self.hh_cars.push(h.cars);
        (self.hh_home.len() - 1) as HouseholdId
    }

    fn push_person(&mut self, p: Person) -> PersonId {
        self.p_household.push(p.household);
        self.p_age.push(p.age);
        self.p_role.push(p.role);
        self.p_work.push(p.work);
        self.p_school.push(p.school);
        self.p_plan.push(DayPlan::default());
        self.p_away.push(false);
        self.p_education.push(Education::None);
        (self.p_household.len() - 1) as PersonId
    }

    /// Appends everyone in `other` (e.g. newly arrived households).
    /// Moves households to new homes: each `(household, node)` pair. The
    /// home stops of their members' plans move with them.
    pub fn move_households(&mut self, moves: &[(HouseholdId, NodeId)]) {
        if moves.is_empty() {
            return;
        }
        let mut to = vec![None; self.hh_home.len()];
        for &(h, node) in moves {
            self.hh_home[h as usize] = node;
            to[h as usize] = Some(node);
        }
        for (p, &h) in self.p_household.iter().enumerate() {
            if let Some(node) = to[h as usize] {
                for a in &mut self.p_plan[p].activities {
                    if a.kind == crate::plan::ActivityKind::Home {
                        a.location = Some(node);
                    }
                }
            }
        }
    }

    /// Removes the households marked in `leaving` (by household) and
    /// everyone in them, keeping the rest in order. Returns each old
    /// person's new id, `None` for those who left.
    pub fn remove_households(&mut self, leaving: &[bool]) -> Vec<Option<PersonId>> {
        let mut new_hh = vec![None; self.hh_home.len()];
        let mut next = 0 as HouseholdId;
        for (h, slot) in new_hh.iter_mut().enumerate() {
            if !leaving.get(h).copied().unwrap_or(false) {
                *slot = Some(next);
                next += 1;
            }
        }
        let kept: Vec<Option<PersonId>> = new_hh.clone();
        fn keep<T>(v: &mut Vec<T>, map: &[Option<u32>]) {
            let mut i = 0;
            v.retain(|_| {
                let keep = map[i].is_some();
                i += 1;
                keep
            });
        }
        keep(&mut self.hh_home, &kept);
        keep(&mut self.hh_income, &kept);
        keep(&mut self.hh_cars, &kept);
        let mut map = Vec::with_capacity(self.p_household.len());
        let mut next_p = 0 as PersonId;
        for &h in &self.p_household {
            if new_hh[h as usize].is_some() {
                map.push(Some(next_p));
                next_p += 1;
            } else {
                map.push(None);
            }
        }
        keep(&mut self.p_household, &map);
        for h in &mut self.p_household {
            *h = new_hh[*h as usize].expect("kept person in a kept household");
        }
        keep(&mut self.p_age, &map);
        keep(&mut self.p_role, &map);
        keep(&mut self.p_work, &map);
        keep(&mut self.p_school, &map);
        keep(&mut self.p_plan, &map);
        keep(&mut self.p_away, &map);
        keep(&mut self.p_education, &map);
        map
    }

    /// Adds a person to an existing household (a newborn), with an empty
    /// plan until the next day is planned. Returns their id.
    pub fn push_newcomer(&mut self, p: Person) -> PersonId {
        self.push_person(p)
    }

    /// Removes the people marked in `gone` (by person), and any household
    /// left with nobody in it, keeping the rest in order. Returns each old
    /// person's new id, `None` for those removed.
    pub fn remove_people(&mut self, gone: &[bool]) -> Vec<Option<PersonId>> {
        let households = self.household_count();
        let mut left = vec![false; households];
        for (p, &h) in self.p_household.iter().enumerate() {
            if !gone.get(p).copied().unwrap_or(false) {
                left[h as usize] = true;
            }
        }
        let mut new_hh = vec![None; households];
        let mut next = 0 as HouseholdId;
        for (h, slot) in new_hh.iter_mut().enumerate() {
            if left[h] {
                *slot = Some(next);
                next += 1;
            }
        }
        fn keep<T>(v: &mut Vec<T>, map: &[Option<u32>]) {
            let mut i = 0;
            v.retain(|_| {
                let keep = map[i].is_some();
                i += 1;
                keep
            });
        }
        keep(&mut self.hh_home, &new_hh);
        keep(&mut self.hh_income, &new_hh);
        keep(&mut self.hh_cars, &new_hh);
        let mut map = Vec::with_capacity(self.p_household.len());
        let mut next_p = 0 as PersonId;
        for p in 0..self.p_household.len() {
            if gone.get(p).copied().unwrap_or(false) {
                map.push(None);
            } else {
                map.push(Some(next_p));
                next_p += 1;
            }
        }
        keep(&mut self.p_household, &map);
        for h in &mut self.p_household {
            *h = new_hh[*h as usize].expect("a kept person's household is kept");
        }
        keep(&mut self.p_age, &map);
        keep(&mut self.p_role, &map);
        keep(&mut self.p_work, &map);
        keep(&mut self.p_school, &map);
        keep(&mut self.p_plan, &map);
        keep(&mut self.p_away, &map);
        keep(&mut self.p_education, &map);
        map
    }

    pub fn extend(&mut self, other: Population) {
        let offset = self.household_count() as HouseholdId;
        self.hh_home.extend(other.hh_home);
        self.hh_income.extend(other.hh_income);
        self.hh_cars.extend(other.hh_cars);
        self.p_household
            .extend(other.p_household.into_iter().map(|h| h + offset));
        self.p_age.extend(other.p_age);
        self.p_role.extend(other.p_role);
        self.p_work.extend(other.p_work);
        self.p_school.extend(other.p_school);
        self.p_plan.extend(other.p_plan);
        self.p_away.extend(other.p_away);
        self.p_education.extend(other.p_education);
    }

    /// Sends worker `p` to a job in another town, reached by the road out
    /// of town at `gateway`: their working day now starts with a drive
    /// there. Returns the job they leave in town, if they had one.
    pub fn work_away(&mut self, p: PersonId, gateway: NodeId) -> Option<NodeId> {
        let i = p as usize;
        let left = self.p_work[i].filter(|_| !self.p_away[i]);
        for a in &mut self.p_plan[i].activities {
            if a.kind == ActivityKind::Work {
                a.location = Some(gateway);
            }
        }
        self.p_work[i] = Some(gateway);
        self.p_away[i] = true;
        left
    }

    /// Jobs held in town, one node per worker: workers who work in
    /// another town are left out.
    pub fn local_jobs(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.p_work
            .iter()
            .zip(&self.p_away)
            .filter_map(|(w, away)| w.filter(|_| !away))
    }

    /// Gives everyone from person `first` on the schooling people bring
    /// from the region (see [`regional_education`]), each from a stream of
    /// their own so no other draw changes. Also fills in saves from
    /// before education was kept.
    pub fn educate_from(&mut self, first: usize, seed: u64) {
        self.p_education
            .resize(self.person_count(), Education::None);
        for p in first..self.person_count() {
            let mut rng =
                Rng::new(seed ^ 0x4544_5543 ^ (p as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let income = self.hh_income[self.p_household[p] as usize];
            self.p_education[p] =
                regional_education(self.p_age[p], self.p_role[p], income, &mut rng);
        }
    }

    /// Regenerates every person's plan for a new day.
    pub fn plan_day(&mut self, rng: &mut Rng) {
        for i in 0..self.person_count() {
            self.plan_person(i as PersonId, rng);
        }
    }

    /// Regenerates person `p`'s plan for the day, from where they live,
    /// work and study now.
    pub fn plan_person(&mut self, p: PersonId, rng: &mut Rng) {
        let i = p as usize;
        let inputs = PlanInputs {
            home: self.hh_home[self.p_household[i] as usize],
            work: self.p_work[i],
            school: self.p_school[i],
            is_retired: self.p_role[i] == Role::Retired,
        };
        self.p_plan[i] = generate_day(rng, &inputs);
    }
}

/// Schooling of a person who grew up elsewhere. Pupils have finished the
/// rungs below their age; of adults about a tenth stopped after primary
/// school and a third finished college, college more often the richer
/// the household (median income 60k).
pub fn regional_education(age: u8, role: Role, income: f32, rng: &mut Rng) -> Education {
    match (age, role) {
        (0..=13, _) => Education::None,
        (14..=17, _) => Education::Primary,
        (18..=21, Role::Student) => Education::HighSchool,
        _ => {
            let rich = (income.max(1.0) / 60_000.0).sqrt() as f64;
            let college = (0.33 * rich).min(0.85);
            let primary = (0.10 / rich).min(0.4);
            let x = rng.unit_f64();
            if age >= 22 && x < college {
                Education::College
            } else if x > 1.0 - primary {
                Education::Primary
            } else {
                Education::HighSchool
            }
        }
    }
}

/// Where people can live, work and study, with capacity weights. Until land
/// development exists these come from scenario setup; later they come from
/// buildings.
#[derive(Clone, Debug, Default)]
pub struct PopulationSpec {
    /// Total households to create.
    pub households: u32,
    /// `(node, weight)`: relative housing capacity at each node.
    pub homes: Vec<(NodeId, f32)>,
    /// `(node, weight)`: relative job counts.
    pub jobs: Vec<(NodeId, f32)>,
    /// `(node, weight)`: relative school capacity.
    pub schools: Vec<(NodeId, f32)>,
    /// How much a household living at each node needs a car, 0..1 (see
    /// [`cars_for`]), indexed by node. Empty: 0.5 everywhere.
    pub car_need: Vec<f32>,
    /// Lowest yearly income to draw: households are drawn from the usual
    /// income spread, above this. 0 for everyone.
    pub min_income: f32,
    /// Yearly income to draw below, if above 0.
    pub max_income: f32,
}

/// How strongly car need moves the odds of owning each car: from a place
/// where nothing needs a car to one where everything does, the odds rise
/// about 20-fold. Studies of car ownership find density and transit
/// access among the strongest predictors after income.
pub const CAR_NEED_EFFECT: f64 = 3.0;

/// How many cars a household chooses to own: one chance per car it could
/// use (one per three members, rounded up), each more likely with income,
/// household size and how much its home needs a car (`need`, 0..1; 0.5 is
/// a typical place).
pub fn cars_for(income: f32, size: u32, need: f32, rng: &mut Rng) -> u8 {
    let base = (0.35 + income as f64 / 200_000.0 + 0.05 * size as f64).min(0.95);
    let odds = base / (1.0 - base) * (CAR_NEED_EFFECT * (need as f64 - 0.5)).exp();
    let chance = odds / (1.0 + odds);
    let mut cars = 0u8;
    for _ in 0..(1 + size / 3) {
        if rng.unit_f64() < chance {
            cars += 1;
        }
    }
    cars
}

/// Picks a node with probability proportional to its weight.
struct Picker {
    nodes: Vec<NodeId>,
    cumulative: Vec<f64>,
}

impl Picker {
    fn new(items: &[(NodeId, f32)]) -> Option<Picker> {
        let mut total = 0.0;
        let mut cumulative = Vec::with_capacity(items.len());
        for &(_, w) in items {
            total += w.max(0.0) as f64;
            cumulative.push(total);
        }
        (total > 0.0).then(|| Picker {
            nodes: items.iter().map(|i| i.0).collect(),
            cumulative,
        })
    }

    fn pick(&self, rng: &mut Rng) -> NodeId {
        let x = rng.unit_f64() * self.cumulative.last().copied().unwrap_or(0.0);
        let i = self.cumulative.partition_point(|&c| c <= x);
        self.nodes[i.min(self.nodes.len() - 1)]
    }
}

/// Creates a synthetic population with a realistic mix of household sizes,
/// ages, incomes and car ownership, then plans day 0.
///
/// # Panics
/// If `spec.homes` has no positive weight.
pub fn generate(spec: &PopulationSpec, seed: u64) -> Population {
    let mut rng = Rng::new(seed);
    let homes = Picker::new(&spec.homes).expect("need somewhere to live");
    let jobs = Picker::new(&spec.jobs);
    let schools = Picker::new(&spec.schools);
    let mut pop = Population::default();

    for _ in 0..spec.households {
        // Household size: 1 (30%), 2 (33%), 3 (16%), 4 (14%), 5 (7%).
        let size = match rng.below(100) {
            0..=29 => 1,
            30..=62 => 2,
            63..=78 => 3,
            79..=92 => 4,
            _ => 5,
        };
        // Log-normal-ish income: median around 60k.
        let mut income;
        loop {
            let z: f64 = (0..6).map(|_| rng.unit_f64()).sum::<f64>() - 3.0;
            income = (60_000.0 * (0.6 * z).exp()) as f32;
            if income >= spec.min_income && (spec.max_income <= 0.0 || income < spec.max_income) {
                break;
            }
        }
        // Car ownership rises with income, household size and how much
        // the home's location needs a car.
        let home = homes.pick(&mut rng);
        let need = spec.car_need.get(home as usize).copied().unwrap_or(0.5);
        let cars = cars_for(income, size, need, &mut rng);
        let h = pop.push_household(Household { home, income, cars });

        for member in 0..size {
            let age: u8 = if member < 2 {
                // Adults.
                if size == 1 || member == 0 {
                    20 + rng.below(66) as u8
                } else {
                    22 + rng.below(60) as u8
                }
            } else {
                rng.below(18) as u8
            };
            let role = match age {
                0..=5 => Role::Child,
                6..=17 => Role::Student,
                18..=21 if rng.below(100) < 60 => Role::Student,
                66.. => Role::Retired,
                _ if rng.below(100) < 78 => Role::Worker,
                _ => Role::AtHome,
            };
            let work = match (&jobs, role) {
                (Some(j), Role::Worker) => Some(j.pick(&mut rng)),
                _ => None,
            };
            let school = match (&schools, role) {
                (Some(s), Role::Student) => Some(s.pick(&mut rng)),
                _ => None,
            };
            pop.push_person(Person {
                household: h,
                age,
                role,
                work,
                school,
            });
        }
    }
    pop.plan_day(&mut rng);
    pop.educate_from(0, seed);
    pop
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::ActivityKind;

    fn spec(households: u32) -> PopulationSpec {
        PopulationSpec {
            min_income: 0.0,
            max_income: 0.0,
            households,
            homes: (0..50).map(|n| (n, 1.0)).collect(),
            jobs: (50..60).map(|n| (n, 2.0)).collect(),
            schools: vec![(60, 1.0)],
            car_need: Vec::new(),
        }
    }

    #[test]
    fn extend_keeps_household_links() {
        let mut a = generate(&spec(10), 1);
        let b = generate(&spec(5), 2);
        let (ha, pa) = (a.household_count(), a.person_count());
        let first_b_home = b.hh_home[b.p_household[0] as usize];
        a.extend(b);
        assert_eq!(a.household_count(), ha + 5);
        let p = a.person(pa as PersonId);
        assert_eq!(a.household(p.household).home, first_b_home);
    }

    #[test]
    fn removing_households_keeps_everyone_else_intact() {
        let mut pop = generate(&spec(40), 3);
        let before = pop.clone();
        let leaving: Vec<bool> = (0..40).map(|h| h % 3 == 0).collect();
        let map = pop.remove_households(&leaving);
        assert_eq!(pop.household_count(), 40 - 14);
        assert_eq!(map.len(), before.person_count());
        // Every person who stayed has the same age, work and home as before.
        for (old, new) in map.iter().enumerate() {
            let old_hh = before.p_household[old] as usize;
            match new {
                None => assert!(leaving[old_hh]),
                Some(p) => {
                    assert!(!leaving[old_hh]);
                    let (a, b) = (before.person(old as PersonId), pop.person(*p));
                    assert_eq!((a.age, a.work, a.school), (b.age, b.work, b.school));
                    assert_eq!(before.hh_home[old_hh], pop.hh_home[b.household as usize]);
                    assert_eq!(
                        before.hh_income[old_hh],
                        pop.hh_income[b.household as usize]
                    );
                }
            }
        }
        let kept = map.iter().filter(|p| p.is_some()).count();
        assert_eq!(pop.person_count(), kept);
        assert_eq!(pop.p_plan.len(), kept);
        assert_eq!(pop.p_away.len(), kept);
    }

    #[test]
    fn deterministic_from_seed() {
        let a = generate(&spec(500), 7);
        let b = generate(&spec(500), 7);
        assert_eq!(a.p_plan, b.p_plan);
        assert_eq!(a.hh_home, b.hh_home);
    }

    #[test]
    fn realistic_mix() {
        let pop = generate(&spec(10_000), 1);
        let n = pop.person_count() as f64;
        let per_household = n / pop.household_count() as f64;
        assert!((2.1..2.7).contains(&per_household), "{per_household}");
        let workers = pop.p_role.iter().filter(|r| **r == Role::Worker).count() as f64;
        assert!(
            (0.35..0.6).contains(&(workers / n)),
            "worker share {}",
            workers / n
        );
        let car_free = pop.hh_cars.iter().filter(|c| **c == 0).count() as f64;
        let share = car_free / pop.household_count() as f64;
        assert!((0.1..0.5).contains(&share), "car-free share {share}");
    }

    #[test]
    fn car_need_drives_ownership() {
        let mean = |need: f32| {
            let mut rng = Rng::new(9);
            (0..4000)
                .map(|_| cars_for(60_000.0, 2, need, &mut rng) as f64)
                .sum::<f64>()
                / 4000.0
        };
        let (low, mid, high) = (mean(0.0), mean(0.5), mean(1.0));
        assert!(low < 0.6 * mid && mid < high, "{low} {mid} {high}");
        // A typical place keeps the original calibration: about 0.8 per
        // two-person household at the median income.
        assert!((0.7..0.9).contains(&mid), "{mid}");
    }

    #[test]
    fn plans_are_well_formed() {
        let pop = generate(&spec(2_000), 3);
        for (i, plan) in pop.p_plan.iter().enumerate() {
            let acts = &plan.activities;
            let p = pop.person(i as PersonId);
            let home = pop.household(p.household).home;
            assert!(acts.len() >= 2, "person {i} stays home all day");
            assert_eq!(acts[0].kind, ActivityKind::Home);
            assert_eq!(acts.last().unwrap().kind, ActivityKind::Home);
            assert_eq!(acts.last().unwrap().location, Some(home));
            for w in acts.windows(2) {
                let end = w[0].start + w[0].duration.unwrap();
                assert!(end <= w[1].start, "person {i}: overlap {w:?}");
            }
            for a in acts {
                assert_eq!(a.kind.is_fixed(), a.location.is_some());
                if a.kind == ActivityKind::Work {
                    assert_eq!(a.location, p.work);
                }
            }
            assert!(acts.last().unwrap().start < 30 * crate::plan::HOUR);
        }
    }

    #[test]
    fn morning_peak_for_commuters() {
        let pop = generate(&spec(5_000), 4);
        let mut departures = [0u32; 24];
        for plan in &pop.p_plan {
            if let Some(a) = plan.activities.get(1) {
                if matches!(a.kind, ActivityKind::Work | ActivityKind::School) {
                    departures[(a.start / crate::plan::HOUR) as usize] += 1;
                }
            }
        }
        let peak: u32 = departures[7..9].iter().sum();
        let total: u32 = departures.iter().sum();
        assert!(peak as f64 / total as f64 > 0.5, "{departures:?}");
    }
}
