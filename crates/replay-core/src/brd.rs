use std::{collections::BTreeMap, io::Read};

use base64::{
    Engine,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};
use flate2::bufread::GzDecoder;
use serde::{Deserialize, Serialize};

use crate::{Error, LANE_COUNT, MAX_TIME_US};

const MAX_REPLAY_BYTES: usize = 8 * 1024 * 1024;
const MAX_EVENTS: usize = 250_000;
const RECORD_BYTES: usize = 9;

/// Validated mapping from original chart lane to replay lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneShuffle([u8; LANE_COUNT]);

impl LaneShuffle {
    pub const IDENTITY: Self = Self([0, 1, 2, 3, 4, 5, 6, 7]);

    /// Invert the replay's single destination-to-source permutation.
    pub fn from_destination_to_source(pattern: &[u8]) -> Result<Self, Error> {
        let invalid = || Error::Replay("laneShufflePattern must be a permutation of 0..7");
        if pattern.len() != LANE_COUNT {
            return Err(invalid());
        }
        let mut inverse = [u8::MAX; LANE_COUNT];
        for (destination, &source) in pattern.iter().enumerate() {
            let slot = inverse.get_mut(usize::from(source)).ok_or_else(invalid)?;
            if *slot != u8::MAX {
                return Err(invalid());
            }
            *slot = destination as u8;
        }
        Ok(Self(inverse))
    }

    pub(crate) fn destination(self, source: usize) -> u8 {
        self.0[source]
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReplayMetadata {
    pub sha256: String,
    pub player: Option<String>,
    #[serde(rename = "randomoption", default)]
    pub random_option: i64,
    #[serde(rename = "randomoptionseed")]
    pub random_seed: Option<i64>,
    #[serde(rename = "laneShufflePattern")]
    pub lane_shuffle_pattern: Option<Vec<Vec<u8>>>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct ReplayFile {
    keyinput: String,
    #[serde(flatten)]
    metadata: ReplayMetadata,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct InputEvent {
    pub time_us: i64,
    /// Signed BRD key. Positive is a press and negative is a release.
    pub key: i8,
}

#[derive(Debug)]
pub struct Replay {
    pub metadata: ReplayMetadata,
    pub lane_shuffle: LaneShuffle,
    pub events: Vec<InputEvent>,
}

/// Decode one BRD, or the equivalent uncompressed JSON accepted by the prototype.
pub fn parse_brd(bytes: &[u8]) -> Result<Replay, Error> {
    let ReplayFile { keyinput, metadata } = read_replay_file(bytes)?;
    let lane_shuffle = validate_metadata(&metadata)?;

    let engine = if keyinput.ends_with('=') {
        &URL_SAFE
    } else {
        &URL_SAFE_NO_PAD
    };
    let compressed = engine.decode(keyinput)?;
    let raw = gunzip(&compressed, MAX_EVENTS * RECORD_BYTES, "keyinput")?;
    let records = raw.chunks_exact(RECORD_BYTES);
    if !records.remainder().is_empty() {
        return Err(Error::Replay(
            "keyinput record length is not a multiple of 9",
        ));
    }
    let mut events = Vec::with_capacity(records.len());
    let mut previous = -MAX_TIME_US;
    for record in records {
        let key = i8::from_le_bytes([record[0]]);
        if !(1..=8).contains(&key.unsigned_abs()) {
            return Err(Error::UnsupportedKey(key));
        }
        let mut timestamp = [0; 8];
        timestamp.copy_from_slice(&record[1..]);
        let time_us = i64::from_le_bytes(timestamp);
        if !(-MAX_TIME_US..=MAX_TIME_US).contains(&time_us) || time_us < previous {
            return Err(Error::Replay(
                "keyinput timestamps are out of range or out of order",
            ));
        }
        if events
            .first()
            .is_some_and(|first: &InputEvent| time_us - first.time_us > MAX_TIME_US)
        {
            return Err(Error::Limit("replay duration"));
        }
        events.push(InputEvent { time_us, key });
        previous = time_us;
    }
    Ok(Replay {
        metadata,
        lane_shuffle,
        events,
    })
}

/// Read validated BRD metadata without inflating the inner keyinput stream.
pub fn inspect_brd(bytes: &[u8]) -> Result<ReplayMetadata, Error> {
    let file = read_replay_file(bytes)?;
    validate_metadata(&file.metadata)?;
    Ok(file.metadata)
}

fn read_replay_file(bytes: &[u8]) -> Result<ReplayFile, Error> {
    if bytes.len() > MAX_REPLAY_BYTES {
        return Err(Error::Limit("BRD bytes"));
    }
    let json;
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        json = gunzip(bytes, MAX_REPLAY_BYTES, "BRD")?;
        &json
    } else {
        bytes
    };
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
    )?)
}

fn validate_metadata(metadata: &ReplayMetadata) -> Result<LaneShuffle, Error> {
    if metadata.sha256.len() != 64 || !metadata.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Replay("expected a 64-digit SHA-256 hash"));
    }
    if !(0..=2).contains(&metadata.random_option) {
        return Err(Error::UnsupportedRandom(metadata.random_option));
    }
    let lane_shuffle = match metadata.lane_shuffle_pattern.as_deref() {
        Some([pattern]) => LaneShuffle::from_destination_to_source(pattern)?,
        None | Some([]) if metadata.random_option == 0 => LaneShuffle::IDENTITY,
        None | Some([]) => return Err(Error::Replay("missing laneShufflePattern")),
        Some(_) => return Err(Error::Replay("expected exactly one 7KEY lane permutation")),
    };

    Ok(lane_shuffle)
}

fn gunzip(bytes: &[u8], limit: usize, stream: &'static str) -> Result<Vec<u8>, Error> {
    let mut decoder = GzDecoder::new(bytes);
    let mut result = Vec::new();
    decoder
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut result)
        .map_err(|source| Error::Gzip { stream, source })?;
    if result.len() > limit {
        return Err(Error::Limit(stream));
    }
    if !decoder.get_ref().is_empty() {
        return Err(Error::Replay("unexpected bytes after gzip member"));
    }
    Ok(result)
}
