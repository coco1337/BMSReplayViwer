use std::io::Write;

use base64::{
    Engine,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};
use flate2::{Compression, write::GzEncoder};
use replay_core::{AnalysisOptions, Error, LaneShuffle, analyze, parse_bms, parse_brd};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const CHART: &[u8] = include_bytes!("../../../fixtures/synthetic.bms");
const BRD: &[u8] = include_bytes!("../../../fixtures/synthetic.brd");
const SMALL_CHART: &[u8] = b"#PLAYER 1\n#BPM 120\n#00018:01\n#00011:00000100\n";

#[test]
fn decodes_dedicated_long_notes_across_measures_on_the_shuffled_timeline() {
    let chart = b"#BPM 120\n#BPM01 240\n#STOP01 48\n#LNTYPE 1\n#LNMODE 2\n\
        #00154:0002\n#00054:00010000\n#00008:00010000\n#00009:00010000\n\
        #00014:00000300\n#00058:00000101\n#00102:0.5\n#00254:0101\n";
    let shuffle = LaneShuffle::from_destination_to_source(&[2, 0, 6, 5, 1, 3, 4, 7]).unwrap();
    let chart = parse_bms(chart, shuffle).unwrap();
    assert_eq!(
        chart
            .notes
            .iter()
            .map(|note| (note.lane, note.time_us, note.end_time_us))
            .collect::<Vec<_>>(),
        [
            (5, 500_000, Some(1_750_000)),
            (3, 1_000_000, Some(1_250_000)),
            (5, 2_000_000, Some(2_500_000)),
        ]
    );
    assert_eq!(
        chart
            .audio
            .cues
            .iter()
            .filter(|cue| cue.sample == 2)
            .count(),
        1
    );
    assert!(
        chart
            .audio
            .cues
            .iter()
            .any(|cue| cue.time_us == 1_750_000 && cue.sample == 2)
    );
    assert!(
        chart
            .audio
            .cues
            .iter()
            .any(|cue| cue.time_us == 1_000_000 && cue.sample == 3 && cue.background)
    );
    assert!(!chart.audio.cues.iter().any(|cue| cue.time_us == 1_250_000));
}

#[test]
fn lnobj_uses_the_previous_note_and_has_no_release_keysound() {
    let chart = b"#BPM 120\n#LNOBJ AA\n#00018:010203AA\n#00154:04\n#00114:000000AA\n";
    let chart = parse_bms(chart, LaneShuffle::IDENTITY).unwrap();
    assert_eq!(
        chart
            .notes
            .iter()
            .map(|note| (note.time_us, note.end_time_us))
            .collect::<Vec<_>>(),
        [
            (0, None),
            (500_000, None),
            (1_000_000, Some(1_500_000)),
            (2_000_000, Some(3_500_000)),
        ]
    );
    assert_eq!(chart.audio.cues.len(), 4);
}

#[test]
fn pairs_the_release_of_each_matched_press_and_keeps_missing_and_late_ends() {
    let chart = b"#BPM 120\n#00018:00\n#00054:00010001\n#00154:0101\n#00254:0101\n";
    let raw = records(&[
        (4, 490_000),
        (-3, 600_000),
        (-4, 1_480_000),
        (4, 2_010_000),
        (-4, 2_800_000),
        (4, 4_010_000),
    ]);
    let result = analyze(
        chart,
        &to_brd(&metadata(chart, &raw)),
        AnalysisOptions {
            tolerance_ms: 100.0,
            offset_ms: 10.0,
        },
    )
    .unwrap();
    assert_eq!(result.pairs.len(), 3);
    assert_eq!(result.pairs[0].error_ms, 0.0);
    let end = result.pairs[0].release.as_ref().unwrap();
    assert_eq!(
        (end.event_index, end.error_ms, end.within_tolerance),
        (2, -10.0, true)
    );
    let early_end = result.pairs[1].release.as_ref().unwrap();
    assert_eq!(
        (early_end.error_ms, early_end.within_tolerance),
        (-190.0, false)
    );
    assert!(result.pairs[2].release.is_none());
    assert_eq!(result.events.len(), 6);
}

