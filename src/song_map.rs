use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ffmpeg_sidecar::command::FfmpegCommand;

use crate::fuzzy::SongName;
use crate::video::{ChapterMarker, Timestamp, Video};

error_set::error_set! {
    CompileError := {
        #[display("failed to create output directory {path:?}: {source}")]
        CreateDirectory {
            path: PathBuf,
            source: std::io::Error,
        },
        #[display("failed to spawn ffmpeg for {input:?} -> {output:?}: {source}")]
        SpawnFfmpeg {
            input: PathBuf,
            output: PathBuf,
            source: std::io::Error,
        },
        #[display("ffmpeg failed clipping {input:?} -> {output:?} (exit {code:?}): {stderr}")]
        FfmpegFailed {
            input: PathBuf,
            output: PathBuf,
            code: Option<i32>,
            stderr: String,
        },
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Song {
    pub path: PathBuf,
    pub marker: ChapterMarker,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClipJob {
    pub song_name: SongName,
    pub input: PathBuf,
    pub start: Timestamp,
    pub end: Timestamp,
    pub output: PathBuf,
}

impl ClipJob {
    pub fn into_ffmpeg_command(&self) -> FfmpegCommand {
        let mut command = FfmpegCommand::new();
        command
            .hide_banner()
            .overwrite()
            .args(["-loglevel", "error"])
            .args(["-ss", &self.start.to_string()])
            .args(["-to", &self.end.to_string()])
            .input(&self.input)
            .map("0")
            .args(["-map_chapters", "-1"])
            .args(["-c", "copy"])
            .args(["-avoid_negative_ts", "make_zero"])
            .output(&self.output);
        command
    }
}

// We can't use HashMap since fuzzy equality has no canonical hash key,
// and BTreeMap requires a total order (Ord). Linear search is fast enough
// for typical concert / playlist chapter counts.
#[derive(Debug, Default, Clone)]
pub struct SongMap(pub Vec<(SongName, Vec<Song>)>);

impl SongMap {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, id: &SongName, song: Song) {
        match self.0.iter_mut().find(|(existing, _)| existing == id) {
            Some((_, songs)) => songs.push(song),
            None => self.0.push((id.clone(), vec![song])),
        }
    }

    pub fn push_with_threshold(&mut self, id: &SongName, song: Song, threshold: f64) {
        match self
            .0
            .iter_mut()
            .find(|(existing, _)| existing.fuzzy_eq(id, threshold))
        {
            Some((_, songs)) => songs.push(song),
            None => self.0.push((id.clone(), vec![song])),
        }
    }

    pub fn add_video(&mut self, video: Video) {
        let (path, chapters) = video.into_parts();
        for marker in chapters {
            let song_name = marker.song.clone();
            self.push(
                &song_name,
                Song {
                    path: path.clone(),
                    marker,
                },
            );
        }
    }

    pub fn add_video_with_threshold(&mut self, video: Video, threshold: f64) {
        let (path, chapters) = video.into_parts();
        for marker in chapters {
            let song_name = marker.song.clone();
            self.push_with_threshold(
                &song_name,
                Song {
                    path: path.clone(),
                    marker,
                },
                threshold,
            );
        }
    }

    pub fn entries(&self) -> &[(SongName, Vec<Song>)] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Build the ordered list of clip jobs with layout:
    /// `<directory>/<sanitized_song_name>/<video_stem><postfix>.<ext>`
    pub fn plan(&self, postfix: &str, directory: &Path) -> Vec<ClipJob> {
        let mut jobs = Vec::new();
        let mut used_outputs = HashSet::new();

        for (name, songs) in &self.0 {
            let song_dir = directory.join(sanitize_path_component(name.as_str()));

            for song in songs {
                let output = unique_output_path(&song_dir, &song.path, postfix, &mut used_outputs);
                jobs.push(ClipJob {
                    song_name: name.clone(),
                    input: song.path.clone(),
                    start: song.marker.start,
                    end: song.marker.end,
                    output,
                });
            }
        }

        jobs
    }

    pub fn compile(
        self,
        postfix: impl AsRef<str>,
        directory: impl AsRef<Path>,
    ) -> Result<Vec<PathBuf>, CompileError> {
        let jobs = self.plan(postfix.as_ref(), directory.as_ref());
        let mut outputs = Vec::with_capacity(jobs.len());

        for job in jobs {
            if let Some(parent) = job.output.parent() {
                std::fs::create_dir_all(parent).map_err(|source| {
                    CompileError::CreateDirectory {
                        path: parent.to_path_buf(),
                        source,
                    }
                })?;
            }

            let mut command = job.into_ffmpeg_command();
            let output = command.as_inner_mut().output().map_err(|source| {
                CompileError::SpawnFfmpeg {
                    input: job.input.clone(),
                    output: job.output.clone(),
                    source,
                }
            })?;

            if !output.status.success() {
                return Err(CompileError::FfmpegFailed {
                    input: job.input,
                    output: job.output,
                    code: output.status.code(),
                    stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
                });
            }

            outputs.push(job.output);
        }

        Ok(outputs)
    }
}

impl FromIterator<Video> for SongMap {
    fn from_iter<T: IntoIterator<Item = Video>>(iter: T) -> Self {
        let mut map = Self::new();
        for video in iter {
            map.add_video(video);
        }
        map
    }
}

pub(crate) fn sanitize_path_component(name: &str) -> String {
    let mut sanitized = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
            )
        {
            sanitized.push('_');
        } else {
            sanitized.push(ch);
        }
    }

    let trimmed = sanitized.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if trimmed.is_empty() {
        "untitled".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn unique_output_path(
    song_dir: &Path,
    video_path: &Path,
    postfix: &str,
    used_outputs: &mut HashSet<PathBuf>,
) -> PathBuf {
    let stem = video_path
        .file_stem()
        .map(|s| s.to_string_lossy())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "clip".into());
    let extension = video_path.extension().map(|e| e.to_string_lossy());

    let build_candidate = |suffix_num: Option<usize>| -> PathBuf {
        let mut filename = format!("{stem}{postfix}");
        if let Some(n) = suffix_num {
            filename.push_str(&format!("_{n}"));
        }
        if let Some(ext) = &extension {
            filename.push('.');
            filename.push_str(ext);
        }
        song_dir.join(filename)
    };

    let first = build_candidate(None);
    if used_outputs.insert(first.clone()) {
        return first;
    }

    for n in 2usize.. {
        let candidate = build_candidate(Some(n));
        if used_outputs.insert(candidate.clone()) {
            return candidate;
        }
    }

    unreachable!("infinite counter yields an unused path")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn marker(start_secs: u64, end_secs: u64, title: &str) -> ChapterMarker {
        ChapterMarker {
            start: Timestamp::new(Duration::from_secs(start_secs)),
            end: Timestamp::new(Duration::from_secs(end_secs)),
            song: SongName::from(title),
        }
    }

    #[test]
    fn groups_fuzzy_matching_songs_across_videos() {
        let v1 = Video::from_chapters(
            PathBuf::from("/videos/live_day1.mkv"),
            vec![
                marker(0, 200, "秒針を噛む"),
                marker(200, 420, "Obenkyou Shitoiteyo"),
            ],
        );
        let v2 = Video::from_chapters(
            PathBuf::from("/videos/live_day2.mp4"),
            vec![
                marker(10, 215, "秒針を噛む。"),
                marker(215, 430, "Obenkyo Shitoiteyo"),
            ],
        );

        let map: SongMap = [v1, v2].into_iter().collect();
        assert_eq!(map.len(), 2);
        assert_eq!(map.entries()[0].0.as_str(), "秒針を噛む");
        assert_eq!(map.entries()[0].1.len(), 2);
        assert_eq!(map.entries()[1].0.as_str(), "Obenkyou Shitoiteyo");
        assert_eq!(map.entries()[1].1.len(), 2);
    }

    #[test]
    fn plans_subdirectory_per_song_with_postfix_and_deduplication() {
        let video = Video::from_chapters(
            PathBuf::from("concerts/tour_2025.mkv"),
            vec![
                marker(0, 180, "A/B: Encore?"),
                marker(600, 780, "A/B: Encore?"),
            ],
        );

        let mut map = SongMap::new();
        map.add_video(video);

        let jobs = map.plan("_cut", Path::new("out"));
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].input, PathBuf::from("concerts/tour_2025.mkv"));
        assert_eq!(
            jobs[0].output,
            PathBuf::from("out/A_B_ Encore_/tour_2025_cut.mkv")
        );
        assert_eq!(
            jobs[1].output,
            PathBuf::from("out/A_B_ Encore_/tour_2025_cut_2.mkv")
        );
    }

    #[test]
    fn sanitizes_dangerous_path_components() {
        assert_eq!(sanitize_path_component(".."), "untitled");
        assert_eq!(sanitize_path_component("   "), "untitled");
        assert_eq!(sanitize_path_component("a/b\\c:d"), "a_b_c_d");
        assert_eq!(sanitize_path_component(".hidden."), "hidden");
    }
}
