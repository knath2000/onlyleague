use crate::baseline::{BaselineStatus, MetaBaseline};
use crate::cache;
use crate::ddragon::{Ddragon, PatchData};
use crate::lanes::{GameMode, Role};
use crate::lcu::game::{GameEvent, LcuState};
use crate::opgg::{OpggClient, champion_slug};
use crate::state::{self, AppState};
use crate::ugg::{RawUggCache, UggClient};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// The champion, lane and mode that are being played. The lane is unknown in modes that do not
/// assign one. A role swap after lock-in is a different pick.
struct Pick {
    champion: String,
    role: Option<Role>,
    game_mode: GameMode,
}

impl Pick {
    /// The pick in the current draft or game, once it is final.
    fn current(lcu: &LcuState) -> Option<Self> {
        let queue_mode = GameMode::for_queue(lcu.queue_id);
        if let Some(draft) = &lcu.champ_select {
            return Some(Self {
                champion: draft.my_champion.clone().filter(|_| draft.is_locked_in)?,
                role: draft.my_role.assigned(),
                game_mode: queue_mode,
            });
        }
        let game = lcu.in_game.as_ref()?;
        Some(Self {
            champion: Some(game.my_champion.clone()).filter(|name| !name.is_empty())?,
            role: game.my_role.assigned(),
            game_mode: if game.game_mode.eq_ignore_ascii_case("ARAM") {
                GameMode::Aram
            } else {
                queue_mode
            },
        })
    }

    fn key(&self) -> String {
        let role = self.role.map_or("?", Role::as_str);
        format!("{}:{role}:{}", self.champion, self.game_mode.as_str())
    }
}

struct BaselineRequest {
    champion: String,
    role: Role,
    game_mode: GameMode,
    key: String,
    position_source: &'static str,
    /// Skip fresh caches because the player asked for new data.
    force: bool,
}

impl BaselineRequest {
    fn new(pick: Pick, role: Role, position_source: &'static str, force: bool) -> Self {
        let pick = Pick {
            role: Some(role),
            ..pick
        };
        Self {
            key: pick.key(),
            champion: pick.champion,
            role,
            game_mode: pick.game_mode,
            position_source,
            force,
        }
    }

    /// A saved baseline for this request. A stale one is only used if `allow_stale` is set.
    fn cached(&self, path: &Path, source: &str, allow_stale: bool) -> Option<MetaBaseline> {
        let mut baseline = cache::read_typed::<MetaBaseline>(path)?;
        let fresh = is_fresh(baseline.fetched_at, self.force);
        if !fresh && !allow_stale {
            return None;
        }
        let age = if fresh { "fresh" } else { "stale" };
        eprintln!("[onlyleague] using {age} {source} cache: {}", self.key);
        baseline.position_source = self.position_source.to_string();
        Some(baseline)
    }

    /// Label a new baseline with where its role came from and keep it for later.
    fn store(&self, path: &Path, mut baseline: MetaBaseline) -> MetaBaseline {
        baseline.position_source = self.position_source.to_string();
        let _ = cache::write_typed(path, &baseline);
        baseline
    }
}

fn is_fresh(fetched_at: u64, force: bool) -> bool {
    !force && cache::now_secs().saturating_sub(fetched_at) < cache::CACHE_TTL_SECS
}

/// Called from the supervisor loop. Starts a fetch when a new champion/role/mode is in play
/// and no fetch for that context is already running or complete.
pub fn maybe_fetch(app: &AppHandle) {
    fetch_current(app, false);
}

/// Fetch the current baseline again, ignoring cached data unless the sources fail.
pub fn refresh(app: &AppHandle) {
    fetch_current(app, true);
}