#[test]
fn schedules_layered_bgm_and_keysounds_on_the_chart_clock() {
    let chart = b"#BPM 120\n#BPM01 240\n#STOP01 48\n#WAV01 bg one.ogg\n#WAV02 bg two.ogg\n#WAV03 click.wav\n\
        #00001:00010000\n#00001:00020000\n#00018:00030300\n#00008:00010000\n#00009:00010000\n";
    let chart = parse_bms(chart, LaneShuffle::IDENTITY).unwrap();
    assert_eq!(chart.audio.files[&1], "bg one.ogg");
    assert_eq!(
        chart
            .audio
            .cues
            .iter()
            .map(|cue| (cue.time_us, cue.sample, cue.background))
            .collect::<Vec<_>>(),
        [
            (500_000, 1, true),
            (500_000, 2, true),
            (500_000, 3, false),
            (1_000_000, 3, false),
        ]
    );
    assert_eq!(
        chart
            .notes
            .iter()
            .map(|note| note.time_us)
            .collect::<Vec<_>>(),
        [500_000, 1_000_000]
    );
}

#[derive(Deserialize)]
struct Fixture {
    title: String,
    artist: String,
    bpm: f64,
    notes: Vec<(f64, u8)>,
    events: Vec<(f64, i8)>,
    measures: Vec<f64>,
}

#[test]
fn matches_prototype_fixture() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("../../../fixtures/synthetic.json")).unwrap();
    let result = analyze(CHART, BRD, AnalysisOptions::default()).unwrap();
    assert_eq!(result.chart.title, fixture.title);
    assert_eq!(result.chart.artist, fixture.artist);
    assert_eq!(result.chart.initial_bpm, fixture.bpm);
    assert_eq!(
        result
            .chart
            .notes
            .iter()
            .map(|n| (n.time_us as f64 / 1000.0, n.lane))
            .collect::<Vec<_>>(),
        fixture.notes
    );
    assert_eq!(
        result
            .events
            .iter()
            .map(|e| (e.time_us as f64 / 1000.0, e.key))
            .collect::<Vec<_>>(),
        fixture.events
    );
    assert_eq!(
        result
            .chart
            .measure_times_us
            .iter()
            .map(|&t| t as f64 / 1000.0)
            .collect::<Vec<_>>(),
        fixture.measures
    );
    assert_eq!(
        result.replay_metadata.player.as_deref(),
        Some("synthetic-demo")
    );
    assert_eq!(result.replay_metadata.random_seed, Some(0));
    assert_eq!(result.replay_metadata.extra["gauge"], 4);
    assert_eq!(result.presses.len(), 217);
    assert_eq!(result.chart.notes.len() - result.pairs.len(), 5);
    assert_eq!(result.presses.len() - result.pairs.len(), 2);
    assert_eq!(result.timing.matched, 215);
    assert!((result.timing.mean_ms.unwrap() - 1.330232558139535).abs() < 1e-12);
    assert!((result.timing.std_dev_ms.unwrap() - 15.569133668953153).abs() < 1e-12);
    assert!(serde_json::to_value(result).unwrap()["lanes"].is_array());
}

#[test]
fn matches_exact_prototype_pairs_across_settings() {
    // Regenerate the reference digests with node scripts/smoke-test.cjs --pair-digests.
    let scenarios = [
        (
            100.0,
            0.0,
            215,
            "9ec5accc3a6964bd92640ff9ad4836248d472f7e862d68b8a0bb1be6a27a960c",
        ),
        (
            25.0,
            -8.0,
            190,
            "c33e33b3b888f01d0ad9969407f161dad0c74da012df766c17625d4c067c33e9",
        ),
        (
            180.0,
            19.0,
            215,
            "cc591dba3e86a667d8fec80b7dfa33b975f9ad4a6db12dfd3a86d87b589fc3f1",
        ),
    ];
    for (tolerance_ms, offset_ms, count, expected) in scenarios {
        let result = analyze(
            CHART,
            BRD,
            AnalysisOptions {
                tolerance_ms,
                offset_ms,
            },
        )
        .unwrap();
        assert_eq!(result.pairs.len(), count);
        let pairs: Vec<_> = result
            .pairs
            .iter()
            .map(|p| {
                (
                    p.note_index,
                    p.press_index,
                    (p.error_ms * 1000.0).round() as i64,
                )
            })
            .collect();
        assert_eq!(hash(&serde_json::to_vec(&pairs).unwrap()), expected);
    }
}

