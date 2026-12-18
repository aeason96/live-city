//! People grow older, day by day: children start school, students
//! finish it and look for work, workers retire, the old die, and couples
//! have children. Game time runs fast, as in city builders: a person
//! ages a year every [`YEAR_DAYS`] days on average.

use crate::population::{Education, HouseholdId, Person, PersonId, Population, Role};
use lc_network::rng::Rng;
use lc_network::NodeId;

/// Simulated days per year of age, on average: a teenager finishes high
/// school within about 80 days, and a college course takes about as long.
pub const YEAR_DAYS: f64 = 20.0;
/// Age at which children start primary school.
pub const SCHOOL_AGE: u8 = 6;
/// Age at which pupils finish primary school and move up to high school.
pub const PRIMARY_DONE: u8 = 14;
/// Age at which pupils finish high school.
pub const HIGH_SCHOOL_DONE: u8 = 18;
/// Age at which students finish college.
pub const COLLEGE_DONE: u8 = 22;
/// Share of high-school leavers who go on to college.
pub const COLLEGE_SHARE: u64 = 60;
/// Age at which workers retire.
pub const RETIREMENT_AGE: u8 = 66;
/// Share of a worker's pay their household loses when they retire.
pub const PENSION_CUT: f32 = 0.4;
/// Least yearly income a household is left with.
pub const MIN_INCOME: f32 = 8_000.0;
/// Children a couple with an adult of [`PARENT_AGES`] and room for one
/// more has per year: about 1.6 over fifteen years.
pub const BIRTHS_PER_YEAR: f64 = 0.11;
/// Ages of an adult who may have a child.
pub const PARENT_AGES: std::ops::RangeInclusive<u8> = 22..=40;
/// Most members a household grows to by births.
pub const MOST_MEMBERS: usize = 5;
/// Share of households of retired people who move away each year, to
/// be near family or somewhere smaller, freeing their home.
pub const RETIRED_LEAVE_PER_YEAR: f64 = 0.08;

/// Chance of dying in the year after a birthday at `age` (Gompertz): about
/// 2% at 70, 10% at 85 and 45% at 100. Nobody dies younger than 60 here.
pub fn death_chance(age: u8) -> f64 {
    if age < 60 {
        return 0.0;
    }
    (0.1 * ((age as f64 - 85.0) / 10.0).exp()).min(1.0)
}

/// What a day of ageing changed.
#[derive(Debug, Default)]
pub struct Aged {
    /// Each old person's new id (`None` for those who died, or whose
    /// household left with nobody grown-up in it), for the people who
    /// were there before; newborns come after them.
    pub map: Vec<Option<PersonId>>,
    /// People (new ids) who left school today and look for work.
    pub leavers: Vec<PersonId>,
    /// Children who started school and students who moved on to college.
    pub new_pupils: u32,
    pub births: u32,
    pub deaths: u32,
    pub retirements: u32,
    /// Households of retired people who moved away.
    pub retired_left: u32,
    /// People (new ids) whose day changed: new pupils, leavers, the newly
    /// retired and newborns. Their plans are for the caller to redo once
    /// it has found them a school or a job.
    pub changed: Vec<PersonId>,
    /// Pupils (new ids) who finished a rung today, with the school they
    /// went to: the caller credits the rung only if that school teaches
    /// it (a teenager taught at a primary school for want of a high
    /// school finishes nothing).
    pub graduates: Vec<(PersonId, Education, NodeId)>,
}