fn fetch_current(app: &AppHandle, force: bool) {
    let pick = {
        let state = app.state::<AppState>();
        let lcu = state.lcu.lock().expect("lcu lock");
        let Some(pick) = Pick::current(&lcu) else {
            return;
        };
        let known = lcu.baseline_context.as_deref() == Some(pick.key().as_str())
            && lcu.baseline_status != BaselineStatus::Idle;
        if known && !force {
            return;
        }
        pick
    };

    let context = pick.key();
    let (role, position_source) = match (pick.role, pick.game_mode) {
        (Some(role), _) => (role, "assigned"),
        (None, GameMode::Aram) => (Role::Aram, "aram"),
        (None, _) => return infer_and_fetch(app, pick, force),
    };
    let request = BaselineRequest::new(pick, role, position_source, force);
    state::set_baseline_loading(app, request.key.clone(), context);
    eprintln!("[onlyleague] baseline fetch start: {}", request.key);
    tauri::async_runtime::spawn(run_fetch(app.clone(), request));
}

fn infer_and_fetch(app: &AppHandle, pick: Pick, force: bool) {
    let context = pick.key();
    state::set_baseline_loading(app, context.clone(), context.clone());
    eprintln!("[onlyleague] baseline role inference start: {context}");

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match infer_role(&app, &pick.champion, pick.game_mode).await {
            Ok(role) => {
                if !state::is_current_baseline(&app, &context) {
                    return;
                }
                let request = BaselineRequest::new(pick, role, "inferred", force);
                eprintln!("[onlyleague] inferred role: {}", request.key);
                state::set_baseline_loading(&app, request.key.clone(), context);
                run_fetch(app, request).await;
            }
            Err(error) => {
                let message = format!("Lane detection failed: {error}");
                eprintln!("[onlyleague] {message} ({context})");
                state::set_baseline_error(&app, &context, &message);
            }
        }
    });
}

async fn infer_role(app: &AppHandle, champion: &str, game_mode: GameMode) -> Result<Role, String> {
    if game_mode.ugg().is_some() {
        match infer_role_ugg(app, champion, game_mode).await {
            Ok(role) => return Ok(role),
            Err(error) => eprintln!("[onlyleague] u.gg role inference failed: {error}"),
        }
    }

    let client = OpggClient::new()?;
    client
        .primary_position(champion, game_mode)
        .await?
        .ok_or_else(|| "Could not determine a lane for this champion.".to_string())
}

async fn infer_role_ugg(
    app: &AppHandle,
    champion: &str,
    game_mode: GameMode,
) -> Result<Role, String> {
    let (patch, data) = load_patch_data(app).await?;
    let champion_id = data
        .champion_id(champion)
        .ok_or_else(|| format!("Unknown champion {champion} in Data Dragon"))?;
    let client = UggClient::new()?;
    let raw = load_raw_ugg(
        app,
        &client,
        champion_id,
        game_mode,
        &patch,
        champion,
        false,
    )
    .await?;
    UggClient::infer_role(&raw, game_mode).ok_or_else(|| "u.gg returned no role data".to_string())
}

async fn run_fetch(app: AppHandle, request: BaselineRequest) {
    match fetch(&app, &request).await {
        Ok(baseline) => {
            eprintln!(
                "[onlyleague] baseline ready: {} {} {} ({})",
                request.champion,
                request.role.as_str(),
                request.game_mode.as_str(),
                baseline.source
            );
            let patch = (baseline.source == "u.gg").then(|| baseline.patch.clone());
            state::set_baseline(&app, &request.key, baseline);
            if let Some(patch) = patch {
                add_second_baseline(&app, &request, &patch).await;
            }
        }
        Err(error) => {
            eprintln!(
                "[onlyleague] baseline fetch failed ({}): {error}",
                request.key
            );
            state::set_baseline_error(&app, &request.key, &error);
        }
    }
}

/// Get OP.GG's view of the same pick, so the AI can compare two sources without searching the
/// web. The panel already shows the baseline, so a failure changes nothing.
async fn add_second_baseline(app: &AppHandle, request: &BaselineRequest, patch: &str) {
    match fetch_opgg(app, request, patch).await {
        Ok(second) => state::add_second_baseline(app, &request.key, second),
        Err(error) => eprintln!(
            "[onlyleague] no OP.GG comparison ({}): {error}",
            request.key
        ),
    }
}

