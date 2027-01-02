use crate::baseline::{BaselineStats, BaselineStatus, ItemPick, MetaBaseline, RunePage};
use crate::lanes::{GameMode, Role};
use crate::lcu::champselect;
use crate::lcu::game::ConnectionStatus;
use crate::liveclient;
use crate::riot::record::{
    Event, Frame, Monster, Place, Player, PlayerFrame, RECORD_VERSION, Record, What,
};
use crate::state::{self, AppState};
use serde_json::Value;
use std::collections::HashMap;
use tauri::{AppHandle, Manager};

/// A realistic draft-lobby snapshot used by mock mode and the parser tests.
pub const MOCK_SESSION: &str = r#"{
  "localPlayerCellId": 2,
  "myTeam": [
    { "cellId": 0, "championId": 122, "assignedPosition": "top", "spell1Id": 4, "spell2Id": 12 },
    { "cellId": 1, "championId": 254, "assignedPosition": "jungle", "spell1Id": 11, "spell2Id": 4 },
    { "cellId": 2, "championId": 103, "assignedPosition": "middle", "spell1Id": 4, "spell2Id": 14 },
    { "cellId": 3, "championId": 236, "assignedPosition": "bottom", "spell1Id": 7, "spell2Id": 4 },
    { "cellId": 4, "championId": 412, "assignedPosition": "utility", "spell1Id": 3, "spell2Id": 4 }
  ],
  "theirTeam": [
    { "cellId": 5, "championId": 157, "assignedPosition": "top" },
    { "cellId": 6, "championId": 64, "assignedPosition": "jungle" },
    { "cellId": 7, "championId": 238, "assignedPosition": "middle" },
    { "cellId": 8, "championId": 222, "assignedPosition": "bottom" },
    { "cellId": 9, "championId": 89, "assignedPosition": "utility" }
  ],
  "actions": [
    [
      { "actorCellId": 2, "championId": 103, "completed": true, "type": "pick" }
    ]
  ],
  "bans": {
    "myTeamBans": [24, 90],
    "theirTeamBans": [99, 17]
  }
}"#;

