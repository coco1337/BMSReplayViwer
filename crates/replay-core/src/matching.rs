use serde::Serialize;

use crate::{Chart, Error, InputEvent, LANE_COUNT, MAX_TIME_US, Replay, ReplayMetadata};

const MAX_ALIGNMENT_CELLS: usize = 32_000_000;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct AnalysisOptions {
    pub tolerance_ms: f64,
    /// Added to the replay timestamp for matching. Raw event times are preserved.
    pub offset_ms: f64,
}

impl Default for AnalysisOptions {
    fn default() -> Self {
        Self {
            tolerance_ms: 100.0,
            offset_ms: 0.0,
        }
    }
}

impl AnalysisOptions {
    pub(crate) fn validate(self) -> Result<(), Error> {
        let max_ms = MAX_TIME_US as f64 / 1000.0;
        if !(0.0..=max_ms).contains(&self.tolerance_ms) {
            return Err(Error::Options("tolerance must be between 0 and 24 hours"));
        }
        if !(-max_ms..=max_ms).contains(&self.offset_ms) {
            return Err(Error::Options("offset must be between -24 and +24 hours"));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct Press {
    pub lane: u8,
    pub event_index: usize,
    pub release_event_index: Option<usize>,
    pub hold_us: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct Pair {
    pub note_index: usize,
    pub press_index: usize,
    /// Offset-adjusted press time minus chart note time.
    pub error_ms: f64,
    /// The release belonging to this press when the chart note has an end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseMatch>,
}

#[derive(Debug, Serialize)]
pub struct ReleaseMatch {
    pub event_index: usize,
    /// Offset-adjusted release time minus chart long-note end time.
    pub error_ms: f64,
    pub within_tolerance: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct TimingStats {
    pub matched: usize,
    pub mean_ms: Option<f64>,
    /// Population standard deviation.
    pub std_dev_ms: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct LaneStats {
    pub note_count: usize,
    pub press_count: usize,
    pub timing: TimingStats,
}

#[derive(Debug, Serialize)]
pub struct Analysis {
    pub chart: Chart,
    pub replay_metadata: ReplayMetadata,
    pub options: AnalysisOptions,
    pub events: Vec<InputEvent>,
    pub presses: Vec<Press>,
    pub pairs: Vec<Pair>,
    pub lanes: [LaneStats; LANE_COUNT],
    pub timing: TimingStats,
}

#[derive(Debug, Serialize)]
pub struct Alignment {
    pub options: AnalysisOptions,
    pub pairs: Vec<Pair>,
    pub lanes: [LaneStats; LANE_COUNT],
    pub timing: TimingStats,
}

/// A verified timeline. Serialization omits settings and matching results.
#[derive(Debug, Serialize)]
pub struct PreparedReplay {
    chart: Chart,
    replay_metadata: ReplayMetadata,
    events: Vec<InputEvent>,
    presses: Vec<Press>,
}

impl PreparedReplay {
    pub fn audio(&self) -> &crate::ChartAudio {
        &self.chart.audio
    }

    pub(crate) fn new(chart: Chart, replay: Replay) -> Self {
        let presses = collect_presses(&replay.events);
        Self {
            chart,
            replay_metadata: replay.metadata,
            events: replay.events,
            presses,
        }
    }

    pub fn align(&self, options: AnalysisOptions) -> Result<Alignment, Error> {
        options.validate()?;
        match_chart(self, options)
    }

    pub(crate) fn into_analysis(self, alignment: Alignment) -> Analysis {
        Analysis {
            chart: self.chart,
            replay_metadata: self.replay_metadata,
            options: alignment.options,
            events: self.events,
            presses: self.presses,
            pairs: alignment.pairs,
            lanes: alignment.lanes,
            timing: alignment.timing,
        }
    }
}

fn match_chart(prepared: &PreparedReplay, options: AnalysisOptions) -> Result<Alignment, Error> {
    let mut notes_by_lane: [Vec<(usize, f64)>; LANE_COUNT] = Default::default();
    let mut presses_by_lane: [Vec<(usize, f64)>; LANE_COUNT] = Default::default();
    for (index, note) in prepared.chart.notes.iter().enumerate() {
        notes_by_lane[usize::from(note.lane)].push((index, note.time_us as f64 / 1000.0));
    }
    for (index, press) in prepared.presses.iter().enumerate() {
        let time_ms = prepared.events[press.event_index].time_us as f64 / 1000.0;
        presses_by_lane[usize::from(press.lane)].push((index, time_ms + options.offset_ms));
    }

    let mut remaining_cells = MAX_ALIGNMENT_CELLS;
    let mut pairs = Vec::new();
    let mut lanes = std::array::from_fn(|lane| LaneStats {
        note_count: notes_by_lane[lane].len(),
        press_count: presses_by_lane[lane].len(),
        timing: TimingStats::default(),
    });
    for (lane, (notes, presses)) in notes_by_lane.iter().zip(&presses_by_lane).enumerate() {
        let matched = if notes.is_empty() || presses.is_empty() {
            Vec::new()
        } else {
            let cells = (notes.len() + 1)
                .checked_mul(presses.len() + 1)
                .filter(|&cells| cells <= remaining_cells)
                .ok_or(Error::Limit("note/input alignment"))?;
            remaining_cells -= cells;
            align(notes, presses, options.tolerance_ms, cells)
        };
        lanes[lane].timing = stats(&matched);
        pairs.extend(matched);
    }
    pairs.sort_by_key(|pair| pair.note_index);
    for pair in &mut pairs {
        if let (Some(end), Some(event_index)) = (
            prepared.chart.notes[pair.note_index].end_time_us,
            prepared.presses[pair.press_index].release_event_index,
        ) {
            let release_ms = prepared.events[event_index].time_us as f64 / 1000.0;
            let error_ms = release_ms + options.offset_ms - end as f64 / 1000.0;
            pair.release = Some(ReleaseMatch {
                event_index,
                error_ms,
                within_tolerance: error_ms.abs() <= options.tolerance_ms,
            });
        }
    }
    let timing = stats(&pairs);
    Ok(Alignment {
        options,
        pairs,
        lanes,
        timing,
    })
}

fn collect_presses(events: &[InputEvent]) -> Vec<Press> {
    let mut presses: Vec<Press> = Vec::new();
    let mut held = [None; LANE_COUNT];
    for (index, event) in events.iter().enumerate() {
        let lane = event.key.unsigned_abs() - 1;
        let slot = &mut held[usize::from(lane)];
        if event.key > 0 {
            *slot = Some(presses.len());
            presses.push(Press {
                lane,
                event_index: index,
                release_event_index: None,
                hold_us: None,
            });
        } else if let Some(previous) = slot.take() {
            presses[previous].release_event_index = Some(index);
            presses[previous].hold_us =
                Some(event.time_us - events[presses[previous].event_index].time_us);
        }
    }
    presses
}

#[derive(Clone, Copy)]
enum Step {
    SkipNote,
    SkipPress,
    Pair,
}

// Two cost rows and one traceback byte per cell. Ties follow the prototype's
// order: pair first, then skip note, then skip press.
fn align(
    notes: &[(usize, f64)],
    presses: &[(usize, f64)],
    tolerance_ms: f64,
    cells: usize,
) -> Vec<Pair> {
    let width = presses.len() + 1;
    let gap = tolerance_ms * 0.52;
    let mut previous: Vec<f64> = (0..width).map(|j| j as f64 * gap).collect();
    let mut current = vec![0.0; width];
    let mut trace = vec![Step::SkipPress; cells];
    for (row_index, &(_, note_time)) in notes.iter().enumerate() {
        let i = row_index + 1;
        current[0] = i as f64 * gap;
        trace[i * width] = Step::SkipNote;
        for (column_index, &(_, press_time)) in presses.iter().enumerate() {
            let j = column_index + 1;
            let skip_note = previous[j] + gap;
            let skip_press = current[j - 1] + gap;
            let distance = (press_time - note_time).abs();
            let pair = previous[j - 1] + distance;
            let (cost, step) =
                if distance <= tolerance_ms && pair <= skip_note && pair <= skip_press {
                    (pair, Step::Pair)
                } else if skip_note <= skip_press {
                    (skip_note, Step::SkipNote)
                } else {
                    (skip_press, Step::SkipPress)
                };
            current[j] = cost;
            trace[i * width + j] = step;
        }
        std::mem::swap(&mut current, &mut previous);
    }
    let (mut i, mut j) = (notes.len(), presses.len());
    let mut result = Vec::new();
    while i > 0 && j > 0 {
        match trace[i * width + j] {
            Step::SkipNote => i -= 1,
            Step::SkipPress => j -= 1,
            Step::Pair => {
                i -= 1;
                j -= 1;
                result.push(Pair {
                    note_index: notes[i].0,
                    press_index: presses[j].0,
                    error_ms: presses[j].1 - notes[i].1,
                    release: None,
                });
            }
        }
    }
    result.reverse();
    result
}

fn stats(pairs: &[Pair]) -> TimingStats {
    let matched = pairs.len();
    if matched == 0 {
        return TimingStats {
            matched,
            mean_ms: None,
            std_dev_ms: None,
        };
    }
    let mean = pairs.iter().map(|pair| pair.error_ms).sum::<f64>() / matched as f64;
    let variance = pairs
        .iter()
        .map(|pair| (pair.error_ms - mean).powi(2))
        .sum::<f64>()
        / matched as f64;
    TimingStats {
        matched,
        mean_ms: Some(mean),
        std_dev_ms: Some(variance.sqrt()),
    }
}