async fn fetch(app: &AppHandle, request: &BaselineRequest) -> Result<MetaBaseline, String> {
    let (patch, ddragon) = resolve_patch(app).await?;

    // 1. Fresh u.gg baseline for this exact role.
    let ugg_path = cache_path_ugg(app, &patch, request)?;
    if let Some(cached) = request.cached(&ugg_path, "u.gg", false) {
        return Ok(cached);
    }

    // 2. Fetch u.gg (or reuse its raw JSON cache).
    let ugg_error = if request.game_mode.ugg().is_none() {
        format!("u.gg does not support mode {}", request.game_mode.as_str())
    } else {
        match ddragon.load_patch(app, &patch).await {
            Ok(data) => match fetch_ugg(app, request, &patch, &data, &ugg_path).await {
                Ok(baseline) => return Ok(baseline),
                Err(error) => {
                    eprintln!(
                        "[onlyleague] u.gg baseline failed ({}): {error}",
                        request.key
                    );
                    error
                }
            },
            Err(error) => {
                eprintln!("[onlyleague] Data Dragon patch data unavailable: {error}");
                error
            }
        }
    };

    // 3. Stale u.gg baseline is better than no baseline.
    if let Some(cached) = request.cached(&ugg_path, "u.gg", true) {
        return Ok(cached);
    }

    // 4. OP.GG fallback.
    fetch_opgg(app, request, &patch)
        .await
        .map_err(|error| format!("u.gg failed: {ugg_error}; OP.GG failed: {error}"))
}

async fn fetch_opgg(
    app: &AppHandle,
    request: &BaselineRequest,
    patch: &str,
) -> Result<MetaBaseline, String> {
    let path = cache_path_opgg(app, patch, request)?;
    if let Some(cached) = request.cached(&path, "OP.GG", false) {
        return Ok(cached);
    }
    let result = OpggClient::new()?
        .champion_analysis(&request.champion, request.role, request.game_mode, patch)
        .await;
    match result {
        Ok(baseline) => Ok(request.store(&path, baseline)),
        Err(error) => request.cached(&path, "OP.GG", true).ok_or(error),
    }
}

async fn resolve_patch(app: &AppHandle) -> Result<(String, Ddragon), String> {
    let ddragon = Ddragon::new()?;
    let existing_patch = {
        let state = app.state::<AppState>();
        state.lcu.lock().expect("lcu lock").patch.clone()
    };

    let patch = match existing_patch {
        Some(patch) => patch,
        None => match ddragon.latest_version().await {
            Ok(version) => {
                let _ = ddragon.ensure_patch(app, &version).await;
                state::apply(app, GameEvent::Patch(&version));
                version
            }
            Err(_) => "unknown".to_string(),
        },
    };

    let _ = ddragon.ensure_patch(app, &patch).await;
    Ok((patch, ddragon))
}

async fn load_patch_data(app: &AppHandle) -> Result<(String, PatchData), String> {
    let (patch, ddragon) = resolve_patch(app).await?;
    let data = ddragon.load_patch(app, &patch).await?;
    Ok((patch, data))
}

async fn load_raw_ugg(
    app: &AppHandle,
    client: &UggClient,
    champion_id: i64,
    game_mode: GameMode,
    patch: &str,
    champion: &str,
    force: bool,
) -> Result<Value, String> {
    let raw_path = cache_path_ugg_raw(app, patch, champion, game_mode)?;
    if let Some(cached) = cache::read_typed::<RawUggCache>(&raw_path)
        && is_fresh(cached.fetched_at, force)
    {
        return Ok(cached.raw);
    }

    let raw = client.overview(champion_id, game_mode, patch).await?;
    let _ = cache::write_typed(
        &raw_path,
        &RawUggCache {
            fetched_at: cache::now_secs(),
            raw: raw.clone(),
        },
    );
    Ok(raw)
}