/// One day of ageing, from a stream of its own (`rng`). Each person has a
/// birthday with chance 1 / [`YEAR_DAYS`]; on it, children of
/// [`SCHOOL_AGE`] start school (their school is for the caller to pick),
/// pupils of [`HIGH_SCHOOL_DONE`] go on to college or look for work,
/// students of [`COLLEGE_DONE`] look for work, and people of
/// [`RETIREMENT_AGE`] retire, leaving their job. The old may die (see
/// [`death_chance`]); a household left with no adult moves away. Then
/// couples with a parent of [`PARENT_AGES`] may have a child (see
/// [`BIRTHS_PER_YEAR`]).
pub fn age_one_day(pop: &mut Population, rng: &mut Rng) -> Aged {
    let mut aged = Aged::default();
    let n = pop.person_count();
    let birthday = 1.0 / YEAR_DAYS;
    let mut dying = vec![false; n];
    let mut leavers_old: Vec<usize> = Vec::new();
    let mut changed_old: Vec<usize> = Vec::new();
    let mut graduates_old: Vec<(usize, Education, NodeId)> = Vec::new();
    for (p, dies) in dying.iter_mut().enumerate() {
        if rng.unit_f64() >= birthday {
            continue;
        }
        let age = pop.p_age[p].saturating_add(1);
        pop.p_age[p] = age;
        if rng.unit_f64() < death_chance(age) {
            *dies = true;
            aged.deaths += 1;
            continue;
        }
        if pop.p_role[p] == Role::Student {
            let rung = match age {
                PRIMARY_DONE => Some(Education::Primary),
                HIGH_SCHOOL_DONE => Some(Education::HighSchool),
                a if a >= COLLEGE_DONE => Some(Education::College),
                _ => None,
            };
            if let (Some(rung), Some(school)) = (rung, pop.p_school[p]) {
                graduates_old.push((p, rung, school));
            }
        }
        match (pop.p_role[p], age) {
            (Role::Child, a) if a >= SCHOOL_AGE => {
                pop.p_role[p] = Role::Student;
                aged.new_pupils += 1;
                changed_old.push(p);
            }
            (Role::Student, HIGH_SCHOOL_DONE) => {
                if rng.below(100) < COLLEGE_SHARE {
                    aged.new_pupils += 1;
                    changed_old.push(p);
                } else {
                    leavers_old.push(p);
                }
            }
            (Role::Student, a) if a >= COLLEGE_DONE => leavers_old.push(p),
            (Role::Worker | Role::AtHome, a) if a >= RETIREMENT_AGE => {
                if pop.p_role[p] == Role::Worker {
                    // A pension of three fifths of their pay.
                    let h = pop.p_household[p] as usize;
                    let cut = PENSION_CUT * pop.p_education[p].wage();
                    pop.hh_income[h] = (pop.hh_income[h] - cut).max(MIN_INCOME);
                }
                pop.p_role[p] = Role::Retired;
                pop.p_work[p] = None;
                pop.p_away[p] = false;
                aged.retirements += 1;
                changed_old.push(p);
            }
            _ => {}
        }
    }
    for &p in &leavers_old {
        pop.p_role[p] = Role::AtHome;
        pop.p_school[p] = None;
    }
    // A household with no adult left moves away whole, and so, now and
    // then, does one of retired people.
    let households = pop.household_count();
    let mut adults = vec![0u32; households];
    let mut all_retired = vec![true; households];
    for (p, &h) in pop.p_household.iter().enumerate() {
        let h = h as usize;
        if !dying[p] && pop.p_age[p] >= 18 {
            adults[h] += 1;
        }
        all_retired[h] &= pop.p_role[p] == Role::Retired;
    }
    let retired_leave = RETIRED_LEAVE_PER_YEAR / YEAR_DAYS;
    let leaving: Vec<bool> = (0..households)
        .map(|h| adults[h] == 0 || (all_retired[h] && rng.unit_f64() < retired_leave))
        .collect();
    aged.retired_left = leaving
        .iter()
        .zip(&adults)
        .filter(|(&l, &a)| l && a > 0)
        .count() as u32;
    for (d, &h) in dying.iter_mut().zip(&pop.p_household) {
        if leaving[h as usize] {
            *d = true;
        }
    }
    aged.map = pop.remove_people(&dying);
    aged.leavers = leavers_old.iter().filter_map(|&p| aged.map[p]).collect();
    aged.graduates = graduates_old
        .iter()
        .filter_map(|&(p, rung, school)| aged.map[p].map(|q| (q, rung, school)))
        .collect();
    aged.changed = changed_old
        .iter()
        .chain(&leavers_old)
        .filter_map(|&p| aged.map[p])
        .collect();
    // Births.
    let households = pop.household_count();
    let mut members = vec![0usize; households];
    let mut adults = vec![0usize; households];
    let mut parent = vec![false; households];
    for p in 0..pop.person_count() {
        let h = pop.p_household[p] as usize;
        members[h] += 1;
        adults[h] += usize::from(pop.p_age[p] >= 18);
        parent[h] |= PARENT_AGES.contains(&pop.p_age[p]);
    }
    let chance = BIRTHS_PER_YEAR / YEAR_DAYS;
    for h in 0..households {
        if parent[h] && adults[h] >= 2 && members[h] < MOST_MEMBERS && rng.unit_f64() < chance {
            let baby = pop.push_newcomer(Person {
                household: h as HouseholdId,
                age: 0,
                role: Role::Child,
                work: None,
                school: None,
            });
            aged.changed.push(baby);
            aged.births += 1;
        }
    }
    aged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::population::{generate, PopulationSpec};

    fn town(seed: u64) -> Population {
        generate(
            &PopulationSpec {
                min_income: 0.0,
                max_income: 0.0,
                households: 500,
                homes: (0..50).map(|n| (n, 1.0)).collect(),
                jobs: (50..60).map(|n| (n, 2.0)).collect(),
                schools: vec![(60, 1.0)],
                car_need: Vec::new(),
            },
            seed,
        )
    }

    #[test]
    fn ageing_is_deterministic() {
        let (mut a, mut b) = (town(1), town(1));
        for day in 0..30 {
            age_one_day(&mut a, &mut Rng::new(day));
            age_one_day(&mut b, &mut Rng::new(day));
        }
        assert_eq!(a.p_age, b.p_age);
        assert_eq!(a.p_role, b.p_role);
        assert_eq!(a.hh_home, b.hh_home);
    }

    #[test]
    fn a_year_of_days_ages_people_about_a_year() {
        // Everyone 30 and working: nobody dies, retires or leaves, and
        // newborns join at the end.
        let mut pop = town(2);
        let n = pop.person_count();
        for p in 0..n {
            pop.p_age[p] = 30;
            pop.p_role[p] = Role::Worker;
        }
        let mut born = 0;
        for day in 0..YEAR_DAYS as u64 * 5 {
            born += age_one_day(&mut pop, &mut Rng::new(100 + day)).births;
        }
        assert!(born > 0, "nobody was born");
        assert_eq!(pop.person_count(), n + born as usize);
        let mean = pop.p_age[..n].iter().map(|&a| a as f64).sum::<f64>() / n as f64;
        assert!(
            (mean - 35.0).abs() < 0.5,
            "mean age {mean} after five years"
        );
    }

    #[test]
    fn roles_follow_age() {
        let mut pop = town(3);
        for day in 0..200 {
            let aged = age_one_day(&mut pop, &mut Rng::new(7 + day));
            for &p in &aged.leavers {
                assert_eq!(pop.p_role[p as usize], Role::AtHome);
            }
        }
        for p in 0..pop.person_count() {
            let (age, role) = (pop.p_age[p], pop.p_role[p]);
            if role == Role::Child {
                assert!(age < SCHOOL_AGE);
            }
            if role == Role::Student {
                assert!(
                    (SCHOOL_AGE..COLLEGE_DONE).contains(&age),
                    "student of {age}"
                );
            }
            if age < 18 {
                assert!(matches!(role, Role::Child | Role::Student));
            }
        }
        // Every household still has an adult.
        let mut adult = vec![false; pop.household_count()];
        for p in 0..pop.person_count() {
            adult[pop.p_household[p] as usize] |= pop.p_age[p] >= 18;
        }
        assert!(adult.iter().all(|&a| a));
    }

    #[test]
    fn pupils_finish_the_rung_for_their_age_at_their_school() {
        let mut pop = town(5);
        let mut seen = [0u32; 4];
        for day in 0..200 {
            let aged = age_one_day(&mut pop, &mut Rng::new(50 + day));
            for &(p, rung, school) in &aged.graduates {
                seen[rung as usize] += 1;
                assert_eq!(school, 60, "graduates name their school");
                let age = pop.p_age[p as usize];
                let want = match rung {
                    Education::Primary => PRIMARY_DONE,
                    Education::HighSchool => HIGH_SCHOOL_DONE,
                    _ => COLLEGE_DONE,
                };
                assert!(age == want || (rung == Education::College && age > want));
            }
            // Ageing itself credits nothing: that is for the caller.
            assert!(pop.p_education.len() == pop.person_count());
        }
        assert!(seen[1] > 0 && seen[2] > 0 && seen[3] > 0, "{seen:?}");
    }

    #[test]
    fn newcomers_bring_schooling_by_age() {
        let pop = town(9);
        for p in 0..pop.person_count() {
            let (age, e) = (pop.p_age[p], pop.p_education[p]);
            if age < PRIMARY_DONE {
                assert_eq!(e, Education::None);
            }
            if age >= 18 && pop.p_role[p] != Role::Student {
                assert!(e >= Education::Primary);
            }
        }
        let adults: Vec<usize> = (0..pop.person_count())
            .filter(|&p| pop.p_age[p] >= 22)
            .collect();
        let college = adults
            .iter()
            .filter(|&&p| pop.p_education[p] == Education::College)
            .count();
        let share = college as f64 / adults.len() as f64;
        assert!((0.2..0.5).contains(&share), "college share {share}");
    }
}
