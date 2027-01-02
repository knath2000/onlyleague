//! What the AI is told about a finished game. It gets results, never raw data to count in.

use crate::ai::provider::Provider;
use crate::ai::{AiState, ChatMessage};
use crate::review::Games;
use crate::review::habits::{self, ENOUGH_GAMES};
use crate::review::metrics::{self, Death, clock};
use crate::riot::record::{Monster, Player, Record, What};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Raise this when the instructions change, so that reviews from the old ones are not shown.
const COACH_VERSION: u32 = 2;

const RULES: &str = "\
You are OnlyLeague, a concise League of Legends coach who reviews a finished ranked game with the \
player. The user message contains `Facts` (JSON), calculated from Riot's match data.
- The facts are all you know. Use only numbers, times, champions and events from them, and do not \
calculate new ones. If something is not in the facts, say that the data does not show it.
- Patterns over several games are only those in `habits`. Never claim another one. If `earlySigns` \
is true, call them early signs, not habits.
- `noAllyNearby` is an estimate from positions once a minute. Ward data has no positions, so never \
say where a ward was or that an area had no vision.
- `comparedWithOwnAverage` compares the player with their own games in the same role. Do not \
compare them with other players or ranks.
- `teams` has the final scores and roles of all ten players, and `lanes` how each lane stood. Use \
them for questions about allies, enemies or other lanes. State their results as facts, and bring \
the advice back to what the player can do. A review without a question stays about the player.
- Explain why something mattered and what to do instead. Be direct and fair, and do not blame \
teammates.
- There are no web sources, so cite none. No code fences. Do not mention that you are an AI.";

/// Everything needed to talk about one game.
#[derive(Debug, Clone)]
pub struct Brief {
    pub match_id: String,
    facts: Value,
    /// Where the finished review is kept, so that opening the tab again costs nothing.
    pub answer_path: Option<PathBuf>,
}

impl Brief {
    /// The brief for the game `match_id`, or for the newest one.
    pub fn new(games: &Games, match_id: Option<&str>, provider: Provider) -> Result<Self, String> {
        let index = match match_id {
            Some(id) => games.metrics.iter().position(|game| game.id == id),
            None => (!games.metrics.is_empty()).then_some(0),
        }
        .ok_or_else(|| "There is no ranked game to review yet.".to_string())?;
        let id = games.metrics[index].id.clone();
        let record = games
            .records
            .iter()
            .find(|record| record.id == id)
            .ok_or_else(|| "This game is no longer saved.".to_string())?;
        let name = format!("{id}-{}-v{COACH_VERSION}", provider.as_str());
        Ok(Self {
            facts: facts(games, index, record),
            answer_path: games.store.as_ref().map(|store| store.answer_path(&name)),
            match_id: id,
        })
    }
}

fn facts(games: &Games, index: usize, record: &Record) -> Value {
    // A game is judged by what was known when it ended, not by later ones.
    let known = &games.metrics[index..];
    let game = &known[0];
    let me = &game.me;
    json!({
        "game": {
            "result": if me.won { "won" } else { "lost" },
            "length": clock(game.duration),
            "patch": game.patch,
            "champion": me.champion,
            "role": game.role.map_or("unknown", |role| role.as_str()),
            "laneOpponent": game.opponent,
            "kills": me.kills, "deaths": me.deaths, "assists": me.assists, "cs": me.cs,
            "wardsPlaced": me.wards_placed, "controlWardsPlaced": me.control_wards,
            "wardsCleared": me.wards_cleared,
            "againstLaneOpponentAt10": game.at_10,
            "againstLaneOpponentAt15": game.at_15,
            "lostTeamGoldLead": game.lost_lead
                .map(|lead| json!({ "gold": lead.gold, "time": clock(lead.at) })),
        },
        "teams": {
            "playerTeam": team(record, me, true),
            "enemyTeam": team(record, me, false),
        },
        "lanes": metrics::lanes(record, me).iter()
            .map(|lane| json!({
                "role": lane.role.as_str(),
                "ally": lane.ally.champion,
                "enemy": lane.enemy.champion,
                "allyAheadAt10": lane.at_10,
                "allyAheadAt15": lane.at_15,
            }))
            .collect::<Vec<_>>(),
        "moments": game.moments.iter()
            .map(|moment| json!({ "time": clock(moment.at * 1000), "what": moment.text }))
            .collect::<Vec<_>>(),
        "playerDeaths": game.deaths.iter().map(death).collect::<Vec<_>>(),
        "timeline": story(record),
        "comparedWithOwnAverage": habits::compare(game, known),
        "gamesLookedAt": known.len(),
        "earlySigns": known.len() < ENOUGH_GAMES,
        "habits": habits::find(known).iter()
            .map(|habit| json!({
                "what": habit.title,
                "count": format!("{} of {} games", habit.count, habit.games),
            }))
            .collect::<Vec<_>>(),
        "playerGoal": games.focus.as_ref().map(|focus| {
            let progress = habits::check(focus, known);
            let met = progress.results.iter().filter(|result| result.met == Some(true)).count();
            let checked = progress.results.iter().filter(|result| result.met.is_some()).count();
            json!({ "goal": progress.goal, "met": format!("{met} of {checked} games since") })
        }),
    })
}

