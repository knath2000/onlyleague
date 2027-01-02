//! One finished game, cut down to what a review needs. Names and IDs of the players are left out.

use crate::lanes::Role;
use crate::riot::is_ranked;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Raise this when the record needs more data, so that saved games are fetched again.
pub const RECORD_VERSION: u32 = 1;

/// Times are in milliseconds since the start of the game unless they say otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub version: u32,
    pub id: String,
    pub queue: i64,
    pub patch: String,
    /// Unix time in milliseconds.
    pub ended_at: u64,
    pub duration: u64,
    /// Remakes and aborted games are saved only so that they are not fetched again.
    pub remake: bool,
    /// The player's participant number.
    pub me: u8,
    pub players: Vec<Player>,
    pub frames: Vec<Frame>,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Player {
    pub number: u8,
    pub team: i64,
    pub champion: String,
    pub role: Role,
    pub won: bool,
    pub kills: u32,
    pub deaths: u32,
    pub assists: u32,
    pub cs: u32,
    pub gold: u32,
    pub wards_placed: u32,
    pub control_wards: u32,
    pub wards_cleared: u32,
}

/// The state of all players, about once a minute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub at: u64,
    pub players: Vec<PlayerFrame>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayerFrame {
    pub number: u8,
    pub gold: i64,
    pub cs: i64,
    pub place: Option<Place>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum What {
    Kill {
        /// 0 when a tower or minion did it.
        killer: u8,
        victim: u8,
        assists: Vec<u8>,
        place: Option<Place>,
    },
    WardPlaced {
        by: u8,
    },
    Monster {
        team: i64,
        kind: Monster,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Monster {
    Dragon,
    Baron,
}

impl Record {
    pub fn player(&self, number: u8) -> Option<&Player> {
        self.players.iter().find(|player| player.number == number)
    }

    /// Whether this game can be reviewed at all.
    pub fn counts(&self) -> bool {
        self.version == RECORD_VERSION && !self.remake && is_ranked(self.queue)
    }
}

/// Read Riot's match and timeline. Returns `None` if they do not describe a game of this player.
pub fn read(game: &Value, timeline: &Value, player_id: &str) -> Option<Record> {
    let info = game.get("info")?;
    let id = game.get("metadata")?.get("matchId")?.as_str()?.to_string();
    let participants = info.get("participants")?.as_array()?;
    let me = participants
        .iter()
        .find(|entry| entry.get("puuid").and_then(Value::as_str) == Some(player_id))?;
    let frames = timeline.get("info")?.get("frames")?.as_array()?;

    let aborted = info
        .get("endOfGameResult")
        .and_then(Value::as_str)
        .is_some_and(|result| result.starts_with("Abort"));
    let early = me.get("gameEndedInEarlySurrender").and_then(Value::as_bool) == Some(true);

    Some(Record {
        version: RECORD_VERSION,
        id,
        queue: info.get("queueId")?.as_i64()?,
        patch: text(info, "gameVersion")
            .split('.')
            .take(2)
            .collect::<Vec<_>>()
            .join("."),
        ended_at: number(info, "gameEndTimestamp"),
        duration: number(info, "gameDuration") * 1000,
        remake: aborted || early,
        me: number(me, "participantId") as u8,
        players: participants.iter().map(player).collect(),
        frames: frames.iter().map(frame).collect(),
        events: frames
            .iter()
            .filter_map(|frame| frame.get("events")?.as_array())
            .flatten()
            .filter_map(event)
            .collect(),
    })
}

fn player(entry: &Value) -> Player {
    let count = |key| number(entry, key) as u32;
    Player {
        number: number(entry, "participantId") as u8,
        team: number(entry, "teamId") as i64,
        champion: champion_name(text(entry, "championName")),
        role: Role::from_name(text(entry, "teamPosition")),
        won: entry.get("win").and_then(Value::as_bool) == Some(true),
        kills: count("kills"),
        deaths: count("deaths"),
        assists: count("assists"),
        cs: count("totalMinionsKilled") + count("neutralMinionsKilled"),
        gold: count("goldEarned"),
        wards_placed: count("wardsPlaced"),
        control_wards: count("detectorWardsPlaced"),
        wards_cleared: count("wardsKilled"),
    }
}

fn frame(entry: &Value) -> Frame {
    let mut players: Vec<PlayerFrame> = entry
        .get("participantFrames")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|players| players.values())
        .map(|player| PlayerFrame {
            number: number(player, "participantId") as u8,
            gold: number(player, "totalGold") as i64,
            cs: (number(player, "minionsKilled") + number(player, "jungleMinionsKilled")) as i64,
            place: place(player),
        })
        .collect();
    players.sort_by_key(|player| player.number);
    Frame {
        at: number(entry, "timestamp"),
        players,
    }
}

fn event(entry: &Value) -> Option<Event> {
    let what = match text(entry, "type") {
        "CHAMPION_KILL" => What::Kill {
            killer: number(entry, "killerId") as u8,
            victim: number(entry, "victimId") as u8,
            assists: entry
                .get("assistingParticipantIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|number| number.as_u64())
                .map(|number| number as u8)
                .collect(),
            place: place(entry),
        },
        // Traps such as Teemo's mushrooms are listed as wards too.
        "WARD_PLACED"
            if !matches!(text(entry, "wardType"), "TEEMO_MUSHROOM" | "UNDEFINED" | "") =>
        {
            What::WardPlaced {
                by: number(entry, "creatorId") as u8,
            }
        }
        "ELITE_MONSTER_KILL" => What::Monster {
            team: number(entry, "killerTeamId") as i64,
            kind: match text(entry, "monsterType") {
                "DRAGON" => Monster::Dragon,
                "BARON_NASHOR" => Monster::Baron,
                _ => return None,
            },
        },
        _ => return None,
    };
    Some(Event {
        at: number(entry, "timestamp"),
        what,
    })
}

fn place(entry: &Value) -> Option<Place> {
    let position = entry.get("position")?;
    Some(Place {
        x: position.get("x")?.as_f64()?,
        y: position.get("y")?.as_f64()?,
    })
}

fn number(entry: &Value, key: &str) -> u64 {
    entry.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn text<'a>(entry: &'a Value, key: &str) -> &'a str {
    entry.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Riot's match data writes `LeeSin` and calls Wukong `MonkeyKing`.
fn champion_name(id: &str) -> String {
    if id == "MonkeyKing" {
        return "Wukong".to_string();
    }
    let mut name = String::new();
    let mut after_lowercase = false;
    for letter in id.chars() {
        if letter.is_uppercase() && after_lowercase {
            name.push(' ');
        }
        after_lowercase = letter.is_lowercase();
        name.push(letter);
    }
    name
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    /// A small game in the documented format: player 3 of 10 is the player being reviewed.
    pub fn raw_game() -> (Value, Value) {
        let roles = ["TOP", "JUNGLE", "MIDDLE", "BOTTOM", "UTILITY"];
        let participants: Vec<Value> = (1..=10)
            .map(|number| {
                json!({
                    "participantId": number, "puuid": format!("id-{number}"),
                    "riotIdGameName": format!("Secret{number}"), "riotIdTagline": "TAG",
                    "summonerName": format!("Secret{number}"),
                    "teamId": if number <= 5 { 100 } else { 200 },
                    "championName": if number == 3 { "Ahri" } else { "LeeSin" },
                    "teamPosition": roles[(number - 1) % 5], "win": number <= 5,
                    "kills": 2, "deaths": 1, "assists": 3,
                    "totalMinionsKilled": 100, "neutralMinionsKilled": 7, "goldEarned": 9000,
                    "wardsPlaced": 8, "detectorWardsPlaced": 1, "wardsKilled": 2,
                    "gameEndedInEarlySurrender": false
                })
            })
            .collect();
        let game = json!({
            "metadata": { "matchId": "NA1_123", "participants": ["id-3"] },
            "info": {
                "queueId": 420, "gameVersion": "16.24.700.1", "gameDuration": 1500,
                "gameEndTimestamp": 1_798_000_000_000u64, "endOfGameResult": "GameComplete",
                "participants": participants
            }
        });
        let players: serde_json::Map<String, Value> = (1..=10)
            .map(|number| {
                let player = json!({
                    "participantId": number, "totalGold": 500, "minionsKilled": 10,
                    "jungleMinionsKilled": 1, "position": { "x": number * 100, "y": 50 }
                });
                (number.to_string(), player)
            })
            .collect();
        let timeline = json!({ "info": { "frameInterval": 60000, "frames": [
            { "timestamp": 0, "participantFrames": players, "events": [] },
            { "timestamp": 60020, "participantFrames": players, "events": [
                { "type": "WARD_PLACED", "timestamp": 30000, "creatorId": 3, "wardType": "YELLOW_TRINKET" },
                { "type": "WARD_PLACED", "timestamp": 31000, "creatorId": 3, "wardType": "TEEMO_MUSHROOM" },
                { "type": "CHAMPION_KILL", "timestamp": 40000, "killerId": 8, "victimId": 3,
                  "assistingParticipantIds": [7], "position": { "x": 300, "y": 400 } },
                { "type": "ELITE_MONSTER_KILL", "timestamp": 50000, "killerTeamId": 200,
                  "monsterType": "DRAGON", "monsterSubType": "FIRE_DRAGON" },
                { "type": "ELITE_MONSTER_KILL", "timestamp": 51000, "killerTeamId": 200,
                  "monsterType": "HORDE" },
                { "type": "ITEM_PURCHASED", "timestamp": 52000, "participantId": 3 }
            ] }
        ] } });
        (game, timeline)
    }

    #[test]
    fn a_game_is_cut_down_without_names_or_ids() {
        let (game, timeline) = raw_game();
        let record = read(&game, &timeline, "id-3").unwrap();
        assert!(record.counts());
        assert_eq!((record.me, record.patch.as_str()), (3, "16.24"));
        assert_eq!(record.duration, 1_500_000);
        let me = record.player(3).unwrap();
        assert_eq!(
            (me.champion.as_str(), me.role, me.cs),
            ("Ahri", Role::Mid, 107)
        );
        assert_eq!(record.player(1).unwrap().champion, "Lee Sin");
        assert_eq!(record.events.len(), 3, "{:?}", record.events);
        assert_eq!(record.frames[1].players[9].number, 10);

        let saved = serde_json::to_string(&record).unwrap();
        assert!(!saved.contains("Secret") && !saved.contains("id-") && !saved.contains("TAG"));
        assert_eq!(serde_json::from_str::<Record>(&saved).unwrap(), record);
    }

    #[test]
    fn remakes_and_other_queues_do_not_count() {
        let (game, timeline) = raw_game();
        let counts = |change: &dyn Fn(&mut Value)| {
            let mut game = game.clone();
            change(&mut game["info"]);
            read(&game, &timeline, "id-3").unwrap().counts()
        };
        assert!(counts(&|_| {}));
        assert!(counts(&|info| info["queueId"] = json!(440)));
        assert!(!counts(&|info| info["queueId"] = json!(450)));
        assert!(!counts(
            &|info| info["endOfGameResult"] = json!("Abort_Unexpected")
        ));
        assert!(!counts(&|info| {
            info["participants"][2]["gameEndedInEarlySurrender"] = json!(true);
        }));
    }

    #[test]
    fn incomplete_answers_are_refused() {
        let (game, timeline) = raw_game();
        assert!(read(&game, &timeline, "someone else").is_none());
        assert!(read(&game, &json!({}), "id-3").is_none());
        assert!(read(&Value::Null, &timeline, "id-3").is_none());
    }

    #[test]
    fn champion_ids_become_names() {
        for (id, name) in [
            ("MissFortune", "Miss Fortune"),
            ("JarvanIV", "Jarvan IV"),
            ("MonkeyKing", "Wukong"),
            ("Ahri", "Ahri"),
        ] {
            assert_eq!(champion_name(id), name);
        }
    }
}