async fn fetch_ugg(
    app: &AppHandle,
    request: &BaselineRequest,
    patch: &str,
    data: &PatchData,
    baseline_path: &Path,
) -> Result<MetaBaseline, String> {
    let champion_id = data
        .champion_id(&request.champion)
        .ok_or_else(|| format!("Unknown champion {} in Data Dragon", request.champion))?;
    let client = UggClient::new()?;
    let raw = load_raw_ugg(
        app,
        &client,
        champion_id,
        request.game_mode,
        patch,
        &request.champion,
        request.force,
    )
    .await?;
    let baseline = client.build_baseline(
        &raw,
        &request.champion,
        champion_id,
        request.role,
        request.game_mode,
        patch,
        data,
    )?;
    Ok(request.store(baseline_path, baseline))
}

fn cache_path_ugg(
    app: &AppHandle,
    patch: &str,
    request: &BaselineRequest,
) -> Result<PathBuf, String> {
    Ok(cache::dir(app)?.join("ugg").join(patch).join(format!(
        "{}-{}-{}.json",
        champion_slug(&request.champion).to_ascii_lowercase(),
        request.role.as_str().to_ascii_lowercase(),
        request.game_mode.as_str()
    )))
}

fn cache_path_ugg_raw(
    app: &AppHandle,
    patch: &str,
    champion: &str,
    game_mode: GameMode,
) -> Result<PathBuf, String> {
    Ok(cache::dir(app)?
        .join("ugg")
        .join("raw")
        .join(patch)
        .join(format!(
            "{}-{}.json",
            champion_slug(champion).to_ascii_lowercase(),
            game_mode.as_str()
        )))
}

fn cache_path_opgg(
    app: &AppHandle,
    patch: &str,
    request: &BaselineRequest,
) -> Result<PathBuf, String> {
    let champion = champion_slug(&request.champion).to_ascii_lowercase();
    let role = request.role.opgg();
    Ok(cache::dir(app)?.join("opgg").join(patch).join(format!(
        "{champion}-{role}-{}.json",
        request.game_mode.as_str()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lcu::champselect::ChampSelectState;

    fn locked_in(role: Role) -> LcuState {
        LcuState {
            champ_select: Some(ChampSelectState {
                my_champion: Some("Ahri".to_string()),
                my_role: role,
                is_locked_in: true,
                ..ChampSelectState::default()
            }),
            ..LcuState::default()
        }
    }

    #[test]
    fn a_role_swap_needs_a_new_baseline() {
        let key = |role| Pick::current(&locked_in(role)).unwrap().key();
        assert_eq!(key(Role::Mid), "Ahri:MID:ranked");
        assert_eq!(key(Role::Top), "Ahri:TOP:ranked");
        assert_eq!(key(Role::Fill), "Ahri:?:ranked");
    }

    #[test]
    fn nothing_is_fetched_before_lock_in() {
        let mut lcu = locked_in(Role::Mid);
        lcu.champ_select.as_mut().unwrap().is_locked_in = false;
        assert!(Pick::current(&lcu).is_none());
        assert!(Pick::current(&LcuState::default()).is_none());
    }

    #[test]
    fn a_stale_baseline_is_only_used_when_allowed() {
        let path = std::env::temp_dir().join(format!(
            "onlyleague-baseline-test-{}.json",
            std::process::id()
        ));
        let pick = Pick::current(&locked_in(Role::Mid)).unwrap();
        let request = BaselineRequest::new(pick, Role::Mid, "inferred", false);
        assert!(request.cached(&path, "test", true).is_none());

        // The mock baseline was fetched at time 0.
        request.store(&path, crate::mock::baseline_fixture());
        assert!(request.cached(&path, "test", false).is_none());
        let stale = request.cached(&path, "test", true).unwrap();
        assert_eq!(stale.position_source, "inferred");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn refresh_ignores_a_fresh_cache() {
        let now = cache::now_secs();
        assert!(is_fresh(now, false));
        assert!(!is_fresh(now, true));
        assert!(!is_fresh(now - cache::CACHE_TTL_SECS - 1, false));
    }
}
