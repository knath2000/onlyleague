//! Loads new ranked games: when the Review tab opens and after each ranked game.

use crate::keychain;
use crate::review;
use crate::riot::client::{RiotClient, RiotError};
use crate::riot::store::{self, GAMES, Store};
use crate::riot::{Account, record};
use crate::state::AppState;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Remakes do not count, so ask for more games than are needed.
const IDS: usize = 40;
/// Riot lists a game a little after it ended. Stop looking after about a quarter of an hour.
const AFTER_GAME: [u64; 6] = [20, 30, 60, 120, 240, 480];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncState {
    pub running: bool,
    /// Games loaded so far by the running sync.
    pub loaded: usize,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Sync(Mutex<SyncState>);

impl Sync {
    pub fn snapshot(&self) -> SyncState {
        self.0.lock().expect("sync lock").clone()
    }

    /// Only one sync runs at a time. Returns whether this one may.
    fn begin(&self) -> bool {
        let mut state = self.0.lock().expect("sync lock");
        if state.running {
            return false;
        }
        *state = SyncState {
            running: true,
            ..SyncState::default()
        };
        true
    }

    fn loaded(&self) {
        self.0.lock().expect("sync lock").loaded += 1;
    }

    fn finish(&self, error: Option<String>) {
        let mut state = self.0.lock().expect("sync lock");
        state.running = false;
        state.error = error;
    }
}

/// Load new games in the background, if a key and an account are there.
pub fn start(app: &AppHandle) {
    let (Some(key), Some(account)) = (keychain::RIOT.get(), store::account(app)) else {
        return;
    };
    if !app.state::<AppState>().sync.begin() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = run(&app, key, &account).await;
    });
}

/// Follow up on a ranked game that just ended, until Riot lists it.
pub fn after_game(app: &AppHandle, game_number: u64) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for delay in AFTER_GAME {
            tokio::time::sleep(Duration::from_secs(delay)).await;
            let (Some(key), Some(account)) = (keychain::RIOT.get(), store::account(&app)) else {
                return;
            };
            if app.state::<AppState>().sync.begin()
                && run(&app, key, &account).await == Err(RiotError::Key)
            {
                return;
            }
            if is_saved(&app, &account, game_number) {
                eprintln!("[onlyleague] review: the finished game was loaded");
                return;
            }
        }
        eprintln!("[onlyleague] review: Riot did not list the finished game in time");
    });
}

fn is_saved(app: &AppHandle, account: &Account, number: u64) -> bool {
    Store::open(app, account).is_ok_and(|store| store.has_game(number))
}

/// Run the sync that `begin` allowed, and tell the panel how it goes.
async fn run(app: &AppHandle, key: String, account: &Account) -> Result<(), RiotError> {
    review::publish(app);
    let result = load(app, key, account).await;
    if let Err(error) = &result {
        eprintln!("[onlyleague] review: loading games failed: {error}");
    }
    let message = result.as_ref().err().map(|error| match error {
        // The only thing that can be missing here is the account itself.
        RiotError::NotFound => "Riot does not know this Riot ID. Sign in to the League client so \
                                OnlyLeague can read it again."
            .to_string(),
        error => error.to_string(),
    });
    app.state::<AppState>().sync.finish(message);
    review::publish(app);
    result
}

async fn load(app: &AppHandle, key: String, account: &Account) -> Result<(), RiotError> {
    let store = Store::open(app, account).map_err(RiotError::Other)?;
    let client = RiotClient::new(key)?;
    let platform = account.platform;
    let player_id = client.player_id(account).await?;
    let mut usable = 0;
    for id in client.ranked_ids(platform, &player_id, IDS).await? {
        if usable == GAMES {
            break;
        }
        if let Some(saved) = store.load(&id) {
            usable += usize::from(saved.counts());
            continue;
        }
        let game = match client.game(platform, &id).await {
            Err(RiotError::NotFound) => continue,
            game => game?,
        };
        let timeline = match client.timeline(platform, &id).await {
            Err(RiotError::NotFound) => continue,
            timeline => timeline?,
        };
        let Some(record) = record::read(&game, &timeline, &player_id) else {
            eprintln!("[onlyleague] review: skipped a game with incomplete data");
            continue;
        };
        store.save(&record).map_err(RiotError::Other)?;
        if record.counts() {
            usable += 1;
            app.state::<AppState>().sync.loaded();
            review::publish(app);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_sync_at_a_time_and_a_new_one_forgets_the_old_error() {
        let sync = Sync::default();
        assert!(sync.begin());
        assert!(!sync.begin());
        sync.loaded();
        assert_eq!(sync.snapshot().loaded, 1);
        sync.finish(Some("offline".to_string()));
        assert_eq!(sync.snapshot().error.as_deref(), Some("offline"));
        assert!(sync.begin());
        assert_eq!(sync.snapshot().error, None);
        assert_eq!(sync.snapshot().loaded, 0);
    }

    /// Compares the newest real ranked game with what the code expects of Riot's data, and saves
    /// it as a fixture without anything that identifies the players.
    #[test]
    #[ignore = "needs a Riot key in the Keychain and the League client signed in"]
    fn a_real_ranked_game_has_the_expected_data() {
        use crate::lcu::{client::LcuClient, credentials};
        use crate::review::metrics;
        use serde_json::Value;

        tauri::async_runtime::block_on(async {
            let lcu = LcuClient::new(&credentials::resolve().expect("the client is open")).unwrap();
            let account = lcu.account().await.unwrap().expect("someone is signed in");
            let last = lcu.game().await.unwrap().and_then(|game| game.number);
            let riot = RiotClient::new(keychain::RIOT.get().expect("a Riot key")).unwrap();
            let player_id = riot.player_id(&account).await.unwrap();
            let platform = account.platform;
            let ids = riot.ranked_ids(platform, &player_id, IDS).await.unwrap();
            let listed =
                last.map(|number| ids.iter().any(|id| id.ends_with(&format!("_{number}"))));
            println!(
                "ranked games: {}, the client's last game is listed: {listed:?}",
                ids.len()
            );

            for id in &ids {
                let game = riot.game(platform, id).await.unwrap();
                let timeline = riot.timeline(platform, id).await.unwrap();
                let mut record = record::read(&game, &timeline, &player_id).expect("readable");
                if !record.counts() {
                    continue;
                }
                let events = timeline["info"]["frames"].as_array().unwrap();
                let wards: Vec<&Value> = events
                    .iter()
                    .flat_map(|frame| frame["events"].as_array().unwrap())
                    .filter(|event| event["type"] == "WARD_PLACED")
                    .collect();
                let placed = wards
                    .iter()
                    .filter(|ward| ward["position"].is_object())
                    .count();
                println!("wards: {}, with a position: {placed}", wards.len());

                let game = metrics::measure(&record).unwrap();
                println!("{game:#?}");
                assert_eq!(record.players.len(), 10);
                assert_eq!(game.deaths.len(), game.me.deaths as usize);
                assert!(
                    (5.0..90.0).contains(&game.minutes()),
                    "duration is not in seconds"
                );
                assert!(
                    record.ended_at > 1_600_000_000_000,
                    "end is not in milliseconds"
                );
                assert!(game.opponent.is_some() && game.at_10.is_some());

                record.id = format!("{}_1", id.split('_').next().unwrap());
                record.ended_at = 1;
                let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/riot/fixtures/ranked.json");
                crate::cache::write_typed(std::path::Path::new(path), &record).unwrap();
                return;
            }
            panic!("no ranked game to check");
        });
    }
}
