use crate::baseline::{BaselineStatus, MetaBaseline};
use crate::cache;
use crate::ddragon::{Ddragon, PatchData};
use crate::lcu::game::GameEvent;
use crate::opgg::{OpggClient, champion_slug, game_mode_for_queue, role_to_opgg};
use crate::state::{self, AppState};
use crate::ugg::{RawUggCache, UggClient};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

struct BaselineRequest {
    champion: String,
    role: String,
    game_mode: String,
    key: String,
    position_source: String,
    /// Skip fresh caches because the player asked for new data.
    force: bool,
}

/// Identifies what a baseline was fetched for. A role swap after lock-in changes it.
fn context_key(champion: &str, role: Option<&str>, game_mode: &str) -> String {
    format!("{champion}:{}:{game_mode}", role.unwrap_or("?"))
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
    let (champion, role, game_mode) = {
        let state = app.state::<AppState>();
        let lcu = state.lcu.lock().expect("lcu lock");

        let (champion, role, game_mode) = if let Some(champ_select) = lcu.champ_select.as_ref() {
            if !champ_select.is_locked_in {
                return;
            }
            let Some(champion) = champ_select.my_champion.clone() else {
                return;
            };
            let role = if champ_select.my_role.is_empty() || champ_select.my_role == "FILL" {
                None
            } else {
                Some(champ_select.my_role.clone())
            };
            (
                champion,
                role,
                game_mode_for_queue(lcu.queue_id).to_string(),
            )
        } else if let Some(in_game) = lcu.in_game.as_ref() {
            if in_game.my_champion.is_empty() {
                return;
            }
            let game_mode = if in_game.game_mode.eq_ignore_ascii_case("ARAM") {
                "aram".to_string()
            } else {
                game_mode_for_queue(lcu.queue_id).to_string()
            };
            let role = if in_game.my_role.is_empty() || in_game.my_role == "FILL" {
                None
            } else {
                Some(in_game.my_role.clone())
            };
            (in_game.my_champion.clone(), role, game_mode)
        } else {
            return;
        };

        let context = context_key(&champion, role.as_deref(), &game_mode);
        let busy = !force
            && lcu.baseline_context.as_deref() == Some(context.as_str())
            && matches!(
                lcu.baseline_status,
                BaselineStatus::Loading | BaselineStatus::Ready | BaselineStatus::Error
            );
        if busy {
            return;
        }

        (champion, role, game_mode)
    };

    let context = context_key(&champion, role.as_deref(), &game_mode);

    if let Some(role) = role {
        start_fetch(
            app,
            champion,
            role,
            "assigned".to_string(),
            game_mode,
            context,
            force,
        );
        return;
    }

    if game_mode == "aram" {
        start_fetch(
            app,
            champion,
            "ARAM".to_string(),
            "aram".to_string(),
            game_mode,
            context,
            force,
        );
        return;
    }

    infer_and_fetch(app, champion, game_mode, context, force);
}

fn start_fetch(
    app: &AppHandle,
    champion: String,
    role: String,
    position_source: String,
    game_mode: String,
    context: String,
    force: bool,
) {
    let key = format!("{champion}:{role}:{game_mode}");
    state::set_baseline_loading(app, key.clone(), context);
    eprintln!("[onlyleague] baseline fetch start: {key}");

    let request = BaselineRequest {
        champion,
        role,
        game_mode,
        key,
        position_source,
        force,
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move { run_fetch(app, request).await });
}

fn infer_and_fetch(
    app: &AppHandle,
    champion: String,
    game_mode: String,
    context: String,
    force: bool,
) {
    let key = format!("{champion}:?:{game_mode}");
    state::set_baseline_loading(app, key.clone(), context.clone());
    eprintln!("[onlyleague] baseline role inference start: {champion} ({game_mode})");

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match infer_role(&app, &champion, &game_mode).await {
            Ok(role) => {
                if !state::is_current_baseline(&app, &key) {
                    return;
                }
                eprintln!("[onlyleague] inferred role {role} for {champion}");
                let key = format!("{champion}:{role}:{game_mode}");
                state::set_baseline_loading(&app, key.clone(), context);
                let request = BaselineRequest {
                    champion,
                    role,
                    game_mode,
                    key,
                    position_source: "inferred".to_string(),
                    force,
                };
                run_fetch(app, request).await;
            }
            Err(error) => {
                let message = format!("Lane detection failed: {error}");
                eprintln!("[onlyleague] {message} ({champion})");
                state::set_baseline_error(&app, &key, &message);
            }
        }
    });
}

