use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use chapter_split::{DEFAULT_SIMILARITY_THRESHOLD, SongMap, Video};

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

    /// Print the planned clips without creating directories or invoking ffmpeg.
    #[arg(long)]
    dry_run: bool,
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
    let mut song_map = SongMap::new();

    for input in cli.inputs {
        let video = Video::new(input).map_err(|err| err.to_string())?;
        song_map.add_video_with_threshold(video, cli.threshold);
    }

    if song_map.is_empty() {
        println!("No chapters found in the provided input videos.");
        return Ok(());
    }

    let plan = song_map.plan(&cli.postfix, &cli.output);
    if cli.dry_run {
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
        }
        return Ok(());
    }

    let group_count = song_map.len();
    let written = song_map
        .compile(&cli.postfix, &cli.output)
        .map_err(|err| err.to_string())?;

    println!(
        "Wrote {} clip(s) across {} song group(s) into {}:",
        written.len(),
        group_count,
        cli.output.display()
    );
    for path in written {
        println!("  {}", path.display());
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