#[test]
fn reconstructs_bpm_stop_and_fractional_measure_timing() {
    let chart = parse_bms(
        b"#PLAYER 1\n#BPM 120\n#BPM01 240\n#STOP01 48\n\
        #00011:01000000\n#00018:00010000\n#00008:0000010000000000\n#00009:00010000\n\
        #00019:00000100\n#00102:0.5\n#00111:0001\n#00211:01\n#00203:78\n#00218:0001",
        LaneShuffle::IDENTITY,
    )
    .unwrap();
    let notes: Vec<_> = chart.notes.iter().map(|n| (n.time_us, n.lane)).collect();
    assert_eq!(
        notes,
        [
            (0, 0),
            (500_000, 5),
            (1_000_000, 6),
            (1_750_000, 0),
            (2_000_000, 0),
            (3_000_000, 5)
        ]
    );
    assert_eq!(chart.measure_times_us, [0, 1_500_000, 2_000_000, 4_000_000]);
}

#[test]
fn decodes_shift_jis_and_uses_inverse_permutation() {
    let (bytes, _, _) =
        encoding_rs::SHIFT_JIS.encode("#TITLE 音楽\r\n#BPM 120\r\n#00018:01\r\n#00011:01\r\n");
    let shuffle = LaneShuffle::from_destination_to_source(&[2, 0, 6, 5, 1, 3, 4, 7]).unwrap();
    let chart = parse_bms(&bytes, shuffle).unwrap();
    assert_eq!(chart.title, "音楽");
    assert_eq!(
        chart.notes.iter().map(|n| n.lane).collect::<Vec<_>>(),
        [1, 3]
    );
    for pattern in [
        &[0, 1, 2, 3, 4, 5, 6, 6][..],
        &[0, 1, 2, 3, 4, 5, 6, 8],
        &[0, 1],
    ] {
        assert!(LaneShuffle::from_destination_to_source(pattern).is_err());
    }
}

#[test]
fn applies_offset_and_preserves_unmatched_events_and_holds() {
    let raw = records(&[
        (-6, -20_000),
        (6, -15_000),
        (-6, 2000),
        (1, 720_000),
        (-1, 765_000),
        (2, 1_100_000),
        (1, 1_120_000),
        (1, 1_130_000),
        (-1, 1_140_000),
    ]);
    let bytes = to_brd(&metadata(SMALL_CHART, &raw));
    let result = analyze(
        SMALL_CHART,
        &bytes,
        AnalysisOptions {
            tolerance_ms: 10.0,
            offset_ms: 20.0,
        },
    )
    .unwrap();
    assert_eq!(result.events.len(), 9);
    assert_eq!(result.events[0].key, -6);
    assert_eq!(result.events[1].time_us, -15_000);
    assert_eq!(result.presses.len(), 5);
    assert_eq!(result.presses[0].hold_us, Some(17_000));
    assert_eq!(result.presses[1].release_event_index, Some(4));
    assert_eq!(result.presses[2].hold_us, None);
    assert_eq!(result.presses[3].hold_us, None);
    assert_eq!(result.presses[4].hold_us, Some(10_000));
    assert_eq!(result.pairs.len(), 1);
    assert_eq!(result.pairs[0].note_index, 0);
    assert_eq!(result.pairs[0].error_ms, 5.0);
    assert_eq!(result.lanes[5].timing.mean_ms, Some(5.0));
    assert_eq!(result.lanes[0].timing.mean_ms, None);
}

