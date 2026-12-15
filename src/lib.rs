pub mod ffmetadata;
pub mod fuzzy;
pub mod lrc;
pub mod probe;
pub mod song_map;
pub mod srt;
pub mod video;

pub use ffmetadata::{ChapterParseError, FFmetadata, FFmetadataGrammarError, FFmetadataParseError};
pub use fuzzy::{
    DEFAULT_SIMILARITY_THRESHOLD, SongName, fuzzy_match, fuzzy_match_with_threshold,
    normalize_song_name, similarity,
};
pub use lrc::{format_lrc_timestamp, subtitles_to_lrc};
pub use probe::{
    MediaProbe, ProbeError, audio_extension_for_codec, is_text_subtitle_codec, parse_ffmpeg_stderr,
    probe_media,
};
pub use song_map::{
    AudioFormat, ClipJob, ClipOutput, CompileError, OutputMode, Song, SongMap, WrittenClip,
};
pub use srt::{
    Srt, SrtBlockParseError, SrtGrammarError, SrtParseError, SrtTimestampParseError, Subtitle,
    SubtitleLoadError, extract_embedded_srt, find_neighboring_srt, load_subtitles_for_video,
};
pub use video::{ChapterMarker, Timestamp, Video, VideoError};
