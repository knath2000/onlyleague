//! Patterns over several games, each with its count, and the one the player is working on.

use crate::review::metrics::{BIG_LEAD, Metrics, Phase};
use serde::{Deserialize, Serialize};

const EARLY: u64 = 10 * 60_000;
const BEHIND_CS: i64 = 10;
const BEHIND_GOLD: i64 = 500;
/// With fewer games, habits are early signs.
pub const ENOUGH_GAMES: usize = 10;
/// Something that happened once is not a habit, and neither is something rare.
const MIN_COUNT: usize = 2;
const MIN_SHARE: f64 = 0.3;
/// An average of fewer games in the role says nothing.
const MIN_ROLE_GAMES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HabitKind {
    EarlyDeathWithoutWard,
    DeathsInLane,
    DeathsAlone,
    DeathBeforeObjective,
    BehindInCs,
    BehindInGold,
    NoControlWard,
    LostLead,
}

impl HabitKind {
    const ALL: [Self; 8] = [
        Self::EarlyDeathWithoutWard,
        Self::DeathsInLane,
        Self::DeathsAlone,
        Self::DeathBeforeObjective,
        Self::BehindInCs,
        Self::BehindInGold,
        Self::NoControlWard,
        Self::LostLead,
    ];

    fn title(self) -> String {
        match self {
            Self::EarlyDeathWithoutWard => {
                "Died before 10:00 without placing a ward in the 2 minutes before".to_string()
            }
            Self::DeathsInLane => "Died 2 or more times before 14:00".to_string(),
            Self::DeathsAlone => "Died 2 or more times with no ally nearby".to_string(),
            Self::DeathBeforeObjective => {
                "Died in the minute before a dragon or Baron was taken".to_string()
            }
            Self::BehindInCs => {
                format!("{BEHIND_CS} or more cs behind your lane opponent at 10:00")
            }
            Self::BehindInGold => {
                format!("{BEHIND_GOLD} or more gold behind your lane opponent at 15:00")
            }
            Self::NoControlWard => "Placed no control ward".to_string(),
            Self::LostLead => {
                format!("Lost after your team led by {BIG_LEAD} gold or more")
            }
        }
    }

    /// The same as something to do.
    fn goal(self) -> String {
        match self {
            Self::EarlyDeathWithoutWard => {
                "Before 10:00, never die without a ward placed in the last 2 minutes".to_string()
            }
            Self::DeathsInLane => "Die at most once before 14:00".to_string(),
            Self::DeathsAlone => "Die at most once with no ally nearby".to_string(),
            Self::DeathBeforeObjective => {
                "Stay alive in the minute before every dragon and Baron".to_string()
            }
            Self::BehindInCs => {
                format!("Be less than {BEHIND_CS} cs behind your lane opponent at 10:00")
            }
            Self::BehindInGold => {
                format!("Be less than {BEHIND_GOLD} gold behind your lane opponent at 15:00")
            }
            Self::NoControlWard => "Place at least one control ward".to_string(),
            Self::LostLead => format!("Win the games your team leads by {BIG_LEAD} gold"),
        }
    }

