use std::{cmp::Ordering, collections::BTreeMap};

use encoding_rs::SHIFT_JIS;
use serde::Serialize;

use crate::{Error, LANE_COUNT, LaneShuffle, MAX_CHART_BYTES, MAX_TIME_US};

const LANE_DIGITS: &[u8; LANE_COUNT] = b"12345896";
const MAX_OBJECT_SLOTS: usize = 500_000;
const MICROS_PER_MINUTE: f64 = 60_000_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Note {
    pub time_us: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_time_us: Option<i64>,
    /// Destination lane in 0..=7, with scratch last.
    pub lane: u8,
}

#[derive(Debug, Serialize)]
pub struct Chart {
    pub title: String,
    pub artist: String,
    pub initial_bpm: f64,
    pub notes: Vec<Note>,
    /// Measure starts, including the boundary after the final measure.
    pub measure_times_us: Vec<i64>,
    #[serde(skip)]
    pub audio: ChartAudio,
}

#[derive(Debug, Default, Serialize)]
pub struct ChartAudio {
    pub files: BTreeMap<u16, String>,
    pub cues: Vec<AudioCue>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct AudioCue {
    pub time_us: i64,
    pub sample: u16,
    pub background: bool,
}

#[derive(Clone, Copy)]
enum Channel {
    Note { lane: u8, dedicated_ln: bool },
    Background,
    HexBpm,
    Bpm,
    Stop,
}

struct Record<'a> {
    measure: usize,
    line: usize,
    channel: Channel,
    objects: &'a [u8],
}

#[derive(Default)]
struct Point {
    notes: [NoteObject; LANE_COUNT],
    background: Vec<u16>,
    bpm: Option<f64>,
    stop: Option<f64>,
}

#[derive(Clone, Copy, Default)]
struct NoteObject {
    sample: u16,
    line: u32,
    dedicated_ln: bool,
}

#[derive(Clone, Copy)]
struct LongStart {
    note_index: usize,
    object: NoteObject,
}

// Compare subdivisions as exact fractions so e.g. 1/3 and 2/6 share a point.
#[derive(Clone, Copy, Eq)]
struct Fraction {
    numerator: u32,
    denominator: u32,
}

impl Fraction {
    const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };
    const ONE: Self = Self {
        numerator: 1,
        denominator: 1,
    };

    fn difference(self, previous: Self) -> f64 {
        let numerator = i64::from(self.numerator) * i64::from(previous.denominator)
            - i64::from(previous.numerator) * i64::from(self.denominator);
        numerator as f64 / (f64::from(self.denominator) * f64::from(previous.denominator))
    }
}

impl Ord for Fraction {
    fn cmp(&self, other: &Self) -> Ordering {
        (u64::from(self.numerator) * u64::from(other.denominator))
            .cmp(&(u64::from(other.numerator) * u64::from(self.denominator)))
    }
}

impl PartialOrd for Fraction {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Fraction {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

/// Parse a supported 7KEY BMS given a validated lane permutation.
pub fn parse_bms(bytes: &[u8], shuffle: LaneShuffle) -> Result<Chart, Error> {
    if bytes.len() > MAX_CHART_BYTES {
        return Err(Error::Limit("BMS bytes"));
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let decoded;
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            decoded = SHIFT_JIS
                .decode_without_bom_handling_and_without_replacement(bytes)
                .ok_or_else(|| invalid(1, "invalid UTF-8 or Shift-JIS encoding"))?;
            &decoded
        }
    };

