#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod catalog;
mod song_database;
#[cfg(test)]
mod tests;

use audio::{AudioManifest, MAX_SAMPLE_BYTES, resolve_audio};
use catalog::{
    Catalog, ChartChoice, MAX_INPUT_BYTES, ReplayList, Song, confined_file, read_limited,
};
use replay_core::{Alignment, AnalysisOptions, PreparedReplay, prepare};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};
use tauri::{AppHandle, State, ipc::Response};
use tauri_plugin_dialog::DialogExt;

const SAMPLE_CHART: &[u8] = include_bytes!("../../../../fixtures/synthetic.bms");
const SAMPLE_REPLAY: &[u8] = include_bytes!("../../../../fixtures/synthetic.brd");

#[derive(Default)]
struct Desktop {
    catalog: Option<Catalog>,
    sessions: HashMap<u32, Session>,
    next_session: u32,
}

struct Session {
    prepared: PreparedReplay,
    audio_folder: Option<PathBuf>,
    samples: BTreeMap<u16, PathBuf>,
}

#[derive(Serialize)]
struct OpenReplay {
    id: u32,
    timeline: serde_json::Value,
    audio: AudioManifest,
}

type DesktopState<'a> = State<'a, Mutex<Desktop>>;

fn locked<'a>(state: &'a DesktopState<'_>) -> Result<MutexGuard<'a, Desktop>, String> {
    state
        .lock()
        .map_err(|_| "Could not access desktop app state.".into())
}

fn connected(state: &DesktopState<'_>) -> Result<Catalog, String> {
    locked(state)?
        .catalog
        .clone()
        .ok_or_else(|| "Connect the Endless Dream folder.".into())
}

#[tauri::command]
async fn pick_folder(app: AppHandle) -> Result<Option<PathBuf>, String> {
    app.dialog()
        .file()
        .blocking_pick_folder()
        .map(|picked| picked.into_path().map_err(|e| e.to_string()))
        .transpose()
}

#[tauri::command]
async fn pick_input(app: AppHandle, chart: bool) -> Result<Option<PathBuf>, String> {
    let builder = app.dialog().file();
    let builder = if chart {
        builder.add_filter("BMS", &["bms", "bme", "bml"])
    } else {
        builder.add_filter("BRD", &["brd"])
    };
    builder
        .blocking_pick_file()
        .map(|picked| picked.into_path().map_err(|e| e.to_string()))
        .transpose()
}

#[tauri::command]
async fn connect_game(
    state: DesktopState<'_>,
    root: PathBuf,
    replay_dir: Option<PathBuf>,
) -> Result<Catalog, String> {
    let catalog = Catalog::connect(&root, replay_dir.as_deref())?;
    locked(&state)?.catalog = Some(catalog.clone());
    Ok(catalog)
}

#[tauri::command]
async fn find_songs(state: DesktopState<'_>, query: String) -> Result<Vec<Song>, String> {
    connected(&state)?.songs(&query)
}

#[tauri::command]
async fn find_charts(
    state: DesktopState<'_>,
    title: String,
    artist: String,
) -> Result<Vec<ChartChoice>, String> {
    connected(&state)?.charts(&title, &artist)
}

#[tauri::command]
async fn find_replays(state: DesktopState<'_>, chart_id: i64) -> Result<ReplayList, String> {
    let catalog = connected(&state)?;
    let chart = catalog.open_chart(chart_id)?;
    catalog.replays(chart.sha256)
}

fn open(
    state: &DesktopState<'_>,
    chart: &[u8],
    replay: &[u8],
    chart_path: Option<PathBuf>,
) -> Result<OpenReplay, String> {
    let prepared = prepare(chart, replay).map_err(core_error)?;
    let timeline = serde_json::to_value(&prepared).map_err(|e| e.to_string())?;
    let audio_folder = chart_path
        .as_deref()
        .and_then(|path| path.parent())
        .map(PathBuf::from);
    let (audio, samples) = audio_folder
        .as_deref()
        .map(|folder| resolve_audio(prepared.audio(), folder))
        .unwrap_or_default();
    let mut state = locked(state)?;
    if state.sessions.len() >= 8 {
        return Err("Too many analysis sessions are open. Try again in a moment.".into());
    }
    state.next_session = state
        .next_session
        .checked_add(1)
        .ok_or("Restart the app to begin a new analysis session.")?;
    let id = state.next_session;
    state.sessions.insert(
        id,
        Session {
            prepared,
            audio_folder,
            samples,
        },
    );
    Ok(OpenReplay {
        id,
        timeline,
        audio,
    })
}

