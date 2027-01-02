//! What happened to the player in one game, as tested numbers. The AI never calculates anything.

use crate::lanes::Role;
use crate::riot::record::{Event, Frame, Monster, Place, Player, Record, What};
use serde::Serialize;

const MINUTE: u64 = 60_000;
/// Allies further away than this could not have helped. About the width of a screen and a half.
const NEARBY: f64 = 2500.0;
/// How long a placed ward is taken as preparation for what follows.
const WARD_BEFORE: u64 = 2 * MINUTE;
const OBJECTIVE_AFTER: u64 = MINUTE;
/// A team gold lead that should usually win the game.
pub const BIG_LEAD: i64 = 3000;
/// A change in the gold difference within `SWING_WINDOW` that is worth mentioning.
const SWING: i64 = 1500;
const SWING_WINDOW: u64 = 2 * MINUTE;
const MAX_MOMENTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Until 14:00, when the tower plates fall.
    Lane,
    Mid,
    /// From 25:00.
    Late,
}

impl Phase {
    fn at(time: u64) -> Self {
        match time / MINUTE {
            0..14 => Self::Lane,
            14..25 => Self::Mid,
            _ => Self::Late,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Death {
    pub at: u64,
    pub phase: Phase,
    /// Enemies who took part. 0 means a tower, minions or monsters.
    pub enemies: usize,
    /// No ally was near. Positions are known once a minute, so this is an estimate. Missing when
    /// they are not known at all.
    pub alone: Option<bool>,
    /// The player placed a ward in the two minutes before.
    pub warded: bool,
    /// The dragon or Baron that fell within a minute after.
    pub objective: Option<Objective>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Objective {
    pub at: u64,
    pub monster: &'static str,
    pub lost: bool,
}

/// Cs and gold against the lane opponent. Positive means the player is ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LaneDifference {
    pub cs: i64,
    pub gold: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Lead {
    pub at: u64,
    pub gold: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Moment {
    /// Seconds into the game.
    pub at: u64,
    pub good: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub id: String,
    pub ended_at: u64,
    pub patch: String,
    pub duration: u64,
    pub me: Player,
    pub role: Option<Role>,
    pub opponent: Option<String>,
    pub at_10: Option<LaneDifference>,
    pub at_15: Option<LaneDifference>,
    pub deaths: Vec<Death>,
    /// The share of the team's kills the player took part in. Missing if the team had none.
    pub kill_participation: Option<f64>,
    /// The largest team gold lead, if the game was lost in spite of it.
    pub lost_lead: Option<Lead>,
    pub moments: Vec<Moment>,
}

impl Metrics {
    pub fn minutes(&self) -> f64 {
        self.duration as f64 / MINUTE as f64
    }
}

/// Returns `None` if the record does not contain the player.
pub fn measure(record: &Record) -> Option<Metrics> {
    let me = record.player(record.me)?.clone();
    let role = me.role.assigned();
    let opponent = role.and_then(|role| {
        record
            .players
            .iter()
            .find(|player| player.team != me.team && player.role == role)
    });
    let team_kills: u32 = record
        .players
        .iter()
        .filter(|player| player.team == me.team)
        .map(|player| player.kills)
        .sum();
    let deaths = deaths(record, &me);
    let leads = leads(record, me.team);
    let at = |minute| lane_difference(record, me.number, opponent?.number, minute);
    Some(Metrics {
        id: record.id.clone(),
        ended_at: record.ended_at,
        patch: record.patch.clone(),
        duration: record.duration,
        role,
        opponent: opponent.map(|player| player.champion.clone()),
        at_10: at(10),
        at_15: at(15),
        kill_participation: (team_kills > 0)
            .then(|| f64::from(me.kills + me.assists) / f64::from(team_kills)),
        lost_lead: leads
            .iter()
            .max_by_key(|lead| lead.gold)
            .filter(|lead| !me.won && lead.gold >= BIG_LEAD)
            .copied(),
        moments: moments(record, &me, &deaths, &leads),
        deaths,
        me,
    })
}

/// One role with the two players in it.
pub struct Lane<'a> {
    pub role: Role,
    pub ally: &'a Player,
    pub enemy: &'a Player,
    /// Positive means the ally is ahead.
    pub at_10: Option<LaneDifference>,
    pub at_15: Option<LaneDifference>,
}

/// The roles that have exactly one player on each side, from top to support.
pub fn lanes<'a>(record: &'a Record, me: &Player) -> Vec<Lane<'a>> {
    [Role::Top, Role::Jungle, Role::Mid, Role::Adc, Role::Support]
        .into_iter()
        .filter_map(|role| {
            let only = |own: bool| {
                let mut players = record
                    .players
                    .iter()
                    .filter(|player| player.role == role && (player.team == me.team) == own);
                players.next().filter(|_| players.next().is_none())
            };
            let (ally, enemy) = (only(true)?, only(false)?);
            let at = |minute| lane_difference(record, ally.number, enemy.number, minute);
            Some(Lane {
                role,
                ally,
                enemy,
                at_10: at(10),
                at_15: at(15),
            })
        })
        .collect()
}

fn lane_difference(record: &Record, me: u8, opponent: u8, minute: u64) -> Option<LaneDifference> {
    // Frames come a few milliseconds late. The last frame of a shorter game must not count.
    let frame = record
        .frames
        .iter()
        .find(|frame| frame.at.abs_diff(minute * MINUTE) < MINUTE / 6)?;
    let player = |number| frame.players.iter().find(|player| player.number == number);
    let (me, opponent) = (player(me)?, player(opponent)?);
    Some(LaneDifference {
        cs: me.cs - opponent.cs,
        gold: me.gold - opponent.gold,
    })
}

fn deaths(record: &Record, me: &Player) -> Vec<Death> {
    record
        .events
        .iter()
        .filter_map(|event| {
            let What::Kill {
                killer,
                victim,
                assists,
                place,
            } = &event.what
            else {
                return None;
            };
            (*victim == me.number).then(|| Death {
                at: event.at,
                phase: Phase::at(event.at),
                enemies: usize::from(*killer != 0) + assists.len(),
                alone: place.and_then(|place| alone(record, me, event.at, place)),
                warded: record.events.iter().any(|ward| {
                    ward.what == What::WardPlaced { by: me.number }
                        && ward.at <= event.at
                        && event.at - ward.at <= WARD_BEFORE
                }),
                objective: objective_after(&record.events, me.team, event.at),
            })
        })
        .collect()
}

fn objective_after(events: &[Event], team: i64, time: u64) -> Option<Objective> {
    events.iter().find_map(|event| match event.what {
        What::Monster { team: taker, kind }
            if event.at > time && event.at - time <= OBJECTIVE_AFTER =>
        {
            Some(Objective {
                at: event.at,
                monster: name(kind),
                lost: taker != team,
            })
        }
        _ => None,
    })
}

/// Whether every ally was far from `place`, judged by where they were before and after.
fn alone(record: &Record, me: &Player, time: u64, place: Place) -> Option<bool> {
    let after = record.frames.iter().position(|frame| frame.at >= time)?;
    let before = &record.frames[after.checked_sub(1)?];
    let after = &record.frames[after];
    let allies: Vec<u8> = record
        .players
        .iter()
        .filter(|player| player.team == me.team && player.number != me.number)
        .map(|player| player.number)
        .collect();
    let mut known = false;
    for ally in allies {
        if fought_nearby(&record.events, ally, time, place) {
            return Some(false);
        }
        if let Some(position) = position_at(before, after, ally, time) {
            known = true;
            if distance(position, place) <= NEARBY {
                return Some(false);
            }
        }
    }
    known.then_some(true)
}

/// An ally who killed, helped or died close by within ten seconds was certainly there.
fn fought_nearby(events: &[Event], ally: u8, time: u64, place: Place) -> bool {
    events.iter().any(|event| match &event.what {
        What::Kill {
            killer,
            victim,
            assists,
            place: Some(other),
        } => {
            event.at.abs_diff(time) <= 10_000
                && (*killer == ally || *victim == ally || assists.contains(&ally))
                && distance(*other, place) <= NEARBY
        }
        _ => false,
    })
}

fn position_at(before: &Frame, after: &Frame, number: u8, time: u64) -> Option<Place> {
    let place = |frame: &Frame| {
        frame
            .players
            .iter()
            .find(|player| player.number == number)?
            .place
    };
    let (from, to) = (place(before)?, place(after)?);
    let length = (after.at - before.at).max(1) as f64;
    let share = time.saturating_sub(before.at) as f64 / length;
    Some(Place {
        x: from.x + (to.x - from.x) * share,
        y: from.y + (to.y - from.y) * share,
    })
}

fn distance(one: Place, other: Place) -> f64 {
    (one.x - other.x).hypot(one.y - other.y)
}

/// The team's gold lead in every frame. Negative means behind.
fn leads(record: &Record, team: i64) -> Vec<Lead> {
    let mine: Vec<u8> = record
        .players
        .iter()
        .filter(|player| player.team == team)
        .map(|player| player.number)
        .collect();
    record
        .frames
        .iter()
        .map(|frame| Lead {
            at: frame.at,
            gold: frame
                .players
                .iter()
                .map(|player| {
                    if mine.contains(&player.number) {
                        player.gold
                    } else {
                        -player.gold
                    }
                })
                .sum(),
        })
        .collect()
}

/// The few moments that cost or won the most, in order of time.
fn moments(record: &Record, me: &Player, deaths: &[Death], leads: &[Lead]) -> Vec<Moment> {
    // Each with its weight in gold, roughly, so that deaths and swings can be compared.
    let mut found: Vec<(i64, Moment)> = deaths
        .iter()
        .map(|death| (death_weight(death), death_moment(death)))
        .chain(swings(record, me, deaths, leads))
        .collect();
    found.sort_by_key(|(weight, _)| std::cmp::Reverse(*weight));

    let mut chosen: Vec<Moment> = Vec::new();
    for (_, moment) in found {
        // A death and the swing it caused are one moment.
        let window = SWING_WINDOW / 1000;
        if chosen
            .iter()
            .all(|other| other.at.abs_diff(moment.at) >= window)
        {
            chosen.push(moment);
        }
        if chosen.len() == MAX_MOMENTS {
            break;
        }
    }
    chosen.sort_by_key(|moment| moment.at);
    chosen
}

fn death_weight(death: &Death) -> i64 {
    let objective = match death.objective {
        Some(objective) if objective.lost && objective.monster == "Baron" => 3000,
        Some(objective) if objective.lost => 1500,
        _ => 0,
    };
    500 + objective + if death.alone == Some(true) { 500 } else { 0 }
}

fn death_moment(death: &Death) -> Moment {
    let mut text = match (death.alone, death.enemies) {
        (_, 0) => "You died to a tower, minions or monsters".to_string(),
        (Some(true), 1) => "You died alone to 1 enemy".to_string(),
        (Some(true), enemies) => format!("You died alone to {enemies} enemies"),
        (_, 1) => "You died to 1 enemy".to_string(),
        (_, enemies) => format!("You died to {enemies} enemies"),
    };
    if let Some(objective) = death.objective.filter(|objective| objective.lost) {
        let seconds = (objective.at - death.at) / 1000;
        text.push_str(&format!(
            ", and the enemy took {} {seconds} seconds later",
            objective.monster
        ));
    }
    Moment {
        at: death.at / 1000,
        good: false,
        text: text + ".",
    }
}

/// Large changes in the gold difference, each with its weight.
fn swings(record: &Record, me: &Player, deaths: &[Death], leads: &[Lead]) -> Vec<(i64, Moment)> {
    leads
        .iter()
        .filter_map(|start| {
            let end = leads.iter().find(|lead| {
                lead.at > start.at && (lead.at - start.at).abs_diff(SWING_WINDOW) < MINUTE / 6
            })?;
            let change = end.gold - start.gold;
            if change.abs() < SWING {
                return None;
            }
            let good = change > 0;
            let window = start.at..=end.at;
            let during = record
                .events
                .iter()
                .filter(|event| window.contains(&event.at));

            let mut text = if good {
                format!("Your team gained {change} gold on the enemy in two minutes.")
            } else {
                let change = -change;
                format!("The enemy gained {change} gold on your team in two minutes.")
            };
            let own = if good {
                let kills = during.clone().filter(|event| helped_kill(event, me.number));
                match kills.count() {
                    0 => None,
                    1 => Some(" You took part in 1 kill.".to_string()),
                    kills => Some(format!(" You took part in {kills} kills.")),
                }
            } else {
                let times: Vec<String> = deaths
                    .iter()
                    .filter(|death| window.contains(&death.at))
                    .map(|death| clock(death.at))
                    .collect();
                (!times.is_empty()).then(|| format!(" You died at {}.", times.join(" and ")))
            };
            text.push_str(own.as_deref().unwrap_or_default());

            let mut taken: Vec<&str> = during
                .filter_map(|event| match event.what {
                    What::Monster { team, kind } if (team == me.team) == good => Some(name(kind)),
                    _ => None,
                })
                .collect();
            taken.dedup();
            if !taken.is_empty() {
                let who = if good { "Your team" } else { "The enemy" };
                text.push_str(&format!(" {who} took {}.", taken.join(" and ")));
            }
            // What happened without the player teaches them less.
            let weight = change.abs() / if own.is_some() { 1 } else { 2 };
            let at = start.at / 1000;
            Some((weight, Moment { at, good, text }))
        })
        .collect()
}

fn helped_kill(event: &Event, number: u8) -> bool {
    matches!(&event.what, What::Kill { killer, assists, .. }
        if *killer == number || assists.contains(&number))
}

fn name(monster: Monster) -> &'static str {
    match monster {
        Monster::Dragon => "the dragon",
        Monster::Baron => "Baron",
    }
}

/// `754000` milliseconds are `12:34`.
pub fn clock(time: u64) -> String {
    let seconds = time / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::riot::record::{PlayerFrame, RECORD_VERSION};

    pub const ROLES: [Role; 5] = [Role::Top, Role::Jungle, Role::Mid, Role::Adc, Role::Support];

    /// A 20-minute game without any events. The player is number 3, mid against number 8.
    /// Everyone has the same gold and cs, and stands in a corner of their own.
    pub fn quiet_game() -> Record {
        let players = (1..=10u8)
            .map(|number| Player {
                number,
                team: if number <= 5 { 100 } else { 200 },
                champion: format!("Champion{number}"),
                role: ROLES[usize::from(number - 1) % 5],
                won: number <= 5,
                ..Player::default()
            })
            .collect();
        let frames = (0..=20u64)
            .map(|minute| Frame {
                at: minute * MINUTE + minute * 20,
                players: (1..=10u8)
                    .map(|number| PlayerFrame {
                        number,
                        gold: 500 + minute as i64 * 400,
                        cs: minute as i64 * 7,
                        place: Some(Place {
                            x: f64::from(number) * 4000.0,
                            y: 0.0,
                        }),
                    })
                    .collect(),
            })
            .collect();
        Record {
            version: RECORD_VERSION,
            id: "NA1_1".to_string(),
            queue: 420,
            patch: "16.24".to_string(),
            ended_at: 1_000,
            duration: 20 * MINUTE,
            remake: false,
            me: 3,
            players,
            frames,
            events: Vec::new(),
        }
    }

    pub fn death(at: u64, x: f64) -> Event {
        Event {
            at,
            what: What::Kill {
                killer: 8,
                victim: 3,
                assists: vec![7],
                place: Some(Place { x, y: 0.0 }),
            },
        }
    }

    pub fn event(at: u64, what: What) -> Event {
        Event { at, what }
    }

    fn only_death(record: &Record) -> Death {
        let mut deaths = measure(record).unwrap().deaths;
        assert_eq!(deaths.len(), 1);
        deaths.remove(0)
    }

    #[test]
    fn the_lane_is_compared_with_the_opponent_in_the_same_role() {
        let mut record = quiet_game();
        record.frames[10].players[2].cs += 12;
        record.frames[10].players[7].gold += 350;
        let metrics = measure(&record).unwrap();
        assert_eq!(metrics.opponent.as_deref(), Some("Champion8"));
        assert_eq!(metrics.at_10, Some(LaneDifference { cs: 12, gold: -350 }));
        assert_eq!(metrics.at_15, Some(LaneDifference { cs: 0, gold: 0 }));

        // A surrender at 13:40 has a last frame, but none for 15:00.
        record.frames.truncate(14);
        record.frames.last_mut().unwrap().at = 13 * MINUTE + 40_000;
        assert_eq!(measure(&record).unwrap().at_15, None);

        record.players[2].role = Role::Fill;
        let metrics = measure(&record).unwrap();
        assert!(metrics.opponent.is_none() && metrics.at_10.is_none() && metrics.role.is_none());
    }

    #[test]
    fn a_death_is_alone_only_when_no_ally_is_near() {
        let mut record = quiet_game();
        record.events = vec![death(5 * MINUTE, 30_000.0)];
        assert_eq!(only_death(&record).alone, Some(true));
        assert_eq!(only_death(&record).enemies, 2);

        // Ally 4 stands at 16000.
        record.events = vec![death(5 * MINUTE, 17_000.0)];
        assert_eq!(only_death(&record).alone, Some(false));

        // Ally 4 is far away in both frames, but dies next to the player three seconds later.
        let ally_dies = What::Kill {
            killer: 8,
            victim: 4,
            assists: vec![],
            place: Some(Place {
                x: 30_500.0,
                y: 0.0,
            }),
        };
        record.events = vec![
            death(5 * MINUTE, 30_000.0),
            event(5 * MINUTE + 3000, ally_dies),
        ];
        assert_eq!(only_death(&record).alone, Some(false));

        // Ally 4 walks from 16000 to 36000 and passes by at the time of the death.
        record.events = vec![death(5 * MINUTE + 30_000, 26_000.0)];
        record.frames[6].players[3].place = Some(Place {
            x: 36_000.0,
            y: 0.0,
        });
        assert_eq!(only_death(&record).alone, Some(false));

        record.frames.clear();
        assert_eq!(only_death(&record).alone, None);
    }

    #[test]
    fn a_death_knows_about_wards_before_and_objectives_after() {
        let ward = |at, by| event(at, What::WardPlaced { by });
        let dragon = |at, team| {
            let kind = Monster::Dragon;
            event(at, What::Monster { team, kind })
        };
        let time = 8 * MINUTE;
        let death_with = |other: Event| {
            let mut record = quiet_game();
            record.events = vec![death(time, 0.0), other];
            only_death(&record)
        };
        assert!(death_with(ward(time - 2 * MINUTE, 3)).warded);
        assert!(!death_with(ward(time - 2 * MINUTE - 1, 3)).warded);
        assert!(!death_with(ward(time - 1000, 4)).warded, "an ally's ward");
        assert!(!death_with(ward(time + 1000, 3)).warded, "a later ward");

        let lost = death_with(dragon(time + MINUTE, 200)).objective.unwrap();
        assert!(lost.lost && lost.monster == "the dragon");
        assert!(!death_with(dragon(time + 1000, 100)).objective.unwrap().lost);
        assert!(
            death_with(dragon(time + MINUTE + 1, 200))
                .objective
                .is_none()
        );
        assert!(death_with(dragon(time - 1, 200)).objective.is_none());
    }

    #[test]
    fn deaths_belong_to_a_phase() {
        for (at, phase) in [
            (14 * MINUTE - 1, Phase::Lane),
            (14 * MINUTE, Phase::Mid),
            (25 * MINUTE - 1, Phase::Mid),
            (25 * MINUTE, Phase::Late),
        ] {
            assert_eq!(Phase::at(at), phase);
        }
    }

    #[test]
    fn kill_participation_needs_team_kills() {
        let mut record = quiet_game();
        assert_eq!(measure(&record).unwrap().kill_participation, None);
        record.players[0].kills = 6;
        record.players[2].kills = 2;
        record.players[2].assists = 4;
        record.players[9].kills = 30;
        assert_eq!(measure(&record).unwrap().kill_participation, Some(0.75));
    }

    #[test]
    fn only_a_big_lead_in_a_lost_game_was_lost() {
        let mut record = quiet_game();
        record.frames[12].players[0].gold += 3000;
        assert_eq!(measure(&record).unwrap().lost_lead, None);
        record.players[2].won = false;
        let lead = measure(&record).unwrap().lost_lead.unwrap();
        assert_eq!((lead.gold, lead.at / MINUTE), (3000, 12));
        record.frames[12].players[0].gold -= 1;
        assert_eq!(measure(&record).unwrap().lost_lead, None);
    }

    #[test]
    fn moments_are_the_costliest_ones_in_order_and_never_double() {
        let mut record = quiet_game();
        let baron = What::Monster {
            team: 200,
            kind: Monster::Baron,
        };
        record.events = vec![
            death(3 * MINUTE, 12_000.0),
            death(6 * MINUTE, 12_000.0),
            death(9 * MINUTE, 90_000.0),
            death(16 * MINUTE, 90_000.0),
            event(16 * MINUTE + 42_000, baron),
        ];
        // The enemy gains 2000 gold from 16:00 to 18:00, which is the same moment as the Baron.
        for frame in &mut record.frames[17..] {
            frame.players[9].gold += 2000;
        }
        let moments = measure(&record).unwrap().moments;
        assert_eq!(moments.len(), 3);
        assert!(moments.windows(2).all(|pair| pair[0].at < pair[1].at));
        assert_eq!(moments[2].at, 16 * 60);
        assert_eq!(
            moments[2].text,
            "You died alone to 2 enemies, and the enemy took Baron 42 seconds later."
        );
        assert_eq!(moments[1].text, "You died alone to 2 enemies.");
        assert!(measure(&quiet_game()).unwrap().moments.is_empty());
    }

    #[test]
    fn a_gold_swing_says_who_gained_and_what_the_player_did() {
        let mut record = quiet_game();
        for frame in &mut record.frames[12..] {
            frame.players[0].gold += 1800;
        }
        let kill = What::Kill {
            killer: 4,
            victim: 8,
            assists: vec![3],
            place: None,
        };
        let monster = |team| What::Monster {
            team,
            kind: Monster::Dragon,
        };
        let text = |record: &Record| {
            let moments = measure(record).unwrap().moments;
            assert_eq!(moments.len(), 1, "{moments:?}");
            moments[0].text.clone()
        };
        let gained = "Your team gained 1800 gold on the enemy in two minutes.";
        assert_eq!(text(&record), gained);
        record.events = vec![
            event(10 * MINUTE + 30_000, kill.clone()),
            event(11 * MINUTE, kill),
            event(11 * MINUTE + 1000, monster(100)),
            event(11 * MINUTE + 2000, monster(200)),
        ];
        assert_eq!(
            text(&record),
            format!("{gained} You took part in 2 kills. Your team took the dragon.")
        );

        // The same swing for the other side, with a death in it that weighs less.
        for frame in &mut record.frames[12..] {
            frame.players[0].gold -= 3600;
        }
        record.events = vec![
            death(11 * MINUTE + 5_000, 12_000.0),
            event(11 * MINUTE + 1000, monster(200)),
        ];
        assert_eq!(
            text(&record),
            "The enemy gained 1800 gold on your team in two minutes. You died at 11:05. The enemy \
             took the dragon."
        );
    }

    #[test]
    fn swings_without_the_player_matter_less() {
        let mut record = quiet_game();
        // 4000 gold lost at 4:00, 2500 at 10:00 with a death, and three deaths to the dragon.
        for (minute, gold) in [(5, 4000), (11, 2500)] {
            for frame in &mut record.frames[minute..] {
                frame.players[9].gold += gold;
            }
        }
        record.events = vec![death(10 * MINUTE + 30_000, 12_000.0)];
        let (deaths, leads) = (
            measure(&record).unwrap().deaths,
            leads(&record, record.players[2].team),
        );
        let weight = |minute: u64| {
            swings(&record, &record.players[2], &deaths, &leads)
                .into_iter()
                .filter(|(_, moment)| moment.at / 60 == minute)
                .map(|(weight, _)| weight)
                .max()
                .unwrap()
        };
        assert_eq!(weight(4), 2000);
        assert_eq!(weight(10), 2500);
    }

    /// A real ranked game, without anything that identifies its players.
    #[test]
    fn a_real_game_is_measured_as_checked_by_hand() {
        let record: Record =
            serde_json::from_str(include_str!("../riot/fixtures/ranked.json")).unwrap();
        let game = measure(&record).unwrap();
        assert_eq!(game.role, Some(Role::Jungle));
        assert_eq!(game.opponent.as_deref(), Some("Rammus"));
        assert_eq!(game.at_10, Some(LaneDifference { cs: 21, gold: 337 }));
        assert_eq!(game.deaths.len(), 7);
        assert_eq!(
            game.deaths
                .iter()
                .filter(|it| it.objective.is_some())
                .count(),
            3
        );
        assert_eq!(game.kill_participation, Some(0.5625));
        assert_eq!(game.moments.len(), 3);
    }

    #[test]
    fn lanes_pair_the_two_players_of_each_role() {
        let mut record: Record =
            serde_json::from_str(include_str!("../riot/fixtures/ranked.json")).unwrap();
        let me = record.player(record.me).unwrap().clone();
        let all = lanes(&record, &me);
        let pairs: Vec<_> = all
            .iter()
            .map(|lane| {
                (
                    lane.role,
                    lane.ally.champion.as_str(),
                    lane.enemy.champion.as_str(),
                )
            })
            .collect();
        assert_eq!(
            pairs,
            [
                (Role::Top, "Jax", "Shen"),
                (Role::Jungle, "Mordekaiser", "Rammus"),
                (Role::Mid, "Swain", "Veigar"),
                (Role::Adc, "Master Yi", "Varus"),
                (Role::Support, "Darius", "Lux"),
            ]
        );
        assert_eq!(all[1].at_10, Some(LaneDifference { cs: 21, gold: 337 }));

        // Two mid laners and no top laner on one side: neither role has a clear opponent.
        record.players[0].role = Role::Mid;
        let roles: Vec<Role> = lanes(&record, &me).iter().map(|lane| lane.role).collect();
        assert_eq!(roles, [Role::Jungle, Role::Adc, Role::Support]);
    }
}