    let mut chart = Chart {
        title: "Unknown".into(),
        artist: String::new(),
        initial_bpm: 0.0,
        notes: Vec::new(),
        measure_times_us: Vec::new(),
        audio: ChartAudio::default(),
    };
    let mut bpms = BTreeMap::new();
    let mut stops = BTreeMap::new();
    let mut records = Vec::new();
    let mut lengths = [1.0; 1000];
    let mut last_measure = 0;
    let mut object_slots = 0;
    let mut has_7key_channel = false;
    let mut lnobj = None;

    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let Some(body) = line.trim().strip_prefix('#') else {
            continue;
        };
        if body
            .as_bytes()
            .get(..3)
            .is_some_and(|prefix| prefix.iter().all(u8::is_ascii_digit))
        {
            let (address, data) = body
                .split_once(':')
                .filter(|(address, _)| {
                    address.len() == 5 && address.bytes().all(|b| b.is_ascii_alphanumeric())
                })
                .ok_or_else(|| invalid(line_number, "expected a #mmmcc:data record"))?;
            let measure = address[..3]
                .parse::<usize>()
                .map_err(|_| invalid(line_number, "invalid measure number"))?;
            let channel = address[3..].to_ascii_uppercase();
            last_measure = last_measure.max(measure);
            if channel == "02" {
                lengths[measure] = number(data, false, line_number)?;
                continue;
            }
            if matches!(
                channel.as_bytes(),
                [b'2' | b'4' | b'6' | b'D' | b'E', b'1'..=b'9'] | b"17" | b"57"
            ) {
                return Err(unsupported(line_number, format!("channel {channel}")));
            }
            let kind = match channel.as_str() {
                "01" => Channel::Background,
                "03" => Channel::HexBpm,
                "08" => Channel::Bpm,
                "09" => Channel::Stop,
                _ => match channel.as_bytes() {
                    [side @ (b'1' | b'5'), digit] => {
                        let Some(lane) = LANE_DIGITS.iter().position(|known| known == digit) else {
                            continue;
                        };
                        has_7key_channel |= matches!(digit, b'8' | b'9');
                        Channel::Note {
                            lane: shuffle.destination(lane),
                            dedicated_ln: *side == b'5',
                        }
                    }
                    _ => continue,
                },
            };
            let objects = data
                .split_ascii_whitespace()
                .next()
                .unwrap_or("")
                .as_bytes();
            if objects.is_empty()
                || objects.len() % 2 != 0
                || !objects.iter().all(u8::is_ascii_alphanumeric)
            {
                return Err(invalid(
                    line_number,
                    "expected pairs of alphanumeric object digits",
                ));
            }
            object_slots += objects.len() / 2;
            if object_slots > MAX_OBJECT_SLOTS {
                return Err(Error::Limit("BMS object slots"));
            }
            records.push(Record {
                measure,
                line: line_number,
                channel: kind,
                objects,
            });
            continue;
        }

        let (name, value) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
        let name = name.to_ascii_uppercase();
        let value = value.trim();
        match name.as_str() {
            "RANDOM" | "SETRANDOM" | "IF" | "ELSEIF" | "ELSE" | "ENDIF" | "ENDRANDOM"
            | "SWITCH" | "CASE" | "DEF" | "ENDSW" => {
                return Err(unsupported(line_number, name));
            }
            "LNOBJ" => {
                if value.len() != 2 || value == "00" {
                    return Err(invalid(line_number, "expected a nonzero two-digit LNOBJ"));
                }
                let id = object_id(value.as_bytes(), 36, line_number)?;
                if lnobj.is_some_and(|previous| previous != id) {
                    return Err(unsupported(line_number, "multiple LNOBJ values"));
                }
                lnobj = Some(id);
            }
            "LNTYPE" if value != "1" => {
                return Err(unsupported(line_number, format!("LNTYPE {value}")));
            }
            "LNMODE" if !matches!(value, "0" | "1" | "2" | "3") => {
                return Err(unsupported(line_number, format!("LNMODE {value}")));
            }
            "BASE" if value.split_ascii_whitespace().next() != Some("36") => {
                return Err(unsupported(line_number, "non-base-36 objects"));
            }
            "PLAYER" if value.split_ascii_whitespace().next() != Some("1") => {
                return Err(unsupported(line_number, "non-single-player chart"));
            }
            "TITLE" if !value.is_empty() => chart.title = value.into(),
            "ARTIST" => chart.artist = value.into(),
            "BPM" => chart.initial_bpm = number(value, false, line_number)?,
            _ => {
                if let Some(id) = name.strip_prefix("WAV").filter(|id| id.len() == 2) {
                    if !value.is_empty() {
                        chart
                            .audio
                            .files
                            .insert(object_id(id.as_bytes(), 36, line_number)?, value.into());
                    }
                } else if let Some(id) = name.strip_prefix("BPM").filter(|id| id.len() == 2) {
                    bpms.insert(
                        object_id(id.as_bytes(), 36, line_number)?,
                        number(value, false, line_number)?,
                    );
                } else if let Some(id) = name.strip_prefix("STOP").filter(|id| id.len() == 2) {
                    stops.insert(
                        object_id(id.as_bytes(), 36, line_number)?,
                        number(value, true, line_number)?,
                    );
                }
            }
        }
    }
    if chart.initial_bpm == 0.0 {
        return Err(invalid(1, "missing initial BPM"));
    }
    if !has_7key_channel {
        return Err(unsupported(
            1,
            "7KEY cannot be identified without channel 18, 19, 58 or 59",
        ));
    }

