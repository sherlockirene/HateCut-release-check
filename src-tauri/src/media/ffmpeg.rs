use crate::live::{Error, Result};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::NamedTempFile;

fn io_error(error: std::io::Error) -> Error {
    Error::new("MEDIA_IO", error.to_string())
}

pub(crate) fn executables(tool: &str) -> impl Iterator<Item = PathBuf> + '_ {
    let system_paths = [
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/opt/local/bin"),
    ];
    let bundled = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("PodcastMedia"));
    crate::components::active("media")
        .into_iter()
        .chain(bundled.filter(|dir| dir.join("ffmpeg").is_file() && dir.join("ffprobe").is_file()))
        .chain(system_paths)
        .map(move |dir| dir.join(tool))
        .chain(std::iter::once(PathBuf::from(tool)))
}

fn tool_missing(tool: &str) -> Error {
    Error::new(
        "MEDIA_TOOL_MISSING",
        format!("未找到 {tool}。请安装 FFmpeg（包含 ffprobe），或重新安装带媒体工具的内测包。"),
    )
}

pub(crate) fn run(tool: &str, args: &[&std::ffi::OsStr]) -> Result<Output> {
    let _usage = crate::components::usage_guard()?;
    for executable in executables(tool) {
        match Command::new(executable).args(args).output() {
            Ok(output) if output.status.success() => return Ok(output),
            Ok(output) => {
                let details = String::from_utf8_lossy(&output.stderr);
                return Err(Error::new(
                    if tool == "ffprobe" {
                        "MEDIA_PROBE_FAILED"
                    } else {
                        "MKV_EXTRACT_FAILED"
                    },
                    format!(
                        "媒体处理失败。{tool}：{}",
                        details.lines().take(3).collect::<Vec<_>>().join(" ")
                    ),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(error)),
        }
    }
    Err(tool_missing(tool))
}

pub(crate) fn encode_pcm(
    args: &[&std::ffi::OsStr],
    write_pcm: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    let mut diagnostic = tempfile::tempfile().map_err(io_error)?;
    let _usage = crate::components::usage_guard()?;
    for executable in executables("ffmpeg") {
        let mut child = match Command::new(executable)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::from(diagnostic.try_clone().map_err(io_error)?))
            .spawn()
        {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(error)),
        };
        let mut stdin = child.stdin.take().unwrap();
        let result = write_pcm(&mut stdin);
        drop(stdin);
        let status = child.wait().map_err(io_error)?;
        if !status.success() {
            use std::io::Seek;
            diagnostic.rewind().map_err(io_error)?;
            let mut message = Vec::new();
            diagnostic
                .take(4096)
                .read_to_end(&mut message)
                .map_err(io_error)?;
            return Err(Error::new(
                "OUTPUT_IO",
                format!(
                    "FFmpeg WAV 封装失败：{}",
                    String::from_utf8_lossy(&message).trim()
                ),
            ));
        }
        return result;
    }
    Err(tool_missing("ffmpeg"))
}

pub(crate) fn decode_pcm<T>(
    args: &[&std::ffi::OsStr],
    read_pcm: impl FnOnce(&mut dyn Read) -> Result<T>,
) -> Result<T> {
    let mut diagnostic = tempfile::tempfile().map_err(io_error)?;
    let _usage = crate::components::usage_guard()?;
    for executable in executables("ffmpeg") {
        let mut child = match Command::new(executable)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(diagnostic.try_clone().map_err(io_error)?))
            .spawn()
        {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(error)),
        };
        let mut pipe = child.stdout.take().unwrap();
        let result = read_pcm(&mut pipe);
        drop(pipe);
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(io_error)?;
        let value = result?;
        if !status.success() {
            use std::io::Seek;
            diagnostic.rewind().map_err(io_error)?;
            let mut message = Vec::new();
            diagnostic
                .take(4096)
                .read_to_end(&mut message)
                .map_err(io_error)?;
            return Err(Error::new(
                "MKV_EXTRACT_FAILED",
                format!(
                    "媒体解码失败。FFmpeg：{}",
                    String::from_utf8_lossy(&message).trim(),
                ),
            ));
        }
        return Ok(value);
    }
    Err(tool_missing("ffmpeg"))
}

pub(crate) fn extract_audio(input: &Path) -> Result<Vec<u8>> {
    fn word(value: &str) -> &std::ffi::OsStr {
        std::ffi::OsStr::new(value)
    }
    let track = crate::media::probe(input)
        .map_err(|error| {
            if error.code == "MEDIA_NO_AUDIO" {
                Error::new("MKV_NO_AUDIO", error.message)
            } else {
                error
            }
        })?
        .primary_stream_index;
    let stream = format!("0:{track}");
    let result = NamedTempFile::new().map_err(io_error)?;
    run(
        "ffmpeg",
        &[
            word("-nostdin"),
            word("-hide_banner"),
            word("-loglevel"),
            word("error"),
            word("-y"),
            word("-protocol_whitelist"),
            word("file,pipe"),
            word("-i"),
            input.as_os_str(),
            word("-map"),
            word(&stream),
            word("-af"),
            word("aresample=24000:async=1:first_pts=0"),
            word("-ac"),
            word("2"),
            word("-c:a"),
            word("pcm_s16le"),
            word("-f"),
            word("wav"),
            result.path().as_os_str(),
        ],
    )?;
    std::fs::read(result.path()).map_err(io_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_a_real_mkv_and_reports_a_container_without_audio() {
        fn word(value: &str) -> &std::ffi::OsStr {
            std::ffi::OsStr::new(value)
        }
        let sample = NamedTempFile::new().unwrap();
        let args = [
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440",
            "-t",
            "0.25",
            "-c:a",
            "pcm_s16le",
            "-f",
            "matroska",
        ];
        let mut arguments = args.iter().map(|value| word(value)).collect::<Vec<_>>();
        arguments.push(sample.path().as_os_str());
        if let Err(error) = run("ffmpeg", &arguments) {
            if error.code == "MEDIA_TOOL_MISSING" {
                return;
            }
            panic!("{error:?}");
        }
        let wave = extract_audio(sample.path()).unwrap();
        assert_eq!(&wave[..4], b"RIFF");
        assert!(wave.len() > 23_000);
        let video = NamedTempFile::new().unwrap();
        let args = [
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=s=16x16",
            "-t",
            "0.1",
            "-c:v",
            "ffv1",
            "-f",
            "matroska",
        ];
        let mut arguments = args.iter().map(|value| word(value)).collect::<Vec<_>>();
        arguments.push(video.path().as_os_str());
        run("ffmpeg", &arguments).unwrap();
        assert_eq!(
            extract_audio(video.path()).unwrap_err().code,
            "MKV_NO_AUDIO"
        );
    }
}