    /// Whether it happened in this game. `None` if this game cannot tell.
    fn happened(self, game: &Metrics) -> Option<bool> {
        let deaths = &game.deaths;
        Some(match self {
            Self::EarlyDeathWithoutWard => {
                deaths.iter().any(|death| death.at < EARLY && !death.warded)
            }
            Self::DeathsInLane => {
                let lane = deaths.iter().filter(|death| death.phase == Phase::Lane);
                lane.count() >= 2
            }
            Self::DeathsAlone => {
                let alone = deaths
                    .iter()
                    .filter(|death| death.alone == Some(true))
                    .count();
                let unknown = deaths.iter().filter(|death| death.alone.is_none()).count();
                if alone < 2 && alone + unknown >= 2 {
                    return None;
                }
                alone >= 2
            }
            Self::DeathBeforeObjective => deaths.iter().any(|death| death.objective.is_some()),
            Self::BehindInCs => game.at_10?.cs <= -BEHIND_CS,
            Self::BehindInGold => game.at_15?.gold <= -BEHIND_GOLD,
            Self::NoControlWard => game.me.control_wards == 0,
            Self::LostLead => game.lost_lead.is_some(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Habit {
    pub kind: HabitKind,
    pub title: String,
    pub goal: String,
    /// It happened in this many games …
    pub count: usize,
    /// … of this many that can tell.
    pub games: usize,
}

/// The habits in these games, most frequent first.
pub fn find(games: &[Metrics]) -> Vec<Habit> {
    let mut habits: Vec<Habit> = HabitKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let known: Vec<bool> = games
                .iter()
                .filter_map(|game| kind.happened(game))
                .collect();
            let count = known.iter().filter(|happened| **happened).count();
            (count >= MIN_COUNT && count as f64 >= MIN_SHARE * known.len() as f64).then(|| Habit {
                kind,
                title: kind.title(),
                goal: kind.goal(),
                count,
                games: known.len(),
            })
        })
        .collect();
    habits.sort_by(|one, other| {
        let share = |habit: &Habit| habit.count as f64 / habit.games as f64;
        share(other).total_cmp(&share(one))
    });
    habits
}

/// The one goal the player chose, as saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Focus {
    pub kind: HabitKind,
    /// Unix time in milliseconds. Only later games are checked.
    pub since: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusProgress {
    pub kind: HabitKind,
    pub goal: String,
    /// Games since the goal was chosen, oldest first.
    pub results: Vec<FocusResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusResult {
    pub id: String,
    pub champion: String,
    /// `None` if the game cannot tell, for example because it ended too early.
    pub met: Option<bool>,
}

/// Check the goal against every game since. `games` come newest first.
pub fn check(focus: &Focus, games: &[Metrics]) -> FocusProgress {
    FocusProgress {
        kind: focus.kind,
        goal: focus.kind.goal(),
        results: games
            .iter()
            .rev()
            .filter(|game| game.ended_at > focus.since)
            .map(|game| FocusResult {
                id: game.id.clone(),
                champion: game.me.champion.clone(),
                met: focus.kind.happened(game).map(|happened| !happened),
            })
            .collect(),
    }
}

/// One number of the last game next to the player's own average in the same role.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub label: &'static str,
    pub value: f64,
    pub average: f64,
    /// The number of other games behind the average.
    pub games: usize,
}

type Measure = fn(&Metrics) -> Option<f64>;
const COMPARED: [(&str, Measure); 7] = [
    ("Cs difference at 10:00", |game| Some(game.at_10?.cs as f64)),
    ("Gold difference at 15:00", |game| {
        Some(game.at_15?.gold as f64)
    }),
    ("Deaths", |game| Some(f64::from(game.me.deaths))),
    ("Kill participation %", |game| {
        Some(game.kill_participation? * 100.0)
    }),
    ("Cs per minute", |game| per_minute(game, game.me.cs)),
    ("Wards placed per 10 minutes", |game| {
        Some(per_minute(game, game.me.wards_placed)? * 10.0)
    }),
    ("Wards cleared per 10 minutes", |game| {
        Some(per_minute(game, game.me.wards_cleared)? * 10.0)
    }),
];

fn per_minute(game: &Metrics, count: u32) -> Option<f64> {
    (game.duration > 0).then(|| f64::from(count) / game.minutes())
}

pub fn compare(last: &Metrics, others: &[Metrics]) -> Vec<Comparison> {
    let same_role: Vec<&Metrics> = others
        .iter()
        .filter(|game| last.role.is_some() && game.role == last.role && game.id != last.id)
        .collect();
    COMPARED
        .iter()
        .filter_map(|(label, measure)| {
            let values: Vec<f64> = same_role.iter().filter_map(|game| measure(game)).collect();
            (values.len() >= MIN_ROLE_GAMES).then_some(())?;
            Some(Comparison {
                label,
                value: round(measure(last)?),
                average: round(values.iter().sum::<f64>() / values.len() as f64),
                games: values.len(),
            })
        })
        .collect()
}

fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lanes::Role;
    use crate::review::metrics::tests::{death, quiet_game};
    use crate::review::metrics::{LaneDifference, measure};

    /// A game in which nothing bad happens.
    fn good_game(number: u64) -> Metrics {
        let mut game = measure(&quiet_game()).unwrap();
        game.id = format!("NA1_{number}");
        game.ended_at = number;
        game.me.control_wards = 1;
        game
    }

    fn early_death(number: u64) -> Metrics {
        let mut record = quiet_game();
        record.events = vec![death(5 * 60_000, 12_000.0)];
        Metrics {
            deaths: measure(&record).unwrap().deaths,
            ..good_game(number)
        }
    }

    #[test]
    fn a_habit_has_its_count_and_rare_events_are_none() {
        assert!(find(&[]).is_empty());
        assert!(find(&[good_game(1), good_game(2)]).is_empty());
        assert!(find(&[early_death(1)]).is_empty(), "once is not a habit");

        let games: Vec<Metrics> = (0..20)
            .map(|number| {
                if number < 11 {
                    early_death(number)
                } else {
                    good_game(number)
                }
            })
            .collect();
        let habits = find(&games);
        assert_eq!(habits.len(), 1);
        assert_eq!(habits[0].kind, HabitKind::EarlyDeathWithoutWard);
        assert_eq!((habits[0].count, habits[0].games), (11, 20));
        assert!(find(&games[6..]).len() == 1, "5 of 14 is 36%");
        assert!(find(&games[9..]).is_empty(), "2 of 11 is too rare");
    }

    #[test]
    fn games_that_cannot_tell_are_not_counted() {
        let behind = |cs| {
            let mut game = good_game(1);
            game.at_10 = cs;
            game
        };
        let at = |cs| Some(LaneDifference { cs, gold: 0 });
        let games = [
            behind(at(-10)),
            behind(at(-30)),
            behind(at(-9)),
            behind(None),
        ];
        let habits = find(&games);
        assert_eq!(habits.len(), 1);
        assert_eq!((habits[0].count, habits[0].games), (2, 3));
    }

    #[test]
    fn the_most_frequent_habit_comes_first() {
        let mut games = vec![early_death(1), early_death(2), good_game(3)];
        for game in &mut games {
            game.me.control_wards = 0;
        }
        let kinds: Vec<HabitKind> = find(&games).iter().map(|habit| habit.kind).collect();
        assert_eq!(
            kinds,
            [HabitKind::NoControlWard, HabitKind::EarlyDeathWithoutWard]
        );
    }

    #[test]
    fn deaths_with_unknown_company_only_count_when_it_makes_no_difference() {
        let game = |alone: &[Option<bool>]| {
            let mut game = early_death(1);
            let death = game.deaths.remove(0);
            game.deaths = alone
                .iter()
                .map(|alone| crate::review::metrics::Death {
                    alone: *alone,
                    ..death.clone()
                })
                .collect();
            HabitKind::DeathsAlone.happened(&game)
        };
        assert_eq!(game(&[Some(true), Some(true), None]), Some(true));
        assert_eq!(game(&[Some(true), None]), None);
        assert_eq!(game(&[Some(false), None]), Some(false));
        assert_eq!(game(&[]), Some(false));
    }

    #[test]
    fn a_focus_checks_only_later_games_oldest_first() {
        let focus = Focus {
            kind: HabitKind::EarlyDeathWithoutWard,
            since: 2,
        };
        let games = [good_game(4), early_death(3), early_death(2), good_game(1)];
        let progress = check(&focus, &games);
        let results: Vec<_> = progress
            .results
            .iter()
            .map(|result| (result.id.as_str(), result.met))
            .collect();
        assert_eq!(results, [("NA1_3", Some(false)), ("NA1_4", Some(true))]);
    }

    #[test]
    fn the_average_uses_other_games_in_the_same_role() {
        let game = |number, role, deaths| {
            let mut game = good_game(number);
            game.role = Some(role);
            game.me.deaths = deaths;
            game
        };
        let last = game(9, Role::Mid, 8);
        let mut others = vec![
            last.clone(),
            game(1, Role::Mid, 2),
            game(2, Role::Mid, 3),
            game(3, Role::Top, 20),
        ];
        assert!(compare(&last, &others).is_empty(), "two games are too few");
        others.push(game(4, Role::Mid, 5));
        let comparisons = compare(&last, &others);
        let deaths = comparisons.iter().find(|it| it.label == "Deaths").unwrap();
        assert_eq!((deaths.value, deaths.average, deaths.games), (8.0, 3.3, 3));
        assert!(!comparisons.iter().any(|it| it.label.starts_with("Kill")));
    }
}
