use std::collections::HashMap;
use std::sync::Arc;

use aukin_daw::engine::{Mix, Output, render_block};
use aukin_daw::media::Asset;
use aukin_daw::model::{AssetInfo, Clip, Song, Track};
use aukin_daw::storage;

/// WAV mono de 16 bits con un valor constante.
fn wav(rate: u32, frames: u32, value: i16) -> Vec<u8> {
    let data = frames * 2;
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for _ in 0..frames {
        out.extend(value.to_le_bytes());
    }
    out
}

fn example() -> (Song, HashMap<u32, Asset>) {
    let mut song = Song::default();
    song.assets.push(AssetInfo {
        id: 0,
        file_name: "click.wav".into(),
    });
    let mut track = Track::new("click".into());
    track.bus = "Click".into();
    track.clips.push(Clip::new(0, 0.001));
    song.tracks.push(track);
    let asset = Asset::load(Arc::new(wav(48_000, 480, 16_384)), "click.wav", 48_000).unwrap();
    (song, HashMap::from([(0, asset)]))
}

#[test]
fn resamples_to_output_rate() {
    let asset = Asset::load(Arc::new(wav(44_100, 44_100, 16_384)), "a.wav", 48_000).unwrap();
    assert_eq!(asset.frames.len(), 48_000);
    assert!((asset.frames[24_000][0] - 0.5).abs() < 1e-3);
    assert_eq!(asset.frames[100][0], asset.frames[100][1]);
}

#[test]
fn routes_track_to_its_channel_at_its_position() {
    let (song, assets) = example();
    let routes = HashMap::from([(
        "Click".to_string(),
        Output {
            first: 2,
            stereo: false,
            delay_ms: 0.0,
        },
    )]);
    let mix = Mix::build(&song, &assets, &routes, 48_000, 4);
    assert_eq!(mix.end, 48 + 480);

    let mut out = vec![0.0; 100 * 4];
    mix.render(0, 4, &mut out, &[]);
    assert!(out[..48 * 4].iter().all(|s| *s == 0.0));
    let frame = &out[48 * 4..49 * 4];
    assert_eq!([frame[0], frame[1], frame[3]], [0.0; 3]);
    assert!((frame[2] - 0.5).abs() < 1e-3);
}

#[test]
fn missing_output_is_silenced_instead_of_leaking_to_mains() {
    let (song, assets) = example();
    let routes = HashMap::from([(
        "Click".to_string(),
        Output {
            first: 2,
            stereo: false,
            delay_ms: 0.0,
        },
    )]);
    let mix = Mix::build(&song, &assets, &routes, 48_000, 2);
    let mut out = vec![0.0; 1024];
    mix.render(0, 2, &mut out, &[]);
    assert!(out.iter().all(|s| *s == 0.0));
}

#[test]
fn song_and_playlist_survive_a_round_trip() {
    let dir = std::env::temp_dir().join(format!("aukin-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (song, assets) = example();
    let path = dir.join("Canción uno.aukin");
    storage::save_song(&path, &song, &assets).unwrap();
    // Guardar encima de un archivo existente también debe funcionar.
    storage::save_song(&path, &song, &assets).unwrap();

    let set = dir.join("show.aukinset");
    storage::export_set(&set, &[path.clone(), path]).unwrap();
    let songs = storage::import_set(&set, &dir.join("importado")).unwrap();
    assert_eq!(songs.len(), 2);

    let (loaded, loaded_assets) = storage::load_song(&songs[1], 48_000).unwrap();
    assert_eq!(loaded.tracks[0].bus, "Click");
    assert_eq!(loaded.tracks[0].clips[0].start, 0.001);
    assert_eq!(loaded_assets[&0].bytes, assets[&0].bytes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn songs_saved_without_tempo_still_open() {
    let song: Song =
        serde_json::from_str(r#"{"version":1,"name":"vieja","assets":[],"tracks":[]}"#).unwrap();
    assert_eq!((song.bpm, song.beats_per_bar), (120.0, 4));
}

#[test]
fn trimmed_clip_plays_only_its_part_and_output_delay_shifts_it() {
    let (mut song, assets) = example();
    // El audio dura 480 cuadros (10 ms): se usan los 100 del medio.
    let clip = &mut song.tracks[0].clips[0];
    clip.start = 0.0;
    clip.offset = 0.002;
    clip.length = Some(100.0 / 48_000.0);
    let route = |delay_ms| {
        HashMap::from([(
            "Click".to_string(),
            Output {
                first: 0,
                stereo: false,
                delay_ms,
            },
        )])
    };

    let mix = Mix::build(&song, &assets, &route(0.0), 48_000, 2);
    assert_eq!(mix.end, 100);
    let mut out = vec![0.0; 300 * 2];
    mix.render(0, 2, &mut out, &[]);
    assert!(out[99 * 2] != 0.0 && out[100 * 2] == 0.0);

    // 10 ms de retraso = 480 cuadros.
    let mix = Mix::build(&song, &assets, &route(10.0), 48_000, 2);
    assert_eq!(mix.end, 580);
}

#[test]
fn loop_wraps_inside_a_block_and_only_when_inside_the_region() {
    let (song, assets) = example();
    let mix = Mix::build(&song, &assets, &HashMap::new(), 48_000, 2);
    let mut block = vec![0.0; 100 * 2];
    // Región 10..95; empieza en 90: 5 cuadros, vuelve a 10, 85 más, vuelve a 10 y avanza 10.
    assert_eq!(
        render_block(&mix, 90, Some((10, 95)), 2, &mut block, &[]),
        20
    );
    // Sin región, sigue derecho.
    assert_eq!(render_block(&mix, 90, None, 2, &mut block, &[]), 190);
    // Ya pasó el final de la región: no vuelve atrás.
    assert_eq!(
        render_block(&mix, 200, Some((10, 95)), 2, &mut block, &[]),
        300
    );
}
