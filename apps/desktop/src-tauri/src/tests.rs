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

#[test]
fn reads_committed_wal_without_changing_game_files_or_needing_a_source_shm() {
    let directory = tempdir().unwrap();
    let root = directory.path().join("Endless Dream #1 게임");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("chart.bms"), SAMPLE_CHART).unwrap();
    let source = directory.path().join("writer.db");
    let writer = Connection::open(&source).unwrap();
    writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE song (sha256 TEXT, title TEXT, subtitle TEXT, artist TEXT, path TEXT PRIMARY KEY, level INTEGER, difficulty INTEGER, mode INTEGER); PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    writer
        .execute(
            "INSERT INTO song VALUES (?1,'WAL Only','Hyper','Synthetic','chart.bms',9,3,7)",
            [format!("{:x}", Sha256::digest(SAMPLE_CHART))],
        )
        .unwrap();

    let db_path = root.join("songdata.db");
    let wal = root.join("songdata.db-wal");
    let shm = root.join("songdata.db-shm");
    fs::copy(&source, &db_path).unwrap();
    fs::copy(directory.path().join("writer.db-wal"), &wal).unwrap();
    let original = (fs::read(&db_path).unwrap(), fs::read(&wal).unwrap());

    let catalog = Catalog::connect(&root, None).unwrap();
    assert_eq!(catalog.songs("WAL Only").unwrap().len(), 1);
    let chart = catalog.charts("WAL Only", "Synthetic").unwrap();
    assert_eq!(catalog.open_chart(chart[0].id).unwrap().bytes, SAMPLE_CHART);
    drop(catalog);
    assert!(
        !shm.exists(),
        "the viewer must not create a wal-index in the game folder"
    );

    // Block the source wal-index path. A normal read-only SQLite open cannot
    // prepare this database, but the app can rebuild the index in its own temp folder.
    fs::create_dir(&shm).unwrap();
    let original_connection =
        Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY);
    assert!(original_connection.and_then(|db| db.query_row("SELECT title FROM song", [], |row| row.get::<_, String>(0))).is_err());
    let catalog = Catalog::connect(&root, None).unwrap();
    assert_eq!(catalog.songs("").unwrap()[0].title, "WAL Only");
    drop(catalog);
    assert_eq!(fs::read(&db_path).unwrap(), original.0);
    assert_eq!(fs::read(&wal).unwrap(), original.1);
    assert!(shm.is_dir() && fs::read_dir(&shm).unwrap().next().is_none());
    assert!(!root.join("songdata.db-journal").exists());
}