#[test]
fn keeps_sequence_and_prefers_a_match_at_equal_cost() {
    let chart = b"#BPM 120\n#00018:0000\n#00011:0101";
    let raw = records(&[(1, 999_000), (1, 1_001_000)]);
    let result = analyze(
        chart,
        &to_brd(&metadata(chart, &raw)),
        AnalysisOptions::default(),
    )
    .unwrap();
    assert_eq!(result.pairs.len(), 1);
    assert_eq!(
        (result.pairs[0].note_index, result.pairs[0].press_index),
        (1, 1)
    );

    let chart = b"#BPM 1200\n#00018:0000\n#00011:0101";
    let raw = records(&[(1, 70_000), (1, 95_000)]);
    let result = analyze(
        chart,
        &to_brd(&metadata(chart, &raw)),
        AnalysisOptions::default(),
    )
    .unwrap();
    assert_eq!(
        result
            .pairs
            .iter()
            .map(|pair| (pair.note_index, pair.press_index))
            .collect::<Vec<_>>(),
        [(0, 0), (1, 1)]
    );
}

#[test]
fn rejects_hash_errors_and_supports_padded_base64() {
    assert!(matches!(
        analyze(SMALL_CHART, BRD, AnalysisOptions::default()),
        Err(Error::HashMismatch { .. })
    ));
    let raw = records(&[(6, 0)]);
    let mut replay = metadata(SMALL_CHART, &raw);
    replay["sha256"] = json!(hash(SMALL_CHART).to_uppercase());
    replay["keyinput"] = json!(URL_SAFE.encode(gzip(&raw)));
    assert_eq!(
        analyze(
            SMALL_CHART,
            &serde_json::to_vec(&replay).unwrap(),
            AnalysisOptions::default()
        )
        .unwrap()
        .pairs
        .len(),
        1
    );
    replay["sha256"] = json!("not-a-hash");
    assert!(matches!(parse_brd(&to_brd(&replay)), Err(Error::Replay(_))));
}

#[test]
fn rejects_corrupt_replays_and_unsupported_modes() {
    assert!(matches!(parse_brd(&[0x1f, 0x8b]), Err(Error::Gzip { .. })));
    let mut corrupt = BRD.to_vec();
    corrupt.push(0);
    assert!(matches!(parse_brd(&corrupt), Err(Error::Replay(_))));
    let mut replay = metadata(SMALL_CHART, b"");
    replay["keyinput"] = json!("not valid Base64");
    assert!(matches!(parse_brd(&to_brd(&replay)), Err(Error::Base64(_))));
    let mut corrupt = gzip(&records(&[(1, 0)]));
    let crc = corrupt.len() - 8;
    corrupt[crc] ^= 0x80;
    replay["keyinput"] = json!(URL_SAFE_NO_PAD.encode(corrupt));
    assert!(matches!(
        parse_brd(&to_brd(&replay)),
        Err(Error::Gzip { .. })
    ));
    assert!(matches!(
        parse_brd(&to_brd(&metadata(SMALL_CHART, b"x"))),
        Err(Error::Replay(_))
    ));
    for events in [
        &[(1, 1), (1, 0)][..],
        &[(1, i64::MAX)],
        &[(1, -86_400_000_000), (1, 1)],
    ] {
        assert!(parse_brd(&to_brd(&metadata(SMALL_CHART, &records(events)))).is_err());
    }
    for key in [0, 9, -9, i8::MIN] {
        assert!(matches!(
            parse_brd(&to_brd(&metadata(SMALL_CHART, &records(&[(key, 0)])))),
            Err(Error::UnsupportedKey(_))
        ));
    }
    let mut replay = metadata(SMALL_CHART, b"");
    replay["randomoption"] = json!(3);
    assert!(matches!(
        parse_brd(&to_brd(&replay)),
        Err(Error::UnsupportedRandom(3))
    ));
    replay["randomoption"] = json!(1);
    assert!(parse_brd(&to_brd(&replay)).is_err());
    replay["laneShufflePattern"] = json!([[6, 5, 4, 3, 2, 1, 0, 7]]);
    assert!(parse_brd(&to_brd(&replay)).is_ok());
    let result = analyze(SMALL_CHART, &to_brd(&replay), AnalysisOptions::default()).unwrap();
    assert_eq!(
        result
            .chart
            .notes
            .iter()
            .map(|note| note.lane)
            .collect::<Vec<_>>(),
        [1, 6]
    );
    replay["laneShufflePattern"] = json!([[0, 1, 2, 3, 4, 5, 6, 7], [0, 1, 2, 3, 4, 5, 6, 7]]);
    assert!(parse_brd(&to_brd(&replay)).is_err());
}