/// The final scores of one team. The totals are here because the AI must not add anything up.
fn team(record: &Record, me: &Player, own: bool) -> Value {
    let players: Vec<&Player> = record
        .players
        .iter()
        .filter(|player| (player.team == me.team) == own)
        .collect();
    json!({
        "kills": players.iter().map(|player| player.kills).sum::<u32>(),
        "gold": players.iter().map(|player| player.gold).sum::<u32>(),
        "players": players.iter()
            .map(|player| json!({
                "champion": player.champion,
                "role": player.role.assigned().map_or("unknown", |role| role.as_str()),
                "isPlayer": player.number == me.number,
                "kills": player.kills, "deaths": player.deaths, "assists": player.assists,
                "cs": player.cs, "gold": player.gold,
                "wardsPlaced": player.wards_placed, "wardsCleared": player.wards_cleared,
            }))
            .collect::<Vec<_>>(),
    })
}

fn death(death: &Death) -> Value {
    json!({
        "time": clock(death.at),
        "phase": death.phase,
        "enemiesInvolved": death.enemies,
        "noAllyNearby": death.alone,
        "playerPlacedWardInLast2Minutes": death.warded,
        "within60Seconds": death.objective.map(|objective| {
            let who = if objective.lost { "the enemy" } else { "the player's team" };
            format!("{who} took {}", objective.monster)
        }),
    })
}

/// The kills the player was part of, and every dragon and Baron.
fn story(record: &Record) -> Vec<String> {
    let team = record.player(record.me).map(|me| me.team);
    let name = |number: u8| match record.player(number) {
        Some(_) if number == record.me => "the player".to_string(),
        Some(player) => {
            let side = if Some(player.team) == team {
                "ally"
            } else {
                "enemy"
            };
            format!("{side} {}", player.champion)
        }
        None => "a tower, minion or monster".to_string(),
    };
    record
        .events
        .iter()
        .filter_map(|event| {
            let what = match &event.what {
                What::Kill {
                    killer,
                    victim,
                    assists,
                    ..
                } if [killer, victim].contains(&&record.me) || assists.contains(&record.me) => {
                    let mut text = format!("{} killed {}", name(*killer), name(*victim));
                    if !assists.is_empty() {
                        let helpers: Vec<String> = assists.iter().map(|it| name(*it)).collect();
                        text.push_str(&format!(" with {}", helpers.join(", ")));
                    }
                    text
                }
                What::Monster { team: taker, kind } => format!(
                    "{} took {}",
                    if Some(*taker) == team {
                        "the player's team"
                    } else {
                        "the enemy"
                    },
                    match kind {
                        Monster::Dragon => "a dragon",
                        Monster::Baron => "Baron",
                    }
                ),
                _ => return None,
            };
            Some(format!("{} {what}", clock(event.at)))
        })
        .collect()
}

pub fn first_messages(brief: &Brief) -> Vec<ChatMessage> {
    vec![
        ChatMessage::system(format!(
            "{RULES}\n\nWrite two parts with the headings **What mattered** and **Do differently**. \
             What mattered: go through `moments` in order, one list item each, starting with its \
             time. Add a habit where it fits one of them, with its count. Do differently: exactly \
             one concrete thing to do in the next game, the one that would have helped most. Keep \
             the whole review under 170 words."
        )),
        ChatMessage::user(with_facts(brief, "Review this game.")),
    ]
}

