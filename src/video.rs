use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use ffmpeg_sidecar::command::FfmpegCommand;

use crate::ffmetadata::{FFmetadata, FFmetadataParseError};
use crate::fuzzy::SongName;
use crate::probe::{MediaProbe, parse_ffmpeg_stderr};

error_set::error_set! {
    VideoError := {
        #[display("failed to run ffmpeg for {path:?}: {source}")]
        SpawnFfmpeg {
            path: PathBuf,
            source: std::io::Error,
        },
        #[display("ffmpeg failed reading metadata from {path:?} (exit {code:?}): {stderr}")]
        FfmpegFailed {
            path: PathBuf,
            code: Option<i32>,
            stderr: String,
        },
        #[display("ffmpeg produced non-UTF-8 metadata for {path:?}: {source}")]
        InvalidUtf8 {
            path: PathBuf,
            source: std::string::FromUtf8Error,
        },
        #[display("failed to parse chapter metadata: {0}")]
        ParseMetadata(FFmetadataParseError),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub Duration);

impl Timestamp {
    pub const ZERO: Self = Self(Duration::ZERO);

    pub const fn new(duration: Duration) -> Self {
        Self(duration)
    }

    pub const fn as_duration(self) -> Duration {
        self.0
    }
}

impl From<Duration> for Timestamp {
    fn from(duration: Duration) -> Self {
        Self(duration)
    }
}

impl From<Timestamp> for Duration {
    fn from(timestamp: Timestamp) -> Self {
        timestamp.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secs = self.0.as_secs();
        let nanos = self.0.subsec_nanos();
        if nanos == 0 {
            write!(f, "{secs}")
        } else {
            let frac = format!("{nanos:09}");
            let trimmed = frac.trim_end_matches('0');
            write!(f, "{secs}.{trimmed}")
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChapterMarker {
    pub start: Timestamp,
    pub end: Timestamp,
    pub song: SongName,
}

#[derive(Debug, Clone)]
pub struct Video {
    path: PathBuf,
    chapters: Vec<ChapterMarker>,
    probe: Option<MediaProbe>,
}

impl Video {
    pub fn new(path: PathBuf) -> Result<Self, VideoError> {
        let (chapters, probe) = Self::get_ffmetadata_and_probe(&path)?;
        Ok(Self {
            path,
            chapters,
            probe: Some(probe),
        })
    }

    pub fn from_chapters(path: PathBuf, chapters: Vec<ChapterMarker>) -> Self {
        Self {
            path,
            chapters,
            probe: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn chapters(&self) -> &[ChapterMarker] {
        &self.chapters
    }

    pub fn probe(&self) -> Option<&MediaProbe> {
        self.probe.as_ref()
    }

    pub fn into_parts(self) -> (PathBuf, Vec<ChapterMarker>) {
        (self.path, self.chapters)
    }

    fn get_ffmetadata_and_probe(path: &Path) -> Result<(Vec<ChapterMarker>, MediaProbe), VideoError> {
        let mut command = FfmpegCommand::new();
        command
            .hide_banner()
            .args(["-loglevel", "level+info"])
            .input(path)
            .args(["-f", "ffmetadata", "-"]);

        let output = command
            .as_inner_mut()
            .output()
            .map_err(|source| VideoError::SpawnFfmpeg {
                path: path.to_path_buf(),
                source,
            })?;

        if !output.status.success() {
            return Err(VideoError::FfmpegFailed {
                path: path.to_path_buf(),
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }

        let probe = parse_ffmpeg_stderr(&output.stderr);
        let ffmetadata =
            String::from_utf8(output.stdout).map_err(|source| VideoError::InvalidUtf8 {
                path: path.to_path_buf(),
                source,
            })?;

        Ok((FFmetadata::from_str(&ffmetadata)?.0, probe))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamps_for_ffmpeg() {
        assert_eq!(Timestamp::ZERO.to_string(), "0");
        assert_eq!(Timestamp::new(Duration::from_secs(42)).to_string(), "42");
        assert_eq!(
            Timestamp::new(Duration::from_millis(12_345)).to_string(),
            "12.345"
        );
        assert_eq!(
            Timestamp::new(Duration::from_millis(12_500)).to_string(),
            "12.5"
        );
        assert_eq!(
            Timestamp::new(Duration::new(1, 5)).to_string(),
            "1.000000005"
        );
    }
}
