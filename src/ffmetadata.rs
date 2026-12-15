use std::str::FromStr;
use std::time::Duration;

use pest::Parser;
use pest_derive::Parser;

use crate::fuzzy::SongName;
use crate::video::{ChapterMarker, Timestamp};

const DEFAULT_TIMEBASE: (u64, u64) = (1, 1_000_000_000);
const NANOS_PER_SEC: u128 = 1_000_000_000;

#[derive(Debug, Clone, PartialEq, Parser)]
#[grammar = "ffmetadata.pest"]
pub struct FFmetadata(pub Vec<ChapterMarker>);

error_set::error_set! {
    FFmetadataParseError := FFmetadataGrammarError || ChapterParseError

    FFmetadataGrammarError := {
        #[display("failed to parse FFMETADATA1 input: {0}")]
        InvalidFile(Box<pest::error::Error<Rule>>),
    }

    ChapterParseError := {
        #[display("chapter {index} is missing required field `{field}`")]
        MissingField { index: usize, field: &'static str },
        #[display("chapter {index} has invalid timebase `{value}`")]
        InvalidTimebase { index: usize, value: String },
        #[display("chapter {index} has zero denominator in timebase")]
        ZeroTimebaseDenominator { index: usize },
        #[display("chapter {index} has invalid timestamp `{value}` for `{field}`")]
        InvalidTimestamp {
            index: usize,
            field: &'static str,
            value: String,
        },
        #[display("chapter {index} has negative timestamp {value} for `{field}`")]
        NegativeTimestamp {
            index: usize,
            field: &'static str,
            value: i64,
        },
        #[display("chapter {index} timestamp overflows Duration")]
        TimestampOverflow { index: usize },
        #[display("chapter {index} ends before it starts ({end:?} < {start:?})")]
        EndBeforeStart {
            index: usize,
            start: Duration,
            end: Duration,
        },
    }
}

impl FromStr for FFmetadata {
    type Err = FFmetadataParseError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut parsed =
            Self::parse(Rule::file, input).map_err(|err| FFmetadataGrammarError::InvalidFile(Box::new(err)))?;
        let file_pair = parsed
            .next()
            .expect("the `file` rule always produces a pair");

        let mut chapters = Vec::new();
        let mut section = Section::Global;
        let mut chapter_index = 0usize;

        for pair in file_pair.into_inner() {
            match pair.as_rule() {
                Rule::section_header => {
                    if let Section::Chapter(builder) =
                        std::mem::replace(&mut section, Section::Other)
                    {
                        chapters.push(builder.build(chapter_index)?);
                    }

                    let name = pair
                        .into_inner()
                        .next()
                        .expect("section_header always contains section_name")
                        .as_str();
                    if name.eq_ignore_ascii_case("CHAPTER") {
                        chapter_index += 1;
                        section = Section::Chapter(ChapterBuilder::default());
                    } else {
                        section = Section::Other;
                    }
                }
                Rule::entry => {
                    if let Section::Chapter(builder) = &mut section {
                        let mut parts = pair.into_inner();
                        let raw_key = parts
                            .next()
                            .expect("entry always contains key")
                            .as_str();
                        let raw_value = parts
                            .next()
                            .expect("entry always contains value")
                            .as_str();

                        let key = unescape_ffmetadata(raw_key);
                        let value = unescape_ffmetadata(raw_value);
                        builder.set(&key, value);
                    }
                }
                Rule::header | Rule::comment | Rule::EOI => {}
                _ => {}
            }
        }

        if let Section::Chapter(builder) = section {
            chapters.push(builder.build(chapter_index)?);
        }

        Ok(Self(chapters))
    }
}

enum Section {
    Global,
    Chapter(ChapterBuilder),
    Other,
}

#[derive(Default)]
struct ChapterBuilder {
    timebase: Option<String>,
    start: Option<String>,
    end: Option<String>,
    title: Option<String>,
}

impl ChapterBuilder {
    fn set(&mut self, key: &str, value: String) {
        match key {
            "TIMEBASE" => self.timebase = Some(value),
            "START" => self.start = Some(value),
            "END" => self.end = Some(value),
            other if other.eq_ignore_ascii_case("title") => self.title = Some(value),
            _ => {}
        }
    }

    fn build(self, index: usize) -> Result<ChapterMarker, ChapterParseError> {
        let (num, den) = match self.timebase {
            Some(raw) => parse_timebase(index, &raw)?,
            None => DEFAULT_TIMEBASE,
        };

        let start_raw = self
            .start
            .ok_or(ChapterParseError::MissingField { index, field: "START" })?;
        let end_raw = self
            .end
            .ok_or(ChapterParseError::MissingField { index, field: "END" })?;
        let title = self
            .title
            .ok_or(ChapterParseError::MissingField { index, field: "title" })?;

        let start = parse_ticks(index, "START", &start_raw, num, den)?;
        let end = parse_ticks(index, "END", &end_raw, num, den)?;

        if end < start {
            return Err(ChapterParseError::EndBeforeStart { index, start, end });
        }

        Ok(ChapterMarker {
            start: Timestamp::new(start),
            end: Timestamp::new(end),
            song: SongName::new(title),
        })
    }
}

