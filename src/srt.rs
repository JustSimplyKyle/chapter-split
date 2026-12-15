use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use ffmpeg_sidecar::command::FfmpegCommand;
use pest::Parser;
use pest_derive::Parser;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtitle {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

impl Subtitle {
    pub fn new(start: Duration, end: Duration, text: impl Into<String>) -> Self {
        Self {
            start,
            end,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Parser)]
#[grammar = "srt.pest"]
pub struct Srt(pub Vec<Subtitle>);

error_set::error_set! {
    SrtParseError := SrtGrammarError || SrtBlockParseError

    SrtGrammarError := {
        #[display("failed to parse SRT input: {0}")]
        InvalidFile(Box<pest::error::Error<Rule>>),
    }

    SrtBlockParseError := {
        #[display("SRT block is missing required rule {rule:?}")]
        MissingRule { rule: Rule },
        #[display("invalid SRT timing count, expected 2 got {got}")]
        TimingLengthMismatch { got: usize },
    } || SrtTimestampParseError

    SrtTimestampParseError := {
        #[display("SRT timestamp is missing `:` separators")]
        MissingColonSeparator,
        #[display("SRT timestamp is missing a `,` or `.` millisecond separator")]
        MissingMillisSeparator,
        #[display("SRT timestamp contains out-of-range components")]
        InvalidComponent,
        #[display("SRT timestamp overflows Rust Duration")]
        Overflow,
        InvalidNumber(std::num::ParseIntError),
    }

    SubtitleLoadError := {
        #[display("failed to read SRT file {path:?}: {source}")]
        ReadFile {
            path: PathBuf,
            source: std::io::Error,
        },
        #[display("failed to run ffmpeg extracting subtitles from {path:?}: {source}")]
        SpawnFfmpeg {
            path: PathBuf,
            source: std::io::Error,
        },
        #[display("ffmpeg failed extracting subtitles from {path:?} (exit {code:?}): {stderr}")]
        FfmpegFailed {
            path: PathBuf,
            code: Option<i32>,
            stderr: String,
        },
        #[display("extracted subtitles from {path:?} are not valid UTF-8: {source}")]
        InvalidUtf8 {
            path: PathBuf,
            source: std::string::FromUtf8Error,
        },
    } || SrtParseError
}

impl FromStr for Srt {
    type Err = SrtParseError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut parsed = Self::parse(Rule::file, input)
            .map_err(|err| SrtGrammarError::InvalidFile(Box::new(err)))?;
        let subtitles = parsed
            .next()
            .expect("the `file` rule always produces a pair")
            .into_inner()
            .filter(|pair| matches!(pair.as_rule(), Rule::block))
            .map(parse_block)
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Self(subtitles))
    }
}

fn parse_block(block: pest::iterators::Pair<'_, Rule>) -> Result<Subtitle, SrtBlockParseError> {
    let mut cursor = block.into_inner();

    let _index = cursor
        .next()
        .ok_or(SrtBlockParseError::MissingRule { rule: Rule::index })?;

    let timing = cursor
        .next()
        .ok_or(SrtBlockParseError::MissingRule { rule: Rule::timing })?
        .into_inner()
        .map(|pair| parse_srt_timestamp(pair.as_str()))
        .collect::<Result<Vec<_>, _>>()?;

    if timing.len() != 2 {
        return Err(SrtBlockParseError::TimingLengthMismatch { got: timing.len() });
    }

    let text = cursor
        .map(|pair| pair.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    Ok(Subtitle {
        start: timing[0],
        end: timing[1],
        text,
    })
}

fn parse_srt_timestamp(raw: &str) -> Result<Duration, SrtTimestampParseError> {
    let mut colon_parts = raw.split(':');
    let Some(hours_str) = colon_parts.next() else {
        return Err(SrtTimestampParseError::MissingColonSeparator);
    };
    let Some(minutes_str) = colon_parts.next() else {
        return Err(SrtTimestampParseError::MissingColonSeparator);
    };
    let Some(seconds_with_ms) = colon_parts.next() else {
        return Err(SrtTimestampParseError::MissingColonSeparator);
    };
    if colon_parts.next().is_some() {
        return Err(SrtTimestampParseError::MissingColonSeparator);
    }

    let (seconds_str, millis_str) = seconds_with_ms
        .split_once(',')
        .or_else(|| seconds_with_ms.split_once('.'))
        .ok_or(SrtTimestampParseError::MissingMillisSeparator)?;

    let hours: u64 = hours_str.parse()?;
    let minutes: u64 = minutes_str.parse()?;
    let seconds: u64 = seconds_str.parse()?;
    let millis_raw: u64 = millis_str.parse()?;

    let millis = match millis_str.len() {
        1 => millis_raw * 100,
        2 => millis_raw * 10,
        3 => millis_raw,
        _ => return Err(SrtTimestampParseError::InvalidComponent),
    };

    if minutes >= 60 || seconds >= 60 || millis >= 1_000 {
        return Err(SrtTimestampParseError::InvalidComponent);
    }

    let total_secs = hours
        .checked_mul(3600)
        .and_then(|s| s.checked_add(minutes * 60))
        .and_then(|s| s.checked_add(seconds))
        .ok_or(SrtTimestampParseError::Overflow)?;

    Duration::from_secs(total_secs)
        .checked_add(Duration::from_millis(millis))
        .ok_or(SrtTimestampParseError::Overflow)
}

/// Find a neighboring `.srt` file next to `video_path`.
///
/// Prefers `<video_stem>.srt`; if absent, falls back to the first matching
/// `<video_stem>.<tag>.srt` (e.g. `live.ja.srt`) in sorted order.
pub fn find_neighboring_srt(video_path: &Path) -> Option<PathBuf> {
    let exact = video_path.with_extension("srt");
    if exact.is_file() {
        return Some(exact);
    }

    let stem = video_path.file_stem()?.to_str()?;
    let parent = video_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let prefix = format!("{stem}.");

    let mut matches: Vec<PathBuf> = std::fs::read_dir(parent)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            name.starts_with(&prefix)
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"))
        })
        .collect();

    matches.sort();
    matches.into_iter().next()
}

