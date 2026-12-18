use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use replay_core::inspect_brd;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::song_database::SongDatabase;

pub const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_REPLAY_ENTRIES: usize = 50_000;
const MAX_REPLAY_SCAN_BYTES: usize = 128 * 1024 * 1024;
const PLAYABLE: &str = "mode = 7 AND (lower(path) LIKE '%.bms' OR lower(path) LIKE '%.bme' OR lower(path) LIKE '%.bml')";

#[derive(Clone, Serialize)]
pub struct Catalog {
    pub root: PathBuf,
    pub database: PathBuf,
    pub replay_dir: Option<PathBuf>,
    #[serde(skip)]
    snapshot: Arc<SongDatabase>,
}

#[derive(Default, Deserialize)]
struct GameConfig {
    songpath: Option<PathBuf>,
    playerpath: Option<PathBuf>,
    playername: Option<String>,
}

#[derive(Serialize)]
pub struct Song {
    pub title: String,
    pub artist: String,
    charts: u32,
}

#[derive(Serialize)]
pub struct ChartChoice {
    pub id: i64,
    subtitle: String,
    difficulty: i32,
    level: i32,
    pub sha256: Option<String>,
    path: String,
}

#[derive(Serialize)]
pub struct ReplayChoice {
    pub name: String,
    player: Option<String>,
    random_option: i64,
    modified: Option<u64>,
}

#[derive(Serialize)]
pub struct ReplayList {
    pub sha256: String,
    pub replays: Vec<ReplayChoice>,
    pub skipped: usize,
}