fn parse_timebase(index: usize, raw: &str) -> Result<(u64, u64), ChapterParseError> {
    let trimmed = raw.trim();
    let (num_str, den_str) = match trimmed.split_once('/') {
        Some((n, d)) if !d.contains('/') => (n.trim(), d.trim()),
        Some(_) => {
            return Err(ChapterParseError::InvalidTimebase {
                index,
                value: raw.to_owned(),
            });
        }
        None => (trimmed, "1"),
    };

    let num: u64 = num_str.parse().map_err(|_| ChapterParseError::InvalidTimebase {
        index,
        value: raw.to_owned(),
    })?;
    let den: u64 = den_str.parse().map_err(|_| ChapterParseError::InvalidTimebase {
        index,
        value: raw.to_owned(),
    })?;

    if den == 0 {
        return Err(ChapterParseError::ZeroTimebaseDenominator { index });
    }
    if num == 0 {
        return Err(ChapterParseError::InvalidTimebase {
            index,
            value: raw.to_owned(),
        });
    }

    Ok((num, den))
}

fn parse_ticks(
    index: usize,
    field: &'static str,
    raw: &str,
    num: u64,
    den: u64,
) -> Result<Duration, ChapterParseError> {
    let ticks: i64 = raw
        .trim()
        .parse()
        .map_err(|_| ChapterParseError::InvalidTimestamp {
            index,
            field,
            value: raw.to_owned(),
        })?;

    if ticks < 0 {
        return Err(ChapterParseError::NegativeTimestamp {
            index,
            field,
            value: ticks,
        });
    }

    ticks_to_duration(index, ticks as u64, num, den)
}

fn ticks_to_duration(
    index: usize,
    ticks: u64,
    num: u64,
    den: u64,
) -> Result<Duration, ChapterParseError> {
    let den = u128::from(den);
    let scaled = u128::from(ticks)
        .checked_mul(u128::from(num))
        .and_then(|v| v.checked_mul(NANOS_PER_SEC))
        .and_then(|v| v.checked_add(den / 2))
        .ok_or(ChapterParseError::TimestampOverflow { index })?;

    let total_nanos = scaled / den;
    let secs = u64::try_from(total_nanos / NANOS_PER_SEC)
        .map_err(|_| ChapterParseError::TimestampOverflow { index })?;
    let subsec_nanos = (total_nanos % NANOS_PER_SEC) as u32;

    Ok(Duration::new(secs, subsec_nanos))
}

fn unescape_ffmetadata(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\r') => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                        out.push('\n');
                    } else {
                        out.push('\r');
                    }
                }
                Some(escaped) => out.push(escaped),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multiple_chapters_with_global_and_stream_metadata() {
        let input = "\
;FFMETADATA1
major_brand=isom
encoder=Lavf61.7.100
# a comment line

[CHAPTER]
TIMEBASE=1/1000
START=0
END=185250
title=秒針を噛む
extra_tag=ignored

[CHAPTER]
TIMEBASE=1/1000000000
START=185250000000
END=412000000000
TITLE=お勉強しといてよ

[STREAM]
title=Video Track
";

        let FFmetadata(chapters) = FFmetadata::from_str(input).unwrap();
        assert_eq!(chapters.len(), 2);

        assert_eq!(chapters[0].start, Timestamp::ZERO);
        assert_eq!(chapters[0].end, Timestamp::new(Duration::from_millis(185_250)));
        assert_eq!(chapters[0].song.as_str(), "秒針を噛む");

        assert_eq!(
            chapters[1].start,
            Timestamp::new(Duration::from_millis(185_250))
        );
        assert_eq!(chapters[1].end, Timestamp::new(Duration::from_secs(412)));
        assert_eq!(chapters[1].song.as_str(), "お勉強しといてよ");
    }

    #[test]
    fn unescapes_ffmetadata_special_characters_and_multiline_titles() {
        let input = "\
;FFMETADATA1
[CHAPTER]
TIMEBASE=1/1000
START=1000
END=5000
title=a\\=b\\;c\\#d\\\\e\\\nf
";

        let FFmetadata(chapters) = FFmetadata::from_str(input).unwrap();
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].song.as_str(), "a=b;c#d\\e\nf");
    }

    #[test]
    fn defaults_timebase_to_nanoseconds_when_omitted() {
        let input = "\
;FFMETADATA1
[CHAPTER]
START=1000000000
END=2500000000
title=Default Timebase
";

        let FFmetadata(chapters) = FFmetadata::from_str(input).unwrap();
        assert_eq!(chapters[0].start, Timestamp::new(Duration::from_secs(1)));
        assert_eq!(chapters[0].end, Timestamp::new(Duration::from_millis(2_500)));
    }

    #[test]
    fn handles_crlf_and_empty_chapter_list() {
        let input = ";FFMETADATA1\r\nencoder=Lavf\r\n";
        let FFmetadata(chapters) = FFmetadata::from_str(input).unwrap();
        assert!(chapters.is_empty());
    }

    #[test]
    fn rejects_invalid_chapters() {
        let missing_title = ";FFMETADATA1\n[CHAPTER]\nSTART=0\nEND=100\n";
        assert!(matches!(
            FFmetadata::from_str(missing_title),
            Err(FFmetadataParseError::MissingField {
                index: 1,
                field: "title"
            })
        ));

        let end_before_start =
            ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=500\nEND=100\ntitle=Bad\n";
        assert!(matches!(
            FFmetadata::from_str(end_before_start),
            Err(FFmetadataParseError::EndBeforeStart { index: 1, .. })
        ));

        let zero_den =
            ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/0\nSTART=0\nEND=100\ntitle=Bad\n";
        assert!(matches!(
            FFmetadata::from_str(zero_den),
            Err(FFmetadataParseError::ZeroTimebaseDenominator { index: 1 })
        ));

        let missing_header = "[CHAPTER]\nSTART=0\nEND=100\ntitle=No Header\n";
        assert!(matches!(
            FFmetadata::from_str(missing_header),
            Err(FFmetadataParseError::InvalidFile(_))
        ));
    }
}
