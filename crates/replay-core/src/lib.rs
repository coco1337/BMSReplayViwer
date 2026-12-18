//! Byte-oriented analysis of verified BMS/BRD pairs.

mod bms;
mod brd;
mod matching;

pub use bms::{AudioCue, Chart, ChartAudio, Note, parse_bms};
pub use brd::{InputEvent, LaneShuffle, Replay, ReplayMetadata, inspect_brd, parse_brd};
pub use matching::{
    Alignment, Analysis, AnalysisOptions, LaneStats, Pair, PreparedReplay, Press, ReleaseMatch,
    TimingStats,
};

use sha2::{Digest, Sha256};
use thiserror::Error;

const LANE_COUNT: usize = 8;
const MAX_TIME_US: i64 = 24 * 60 * 60 * 1_000_000;
const MAX_CHART_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0} exceeds the supported size or processing limit")]
    Limit(&'static str),
    #[error("invalid BMS on line {line}: {reason}")]
    Chart { line: usize, reason: String },
    #[error("unsupported BMS feature on line {line}: {feature}")]
    UnsupportedChart { line: usize, feature: String },
    #[error("invalid BRD: {0}")]
    Replay(&'static str),
    #[error("invalid BRD JSON: {0}")]
    ReplayJson(#[from] serde_json::Error),
    #[error("invalid BRD keyinput Base64: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("invalid {stream} gzip stream: {source}")]
    Gzip {
        stream: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("unsupported BRD random option: {0}")]
    UnsupportedRandom(i64),
    #[error("unsupported BRD key number: {0}")]
    UnsupportedKey(i8),
    #[error("chart SHA-256 mismatch (expected {expected}, got {actual})")]
    HashMismatch { expected: String, actual: String },
    #[error("invalid analysis options: {0}")]
    Options(&'static str),
}

/// Verify the hash of the original chart bytes before parsing and matching.
pub fn analyze(
    chart_bytes: &[u8],
    replay_bytes: &[u8],
    options: AnalysisOptions,
) -> Result<Analysis, Error> {
    options.validate()?;
    let prepared = prepare(chart_bytes, replay_bytes)?;
    let alignment = prepared.align(options)?;
    Ok(prepared.into_analysis(alignment))
}

/// Verify and parse a file pair once before trying different alignment settings.
pub fn prepare(chart_bytes: &[u8], replay_bytes: &[u8]) -> Result<PreparedReplay, Error> {
    if chart_bytes.len() > MAX_CHART_BYTES {
        return Err(Error::Limit("BMS bytes"));
    }
    let replay = parse_brd(replay_bytes)?;
    let actual = format!("{:x}", Sha256::digest(chart_bytes));
    if !actual.eq_ignore_ascii_case(&replay.metadata.sha256) {
        return Err(Error::HashMismatch {
            expected: replay.metadata.sha256,
            actual,
        });
    }
    let chart = parse_bms(chart_bytes, replay.lane_shuffle)?;
    Ok(PreparedReplay::new(chart, replay))
}