async fn infer_role(app: &AppHandle, champion: &str, game_mode: &str) -> Result<String, String> {
    if UggClient::supported_mode(game_mode).is_some() {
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
    game_mode: &str,
) -> Result<String, String> {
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
                request.champion, request.role, request.game_mode, baseline.source
            );
            state::set_baseline(&app, &request.key, baseline);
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

async fn fetch(app: &AppHandle, request: &BaselineRequest) -> Result<MetaBaseline, String> {
    let (patch, ddragon) = resolve_patch(app).await?;

    // 1. Fresh u.gg baseline for this exact role.
    let ugg_path = cache_path_ugg(app, &patch, request)?;
    if let Some(mut cached) = cache::read_typed::<MetaBaseline>(&ugg_path)
        && is_fresh(cached.fetched_at, request.force)
    {
        cached.position_source = request.position_source.clone();
        eprintln!("[onlyleague] u.gg cache hit: {}", request.key);
        return Ok(cached);
    }

    // 2. Fetch u.gg (or reuse its raw JSON cache).
    let ugg_error = if UggClient::supported_mode(&request.game_mode).is_none() {
        format!("u.gg does not support mode {}", request.game_mode)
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
    if let Some(mut cached) = cache::read_typed::<MetaBaseline>(&ugg_path) {
        cached.position_source = request.position_source.clone();
        eprintln!("[onlyleague] using stale u.gg cache: {}", request.key);
        return Ok(cached);
    }

    // 4. OP.GG fallback.
    let opgg_path = cache_path_opgg(app, &patch, request)?;
    if let Some(mut cached) = cache::read_typed::<MetaBaseline>(&opgg_path)
        && is_fresh(cached.fetched_at, request.force)
    {
        cached.position_source = request.position_source.clone();
        eprintln!("[onlyleague] OP.GG cache hit: {}", request.key);
        return Ok(cached);
    }

    let client = OpggClient::new()?;
    match client
        .champion_analysis(&request.champion, &request.role, &request.game_mode, &patch)
        .await
    {
        Ok(mut baseline) => {
            baseline.position_source = request.position_source.clone();
            let _ = cache::write_typed(&opgg_path, &baseline);
            Ok(baseline)
        }
        Err(error) => {
            if let Some(mut cached) = cache::read_typed::<MetaBaseline>(&opgg_path) {
                cached.position_source = request.position_source.clone();
                eprintln!("[onlyleague] using stale OP.GG cache: {}", request.key);
                return Ok(cached);
            }
            let ugg = ugg_error;
            Err(format!("u.gg failed: {ugg}; OP.GG failed: {error}"))
        }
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
    game_mode: &str,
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
        &request.game_mode,
        patch,
        &request.champion,
        request.force,
    )
    .await?;
    let mut baseline = client.build_baseline(
        &raw,
        &request.champion,
        champion_id,
        &request.role,
        &request.game_mode,
        patch,
        data,
    )?;
    baseline.position_source = request.position_source.clone();
    let _ = cache::write_typed(baseline_path, &baseline);
    Ok(baseline)
}

fn cache_path_ugg(
    app: &AppHandle,
    patch: &str,
    request: &BaselineRequest,
) -> Result<PathBuf, String> {
    Ok(cache::dir(app)?.join("ugg").join(patch).join(format!(
        "{}-{}-{}.json",
        champion_slug(&request.champion).to_ascii_lowercase(),
        request.role.to_ascii_lowercase(),
        request.game_mode
    )))
}

fn cache_path_ugg_raw(
    app: &AppHandle,
    patch: &str,
    champion: &str,
    game_mode: &str,
) -> Result<PathBuf, String> {
    Ok(cache::dir(app)?
        .join("ugg")
        .join("raw")
        .join(patch)
        .join(format!(
            "{}-{}.json",
            champion_slug(champion).to_ascii_lowercase(),
            game_mode
        )))
}

fn cache_path_opgg(
    app: &AppHandle,
    patch: &str,
    request: &BaselineRequest,
) -> Result<PathBuf, String> {
    let champion = champion_slug(&request.champion).to_ascii_lowercase();
    let role = role_to_opgg(&request.role);
    Ok(cache::dir(app)?
        .join("opgg")
        .join(patch)
        .join(format!("{champion}-{role}-{}.json", request.game_mode)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_swap_needs_a_new_baseline() {
        let mid = context_key("Ahri", Some("MID"), "ranked");
        assert_ne!(mid, context_key("Ahri", Some("TOP"), "ranked"));
        assert_ne!(mid, context_key("Ahri", None, "ranked"));
        assert_eq!(mid, context_key("Ahri", Some("MID"), "ranked"));
    }

    #[test]
    fn refresh_ignores_a_fresh_cache() {
        let now = cache::now_secs();
        assert!(is_fresh(now, false));
        assert!(!is_fresh(now, true));
        assert!(!is_fresh(now - cache::CACHE_TTL_SECS - 1, false));
    }
}
