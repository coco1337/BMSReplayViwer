use std::{fs, path::Path};

use replay_core::{LaneShuffle, parse_bms};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

use crate::{SAMPLE_CHART, SAMPLE_REPLAY, audio::resolve_audio, catalog::Catalog};

#[test]
fn reads_game_db_and_verifies_replay_contents_and_chart_candidates() {
    let directory = tempdir().unwrap();
    let root = directory.path();
    let replays = root.join("player/tester/replay");
    fs::create_dir_all(&replays).unwrap();
    fs::write(root.join("config_sys.json"), br#"{"playername":"tester"}"#).unwrap();
    let db_path = root.join("songdata.db");
    let db = Connection::open(&db_path).unwrap();
    db.execute_batch("CREATE TABLE song (sha256 TEXT, title TEXT, subtitle TEXT, artist TEXT, path TEXT PRIMARY KEY, level INTEGER, difficulty INTEGER, mode INTEGER);").unwrap();
    let hash = format!("{:x}", Sha256::digest(SAMPLE_CHART));
    let chart = root.join("actual.bms");
    fs::write(&chart, SAMPLE_CHART).unwrap();
    db.execute(
        "INSERT INTO song VALUES (?1,'곡', 'Hyper','아티스트','missing.bms',9,3,7)",
        [&hash.to_uppercase()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO song VALUES (?1,'곡','Another','아티스트',?2,12,4,7)",
        params![hash, chart.to_str().unwrap()],
    )
    .unwrap();
    fs::write(root.join("nohash.bms"), SAMPLE_CHART).unwrap();
    db.execute(
        "INSERT INTO song VALUES (NULL,'곡','Normal','아티스트','nohash.bms',6,2,7)",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO song VALUES (?1,'DP','','아티스트','dp.bms',12,4,14)",
        [&hash],
    )
    .unwrap();
    drop(db);
    let original_db = fs::read(&db_path).unwrap();

    for name in [
        format!("{hash}.brd"),
        format!("{hash}_2.BRD"),
        "보관 replay.brd".into(),
    ] {
        fs::write(replays.join(name), SAMPLE_REPLAY).unwrap();
    }
    fs::write(replays.join(format!("{hash}_3.brd")), b"invalid replay").unwrap();
    let mut changed_chart = SAMPLE_CHART.to_vec();
    changed_chart.extend_from_slice(b"\n#TITLE Other\n");
    let other_sha = format!("{:x}", Sha256::digest(&changed_chart));
    fs::write(root.join("other.bms"), changed_chart).unwrap();
    fs::write(replays.join(format!("{other_sha}.brd")), SAMPLE_REPLAY).unwrap();

    let catalog = Catalog::connect(root, None).unwrap();
    assert_eq!(
        catalog.replay_dir.as_deref(),
        Some(replays.canonicalize().unwrap().as_path())
    );
    assert_eq!(catalog.songs("아티스트").unwrap().len(), 1);
    assert!(catalog.songs("' OR 1=1 --").unwrap().is_empty());
    let charts = catalog.charts("곡", "아티스트").unwrap();
    assert_eq!(charts.len(), 3);
    assert_eq!(catalog.open_chart(charts[0].id).unwrap().sha256, hash);
    let duplicate = catalog.open_chart(charts[1].id).unwrap();
    assert_eq!(duplicate.path, chart.canonicalize().unwrap());
    let found = catalog.replays(duplicate.sha256).unwrap();
    assert_eq!(found.replays.len(), 3);
    assert_eq!(found.skipped, 1);
    assert!(catalog.replays(other_sha).unwrap().replays.is_empty());
    assert!(catalog.replay_path("../escape.brd").is_err());
    assert_eq!(fs::read(&db_path).unwrap(), original_db);
}

#[test]
fn resolves_audio_only_in_the_verified_chart_folder() {
    let directory = tempdir().unwrap();
    let folder = directory.path().join("chart");
    fs::create_dir_all(folder.join("audio")).unwrap();
    fs::write(folder.join("audio/song.ogg"), [1]).unwrap();
    fs::write(folder.join("key.wav"), [2]).unwrap();
    fs::write(directory.path().join("outside.wav"), [3]).unwrap();
    let chart = parse_bms(b"#BPM 120\n#WAV01 audio\\song.wav\n#WAV02 key.wav\n#WAV03 ../outside.wav\n#00001:01\n#00001:03\n#00018:0002\n", LaneShuffle::IDENTITY).unwrap();
    let folder = folder.canonicalize().unwrap();
    let (manifest, assets) = resolve_audio(&chart.audio, &folder);
    assert_eq!(manifest.samples, [1, 2]);
    assert_eq!(manifest.unavailable, 1);
    assert!(assets[&1].ends_with(Path::new("audio/song.ogg")));
    assert!(manifest.cues[0].background);
    assert_eq!(manifest.cues[0].time_us, 0);
    assert!(!manifest.cues[1].background);
    assert_eq!(manifest.cues[1].time_us, 1_000_000);
}
