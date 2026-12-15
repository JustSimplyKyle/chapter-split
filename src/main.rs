use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, ValueEnum};

use chapter_split::{AudioFormat, DEFAULT_SIMILARITY_THRESHOLD, OutputMode, SongMap, Video};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliAudioFormat {
    /// Detect codec via ffmpeg and stream-copy into its native container.
    Auto,
    M4a,
    Flac,
    Mp3,
    Opus,
    Ogg,
    Wav,
}

impl From<CliAudioFormat> for AudioFormat {
    fn from(format: CliAudioFormat) -> Self {
        match format {
            CliAudioFormat::Auto => Self::Auto,
            CliAudioFormat::M4a => Self::M4a,
            CliAudioFormat::Flac => Self::Flac,
            CliAudioFormat::Mp3 => Self::Mp3,
            CliAudioFormat::Opus => Self::Opus,
            CliAudioFormat::Ogg => Self::Ogg,
            CliAudioFormat::Wav => Self::Wav,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "chapter-split",
    version,
    about = "Split chaptered videos into clips grouped by fuzzy-matched song titles"
)]
struct Cli {
    /// Input video files containing chapter metadata.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,

    /// Output root directory. Clips are written to <output>/<song>/<video_stem><postfix>.<ext>.
    #[arg(short, long)]
    output: PathBuf,

    /// Postfix appended to each source video's file stem before the extension.
    #[arg(short, long, default_value = "")]
    postfix: String,

    /// Fuzzy similarity threshold in [0.0, 1.0] for grouping song names.
    #[arg(short, long, default_value_t = DEFAULT_SIMILARITY_THRESHOLD, value_parser = parse_threshold)]
    threshold: f64,

    /// Convert clips to audio instead of video (container follows ffmpeg's detected audio codec)
    /// and translate neighboring or embedded SRT subtitles into per-clip .lrc files.
    #[arg(short, long)]
    audio: bool,

    /// Audio output format (implies --audio; defaults to `auto`, stream-copying into the native container).
    #[arg(long, value_enum)]
    audio_format: Option<CliAudioFormat>,

    /// Skip translating neighboring/embedded SRT subtitles into .lrc files in audio mode.
    #[arg(long)]
    no_lrc: bool,

    /// Print the planned clips without creating directories or invoking ffmpeg.
    #[arg(long)]
    dry_run: bool,
}

impl Cli {
    fn output_mode(&self) -> OutputMode {
        if self.audio || self.audio_format.is_some() {
            OutputMode::Audio {
                format: self.audio_format.map(Into::into).unwrap_or(AudioFormat::Auto),
                lrc: !self.no_lrc,
            }
        } else {
            OutputMode::Video
        }
    }
}

fn parse_threshold(raw: &str) -> Result<f64, String> {
    let value: f64 = raw
        .parse()
        .map_err(|_| format!("`{raw}` is not a valid floating-point number"))?;
    if !(0.0..=1.0).contains(&value) {
        return Err(format!(
            "threshold must be between 0.0 and 1.0, got {value}"
        ));
    }
    Ok(value)
}

fn run(cli: Cli) -> Result<(), String> {
    let mode = cli.output_mode();
    let mut song_map = SongMap::new();

    for input in cli.inputs {
        let video = Video::new(input).map_err(|err| err.to_string())?;
        song_map.add_video_with_threshold(video, cli.threshold);
    }

    if song_map.is_empty() {
        println!("No chapters found in the provided input videos.");
        return Ok(());
    }

    if cli.dry_run {
        let plan = song_map
            .plan_with_mode(&cli.postfix, &cli.output, mode)
            .map_err(|err| err.to_string())?;
        println!(
            "Planned {} clip(s) across {} song group(s):",
            plan.len(),
            song_map.len()
        );
        for job in &plan {
            println!(
                "  [{} -> {}] {} => {}",
                job.start,
                job.end,
                job.input.display(),
                job.output.display()
            );
            if let Some(lrc) = &job.lrc_output {
                println!("    + lrc => {}", lrc.display());
            }
        }
        return Ok(());
    }

    let group_count = song_map.len();
    let written = song_map
        .compile_with_mode(&cli.postfix, &cli.output, mode)
        .map_err(|err| err.to_string())?;

    println!(
        "Wrote {} clip(s) across {} song group(s) into {}:",
        written.len(),
        group_count,
        cli.output.display()
    );
    for clip in written {
        println!("  {}", clip.media.display());
        if let Some(lrc) = clip.lrc {
            println!("    + {}", lrc.display());
        }
    }

    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