#[test]
fn recovers_a_hot_single_database_journal_only_in_the_temporary_copy() {
    let directory = tempdir().unwrap();
    let root = directory.path().join("beatoraja 복구 테스트");
    fs::create_dir(&root).unwrap();
    let source = directory.path().join("writer.db");
    let writer = Connection::open(&source).unwrap();
    writer.execute_batch("
        PRAGMA journal_mode=DELETE;
        PRAGMA synchronous=FULL;
        PRAGMA cache_size=4;
        PRAGMA cache_spill=ON;
        CREATE TABLE song (sha256 TEXT, title TEXT, subtitle TEXT, artist TEXT, path TEXT PRIMARY KEY, level INTEGER, difficulty INTEGER, mode INTEGER);
        INSERT INTO song VALUES (NULL,'Committed song','','Synthetic','song.bms',6,2,7);
        CREATE TABLE padding (body BLOB);
        WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<40)
            INSERT INTO padding SELECT zeroblob(8192) FROM seq;
        BEGIN IMMEDIATE;
        UPDATE song SET title='Uncommitted change';
        UPDATE padding SET body=randomblob(8192);
    ").unwrap();

    // Freeze a test copy while the writer's dirty pages have spilled to disk.
    let db = root.join("songdata.db");
    let journal = root.join("songdata.db-journal");
    fs::copy(&source, &db).unwrap();
    fs::copy(directory.path().join("writer.db-journal"), &journal).unwrap();
    let original = (fs::read(&db).unwrap(), fs::read(&journal).unwrap());
    let old = Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let error = old
        .query_row("SELECT title FROM song", [], |row| row.get::<_, String>(0))
        .unwrap_err();
    assert_eq!(
        error.sqlite_error().unwrap().extended_code,
        776,
        "old method should hit SQLITE_READONLY_ROLLBACK"
    );
    drop(old);

    let catalog = Catalog::connect(&root, None).unwrap();
    assert_eq!(catalog.songs("").unwrap()[0].title, "Committed song");
    assert!(catalog.songs("Uncommitted").unwrap().is_empty());
    drop(catalog);
    assert_eq!(fs::read(&db).unwrap(), original.0);
    assert_eq!(fs::read(&journal).unwrap(), original.1);
    assert!(!root.join("songdata.db-wal").exists());
    assert!(!root.join("songdata.db-shm").exists());
    writer.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn ignores_a_cold_zeroed_journal() {
    let directory = tempdir().unwrap();
    let root = directory.path();
    let db = root.join("songdata.db");
    let journal = root.join("songdata.db-journal");
    let writer = Connection::open(&db).unwrap();
    writer.execute_batch("
        PRAGMA journal_mode=PERSIST;
        CREATE TABLE song (sha256 TEXT, title TEXT, subtitle TEXT, artist TEXT, path TEXT PRIMARY KEY, level INTEGER, difficulty INTEGER, mode INTEGER);
        INSERT INTO song VALUES (NULL,'Cold catalog','','','song.bms',6,2,7);
    ").unwrap();
    drop(writer);
    let before = fs::read(&journal).unwrap();
    assert!(before.len() >= 8);
    assert_eq!(before[..8], [0; 8]);
    assert_eq!(
        Catalog::connect(root, None).unwrap().songs("").unwrap()[0].title,
        "Cold catalog"
    );
    assert_eq!(fs::read(journal).unwrap(), before);
}

#[test]
fn rejects_malformed_or_external_rollback_journals_without_writing() {
    let directory = tempdir().unwrap();
    let root = directory.path();
    let db = root.join("songdata.db");
    let journal = root.join("songdata.db-journal");
    let original = Connection::open(&db).unwrap();
    original
        .execute_batch("CREATE TABLE song(title TEXT);")
        .unwrap();
    drop(original);
    let magic = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
    let before = fs::read(&db).unwrap();
    let mut external = vec![0; 1024];
    external[..8].copy_from_slice(&magic);
    let end = external.len();
    external[end - 8..].copy_from_slice(&magic);
    for (data, message) in [
        (&magic[..], "header is not valid"),
        (&external[..], "multi-database transaction"),
    ] {
        fs::write(&journal, data).unwrap();
        let error = Catalog::connect(root, None)
            .err()
            .expect("refuse an unsafe journal");
        assert!(error.contains(message), "{error}");
        assert_eq!(fs::read(&db).unwrap(), before);
        assert_eq!(fs::read(&journal).unwrap(), data);
    }
}

#[test]
#[ignore = "requires a local catalog path approved for a schema-only check"]
fn checks_private_recovery_of_an_existing_catalog() {
    let source =
        std::path::PathBuf::from(std::env::var_os("REPLAYVIEWER_VERIFY_DB").expect("catalog path"));
    let journal = source.with_file_name(format!(
        "{}-journal",
        source.file_name().unwrap().to_str().unwrap()
    ));
    let before = [
        Sha256::digest(fs::read(&source).unwrap()),
        Sha256::digest(fs::read(&journal).unwrap()),
    ];
    let snapshot = crate::song_database::SongDatabase::capture(&source).unwrap();
    let db =
        Connection::open_with_flags(snapshot.path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(
        db.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert_eq!(db.query_row("SELECT count(*) FROM pragma_table_info('song') WHERE name IN ('sha256','title','subtitle','artist','path','level','difficulty','mode')", [], |row| row.get::<_, i64>(0)).unwrap(), 8);
    drop(db);
    let snap_path = snapshot.path();
    drop(snapshot);
    assert!(!snap_path.exists());
    assert_eq!(
        [
            Sha256::digest(fs::read(&source).unwrap()),
            Sha256::digest(fs::read(&journal).unwrap())
        ],
        before
    );
    println!("Verified local catalog schema and source hashes only, without reading song records.");
}
