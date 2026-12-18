use crate::catalog::{confined_file, has_extension};
use replay_core::{AudioCue, ChartAudio};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const MAX_SAMPLE_BYTES: usize = 32 * 1024 * 1024;
const FORMATS: [&str; 3] = ["wav", "ogg", "mp3"];

#[derive(Debug, Default, Serialize)]
pub struct AudioManifest {
    pub cues: Vec<AudioCue>,
    pub samples: Vec<u16>,
    pub unavailable: usize,
}

pub fn resolve_audio(chart: &ChartAudio, folder: &Path) -> (AudioManifest, BTreeMap<u16, PathBuf>) {
    let used = chart
        .cues
        .iter()
        .map(|cue| cue.sample)
        .collect::<BTreeSet<_>>();
    let samples = used
        .iter()
        .filter_map(|id| {
            let name = chart.files.get(id)?;
            resolve_sample(folder, name).map(|path| (*id, path))
        })
        .collect::<BTreeMap<_, _>>();
    let manifest = AudioManifest {
        cues: chart
            .cues
            .iter()
            .copied()
            .filter(|cue| samples.contains_key(&cue.sample))
            .collect(),
        samples: samples.keys().copied().collect(),
        unavailable: used.len() - samples.len(),
    };
    (manifest, samples)
}

fn resolve_sample(folder: &Path, raw: &str) -> Option<PathBuf> {
    let name = raw.trim_matches('"').replace('\\', "/");
    let relative = Path::new(&name);
    if relative.is_absolute() || name.contains(':') || relative.file_name().is_none() {
        return None;
    }
    if FORMATS.iter().any(|ext| has_extension(relative, ext))
        && let Some(path) = confined_file(folder, relative)
    {
        return Some(path);
    }
    FORMATS
        .iter()
        .find_map(|extension| confined_file(folder, &relative.with_extension(extension)))
}