/// A sample live game used by mock mode's "In-game" scenario.
pub const MOCK_LIVE_GAME: &str = r#"{
  "activePlayer": {
    "summonerName": "OnlyLeague",
    "riotId": "OnlyLeague#TEST",
    "level": 9,
    "currentGold": 1250.5
  },
  "allPlayers": [
    {
      "summonerName": "OnlyLeague", "riotId": "OnlyLeague#TEST", "championName": "Ahri",
      "team": "ORDER", "position": "MIDDLE", "level": 9,
      "scores": { "kills": 4, "deaths": 2, "assists": 3, "creepScore": 132, "wardScore": 7 }, "isDead": false, "respawnTimer": 0,
      "items": [
        { "itemID": 1056, "displayName": "Doran's Ring", "count": 1 },
        { "itemID": 3020, "displayName": "Sorcerer's Shoes", "count": 1 },
        { "itemID": 3118, "displayName": "Malignance", "count": 1 }
      ]
    },
    {
      "summonerName": "TopDarius", "championName": "Darius",
      "team": "ORDER", "position": "TOP", "level": 10,
      "scores": { "kills": 3, "deaths": 3, "assists": 2 }, "isDead": false, "respawnTimer": 0,
      "items": [{ "itemID": 3071, "displayName": "Black Cleaver", "count": 1 }]
    },
    {
      "summonerName": "JungleVi", "championName": "Vi",
      "team": "ORDER", "position": "JUNGLE", "level": 8,
      "scores": { "kills": 2, "deaths": 4, "assists": 5 }, "isDead": true, "respawnTimer": 6.5,
      "items": [{ "itemID": 6632, "displayName": "Divine Sunderer", "count": 1 }]
    },
    {
      "summonerName": "AdcJhin", "championName": "Jhin",
      "team": "ORDER", "position": "BOTTOM", "level": 8,
      "scores": { "kills": 5, "deaths": 1, "assists": 4 }, "isDead": false, "respawnTimer": 0,
      "items": [{ "itemID": 6672, "displayName": "Kraken Slayer", "count": 1 }]
    },
    {
      "summonerName": "SupThresh", "championName": "Thresh",
      "team": "ORDER", "position": "UTILITY", "level": 7,
      "scores": { "kills": 0, "deaths": 2, "assists": 8 }, "isDead": false, "respawnTimer": 0,
      "items": [{ "itemID": 3860, "displayName": "Bulwark of the Mountain", "count": 1 }]
    },
    {
      "summonerName": "TopYasuo", "championName": "Yasuo",
      "team": "CHAOS", "position": "", "level": 10,
      "scores": { "kills": 6, "deaths": 2, "assists": 1 }, "isDead": false, "respawnTimer": 0,
      "items": [{ "itemID": 6673, "displayName": "Immortal Shieldbow", "count": 1 }]
    },
    {
      "summonerName": "JungleLee", "championName": "Lee Sin",
      "team": "CHAOS", "position": "", "level": 8,
      "scores": { "kills": 3, "deaths": 3, "assists": 4 }, "isDead": false, "respawnTimer": 0,
      "items": [{ "itemID": 6610, "displayName": "Sundered Sky", "count": 1 }]
    },
    {
      "summonerName": "MidZed", "championName": "Zed",
      "team": "CHAOS", "position": "", "level": 9,
      "scores": { "kills": 4, "deaths": 4, "assists": 2 }, "isDead": true, "respawnTimer": 11.0,
      "items": [{ "itemID": 6694, "displayName": "Eclipse", "count": 1 }]
    },
    {
      "summonerName": "AdcJinx", "championName": "Jinx",
      "team": "CHAOS", "position": "", "level": 8,
      "scores": { "kills": 2, "deaths": 5, "assists": 3 }, "isDead": false, "respawnTimer": 0,
      "items": [{ "itemID": 6672, "displayName": "Kraken Slayer", "count": 1 }]
    },
    {
      "summonerName": "SupLeona", "championName": "Leona",
      "team": "CHAOS", "position": "", "level": 7,
      "scores": { "kills": 1, "deaths": 4, "assists": 6 }, "isDead": false, "respawnTimer": 0,
      "items": [{ "itemID": 3190, "displayName": "Locket of the Iron Solari", "count": 1 }]
    }
  ],
  "events": { "Events": [
    { "EventID": 0, "EventName": "GameStart", "EventTime": 0.0 },
    { "EventID": 1, "EventName": "ChampionKill", "EventTime": 90.0, "KillerName": "OnlyLeague", "VictimName": "MidZed", "Assisters": [] },
    { "EventID": 2, "EventName": "TurretKilled", "EventTime": 240.0, "TurretKilled": "Turret_T2_L_03_A", "KillerName": "OnlyLeague", "Assisters": [] },
    { "EventID": 3, "EventName": "FirstBrick", "EventTime": 240.0, "KillerName": "OnlyLeague" },
    { "EventID": 4, "EventName": "DragonKill", "EventTime": 300.0, "DragonType": "Fire", "Stolen": "False", "KillerName": "JungleVi", "Assisters": [] },
    { "EventID": 5, "EventName": "DragonKill", "EventTime": 420.0, "DragonType": "Earth", "Stolen": "False", "KillerName": "JungleLee", "Assisters": [] },
    { "EventID": 6, "EventName": "BaronKill", "EventTime": 560.0, "Stolen": "True", "KillerName": "MidZed", "Assisters": [] },
    { "EventID": 7, "EventName": "Ace", "EventTime": 575.0, "Acer": "TopDarius", "AcingTeam": "ORDER" },
    { "EventID": 8, "EventName": "ChampionKill", "EventTime": 590.0, "KillerName": "TopYasuo", "VictimName": "AdcJhin", "Assisters": [] }
  ] },
  "gameData": { "gameMode": "CLASSIC", "gameTime": 612.4, "mapName": "Map11" }
}"#;