    let mut grid = BTreeMap::<_, Point>::new();
    for measure in 0..=last_measure + 1 {
        grid.entry((measure, Fraction::ZERO)).or_default();
    }
    for record in records {
        let denominator = (record.objects.len() / 2) as u32;
        for (index, object) in record.objects.chunks_exact(2).enumerate() {
            if object == b"00" {
                continue;
            }
            let fraction = Fraction {
                numerator: index as u32,
                denominator,
            };
            let point = grid.entry((record.measure, fraction)).or_default();
            match record.channel {
                Channel::Note { lane, dedicated_ln } => {
                    let slot = &mut point.notes[usize::from(lane)];
                    let sample = object_id(object, 36, record.line)?;
                    if slot.sample != 0
                        && (slot.dedicated_ln != dedicated_ln
                            || (dedicated_ln && slot.sample != sample))
                    {
                        return Err(invalid(
                            record.line,
                            "conflicting note objects on the same lane and beat",
                        ));
                    }
                    // The chart byte limit also bounds the number of lines.
                    *slot = NoteObject {
                        sample,
                        line: record.line as u32,
                        dedicated_ln,
                    };
                }
                Channel::Background => point.background.push(object_id(object, 36, record.line)?),
                Channel::HexBpm => point.bpm = Some(f64::from(object_id(object, 16, record.line)?)),
                Channel::Bpm => point.bpm = Some(lookup(&bpms, object, record.line, "BPM")?),
                Channel::Stop => point.stop = Some(lookup(&stops, object, record.line, "STOP")?),
            }
        }
    }

