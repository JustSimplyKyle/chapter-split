use std::fmt::Write;
use std::time::Duration;

use crate::srt::Subtitle;
use crate::video::Timestamp;

/// Convert the portion of `subtitles` belonging to `[chapter_start, chapter_end)` into LRC format.
///
/// Timestamps are shifted relative to `chapter_start`. Multi-line cues emit one timestamped line
/// per line of text (`[mm:ss.xx]Line 1\n[mm:ss.xx]Line 2`) for standard bilingual LRC players.
/// Returns `None` when no subtitle lines fall within the chapter.
pub fn subtitles_to_lrc(
    subtitles: &[Subtitle],
    chapter_start: Timestamp,
    chapter_end: Timestamp,
    title: Option<&str>,
) -> Option<String> {
    let start = chapter_start.as_duration();
    let end = chapter_end.as_duration();

    let mut lines_out = String::new();

    for subtitle in subtitles {
        if !belongs_to_chapter(subtitle, start, end) {
            continue;
        }

        let relative = subtitle.start.saturating_sub(start);
        let tag = format_lrc_timestamp(relative);

        for raw_line in subtitle.text.lines() {
            let cleaned = strip_subtitle_markup(raw_line);
            let trimmed = cleaned.trim();
            if !trimmed.is_empty() {
                writeln!(&mut lines_out, "{tag}{trimmed}").ok();
            }
        }
    }

    if lines_out.is_empty() {
        return None;
    }

    let mut output = String::with_capacity(lines_out.len() + 64);
    if let Some(title) = title {
        let single_line = title
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !single_line.is_empty() {
            writeln!(&mut output, "[ti:{single_line}]").ok();
        }
    }
    output.push_str(&lines_out);
    Some(output)
}

fn belongs_to_chapter(subtitle: &Subtitle, start: Duration, end: Duration) -> bool {
    if subtitle.start >= start && subtitle.start < end {
        return true;
    }
    if subtitle.start < start && subtitle.end > start {
        let half = subtitle.end.saturating_sub(subtitle.start) / 2;
        let midpoint = subtitle.start.saturating_add(half);
        return midpoint >= start && midpoint < end;
    }
    false
}

/// Format a `Duration` as `[mm:ss.xx]` (centiseconds, rounded to nearest).
pub fn format_lrc_timestamp(duration: Duration) -> String {
    let total_cs = (duration.as_nanos() + 5_000_000) / 10_000_000;
    let cs = total_cs % 100;
    let total_secs = total_cs / 100;
    let secs = total_secs % 60;
    let mins = total_secs / 60;
    format!("[{mins:02}:{secs:02}.{cs:02}]")
}

/// Strip common SRT HTML tags (`<i>`, `</i>`, `<font ...>`) and ASS override tags (`{\an8}`).
fn strip_subtitle_markup(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // ASS override block: {\...}
        if bytes[i] == b'{'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'\\'
            && let Some(rel_end) = line[i..].find('}')
        {
            i += rel_end + 1;
            continue;
        }

        // HTML tag: <tag ...> or </tag>
        if bytes[i] == b'<'
            && i + 1 < bytes.len()
            && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'/')
            && let Some(rel_end) = line[i..].find('>')
        {
            i += rel_end + 1;
            continue;
        }

        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_lrc_timestamps_with_centisecond_rounding() {
        assert_eq!(format_lrc_timestamp(Duration::ZERO), "[00:00.00]");
        assert_eq!(format_lrc_timestamp(Duration::from_millis(5_234)), "[00:05.23]");
        assert_eq!(format_lrc_timestamp(Duration::from_millis(5_235)), "[00:05.24]");
        assert_eq!(format_lrc_timestamp(Duration::from_millis(59_996)), "[01:00.00]");
        assert_eq!(format_lrc_timestamp(Duration::from_secs(6005)), "[100:05.00]");
    }

    #[test]
    fn slices_shifts_and_repeats_timestamps_for_bilingual_lines() {
        let subtitles = vec![
            // Belongs to previous chapter (ends slightly after 10s, midpoint at 9s).
            Subtitle::new(
                Duration::from_millis(8_000),
                Duration::from_millis(10_050),
                "Previous song tail",
            ),
            // Starts slightly before 10s, midpoint at 11.45s -> belongs to this chapter at 00:00.00.
            Subtitle::new(
                Duration::from_millis(9_900),
                Duration::from_millis(13_000),
                "{\\an8}<i>ずっと真夜中でいいのに。</i>\n永遠是深夜有多好。",
            ),
            // Inside chapter [10s, 30s).
            Subtitle::new(
                Duration::from_millis(15_234),
                Duration::from_millis(19_000),
                "Line A <3\nLine B",
            ),
            // Outside chapter (starts at 30s).
            Subtitle::new(
                Duration::from_secs(30),
                Duration::from_secs(35),
                "Next chapter",
            ),
        ];

        let lrc = subtitles_to_lrc(
            &subtitles,
            Timestamp::new(Duration::from_secs(10)),
            Timestamp::new(Duration::from_secs(30)),
            Some("秒針を噛む"),
        )
        .unwrap();

        assert_eq!(
            lrc,
            "[ti:秒針を噛む]\n\
[00:00.00]ずっと真夜中でいいのに。\n\
[00:00.00]永遠是深夜有多好。\n\
[00:05.23]Line A <3\n\
[00:05.23]Line B\n"
        );
    }

    #[test]
    fn returns_none_when_chapter_has_no_subtitles() {
        let subtitles = vec![Subtitle::new(
            Duration::from_secs(50),
            Duration::from_secs(55),
            "Later",
        )];

        assert_eq!(
            subtitles_to_lrc(
                &subtitles,
                Timestamp::ZERO,
                Timestamp::new(Duration::from_secs(20)),
                Some("Instrumental"),
            ),
            None
        );
    }
}
