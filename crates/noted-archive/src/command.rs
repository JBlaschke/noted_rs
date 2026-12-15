use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::process::{Command, Stdio};
use std::time::Duration;
use url::Url;

use crate::ArchiveError;

pub(crate) fn run(
    argv: &[String],
    url: &Url,
    limit: u64,
    time_left: impl Fn() -> Result<Duration, ArchiveError>,
) -> Result<Vec<u8>, ArchiveError> {
    let dir = tempfile::tempdir()?;
    let output = dir.path().join("archive.html");
    let mut command = Command::new(&argv[0]);
    for arg in &argv[1..] {
        match arg.as_str() {
            "{out}" => command.arg(&output),
            "{url}" => command.arg(url.as_str()),
            _ => command.arg(arg),
        };
    }
    time_left()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| ArchiveError::Command(e.to_string()))?;
    let result = (|| {
        loop {
            let remaining = time_left()?;
            match fs::symlink_metadata(&output) {
                Ok(meta) if !meta.is_file() => {
                    return Err(ArchiveError::Command("output is not a regular file".into()));
                }
                Ok(meta) if meta.len() > limit => return Err(ArchiveError::TooLarge { limit }),
                Err(err) if err.kind() != ErrorKind::NotFound => return Err(err.into()),
                _ => (),
            }
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(ArchiveError::Command(status.to_string()));
                }
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(10)));
        }
        let meta =
            fs::symlink_metadata(&output).map_err(|e| ArchiveError::Command(e.to_string()))?;
        if !meta.is_file() || meta.len() == 0 {
            return Err(ArchiveError::Command("no output file".into()));
        }
        if meta.len() > limit {
            return Err(ArchiveError::TooLarge { limit });
        }
        let mut bytes = Vec::new();
        File::open(output)?
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        time_left()?;
        if bytes.len() as u64 > limit {
            return Err(ArchiveError::TooLarge { limit });
        }
        Ok(bytes)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
