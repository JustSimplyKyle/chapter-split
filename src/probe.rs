use std::path::{Path, PathBuf};

use ffmpeg_sidecar::command::FfmpegCommand;
use ffmpeg_sidecar::event::FfmpegEvent;
use ffmpeg_sidecar::log_parser::FfmpegLogParser;

error_set::error_set! {
    ProbeError := {
        #[display("failed to run ffmpeg for {path:?}: {source}")]
        SpawnFfmpeg {
            path: PathBuf,
            source: std::io::Error,
        },
        #[display("ffmpeg failed inspecting {path:?} (exit {code:?}): {stderr}")]
        FfmpegFailed {
            path: PathBuf,
            code: Option<i32>,
            stderr: String,
        },
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaProbe {
    /// Codec name of the first audio stream (e.g. `"aac"`, `"opus"`, `"flac"`).
    pub audio_codec: Option<String>,
    /// Stream index of the first text-based subtitle stream, if any.
    pub text_subtitle_stream: Option<usize>,
    /// Number of video streams in the input.
    pub video_streams: usize,
    /// Input duration in seconds, if reported by FFmpeg.
    pub duration_secs: Option<f64>,
}

/// Probe a media file's streams using `ffmpeg-sidecar` (no `ffprobe` binary required).
pub fn probe_media(path: &Path) -> Result<MediaProbe, ProbeError> {
    let mut command = FfmpegCommand::new();
    command
        .hide_banner()
        .args(["-loglevel", "level+info"])
        .input(path)
        .args(["-f", "ffmetadata", "-"]);

    let output = command
        .as_inner_mut()
        .output()
        .map_err(|source| ProbeError::SpawnFfmpeg {
            path: path.to_path_buf(),
            source,
        })?;

    if !output.status.success() {
        return Err(ProbeError::FfmpegFailed {
            path: path.to_path_buf(),
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    Ok(parse_ffmpeg_stderr(&output.stderr))
}

/// Parse stream metadata from `ffmpeg`'s stderr output using `ffmpeg-sidecar`'s log parser.
pub fn parse_ffmpeg_stderr(stderr: &[u8]) -> MediaProbe {
    let mut parser = FfmpegLogParser::new(stderr);
    let mut probe = MediaProbe::default();

    loop {
        match parser.parse_next_event() {
            Ok(FfmpegEvent::LogEOF) => break,
            Ok(FfmpegEvent::ParsedDuration(duration)) if duration.input_index == 0 => {
                if probe.duration_secs.is_none() {
                    probe.duration_secs = Some(duration.duration);
                }
            }
            Ok(FfmpegEvent::ParsedInputStream(stream)) if stream.parent_index == 0 => {
                if stream.is_video() {
                    probe.video_streams += 1;
                } else if stream.is_audio() && probe.audio_codec.is_none() {
                    let codec = stream.format.trim().to_ascii_lowercase();
                    if !codec.is_empty() {
                        probe.audio_codec = Some(codec);
                    }
                } else if stream.is_subtitle()
                    && probe.text_subtitle_stream.is_none()
                    && is_text_subtitle_codec(&stream.format)
                {
                    probe.text_subtitle_stream = Some(stream.stream_index as usize);
                }
            }
            Ok(_) | Err(_) => {}
        }
    }

    probe
}

/// Returns `true` for subtitle codecs that FFmpeg can convert to SRT text.
pub fn is_text_subtitle_codec(codec: &str) -> bool {
    matches!(
        codec.to_ascii_lowercase().as_str(),
        "subrip"
            | "srt"
            | "ass"
            | "ssa"
            | "mov_text"
            | "webvtt"
            | "text"
            | "ttml"
            | "sami"
            | "microdvd"
            | "mpl2"
            | "subviewer"
            | "subviewer1"
            | "realtext"
    )
}

/// Choose the native container file extension for stream-copying the given FFmpeg audio codec.
pub fn audio_extension_for_codec(codec: &str) -> &'static str {
    let lower = codec.to_ascii_lowercase();
    match lower.as_str() {
        "aac" | "alac" => "m4a",
        "opus" => "opus",
        "vorbis" => "ogg",
        "mp3" => "mp3",
        "flac" => "flac",
        "mp2" => "mp2",
        "ac3" => "ac3",
        "eac3" => "eac3",
        "dts" => "dts",
        "amr_nb" | "amr_wb" => "amr",
        "wmav1" | "wmav2" | "wmapro" | "wmalossless" => "wma",
        other if other.starts_with("pcm_") => "wav",
        _ => "mka",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffmpeg_stderr_streams_and_duration() {
        let stderr = b"\
[info] Input #0, matroska,webm, from 'concert.mkv':
[info]   Duration: 00:05:12.50, start: 0.000000, bitrate: 1234 kb/s
[info]   Stream #0:0: Video: h264 (High), yuv420p, 1920x1080 [SAR 1:1 DAR 16:9], 30 fps, 30 tbr, 1k tbn
[info]   Stream #0:1(jpn): Audio: opus, 48000 Hz, stereo, fltp (default)
[info]   Stream #0:2(eng): Subtitle: hdmv_pgs_subtitle, 1920x1080
[info]   Stream #0:3(jpn): Subtitle: subrip (default)
[info] Output #0, ffmetadata, to 'pipe:':
";
        let probe = parse_ffmpeg_stderr(stderr);
        assert_eq!(probe.video_streams, 1);
        assert_eq!(probe.audio_codec.as_deref(), Some("opus"));
        assert_eq!(probe.text_subtitle_stream, Some(3));
        assert_eq!(probe.duration_secs, Some(312.5));
    }

    #[test]
    fn maps_reported_audio_codecs_to_container_extensions() {
        assert_eq!(audio_extension_for_codec("aac"), "m4a");
        assert_eq!(audio_extension_for_codec("alac"), "m4a");
        assert_eq!(audio_extension_for_codec("opus"), "opus");
        assert_eq!(audio_extension_for_codec("vorbis"), "ogg");
        assert_eq!(audio_extension_for_codec("mp3"), "mp3");
        assert_eq!(audio_extension_for_codec("flac"), "flac");
        assert_eq!(audio_extension_for_codec("pcm_s16le"), "wav");
        assert_eq!(audio_extension_for_codec("truehd"), "mka");
    }
}