#[test]
fn rejects_malformed_and_unsupported_charts() {
    for record in [
        "#BPM NaN",
        "#00002:0",
        "#00003:G1",
        "#00008:GF",
        "#00009:01",
        "#00018:0",
        "#00018:!!",
        "#00018 01",
        "#00054:01",
        "#LNOBJ AA\n#00011:AA",
        "#LNOBJ 00",
    ] {
        let chart = format!("#BPM 120\n#00018:01\n{record}");
        assert!(
            matches!(
                parse_bms(chart.as_bytes(), LaneShuffle::IDENTITY),
                Err(Error::Chart { .. })
            ),
            "{record}"
        );
    }
    for record in [
        "#PLAYER 3",
        "#RANDOM 2",
        "#LNTYPE 2",
        "#00021:01",
        "#00064:0101",
        "#000D1:01",
        "#00017:01",
        "#BASE 62",
    ] {
        let chart = format!("#BPM 120\n#00018:01\n{record}");
        assert!(
            matches!(
                parse_bms(chart.as_bytes(), LaneShuffle::IDENTITY),
                Err(Error::UnsupportedChart { .. })
            ),
            "{record}"
        );
    }
    assert!(matches!(
        parse_bms(b"#BPM 120\n#00011:01", LaneShuffle::IDENTITY),
        Err(Error::UnsupportedChart { .. })
    ));
}

#[test]
fn enforces_resource_and_option_limits() {
    assert!(matches!(
        parse_bms(b"#BPM 0.00001\n#00018:01", LaneShuffle::IDENTITY),
        Err(Error::Limit("chart duration"))
    ));
    let oversized = metadata(SMALL_CHART, &vec![0; 250_000 * 9 + 1]);
    assert!(matches!(
        parse_brd(&to_brd(&oversized)),
        Err(Error::Limit("keyinput"))
    ));
    let chart = format!("#BPM 120\n#00018:{}", "01".repeat(6000));
    let raw = records(&vec![(6, 0); 6000]);
    let replay = to_brd(&metadata(chart.as_bytes(), &raw));
    assert!(matches!(
        analyze(chart.as_bytes(), &replay, AnalysisOptions::default()),
        Err(Error::Limit("note/input alignment"))
    ));
    assert!(matches!(
        analyze(
            CHART,
            BRD,
            AnalysisOptions {
                tolerance_ms: f64::NAN,
                offset_ms: 0.0
            }
        ),
        Err(Error::Options(_))
    ));
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn records(events: &[(i8, i64)]) -> Vec<u8> {
    let mut raw = Vec::new();
    for &(key, timestamp) in events {
        raw.extend_from_slice(&key.to_le_bytes());
        raw.extend_from_slice(&timestamp.to_le_bytes());
    }
    raw
}

fn metadata(chart: &[u8], raw: &[u8]) -> Value {
    json!({"sha256": hash(chart), "keyinput": URL_SAFE_NO_PAD.encode(gzip(raw))})
}

fn to_brd(replay: &Value) -> Vec<u8> {
    gzip(&serde_json::to_vec(replay).unwrap())
}
