//! Daily activity chains.

use lc_network::rng::Rng;
use lc_network::NodeId;

/// Milliseconds since midnight.
pub type Time = u64;

pub const MINUTE: Time = 60_000;
pub const HOUR: Time = 60 * MINUTE;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ActivityKind {
    Home,
    Work,
    School,
    Shop,
    /// Restaurants, cafes, bars.
    Eat,
    /// Parks, plazas, libraries, gyms: the third spaces.
    Leisure,
    /// Errands: services, appointments.
    Errand,
}

impl ActivityKind {
    /// Fixed activities have a known location; flexible ones get a
    /// destination from destination choice.
    pub fn is_fixed(self) -> bool {
        matches!(
            self,
            ActivityKind::Home | ActivityKind::Work | ActivityKind::School
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Activity {
    pub kind: ActivityKind,
    /// Known for fixed activities; `None` until destination choice runs.
    pub location: Option<NodeId>,
    /// Desired start time.
    pub start: Time,
    /// Desired duration. The last activity of the day (home) has none.
    pub duration: Option<Time>,
}

/// One person's intended day. Always starts and ends at home.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DayPlan {
    pub activities: Vec<Activity>,
}

impl DayPlan {
    /// Number of trips this plan implies.
    pub fn trips(&self) -> usize {
        self.activities.len().saturating_sub(1)
    }
}

/// Picks a time uniformly in `[lo, hi)`, rounded to whole minutes.
fn time_between(rng: &mut Rng, lo: Time, hi: Time) -> Time {
    let minutes = (hi - lo) / MINUTE;
    lo + rng.below(minutes.max(1)) * MINUTE
}

/// Inputs to plan generation for one person.
pub struct PlanInputs {
    pub home: NodeId,
    pub work: Option<NodeId>,
    pub school: Option<NodeId>,
    pub is_retired: bool,
}

/// Generates a realistic daily activity chain.
///
/// Shapes follow typical travel-survey patterns: commuters leave between
/// 06:30 and 09:30, a share take a lunch trip, many stop on the way home;
/// people without a commute make one to three discretionary tours.
pub fn generate_day(rng: &mut Rng, p: &PlanInputs) -> DayPlan {
    let mut acts = Vec::new();
    let home = |start| Activity {
        kind: ActivityKind::Home,
        location: Some(p.home),
        start,
        duration: None,
    };
    let flexible = |kind, start, duration| Activity {
        kind,
        location: None,
        start,
        duration: Some(duration),
    };
    acts.push(home(0));

    let anchor = p
        .work
        .map(|n| (ActivityKind::Work, n))
        .or(p.school.map(|n| (ActivityKind::School, n)));

    match anchor {
        Some((kind, place)) => {
            let (lo, hi, length) = match kind {
                ActivityKind::School => (7 * HOUR + 30 * MINUTE, 8 * HOUR + 30 * MINUTE, 7 * HOUR),
                _ => (
                    6 * HOUR + 30 * MINUTE,
                    9 * HOUR + 30 * MINUTE,
                    8 * HOUR + 30 * MINUTE,
                ),
            };
            let start = time_between(rng, lo, hi);
            let wiggle = rng.below(61) * MINUTE;
            let end = start + length - 30 * MINUTE + wiggle;
            // Lunch trip for 25% of workers.
            if kind == ActivityKind::Work && rng.below(100) < 25 {
                let lunch = time_between(rng, 11 * HOUR + 45 * MINUTE, 13 * HOUR);
                acts.push(Activity {
                    kind,
                    location: Some(place),
                    start,
                    duration: Some(lunch - start),
                });
                acts.push(flexible(ActivityKind::Eat, lunch, 40 * MINUTE));
                acts.push(Activity {
                    kind,
                    location: Some(place),
                    start: lunch + 45 * MINUTE,
                    duration: Some(end - (lunch + 45 * MINUTE)),
                });
            } else {
                acts.push(Activity {
                    kind,
                    location: Some(place),
                    start,
                    duration: Some(end - start),
                });
            }
            // 40% stop somewhere on the way home.
            if rng.below(100) < 40 {
                let kind = match rng.below(4) {
                    0 | 1 => ActivityKind::Shop,
                    2 => ActivityKind::Leisure,
                    _ => ActivityKind::Eat,
                };
                acts.push(flexible(
                    kind,
                    end + 15 * MINUTE,
                    30 * MINUTE + rng.below(60) * MINUTE,
                ));
            }
            // 20% go out again in the evening.
            if rng.below(100) < 20 {
                let kind = if rng.below(2) == 0 {
                    ActivityKind::Leisure
                } else {
                    ActivityKind::Eat
                };
                let last_end = acts
                    .last()
                    .map(|a| a.start + a.duration.unwrap_or(0))
                    .unwrap_or(0);
                acts.push(home(last_end + 20 * MINUTE));
                let start = (last_end + 90 * MINUTE).max(19 * HOUR);
                acts.push(flexible(kind, start, HOUR + rng.below(90) * MINUTE));
            }
        }
        None => {
            let tours = 1 + rng.below(if p.is_retired { 3 } else { 2 });
            let mut t = time_between(rng, 9 * HOUR, 11 * HOUR);
            for i in 0..tours {
                let kind = match rng.below(6) {
                    0 | 1 => ActivityKind::Shop,
                    2 | 3 => ActivityKind::Leisure,
                    4 => ActivityKind::Errand,
                    _ => ActivityKind::Eat,
                };
                let duration = 30 * MINUTE + rng.below(90) * MINUTE;
                acts.push(flexible(kind, t, duration));
                t += duration + 20 * MINUTE;
                if i + 1 < tours {
                    // Back home between tours.
                    acts.push(home(t));
                    t += HOUR + rng.below(120) * MINUTE;
                }
            }
        }
    }

    let last_end = acts
        .last()
        .map(|a| a.start + a.duration.unwrap_or(0))
        .unwrap_or(0);
    acts.push(home(last_end + 15 * MINUTE));
    // Intermediate home stays get a duration up to the next start.
    for i in 0..acts.len() - 1 {
        if acts[i].duration.is_none() {
            let next = acts[i + 1].start;
            acts[i].duration = Some(next.saturating_sub(acts[i].start));
        }
    }
    DayPlan { activities: acts }
}
