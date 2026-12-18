use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const DATABASE_NAME: &str = "songdata.db";
const JOURNAL_MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
const SNAPSHOT_LIMIT: u64 = 1024 * 1024 * 1024;
const SNAPSHOT_ATTEMPTS: usize = 3;

pub struct SongDatabase(TempDir);

#[derive(PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: SystemTime,
}

impl SongDatabase {
    pub fn capture(source: &Path) -> Result<Self, String> {
        Self::capture_files(source)
            .map_err(|error| format!("Could not read the Endless Dream song database. ({error})"))
    }

    pub fn path(&self) -> PathBuf {
        self.0.path().join(DATABASE_NAME)
    }

    fn capture_files(main: &Path) -> io::Result<Self> {
        let paths = [
            main.to_path_buf(),
            sidecar(main, "-wal"),
            sidecar(main, "-journal"),
        ];
        let names = [DATABASE_NAME, "songdata.db-wal", "songdata.db-journal"];
        let state = || -> io::Result<[Option<Stamp>; 3]> {
            Ok([stamp(&paths[0])?, stamp(&paths[1])?, stamp(&paths[2])?])
        };

        'attempt: for _ in 0..SNAPSHOT_ATTEMPTS {
            let before = state()?;
            if before[0].is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "songdata.db is missing",
                ));
            }
            let size = before
                .iter()
                .flatten()
                .try_fold(0u64, |sum, meta| sum.checked_add(meta.len));
            if size.is_none_or(|size| size > SNAPSHOT_LIMIT) {
                return Err(io::Error::other(
                    "Song database and journals exceed the 1 GiB snapshot limit.",
                ));
            }

            let snapshot = Self(
                tempfile::Builder::new()
                    .prefix("replayviewer-catalog-")
                    .tempdir()?,
            );
            let mut hashes = [None; 3];
            for i in 0..paths.len() {
                if let Some(meta) = &before[i] {
                    hashes[i] =
                        fingerprint(&paths[i], Some(&snapshot.0.path().join(names[i])), meta.len)?;
                    if hashes[i].is_none() {
                        continue 'attempt;
                    }
                }
            }
            if before != state()? {
                continue;
            }
            // Re-read each source file, then verify their joint state again before
            // letting SQLite see the copy. It never opens the original for recovery.
            for i in 0..paths.len() {
                if let Some(meta) = &before[i]
                    && fingerprint(&paths[i], None, meta.len)? != hashes[i]
                {
                    continue 'attempt;
                }
            }
            if before == state()? {
                snapshot.recover_private_rollback()?;
                return Ok(snapshot);
            }
        }
        Err(io::Error::other(
            "The song database is changing. Wait for the song scan to finish or close the game cleanly, then reconnect.",
        ))
    }

    fn recover_private_rollback(&self) -> io::Result<()> {
        let database = self.path();
        let journal = sidecar(&database, "-journal");
        let mut file = match File::open(&journal) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let len = file.metadata()?.len();
        // SQLite treats a zero header as an inactive PERSIST journal. A tiny file
        // with a nonzero or invalid header cannot be validated here.
        let mut prefix = [0; 8];
        let n = file.read(&mut prefix)?;
        if prefix[..n].iter().all(|&b| b == 0) {
            return Ok(());
        }
        if n != prefix.len() || len <= 512 || prefix != JOURNAL_MAGIC {
            return Err(recovery_error("The rollback journal header is not valid."));
        }
        if sidecar(&database, "-wal").exists() {
            return Err(recovery_error(
                "Both WAL and rollback journals are present.",
            ));
        }
        let mut footer = [0; 8];
        file.seek(SeekFrom::End(-8))?;
        file.read_exact(&mut footer)?;
        if footer == JOURNAL_MAGIC {
            // The footer can name an absolute super-journal. Never let the
            // temporary recovery follow paths back into the game or elsewhere.
            return Err(recovery_error(
                "The rollback journal refers to a multi-database transaction.",
            ));
        }
        drop(file); // Windows SQLite must be able to remove this private file.

        let conn = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| recovery_error("Could not open the temporary database for recovery."))?;
        conn.execute_batch("PRAGMA trusted_schema=OFF;")
            .map_err(|_| {
                recovery_error("Could not configure recovery on the temporary database.")
            })?;
        let integrity: String = conn
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .map_err(|_| recovery_error("SQLite could not recover the temporary database."))?;
        drop(conn);
        if integrity != "ok" || journal.exists() {
            return Err(recovery_error(
                "The recovered copy did not pass validation.",
            ));
        }
        Ok(())
    }
}

fn recovery_error(detail: &str) -> io::Error {
    io::Error::other(format!(
        "{detail} Reopen and close the game cleanly before reconnecting. The game files were not changed."
    ))
}

fn sidecar(file: &Path, suffix: &str) -> PathBuf {
    let mut path = file.as_os_str().to_os_string();
    path.push(suffix);
    PathBuf::from(path)
}

fn stamp(path: &Path) -> io::Result<Option<Stamp>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(Stamp {
            len: meta.len(),
            modified: meta.modified()?,
        })),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Database and journal must be regular files.",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn fingerprint(
    source: &Path,
    destination: Option<&Path>,
    expected: u64,
) -> io::Result<Option<[u8; 32]>> {
    let file = match File::open(source) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut input = file.take(expected + 1);
    let mut out = destination.map(File::create).transpose()?;
    let mut sha = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0;
    loop {
        let count = input.read(&mut buf)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > expected {
            return Ok(None);
        }
        sha.update(&buf[..count]);
        if let Some(out) = &mut out {
            out.write_all(&buf[..count])?;
        }
    }
    if let Some(out) = &mut out {
        out.flush()?;
    }
    Ok((total == expected).then(|| sha.finalize().into()))
}
