//! Saved games. They never change, so unlike the cache they are kept.
//!
//! ```text
//! review/account.json
//! review/{account}/focus.json
//! review/{account}/matches/{match id}.json
//! review/{account}/answers/{match id}-….json
//! ```

use crate::cache::{read_typed, write_typed};
use crate::riot::Account;
use crate::riot::record::{RECORD_VERSION, Record};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// Habits look at this many games.
pub const GAMES: usize = 20;

fn root(app: &AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    Ok(base.join("review"))
}

pub fn account(app: &AppHandle) -> Option<Account> {
    read_typed(&root(app).ok()?.join("account.json"))
}

/// Remember who plays here, if that is new.
pub fn save_account(app: &AppHandle, next: &Account) -> Result<(), String> {
    if account(app).as_ref() == Some(next) {
        return Ok(());
    }
    write_typed(&root(app)?.join("account.json"), next)
}

/// The saved games of one account.
#[derive(Debug, Clone)]
pub struct Store(PathBuf);

impl Store {
    pub fn open(app: &AppHandle, account: &Account) -> Result<Self, String> {
        let mut hasher = DefaultHasher::new();
        let riot_id = format!("{}#{}", account.game_name, account.tag_line).to_lowercase();
        (riot_id, format!("{:?}", account.platform)).hash(&mut hasher);
        Ok(Self(root(app)?.join(format!("{:016x}", hasher.finish()))))
    }

    #[cfg(test)]
    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn focus_path(&self) -> PathBuf {
        self.0.join("focus.json")
    }

    pub fn answer_path(&self, name: &str) -> PathBuf {
        self.0.join("answers").join(format!("{name}.json"))
    }

    fn matches(&self) -> PathBuf {
        self.0.join("matches")
    }

    /// A saved game, including remakes. Games saved by an older version are fetched again.
    pub fn load(&self, id: &str) -> Option<Record> {
        load(&self.matches().join(format!("{id}.json")))
    }

    pub fn save(&self, record: &Record) -> Result<(), String> {
        write_typed(&self.matches().join(format!("{}.json", record.id)), record)
    }

    /// Whether the client's game `number` is already saved.
    pub fn has_game(&self, number: u64) -> bool {
        self.files().iter().any(|(known, _)| *known == number)
    }

    /// Every saved game's number and file.
    fn files(&self) -> Vec<(u64, PathBuf)> {
        std::fs::read_dir(self.matches())
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                Some((game_number(path.file_stem()?.to_str()?)?, path))
            })
            .collect()
    }

    /// The newest games that count, newest first.
    pub fn recent(&self) -> Vec<Record> {
        let mut files = self.files();
        // Game numbers grow over time, so only the files that are needed have to be read.
        files.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
        files
            .iter()
            .filter_map(|(_, path)| load(path))
            .filter(Record::counts)
            .take(GAMES)
            .collect()
    }
}

fn load(path: &Path) -> Option<Record> {
    read_typed::<Record>(path).filter(|record| record.version == RECORD_VERSION)
}

/// The client's game number, which ends the match ID: `NA1_123` is game 123.
fn game_number(match_id: &str) -> Option<u64> {
    match_id.rsplit_once('_')?.1.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::riot::record;

    #[test]
    fn recent_games_come_newest_first_without_remakes_or_broken_files() {
        let folder = std::env::temp_dir().join(format!("onlyleague-store-{}", std::process::id()));
        let store = Store::at(folder.clone());
        let (game, timeline) = record::tests::raw_game();
        let mut saved = record::read(&game, &timeline, "id-3").unwrap();
        for number in [99, 100, 7] {
            saved.id = format!("NA1_{number}");
            store.save(&saved).unwrap();
        }
        saved.id = "NA1_101".to_string();
        saved.remake = true;
        store.save(&saved).unwrap();
        std::fs::write(store.matches().join("NA1_102.json"), "{ half").unwrap();
        std::fs::write(store.matches().join(".DS_Store"), "").unwrap();

        let ids: Vec<String> = store.recent().into_iter().map(|game| game.id).collect();
        assert_eq!(ids, ["NA1_100", "NA1_99", "NA1_7"]);
        assert!(
            store.load("NA1_101").is_some(),
            "known, so not fetched again"
        );
        assert!(store.has_game(7) && !store.has_game(8));
        assert!(store.load("NA1_102").is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
