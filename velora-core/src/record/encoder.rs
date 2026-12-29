//! How ffmpeg is asked to compress, and the program itself, which comes with Velora.
//!
//! It is another program, and not a part of this one: it only talks to it through its command line and what it reads.

use super::Layout;
use crate::config::RecordOptions;
use crate::{log, process};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

const PROGRAM: &str = "velora-ffmpeg.exe";

pub fn program() -> Option<PathBuf> {
    // Tests run from a folder of their own, where it is not.
    let kept = || Path::new(env!("CARGO_MANIFEST_DIR")).join("../velora-capture/ffmpeg").join(PROGRAM);
    process::component(PROGRAM).or_else(|| cfg!(debug_assertions).then(kept).filter(|p| p.exists()))
}

/// Starts ffmpeg, without a console.
pub fn ffmpeg() -> Result<Command, String> {
    let mut command = Command::new(program().ok_or(format!("{PROGRAM} is missing"))?);
    command.args(["-hide_banner", "-loglevel", "warning", "-nostdin", "-y"]).creation_flags(CREATE_NO_WINDOW.0);
    Ok(command)
}

/// What ffmpeg says is kept, in case it fails.
pub fn listen(child: &mut Child) -> Arc<Mutex<String>> {
    let said = Arc::new(Mutex::new(String::new()));
    if let Some(from) = child.stderr.take() {
        let to = said.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(from).split(b'\n').map_while(Result::ok) {
                let mut said = to.lock().unwrap();
                // The end is what matters.
                if said.len() > 8000 {
                    said.clear();
                }
                said.push_str(String::from_utf8_lossy(&line).trim_end());
                said.push('\n');
            }
        });
    }
    said
}

/// How much may be lost, as x264 counts it.
pub fn loss(options: &RecordOptions) -> u32 {
    match options.quality.as_str() {
        "high" => 17,
        "small" => 28,
        "tiny" => 33,
        "custom" => options.loss.round().clamp(0.0, 51.0) as u32,
        _ => 23,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    H265,
}

pub fn codec(options: &RecordOptions) -> Codec {
    if options.codec == "h265" { Codec::H265 } else { Codec::H264 }
}

/// What does the work: the processor, or one of the ways each graphics card has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Engine {
    Processor,
    Nvidia,
    Amd,
    /// Whatever Windows finds, such as that of Intel.
    Windows,
}

pub const CARDS: [Engine; 3] = [Engine::Nvidia, Engine::Amd, Engine::Windows];

/// Millions of pixels a second for each thread of the processor, measured with a screen in 4K. The best is left for
/// last: each one gives larger files than the next.
const X264: [(&str, f64); 3] = [("ultrafast", 38.0), ("superfast", 30.0), ("veryfast", 27.0)];
const X265: f64 = 5.0;

fn threads() -> f64 {
    std::thread::available_parallelism().map_or(4, |n| n.get()) as f64
}

fn load((w, h): (u32, u32), fps: u32) -> f64 {
    w as f64 * h as f64 * fps as f64 / 1e6
}

/// Whether the processor can compress it while it is recorded. If not, it is done when it ends.
pub fn keeps_up(codec: Codec, engine: Engine, size: (u32, u32), fps: u32) -> bool {
    codec == Codec::H264 || engine != Engine::Processor || load(size, fps) * 1.5 <= X265 * threads()
}

/// How hard x264 may work without falling behind.
fn pace(size: (u32, u32), fps: u32, threads: f64) -> &'static str {
    let enough = |(_, speed): &&(&str, f64)| load(size, fps) * 1.6 <= speed * threads;
    X264.iter().rev().find(enough).unwrap_or(&X264[0]).0
}

/// The options that compress. `live` when it has to keep up with the screen.
pub fn compress(codec: Codec, engine: Engine, loss: u32, size: (u32, u32), fps: u32, live: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut say = |text: &str| out.extend(text.split(' ').map(str::to_owned));
    match (engine, codec) {
        (Engine::Processor, Codec::H264) => say(&format!("-c:v libx264 -preset {} -crf {loss}", if live { pace(size, fps, threads()) } else { "faster" })),
        // The same number loses less here.
        (Engine::Processor, Codec::H265) => {
            say(&format!("-c:v libx265 -preset {} -crf {}", if live { "ultrafast" } else { "veryfast" }, (loss + 5).min(51)));
            say("-x265-params log-level=error");
        }
        (Engine::Nvidia, _) => {
            let (name, more) = if codec == Codec::H264 { ("h264_nvenc", 4) } else { ("hevc_nvenc", 6) };
            say(&format!("-c:v {name} -preset p5 -tune hq -rc vbr -cq {} -b:v 0 -spatial-aq 1", (loss + more).min(51)));
        }
        (Engine::Amd, _) => {
            let (name, more) = if codec == Codec::H264 { ("h264_amf", 4) } else { ("hevc_amf", 6) };
            say(&format!("-c:v {name} -quality quality -rc qvbr -qvbr_quality_level {}", (loss + more).min(51)));
        }
        (Engine::Windows, _) => {
            let name = if codec == Codec::H264 { "h264_mf" } else { "hevc_mf" };
            // This one counts how good it is, out of a hundred.
            say(&format!("-c:v {name} -hw_encoding 1 -rate_control quality -quality {}", (112 - 2 * loss.min(50)).clamp(12, 95)));
        }
    }
    // A whole picture every eight seconds: enough to move through the video, and screens hardly change.
    say(&format!("-g {}", fps * 8));
    if codec == Codec::H265 {
        // So that Apple devices know it.
        say("-tag:v hvc1");
    }
    out
}