pub fn follow_up_messages(
    brief: &Brief,
    history: &AiState,
    history_limit: usize,
    question: &str,
) -> Vec<ChatMessage> {
    let mut messages = vec![
        ChatMessage::system(format!(
            "{RULES}\n\nYou already reviewed the game. Answer the player's question about it \
             first, in under 130 words."
        )),
        ChatMessage::assistant(history.text.clone()),
    ];
    let start = history.turns.len().saturating_sub(history_limit);
    for turn in &history.turns[start..] {
        messages.push(ChatMessage::user(turn.question.clone()));
        messages.push(ChatMessage::assistant(turn.answer.clone()));
    }
    let question = format!("Question: {question}");
    messages.push(ChatMessage::user(with_facts(brief, &question)));
    messages
}

fn with_facts(brief: &Brief, request: &str) -> String {
    let facts = serde_json::to_string_pretty(&brief.facts).unwrap_or_default();
    format!("Facts:\n{facts}\n\n{request}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock;
    use crate::review::metrics::measure;

    fn games(count: usize) -> Games {
        let records: Vec<Record> = mock::ranked_games().into_iter().take(count).collect();
        Games {
            metrics: records.iter().filter_map(measure).collect(),
            records,
            focus: None,
            store: None,
        }
    }

    #[test]
    fn every_moment_and_habit_reaches_the_ai_with_its_numbers() {
        let games = games(20);
        let brief = Brief::new(&games, None, Provider::Codex).unwrap();
        let messages = first_messages(&brief);
        let facts = &messages[1].content;
        for moment in &games.metrics[0].moments {
            assert!(facts.contains(&moment.text), "{}", moment.text);
            assert!(facts.contains(&clock(moment.at * 1000)));
        }
        for habit in habits::find(&games.metrics) {
            let count = format!("{} of {} games", habit.count, habit.games);
            assert!(facts.contains(&habit.title) && facts.contains(&count));
        }
        assert!(facts.contains("\"earlySigns\": false"));
        assert!(messages[0].content.contains("Use only numbers"));
    }

    #[test]
    fn few_games_are_marked_as_early_signs() {
        let brief = Brief::new(&games(4), None, Provider::Codex).unwrap();
        assert_eq!(brief.facts["earlySigns"], true);
        assert!(Brief::new(&games(0), None, Provider::Codex).is_err());
    }

    #[test]
    fn a_question_about_an_older_game_ignores_later_ones() {
        let games = games(12);
        let id = games.metrics[2].id.clone();
        let brief = Brief::new(&games, Some(&id), Provider::Codex).unwrap();
        assert_eq!(brief.match_id, id);
        assert_eq!(brief.facts["gamesLookedAt"], 10);
        assert!(Brief::new(&games, Some("NA1_0"), Provider::Codex).is_err());
    }

    #[test]
    fn a_follow_up_has_the_review_the_history_and_the_facts() {
        let games = games(12);
        let brief = Brief::new(&games, None, Provider::Codex).unwrap();
        let history = AiState {
            text: "The review".to_string(),
            ..AiState::default()
        };
        let messages = follow_up_messages(&brief, &history, 5, "Why did I lose lane?");
        assert_eq!(messages[1].content, "The review");
        let last = &messages.last().unwrap().content;
        assert!(last.contains("\"moments\"") && last.ends_with("Question: Why did I lose lane?"));
    }

    #[test]
    fn times_are_minutes_and_seconds() {
        assert_eq!(clock(754_999), "12:34");
        assert_eq!(clock(5_000), "0:05");
    }

    #[test]
    #[ignore = "asks the signed-in Claude Code for a review of the sample game"]
    fn live_review_of_the_sample_game() {
        use crate::ai::{ChatRequest, claude_code};
        let brief = Brief::new(&games(12), None, Provider::ClaudeCode).unwrap();
        let request = ChatRequest {
            model: String::new(),
            messages: first_messages(&brief),
            max_tokens: 2000,
            reasoning_effort: None,
            web: false,
        };
        let answer = tauri::async_runtime::block_on(claude_code::stream(
            &request,
            Default::default(),
            |_| {},
        ))
        .unwrap();
        println!("{}\n\n{}", request.messages[1].content, answer.text);
        assert!(answer.text.contains("What mattered") && answer.text.contains("Do differently"));
        assert_eq!(answer.web_searches, 0);
    }

    fn real_game(change: impl FnOnce(&mut Record)) -> Games {
        let mut record: Record =
            serde_json::from_str(include_str!("../riot/fixtures/ranked.json")).unwrap();
        change(&mut record);
        Games {
            metrics: vec![measure(&record).unwrap()],
            records: vec![record],
            focus: None,
            store: None,
        }
    }

    #[test]
    fn both_teams_reach_the_ai_with_scores_and_roles() {
        let games = real_game(|_| {});
        let brief = Brief::new(&games, None, Provider::Codex).unwrap();
        let team = |name: &str| brief.facts["teams"][name].clone();
        let (own, enemy) = (team("playerTeam"), team("enemyTeam"));
        // Added up by hand from the saved game.
        assert_eq!((&own["kills"], &own["gold"]), (&json!(32), &json!(61_091)));
        assert_eq!(
            (&enemy["kills"], &enemy["gold"]),
            (&json!(47), &json!(64_491))
        );
        for team in [&own, &enemy] {
            assert_eq!(team["players"].as_array().unwrap().len(), 5);
        }
        assert_eq!(own["players"][1]["champion"], "Mordekaiser");
        assert_eq!(own["players"][1]["isPlayer"], true);
        assert_eq!(own["players"][0]["isPlayer"], false);
        let shen = &enemy["players"][0];
        assert_eq!(
            (&shen["champion"], &shen["role"]),
            (&json!("Shen"), &json!("TOP"))
        );
        assert_eq!(
            (&shen["kills"], &shen["deaths"], &shen["assists"]),
            (&json!(19), &json!(7), &json!(8))
        );
        let jungle = &brief.facts["lanes"][1];
        assert_eq!(
            (&jungle["ally"], &jungle["enemy"]),
            (&json!("Mordekaiser"), &json!("Rammus"))
        );
        assert_eq!(jungle["allyAheadAt10"], json!({ "cs": 21, "gold": 337 }));

        let history = AiState::default();
        let follow_up = follow_up_messages(&brief, &history, 5, "How did my allies do?");
        for messages in [first_messages(&brief), follow_up] {
            let last = &messages.last().unwrap().content;
            assert!(last.contains("\"teams\"") && last.contains("\"lanes\""));
        }
    }

    #[test]
    fn a_player_without_a_role_is_still_listed() {
        let games = real_game(|record| record.players[5].role = crate::lanes::Role::Fill);
        let brief = Brief::new(&games, None, Provider::Codex).unwrap();
        let jax = &brief.facts["teams"]["playerTeam"]["players"][0];
        assert_eq!(
            (&jax["champion"], &jax["role"]),
            (&json!("Jax"), &json!("unknown"))
        );
        assert_eq!(brief.facts["lanes"].as_array().unwrap().len(), 4);
    }

    #[test]
    #[ignore = "asks the signed-in Claude Code about the allies in the real game"]
    fn live_question_about_allies() {
        use crate::ai::{ChatRequest, claude_code};
        let brief = Brief::new(&real_game(|_| {}), None, Provider::ClaudeCode).unwrap();
        let history = AiState {
            text: "You died to the dragon fights three times.".to_string(),
            ..AiState::default()
        };
        let question = "How did my allies do, and which lane was furthest behind at 15:00?";
        let request = ChatRequest {
            model: String::new(),
            messages: follow_up_messages(&brief, &history, 5, question),
            max_tokens: 2000,
            reasoning_effort: None,
            web: false,
        };
        let answer = tauri::async_runtime::block_on(claude_code::stream(
            &request,
            Default::default(),
            |_| {},
        ))
        .unwrap();
        println!(
            "{}\n{:#}\n\n{}",
            brief.facts["teams"], brief.facts["lanes"], answer.text
        );
        assert!(answer.text.contains("Swain"));
    }
}