    let mut bpm = chart.initial_bpm;
    let mut previous = (0, Fraction::ZERO);
    let mut time_us = 0.0;
    let mut long_starts: [Option<LongStart>; LANE_COUNT] = [None; LANE_COUNT];
    let mut previous_taps = [None; LANE_COUNT];
    for ((measure, fraction), point) in grid {
        let (previous_measure, previous_fraction) = previous;
        let delta = if measure == previous_measure {
            fraction
        } else {
            Fraction::ONE
        };
        let beats = delta.difference(previous_fraction) * 4.0 * lengths[previous_measure];
        time_us += beats * MICROS_PER_MINUTE / bpm;
        if !time_us.is_finite() || time_us > MAX_TIME_US as f64 {
            return Err(Error::Limit("chart duration"));
        }
        let timestamp = time_us.round() as i64;
        if fraction == Fraction::ZERO {
            chart.measure_times_us.push(timestamp);
        }
        for sample in point.background {
            chart.audio.cues.push(AudioCue {
                time_us: timestamp,
                sample,
                background: true,
            });
        }
        for (lane, object) in point.notes.into_iter().enumerate() {
            if object.sample == 0 {
                continue;
            }
            let line = object.line as usize;
            let open = &mut long_starts[lane];
            let previous_tap = &mut previous_taps[lane];
            if object.dedicated_ln {
                *previous_tap = None;
                if let Some(start) = open.take() {
                    finish_long_note(&mut chart.notes[start.note_index], timestamp, line)?;
                    if object.sample != start.object.sample {
                        chart.audio.cues.push(AudioCue {
                            time_us: timestamp,
                            sample: object.sample,
                            background: false,
                        });
                    }
                    continue;
                }
                *open = Some(LongStart {
                    note_index: chart.notes.len(),
                    object,
                });
            } else if lnobj == Some(object.sample) {
                let start = open
                    .take()
                    .map(|start| start.note_index)
                    .or_else(|| previous_tap.take())
                    .ok_or_else(|| invalid(line, "LNOBJ end has no preceding note on this lane"))?;
                finish_long_note(&mut chart.notes[start], timestamp, line)?;
                continue;
            } else if open.is_some() {
                // The upstream decoder demotes taps inside a dedicated long note to BGM.
                chart.audio.cues.push(AudioCue {
                    time_us: timestamp,
                    sample: object.sample,
                    background: true,
                });
                continue;
            } else {
                *previous_tap = Some(chart.notes.len());
            }
            chart.notes.push(Note {
                time_us: timestamp,
                end_time_us: None,
                lane: lane as u8,
            });
            chart.audio.cues.push(AudioCue {
                time_us: timestamp,
                sample: object.sample,
                background: false,
            });
        }
        bpm = point.bpm.unwrap_or(bpm);
        time_us += point.stop.unwrap_or_default() / 48.0 * MICROS_PER_MINUTE / bpm;
        previous = (measure, fraction);
    }
    if let Some(start) = long_starts
        .into_iter()
        .flatten()
        .min_by_key(|start| start.object.line)
    {
        return Err(invalid(
            start.object.line as usize,
            "long note start has no end on this lane",
        ));
    }
    if chart.notes.is_empty() {
        return Err(invalid(1, "no playable notes"));
    }
    chart.notes.sort_by_key(|note| (note.time_us, note.lane));
    Ok(chart)
}

fn finish_long_note(note: &mut Note, timestamp: i64, line: usize) -> Result<(), Error> {
    if timestamp <= note.time_us {
        return Err(invalid(line, "long note end must be after its start"));
    }
    note.end_time_us = Some(timestamp);
    Ok(())
}

fn number(text: &str, zero_allowed: bool, line: usize) -> Result<f64, Error> {
    text.split_ascii_whitespace()
        .next()
        .and_then(|word| word.parse::<f64>().ok())
        .filter(|&value| value.is_finite() && (value > 0.0 || (zero_allowed && value == 0.0)))
        .ok_or_else(|| invalid(line, "invalid numeric value"))
}

fn object_id(bytes: &[u8], radix: u32, line: usize) -> Result<u16, Error> {
    let digits = std::str::from_utf8(bytes)
        .ok()
        .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    digits
        .and_then(|digits| u16::from_str_radix(digits, radix).ok())
        .ok_or_else(|| invalid(line, "invalid object digits"))
}

fn lookup(
    table: &BTreeMap<u16, f64>,
    object: &[u8],
    line: usize,
    kind: &str,
) -> Result<f64, Error> {
    table
        .get(&object_id(object, 36, line)?)
        .copied()
        .ok_or_else(|| invalid(line, format!("undefined {kind} object")))
}

fn invalid(line: usize, reason: impl Into<String>) -> Error {
    Error::Chart {
        line,
        reason: reason.into(),
    }
}

fn unsupported(line: usize, feature: impl Into<String>) -> Error {
    Error::UnsupportedChart {
        line,
        feature: feature.into(),
    }
}