#[tauri::command]
async fn open_catalog_replay(
    state: DesktopState<'_>,
    chart_id: i64,
    replay_name: String,
) -> Result<OpenReplay, String> {
    let catalog = connected(&state)?;
    let chart = catalog.open_chart(chart_id)?;
    let replay =
        read_limited(&catalog.replay_path(&replay_name)?, MAX_INPUT_BYTES).map_err(input_error)?;
    open(&state, &chart.bytes, &replay, Some(chart.path))
}

#[tauri::command]
async fn open_manual_replay(
    state: DesktopState<'_>,
    chart: PathBuf,
    replay: PathBuf,
) -> Result<OpenReplay, String> {
    let chart = chart.canonicalize().map_err(input_error)?;
    let chart_bytes = read_limited(&chart, MAX_INPUT_BYTES).map_err(input_error)?;
    let replay_bytes = read_limited(&replay, MAX_INPUT_BYTES).map_err(input_error)?;
    open(&state, &chart_bytes, &replay_bytes, Some(chart))
}

#[tauri::command]
async fn open_demo(state: DesktopState<'_>) -> Result<OpenReplay, String> {
    open(&state, SAMPLE_CHART, SAMPLE_REPLAY, None)
}

#[tauri::command]
async fn match_replay(
    state: DesktopState<'_>,
    id: u32,
    tolerance_ms: f64,
    offset_ms: f64,
) -> Result<Alignment, String> {
    let state = locked(&state)?;
    let session = state
        .sessions
        .get(&id)
        .ok_or("The analysis session is closed.")?;
    session
        .prepared
        .align(AnalysisOptions {
            tolerance_ms,
            offset_ms,
        })
        .map_err(core_error)
}

#[tauri::command]
fn close_replay(state: DesktopState<'_>, id: u32) -> Result<(), String> {
    locked(&state)?.sessions.remove(&id);
    Ok(())
}

#[tauri::command]
async fn read_sample(state: DesktopState<'_>, id: u32, sample: u16) -> Result<Response, String> {
    let (path, root) = {
        let state = locked(&state)?;
        let session = state
            .sessions
            .get(&id)
            .ok_or("The analysis session is closed.")?;
        let path = session
            .samples
            .get(&sample)
            .ok_or("No audio file is available for this sample.")?;
        (
            path.clone(),
            session
                .audio_folder
                .clone()
                .ok_or("The chart folder is unavailable.")?,
        )
    };
    let relative = path
        .strip_prefix(&root)
        .map_err(|_| "The audio file is outside the chart folder.")?;
    let file = confined_file(&root, relative).ok_or("Could not find the audio file.")?;
    Ok(Response::new(
        read_limited(&file, MAX_SAMPLE_BYTES).map_err(input_error)?,
    ))
}

fn input_error(error: std::io::Error) -> String {
    format!("Could not read the local file. ({error})")
}

fn core_error(error: replay_core::Error) -> String {
    if matches!(error, replay_core::Error::HashMismatch { .. }) {
        "SHA-256 mismatch. Select the original chart for this replay.".into()
    } else {
        format!("Could not analyze the chart or replay. ({error})")
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Mutex::new(Desktop::default()))
        .invoke_handler(tauri::generate_handler![
            pick_folder,
            pick_input,
            connect_game,
            find_songs,
            find_charts,
            find_replays,
            open_catalog_replay,
            open_manual_replay,
            open_demo,
            match_replay,
            close_replay,
            read_sample
        ])
        .run(tauri::generate_context!())
        .expect("failed to start Replay Viewer");
}
