use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chapter_split::{AudioFormat, OutputMode, SongMap, Video, probe_media};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "chapter-split-{prefix}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn create_chaptered_video(
    dir: &Path,
    name: &str,
    chapters_ffmetadata: &str,
    audio_codec: &str,
    embedded_srt: Option<&str>,
) -> PathBuf {
    let meta_path = dir.join(format!("{name}.ffmetadata"));
    let video_path = dir.join(format!("{name}.mkv"));
    std::fs::write(&meta_path, chapters_ffmetadata).unwrap();

    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-y",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=6:size=160x120:rate=10",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=6",
        "-i",
    ])
    .arg(&meta_path);

    let srt_path = embedded_srt.map(|contents| {
        let path = dir.join(format!("{name}_embed_src.srt"));
        std::fs::write(&path, contents).unwrap();
        path
    });

    if let Some(path) = &srt_path {
        cmd.arg("-i").arg(path);
    }

    cmd.args(["-map", "0:v", "-map", "1:a"]);
    if srt_path.is_some() {
        cmd.args(["-map", "3:s"]);
    }

    cmd.args([
        "-map_chapters",
        "2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-g",
        "10",
        "-c:a",
        audio_codec,
    ]);

    if srt_path.is_some() {
        cmd.args(["-c:s", "srt"]);
    }

    let status = cmd
        .arg(&video_path)
        .status()
        .expect("ffmpeg must be installed to run integration tests");

    assert!(status.success(), "failed to generate synthetic test video");
    video_path
}

fn probe_duration(path: &Path) -> Duration {
    let secs = probe_media(path)
        .unwrap()
        .duration_secs
        .expect("ffmpeg should report duration");
    Duration::from_secs_f64(secs)
}

fn count_video_streams(path: &Path) -> usize {
    probe_media(path).unwrap().video_streams
}

#[test]
fn reads_real_chapters_groups_fuzzily_and_clips_videos() {
    let temp = TempDir::new("pipeline");

    let day1 = create_chaptered_video(
        temp.path(),
        "day1",
        ";FFMETADATA1\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=0\n\
END=2000\n\
title=秒針を噛む\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=2000\n\
END=5000\n\
title=Obenkyou Shitoiteyo\n",
        "aac",
        None,
    );

    let day2 = create_chaptered_video(
        temp.path(),
        "day2",
        ";FFMETADATA1\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=1000\n\
END=3000\n\
title=秒針を噛む。\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=3000\n\
END=6000\n\
title=Obenkyo Shitoiteyo\n",
        "aac",
        None,
    );

    let v1 = Video::new(day1).unwrap();
    let v2 = Video::new(day2).unwrap();

    assert_eq!(v1.chapters().len(), 2);
    assert_eq!(v2.chapters().len(), 2);

    let mut song_map = SongMap::new();
    song_map.add_video(v1);
    song_map.add_video(v2);

    assert_eq!(song_map.len(), 2);

    let out_dir = temp.path().join("clips");
    let written = song_map.compile("_clip", &out_dir).unwrap();
    assert_eq!(written.len(), 4);

    let expected = [
        (out_dir.join("秒針を噛む/day1_clip.mkv"), 2.0),
        (out_dir.join("秒針を噛む/day2_clip.mkv"), 2.0),
        (out_dir.join("Obenkyou Shitoiteyo/day1_clip.mkv"), 3.0),
        (out_dir.join("Obenkyou Shitoiteyo/day2_clip.mkv"), 3.0),
    ];

    for (path, expected_secs) in expected {
        assert!(path.exists(), "expected output missing: {}", path.display());
        let duration = probe_duration(&path);
        let diff = (duration.as_secs_f64() - expected_secs).abs();
        assert!(
            diff < 0.5,
            "unexpected duration {:?} (expected ~{expected_secs}s) for {}",
            duration,
            path.display()
        );

        let clipped_video = Video::new(path).unwrap();
        assert!(
            clipped_video.chapters().is_empty(),
            "clipped song should not retain full-video chapters"
        );
    }
}