pub fn apply(app: &AppHandle) {
    let scenario = app
        .state::<AppState>()
        .settings
        .lock()
        .expect("settings lock")
        .mock_scenario
        .clone();

    let champions = champions();
    let session_value: Value =
        serde_json::from_str(MOCK_SESSION).expect("valid mock session fixture");
    let draft = champselect::parse(&session_value, &champions);
    let baseline = baseline_fixture();

    let (phase, in_game) = if scenario == "ingame" {
        let live_value: Value =
            serde_json::from_str(MOCK_LIVE_GAME).expect("valid mock live fixture");
        (
            "InProgress".to_string(),
            liveclient::parse(&live_value, draft.as_ref()),
        )
    } else {
        ("ChampSelect".to_string(), None)
    };

    let state = app.state::<AppState>();
    {
        let mut lcu = state.lcu.lock().expect("lcu lock");
        let same = lcu.connection == ConnectionStatus::Connected
            && lcu.phase == phase
            && lcu.champ_select == draft
            && lcu.in_game == in_game
            && lcu.baseline.as_ref() == Some(&baseline)
            && lcu.baseline_status == BaselineStatus::Ready;
        if same {
            return;
        }
        lcu.connection = ConnectionStatus::Connected;
        lcu.phase = phase;
        lcu.champions = champions;
        lcu.champ_select = draft;
        lcu.in_game = in_game;
        lcu.patch = Some("mock".to_string());
        lcu.queue_id = Some(420);
        lcu.baseline = Some(baseline);
        lcu.baseline_status = BaselineStatus::Ready;
        lcu.baseline_error = None;
        lcu.baseline_key = Some("mock".to_string());
    }
    state::emit(app);
}

fn champions() -> HashMap<i64, String> {
    [
        (122, "Darius"),
        (254, "Vi"),
        (103, "Ahri"),
        (236, "Jhin"),
        (412, "Thresh"),
        (157, "Yasuo"),
        (64, "Lee Sin"),
        (238, "Zed"),
        (222, "Jinx"),
        (89, "Leona"),
    ]
    .into_iter()
    .map(|(id, name)| (id, name.to_string()))
    .collect()
}

pub fn baseline_fixture() -> MetaBaseline {
    MetaBaseline {
        champion: "Ahri".to_string(),
        position: Role::Mid,
        position_source: "assigned".to_string(),
        patch: "mock".to_string(),
        game_mode: GameMode::Ranked,
        starting_items: vec![
            "Doran's Ring".to_string(),
            "Health Potion".to_string(),
            "Health Potion".to_string(),
        ],
        boots: vec!["Sorcerer's Shoes".to_string()],
        boots_source: None,
        core_items: vec![
            "Malignance".to_string(),
            "Shadowflame".to_string(),
            "Zhonya's Hourglass".to_string(),
        ],
        fourth_items: vec![
            ItemPick {
                item: "Rabadon's Deathcap".to_string(),
                pick_rate: 0.33,
            },
            ItemPick {
                item: "Void Staff".to_string(),
                pick_rate: 0.16,
            },
        ],
        fifth_items: vec![ItemPick {
            item: "Rabadon's Deathcap".to_string(),
            pick_rate: 0.21,
        }],
        skill_order: [
            "W", "Q", "E", "Q", "Q", "R", "Q", "W", "Q", "W", "R", "W", "W", "E", "E",
        ]
        .into_iter()
        .map(str::to_string)
        .collect(),
        skill_priority: vec!["Q".to_string(), "W".to_string(), "E".to_string()],
        runes: RunePage {
            primary_page: "Domination".to_string(),
            primary_runes: vec![
                "Electrocute".to_string(),
                "Taste of Blood".to_string(),
                "Grisly Mementos".to_string(),
                "Ultimate Hunter".to_string(),
            ],
            secondary_page: "Sorcery".to_string(),
            secondary_runes: vec!["Transcendence".to_string(), "Manaflow Band".to_string()],
            shards: vec![
                "Adaptive Force".to_string(),
                "Adaptive Force".to_string(),
                "Health".to_string(),
            ],
        },
        stats: BaselineStats {
            win_rate: 0.51,
            pick_rate: 0.12,
            ban_rate: 0.04,
            kda: 2.55,
            tier: 1,
            rank: 1,
            play: 406022,
        },
        source: "OP.GG".to_string(),
        source_url: Some("https://op.gg/lol/champions/ahri/build/mid".to_string()),
        fetched_at: 0,
    }
}

/// Twelve finished ranked games for the Review tab, newest first. Nothing in them is random.
pub fn ranked_games() -> Vec<Record> {
    (0..12).map(ranked_game).collect()
}