pub struct ChartFile {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

impl Catalog {
    pub fn connect(root: &Path, override_replay: Option<&Path>) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("Could not open the Endless Dream folder. ({e})"))?;
        let config = ["config_sys.json", "config.json"]
            .into_iter()
            .find_map(|file| {
                read_limited(&root.join(file), 2 * 1024 * 1024)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<GameConfig>(&bytes).ok())
            })
            .unwrap_or_default();
        let database = local_path(
            &root,
            config
                .songpath
                .as_deref()
                .unwrap_or(Path::new("songdata.db")),
        )
        .filter(|path| path.is_file())
        .ok_or("Could not find songdata.db. Select the Endless Dream installation folder.")?;

        let replay_dir = if let Some(path) = override_replay {
            let resolved = path
                .canonicalize()
                .map_err(|e| format!("Could not open the replay folder. ({e})"))?;
            let replay = resolved.join("replay");
            if replay.is_dir() {
                replay.canonicalize().ok()
            } else {
                Some(resolved).filter(|path| path.is_dir())
            }
            .ok_or("Select the player folder or the replay folder.")
            .map(Some)?
        } else {
            find_replays(&root, &config)
        };
        let snapshot = Arc::new(SongDatabase::capture(&database)?);
        let catalog = Self {
            root,
            database,
            replay_dir,
            snapshot,
        };
        catalog.songs("")?;
        Ok(catalog)
    }

    fn database(&self) -> Result<Connection, String> {
        let connection =
            Connection::open_with_flags(self.snapshot.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(database_error)?;
        connection
            .busy_timeout(Duration::from_secs(2))
            .map_err(database_error)?;
        Ok(connection)
    }

    pub fn songs(&self, search: &str) -> Result<Vec<Song>, String> {
        let db = self.database()?;
        let sql = format!("SELECT coalesce(title,''), coalesce(artist,''), count(*) FROM song WHERE {PLAYABLE}
            AND (instr(lower(coalesce(title,'')),lower(?1)) > 0 OR instr(lower(coalesce(artist,'')),lower(?1)) > 0)
            GROUP BY coalesce(title,''), coalesce(artist,'') ORDER BY title COLLATE NOCASE, artist COLLATE NOCASE LIMIT 250");
        let mut statement = db.prepare(&sql).map_err(database_error)?;
        let rows = statement
            .query_map([search.trim()], |row| {
                Ok(Song {
                    title: row.get(0)?,
                    artist: row.get(1)?,
                    charts: row.get(2)?,
                })
            })
            .map_err(database_error)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(database_error)
    }

    pub fn charts(&self, title: &str, artist: &str) -> Result<Vec<ChartChoice>, String> {
        let db = self.database()?;
        let sql = format!("SELECT rowid, coalesce(subtitle,''), coalesce(difficulty,0), coalesce(level,0), sha256, path
            FROM song WHERE {PLAYABLE} AND coalesce(title,'')=?1 AND coalesce(artist,'')=?2
            ORDER BY difficulty, level, subtitle, path LIMIT 250");
        let mut statement = db.prepare(&sql).map_err(database_error)?;
        let rows = statement
            .query_map(params![title, artist], chart_row)
            .map_err(database_error)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(database_error)
    }

    pub fn open_chart(&self, id: i64) -> Result<ChartFile, String> {
        let db = self.database()?;
        let query = format!(
            "SELECT rowid, coalesce(subtitle,''), coalesce(difficulty,0), coalesce(level,0), sha256, path FROM song WHERE {PLAYABLE} AND rowid=?1"
        );
        let chart = db
            .query_row(&query, [id], chart_row)
            .optional()
            .map_err(database_error)?
            .ok_or("The selected difficulty is not in the current song database.")?;
        if let Some(file) = self.load_chart(&chart.path, chart.sha256.as_deref()) {
            return Ok(file);
        }
        if let Some(sha256) = chart.sha256 {
            let query = format!(
                "SELECT path FROM song WHERE {PLAYABLE} AND sha256=?1 COLLATE NOCASE AND rowid<>?2 ORDER BY path LIMIT 250"
            );
            let mut statement = db.prepare(&query).map_err(database_error)?;
            let paths = statement
                .query_map(params![sha256, id], |row| row.get::<_, String>(0))
                .map_err(database_error)?;
            for path in paths {
                if let Some(file) = self.load_chart(&path.map_err(database_error)?, Some(&sha256)) {
                    return Ok(file);
                }
            }
        }
        Err("The chart is missing or does not match the SHA-256 in the database. Select the original chart manually.".into())
    }

    fn load_chart(&self, entry: &str, expected: Option<&str>) -> Option<ChartFile> {
        let path = local_path(&self.root, Path::new(entry))?;
        let bytes = read_limited(&path, MAX_INPUT_BYTES).ok()?;
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        expected
            .is_none_or(|expected| sha256.eq_ignore_ascii_case(expected))
            .then_some(ChartFile {
                path,
                bytes,
                sha256,
            })
    }

    pub fn replays(&self, sha256: String) -> Result<ReplayList, String> {
        let Some(dir) = &self.replay_dir else {
            return Err("Select the player folder or the replay folder.".into());
        };
        let mut replays = Vec::new();
        let mut skipped = 0;
        let mut budget = MAX_REPLAY_SCAN_BYTES;
        for (index, item) in fs::read_dir(dir)
            .map_err(|e| format!("Could not read the replay folder. ({e})"))?
            .enumerate()
        {
            if index >= MAX_REPLAY_ENTRIES {
                return Err("The replay folder has too many entries to search.".into());
            }
            let Ok(item) = item else {
                skipped += 1;
                continue;
            };
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            let path = Path::new(&name);
            if !has_extension(path, "brd") {
                continue;
            }
            if filename_hash(path).is_some_and(|hash| !hash.eq_ignore_ascii_case(&sha256)) {
                continue;
            }
            let Ok(file) = self.replay_path(&name) else {
                skipped += 1;
                continue;
            };
            let Ok(bytes) = read_limited(&file, MAX_INPUT_BYTES) else {
                skipped += 1;
                continue;
            };
            budget = budget
                .checked_sub(bytes.len())
                .ok_or("The total size of replay files exceeds the search limit.")?;
            let Ok(metadata) = inspect_brd(&bytes) else {
                skipped += 1;
                continue;
            };
            if !metadata.sha256.eq_ignore_ascii_case(&sha256) {
                continue;
            }
            let modified = file
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|time| time.as_secs());
            replays.push(ReplayChoice {
                name,
                player: metadata.player,
                random_option: metadata.random_option,
                modified,
            });
        }
        replays.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(ReplayList {
            sha256,
            replays,
            skipped,
        })
    }

    pub fn replay_path(&self, name: &str) -> Result<PathBuf, String> {
        let name = Path::new(name);
        let mut components = name.components();
        if !matches!(components.next(), Some(Component::Normal(_)))
            || components.next().is_some()
            || !has_extension(name, "brd")
        {
            return Err("Invalid replay filename.".into());
        }
        self.replay_dir
            .as_ref()
            .and_then(|dir| confined_file(dir, name))
            .ok_or_else(|| "Could not find the selected replay file.".into())
    }
}

fn chart_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChartChoice> {
    Ok(ChartChoice {
        id: row.get(0)?,
        subtitle: row.get(1)?,
        difficulty: row.get(2)?,
        level: row.get(3)?,
        sha256: row
            .get::<_, Option<String>>(4)?
            .filter(|hash| valid_hash(hash)),
        path: row.get(5)?,
    })
}

fn find_replays(root: &Path, config: &GameConfig) -> Option<PathBuf> {
    let profiles = local_path(
        root,
        config.playerpath.as_deref().unwrap_or(Path::new("player")),
    )?;
    if let Some(name) = config.playername.as_deref() {
        let name = Path::new(name);
        if name.components().count() == 1
            && matches!(name.components().next(), Some(Component::Normal(_)))
        {
            let replay = profiles.join(name).join("replay");
            if let Ok(replay) = replay.canonicalize()
                && replay.starts_with(&profiles)
                && replay.is_dir()
            {
                return Some(replay);
            }
        }
    }
    let mut candidates = fs::read_dir(&profiles)
        .ok()?
        .take(1001)
        .filter_map(Result::ok)
        .filter_map(|entry| entry.path().join("replay").canonicalize().ok())
        .filter(|path| path.starts_with(&profiles) && path.is_dir());
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

fn filename_hash(path: &Path) -> Option<&str> {
    let stem = path.file_stem()?.to_str()?;
    let (hash, index) = stem
        .split_once('_')
        .map_or((stem, None), |(hash, index)| (hash, Some(index)));
    (valid_hash(hash)
        && index.is_none_or(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit())))
    .then_some(hash)
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn database_error(error: rusqlite::Error) -> String {
    format!("Could not read the Endless Dream song database. ({error})")
}

pub fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

pub fn confined_file(root: &Path, relative: &Path) -> Option<PathBuf> {
    let path = local_path(root, relative)?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

fn local_path(root: &Path, path: &Path) -> Option<PathBuf> {
    if path.is_absolute() {
        return path.canonicalize().ok();
    }
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let path = root.join(path).canonicalize().ok()?;
    path.starts_with(root).then_some(path)
}

pub fn read_limited(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a regular file within the size limit",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds size limit",
        ));
    }
    Ok(bytes)
}