#[test]
fn audio_mode_detects_codec_and_converts_neighboring_and_embedded_srt_to_lrc() {
    let temp = TempDir::new("audio-lrc");

    // day1: AAC audio + BOTH embedded SRT AND neighboring .srt (neighboring must win!)
    let day1 = create_chaptered_video(
        temp.path(),
        "day1",
        ";FFMETADATA1\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=0\n\
END=2000\n\
title=秒針を噛む\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=2000\n\
END=5000\n\
title=Instrumental\n",
        "aac",
        Some(
            "1\n00:00:00,500 --> 00:00:01,500\nEmbedded should be overridden\n",
        ),
    );
    std::fs::write(
        day1.with_extension("srt"),
        "1\n\
00:00:00,500 --> 00:00:01,500\n\
生活の偽造\n\
偽造的生活\n",
    )
    .unwrap();

    // day2: Opus audio + embedded SRT only (no neighboring .srt)
    let day2 = create_chaptered_video(
        temp.path(),
        "day2",
        ";FFMETADATA1\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=1000\n\
END=4000\n\
title=秒針を噛む。\n",
        "libopus",
        Some(
            "1\n\
00:00:01,250 --> 00:00:02,500\n\
Embedded JP\n\
Embedded ZH\n\
\n\
2\n\
00:00:03,000 --> 00:00:03,800\n\
Second lyric\n",
        ),
    );

    // day3: AAC audio + no subtitles at all
    let day3 = create_chaptered_video(
        temp.path(),
        "day3",
        ";FFMETADATA1\n\
[CHAPTER]\n\
TIMEBASE=1/1000\n\
START=0\n\
END=2000\n\
title=No Subs Track\n",
        "aac",
        None,
    );

    let mut song_map = SongMap::new();
    song_map.add_video(Video::new(day1).unwrap());
    song_map.add_video(Video::new(day2).unwrap());
    song_map.add_video(Video::new(day3).unwrap());

    let out_dir = temp.path().join("audio_out");
    let written = song_map
        .compile_with_mode(
            "_audio",
            &out_dir,
            OutputMode::Audio {
                format: AudioFormat::Auto,
                lrc: true,
            },
        )
        .unwrap();

    assert_eq!(written.len(), 4);

    // 1. day1 / 秒針を噛む -> AAC auto-detected as .m4a + neighboring bilingual .lrc
    let day1_m4a = out_dir.join("秒針を噛む/day1_audio.m4a");
    let day1_lrc = out_dir.join("秒針を噛む/day1_audio.lrc");
    assert!(day1_m4a.exists());
    assert_eq!(count_video_streams(&day1_m4a), 0);
    assert_eq!(probe_media(&day1_m4a).unwrap().audio_codec.as_deref(), Some("aac"));
    assert_eq!(
        std::fs::read_to_string(&day1_lrc).unwrap(),
        "[ti:秒針を噛む]\n\
[00:00.50]生活の偽造\n\
[00:00.50]偽造的生活\n"
    );

    // 2. day2 / 秒針を噛む -> Opus auto-detected as .opus + embedded SRT shifted by -1s
    let day2_opus = out_dir.join("秒針を噛む/day2_audio.opus");
    let day2_lrc = out_dir.join("秒針を噛む/day2_audio.lrc");
    assert!(day2_opus.exists());
    assert_eq!(count_video_streams(&day2_opus), 0);
    assert_eq!(probe_media(&day2_opus).unwrap().audio_codec.as_deref(), Some("opus"));
    assert_eq!(
        std::fs::read_to_string(&day2_lrc).unwrap(),
        "[ti:秒針を噛む]\n\
[00:00.25]Embedded JP\n\
[00:00.25]Embedded ZH\n\
[00:02.00]Second lyric\n"
    );

    // 3. day1 / Instrumental -> chapter has no matching subtitles, so no empty .lrc file
    let inst_m4a = out_dir.join("Instrumental/day1_audio.m4a");
    let inst_lrc = out_dir.join("Instrumental/day1_audio.lrc");
    assert!(inst_m4a.exists());
    assert!(!inst_lrc.exists());

    // 4. day3 / No Subs Track -> audio succeeds without .lrc
    let nosubs_m4a = out_dir.join("No Subs Track/day3_audio.m4a");
    let nosubs_lrc = out_dir.join("No Subs Track/day3_audio.lrc");
    assert!(nosubs_m4a.exists());
    assert!(!nosubs_lrc.exists());
}