/// Extract an embedded text subtitle stream from `video_path` into SRT via `ffmpeg-sidecar`.
pub fn extract_embedded_srt(
    video_path: &Path,
    stream_index: usize,
) -> Result<Srt, SubtitleLoadError> {
    let mut command = FfmpegCommand::new();
    command
        .hide_banner()
        .args(["-loglevel", "error"])
        .input(video_path)
        .map(format!("0:{stream_index}"))
        .args(["-f", "srt", "-"]);

    let output = command
        .as_inner_mut()
        .output()
        .map_err(|source| SubtitleLoadError::SpawnFfmpeg {
            path: video_path.to_path_buf(),
            source,
        })?;

    if !output.status.success() {
        return Err(SubtitleLoadError::FfmpegFailed {
            path: video_path.to_path_buf(),
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    let raw = String::from_utf8(output.stdout).map_err(|source| SubtitleLoadError::InvalidUtf8 {
        path: video_path.to_path_buf(),
        source,
    })?;

    Ok(Srt::from_str(&raw)?)
}

/// Load subtitles for a video: prefers a neighboring `.srt` file, otherwise extracts
/// the embedded text subtitle stream (if present).
pub fn load_subtitles_for_video(
    video_path: &Path,
    text_subtitle_stream: Option<usize>,
) -> Result<Option<Srt>, SubtitleLoadError> {
    if let Some(srt_path) = find_neighboring_srt(video_path) {
        let contents =
            std::fs::read_to_string(&srt_path).map_err(|source| SubtitleLoadError::ReadFile {
                path: srt_path,
                source,
            })?;
        return Ok(Some(Srt::from_str(&contents)?));
    }

    if let Some(stream_index) = text_subtitle_stream {
        return Ok(Some(extract_embedded_srt(video_path, stream_index)?));
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_bilingual_srt() {
        let input = "\u{feff}1\r\n00:00:01,234 --> 00:01:05,678\r\nFirst line\r\nSecond line\r\n\r\n2\r\n01:02:03.4 --> 01:02:05.06\r\nAnother subtitle\r\n";

        let Srt(subtitles) = Srt::from_str(input).unwrap();
        assert_eq!(
            subtitles,
            vec![
                Subtitle::new(
                    Duration::from_millis(1_234),
                    Duration::from_millis(65_678),
                    "First line\nSecond line",
                ),
                Subtitle::new(
                    Duration::from_millis(3_723_400),
                    Duration::from_millis(3_725_060),
                    "Another subtitle",
                ),
            ]
        );
    }

    #[test]
    fn parses_empty_srt_file() {
        let Srt(subtitles) = Srt::from_str("\n  \n").unwrap();
        assert!(subtitles.is_empty());
    }

    #[test]
    fn finds_exact_and_language_tagged_neighboring_srt() {
        let dir = std::env::temp_dir().join(format!(
            "chapter-split-srt-find-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let video = dir.join("concert.mkv");
        std::fs::write(&video, b"").unwrap();
        assert_eq!(find_neighboring_srt(&video), None);

        // Unrelated similar prefix should not match.
        let unrelated = dir.join("concert2.srt");
        std::fs::write(&unrelated, b"").unwrap();
        assert_eq!(find_neighboring_srt(&video), None);

        // Language-tagged neighbor matches.
        let lang_srt = dir.join("concert.ja.srt");
        std::fs::write(&lang_srt, b"").unwrap();
        assert_eq!(find_neighboring_srt(&video), Some(lang_srt));

        // Exact stem match takes priority over language-tagged neighbor.
        let exact_srt = dir.join("concert.srt");
        std::fs::write(&exact_srt, b"").unwrap();
        assert_eq!(find_neighboring_srt(&video), Some(exact_srt));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