fn ranked_game(index: u64) -> Record {
    const MINUTE: u64 = 60_000;
    const ME: u8 = 3;
    const RIVER: f64 = 9500.0;
    const CHAMPIONS: [&str; 10] = [
        "Darius", "Vi", "Ahri", "Jhin", "Thresh", "Yasuo", "Lee Sin", "Zed", "Jinx", "Leona",
    ];
    const ROLES: [Role; 5] = [Role::Top, Role::Jungle, Role::Mid, Role::Adc, Role::Support];

    let won = index % 3 == 1;
    let minutes = 27 + index % 5;
    // The player falls behind in lane in two of three games.
    let slow = index % 3 != 1;
    let kill = |at: u64, killer: u8, victim: u8, assists: &[u8], x: f64| Event {
        at,
        what: What::Kill {
            killer,
            victim,
            assists: assists.to_vec(),
            place: Some(Place { x, y: x }),
        },
    };
    let monster = |at: u64, team: i64, kind: Monster| Event {
        at,
        what: What::Monster { team, kind },
    };
    let ward = |at: u64| Event {
        at,
        what: What::WardPlaced { by: ME },
    };

    let mut events = vec![ward(3 * MINUTE), monster(7 * MINUTE, 100, Monster::Dragon)];
    if slow {
        events.push(kill(8 * MINUTE + 12_000, 7, ME, &[8], RIVER));
    }
    events.push(kill(11 * MINUTE + 30_000, ME, 8, &[2], RIVER));
    events.push(ward(12 * MINUTE));
    if index.is_multiple_of(2) {
        events.push(kill(13 * MINUTE + 5_000, 8, ME, &[], RIVER));
    }
    events.push(kill(17 * MINUTE + 48_000, ME, 9, &[4, 5], 7000.0));
    if !won {
        events.push(kill(21 * MINUTE + 20_000, 8, ME, &[7, 10], RIVER));
        events.push(monster(22 * MINUTE + 2_000, 200, Monster::Baron));
    }
    let count = |number: u8, as_victim: bool| {
        events
            .iter()
            .filter(|event| match event.what {
                What::Kill { killer, victim, .. } => {
                    number == if as_victim { victim } else { killer }
                }
                _ => false,
            })
            .count() as u32
    };

    let players = (1..=10u8)
        .map(|number| {
            let me = number == ME;
            Player {
                number,
                team: if number <= 5 { 100 } else { 200 },
                champion: CHAMPIONS[usize::from(number - 1)].to_string(),
                role: ROLES[usize::from(number - 1) % 5],
                won: (number <= 5) == won,
                // The others' kills are not in the events, which only follow the player.
                kills: count(number, false) + if me { 0 } else { 3 },
                deaths: count(number, true),
                assists: if me { 2 + index as u32 % 4 } else { 1 },
                cs: (minutes * if me && slow { 6 } else { 7 }) as u32,
                gold: 11_000,
                wards_placed: if me { 7 + index as u32 % 3 } else { 9 },
                control_wards: u32::from(!me || index % 4 == 3),
                wards_cleared: if me { 1 + index as u32 % 2 } else { 2 },
            }
        })
        .collect();
    let frames = (0..=minutes)
        .map(|minute| {
            let players = (1..=10u8)
                .map(|number| {
                    let (mut gold, mut cs) = (500 + minute * 400, minute * 7);
                    if number == ME && slow {
                        gold -= minute * 45;
                        cs -= minute * (1 + index % 2);
                    }
                    // The team is ahead until the Baron goes to the other side.
                    if number == 4 {
                        gold += minute.min(21) * 160;
                    }
                    if number == 9 && !won && minute > 21 {
                        gold += (minute - 21) * 1400;
                    }
                    PlayerFrame {
                        number,
                        gold: gold as i64,
                        cs: cs as i64,
                        place: Some(Place {
                            x: 1000.0 + f64::from(number) * 500.0,
                            y: 1000.0,
                        }),
                    }
                })
                .collect();
            Frame {
                at: minute * MINUTE,
                players,
            }
        })
        .collect();

    Record {
        version: RECORD_VERSION,
        id: format!("MOCK_{}", 100 - index),
        queue: 420,
        patch: "mock".to_string(),
        ended_at: (100 - index) * 60 * MINUTE,
        duration: minutes * MINUTE,
        remake: false,
        me: ME,
        players,
        frames,
        events,
    }
}