/// A copy that hardly loses anything and costs little, to compress it later.
pub fn draft(fps: u32) -> Vec<String> {
    format!("-c:v libx264 -preset ultrafast -crf 12 -g {}", fps * 2)
        .split(' ')
        .map(str::to_owned)
        .collect()
}

/// Those of high definition video. They are said where they come from: said about what comes out, ffmpeg would convert
/// every frame to what it already is, at eight times the cost.
const COLORS: [&str; 8] = ["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"];

/// What goes in: frames without compressing, and the sound of a pipe.
pub fn input(layout: Layout, (w, h): (u32, u32), fps: u32, sound: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Nothing has to be guessed about it.
    out.extend(["-probesize", "32", "-f", "rawvideo", "-pixel_format", layout.name()].map(str::to_owned));
    if layout == Layout::Nv12 {
        out.extend(COLORS.map(str::to_owned));
    }
    out.extend(["-video_size".into(), format!("{w}x{h}"), "-framerate".into(), fps.to_string(), "-i".into(), "pipe:0".into()]);
    if let Some(pipe) = sound {
        out.extend(["-probesize", "32", "-f", "f32le", "-ar", "48000", "-ch_layout", "stereo", "-i", pipe].map(str::to_owned));
        out.extend(["-map", "0:v", "-map", "1:a", "-c:a", "aac", "-b:a", "160k"].map(str::to_owned));
    }
    if layout == Layout::Bgra {
        out.extend(["-vf", "scale=out_color_matrix=bt709:out_range=tv,format=nv12"].map(str::to_owned));
        out.extend(COLORS.map(str::to_owned));
    }
    out
}

/// An MP4 that can be read even if the computer turns off before it ends, and is as any other when it does.
pub fn output(file: &Path) -> Vec<std::ffi::OsString> {
    vec!["-movflags".into(), "+hybrid_fragmented".into(), "-f".into(), "mp4".into(), file.into()]
}

/// Whether an engine works on this computer, trying it with a few black frames.
pub fn works(engine: Engine, codec: Codec) -> bool {
    let size = (640, 360);
    let run = || -> Result<bool, String> {
        let mut child = ffmpeg()?
            .args(input(Layout::Nv12, size, 30, None))
            .args(compress(codec, engine, 23, size, 30, true))
            .args(["-f", "null", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut to) = child.stdin.take() {
            let frame = vec![128u8; Layout::Nv12.bytes(size)];
            // It may leave before reading them all, and that is the answer.
            let _ = (0..4).try_for_each(|_| to.write_all(&frame));
        }
        Ok(child.wait().map_err(|e| e.to_string())?.success())
    };
    run().unwrap_or_else(|e| {
        log!("{engine:?}: {e}");
        false
    })
}

/// Compresses a video again. `step` hears how far it is, from 0 to 1, and stops it by saying no.
pub fn again(from: &Path, to: &Path, how: &[String], length: f64, mut step: impl FnMut(f32) -> bool) -> Result<(), String> {
    let mut child = ffmpeg()?
        .arg("-i")
        .arg(from)
        .args(["-map", "0:v:0", "-map", "0:a?", "-c:a", "copy"])
        .args(how)
        .args(["-progress", "pipe:1"])
        .args(output(to))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let said = listen(&mut child);
    let mut go = true;
    if let Some(from) = child.stdout.take() {
        for line in BufReader::new(from.take(u64::MAX)).lines().map_while(Result::ok) {
            // In spite of its name, it is in millionths.
            let Some(done) = line.strip_prefix("out_time_ms=").and_then(|t| t.trim().parse::<f64>().ok()) else { continue };
            go = step((done / 1e6 / length.max(0.1)).clamp(0.0, 1.0) as f32);
            if !go {
                let _ = child.kill();
                break;
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if go && status.success() {
        return Ok(());
    }
    let _ = std::fs::remove_file(to);
    Err(if go { said.lock().unwrap().trim().to_owned() } else { String::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn has(list: &[String], name: &str, value: &str) -> bool {
        list.windows(2).any(|w| w[0] == name && w[1] == value)
    }

    #[test]
    fn the_quality_is_the_one_that_was_chosen() {
        let mut options = Config::default().record;
        let of = |options: &RecordOptions| loss(options);
        let levels: Vec<u32> = ["high", "balanced", "small", "tiny"]
            .iter()
            .map(|q| {
                options.quality = (*q).into();
                of(&options)
            })
            .collect();
        assert!(levels.is_sorted() && levels[0] < levels[3], "{levels:?}");
        (options.quality, options.loss) = ("custom".into(), 31.4);
        assert_eq!(of(&options), 31);
        let how = compress(codec(&options), Engine::Processor, 31, (1920, 1080), 30, true);
        assert!(has(&how, "-c:v", "libx264") && has(&how, "-crf", "31"));
        options.codec = "h265".into();
        let how = compress(codec(&options), Engine::Nvidia, 31, (1920, 1080), 30, true);
        assert!(has(&how, "-c:v", "hevc_nvenc") && has(&how, "-cq", "37") && has(&how, "-tag:v", "hvc1"));
    }

    #[test]
    fn it_works_less_hard_when_there_is_more_to_do() {
        assert_eq!(pace((1920, 1080), 30, 8.0), "veryfast");
        assert_eq!(pace((3840, 2160), 30, 24.0), "veryfast");
        assert_eq!(pace((3840, 2160), 60, 8.0), "ultrafast");
        assert!(keeps_up(Codec::H264, Engine::Processor, (7680, 4320), 60));
        assert!(!keeps_up(Codec::H265, Engine::Processor, (7680, 4320), 60));
        assert!(keeps_up(Codec::H265, Engine::Nvidia, (7680, 4320), 60));
    }
}
