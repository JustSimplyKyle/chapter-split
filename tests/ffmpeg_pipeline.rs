use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chapter_split::{SongMap, Video};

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

fn create_chaptered_video(dir: &Path, name: &str, chapters_ffmetadata: &str) -> PathBuf {
    let meta_path = dir.join(format!("{name}.ffmetadata"));
    let video_path = dir.join(format!("{name}.mkv"));
    std::fs::write(&meta_path, chapters_ffmetadata).unwrap();

    // Use a 1s GOP (-g 10 at 10fps) so stream-copy cuts land accurately on keyframes.
    let status = Command::new("ffmpeg")
        .args([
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
        .arg(&meta_path)
        .args([
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map_chapters",
            "2",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "10",
            "-c:a",
            "aac",
        ])
        .arg(&video_path)
        .status()
        .expect("ffmpeg must be installed to run integration tests");

    assert!(status.success(), "failed to generate synthetic test video");
    video_path
}

fn probe_duration(path: &Path) -> Duration {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe must be installed");
    assert!(output.status.success());
    let secs: f64 = String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    Duration::from_secs_f64(secs)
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

        // Verify original full-video chapters were stripped from the individual clip.
        let clipped_video = Video::new(path).unwrap();
        assert!(
            clipped_video.chapters().is_empty(),
            "clipped song should not retain full-video chapters"
        );
    }
}
