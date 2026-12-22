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

#[test]
fn click_and_count_in_follow_the_first_beat() {
    let song = Song {
        bpm: 120.0,
        first_beat: 0.25,
        click: true,
        count_in: 1,
        ..Song::default()
    };
    let routes = HashMap::new();
    let mix = Mix::build(&song, &HashMap::new(), &routes, 1_000, 2);
    assert_eq!(mix.count_in(0), 2_000);

    // Pulsos cada 500 cuadros desde el 250.
    let mut out = vec![0.0; 2 * 800];
    mix.render(0, 2, &mut out, &[]);
    assert_eq!(out[2 * 100], 0.0);
    assert!(out[2 * 250] > 0.4 && out[2 * 750] > 0.4);

    // La cuenta ocupa solo lo que le queda y deja el resto del bloque a la canción.
    let mut out = vec![0.0; 2 * 800];
    assert_eq!(mix.render_count_in(0, 1_500, 2, &mut out), 500);
    assert!(out[0] > 0.4);
    assert!(out[2 * 500..].iter().all(|s| *s == 0.0));
}

#[test]
fn tempo_map_follows_uneven_beats() {
    let song = Song {
        beats: vec![1.0, 1.5, 2.1, 2.5],
        first_beat: 1.52,
        click: true,
        ..Song::default()
    };
    let map = song.tempo_map();
    // El compás 1 empieza en el pulso más cercano a `first_beat`.
    assert!((map.time_at(0.0) - 1.5).abs() < 1e-9);
    assert!((map.beat_at(1.8) - 0.5).abs() < 1e-9);
    // Fuera de la lista sigue con el tempo del borde, y la ida y vuelta coincide.
    for beat in [-3.0, -0.5, 1.25, 7.0] {
        assert!((map.beat_at(map.time_at(beat)) - beat).abs() < 1e-9);
    }

    let mix = Mix::build(&song, &HashMap::new(), &HashMap::new(), 1_000, 2);
    let mut out = vec![0.0; 2 * 2_600];
    mix.render(0, 2, &mut out, &[]);
    for at in [1_000, 1_500, 2_100, 2_500] {
        assert!(out[2 * at] > 0.4, "falta el pulso en {at}");
    }
    assert_eq!(out[2 * 2_000], 0.0);
}
