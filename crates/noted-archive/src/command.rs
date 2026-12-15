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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn command_timeout_removes_the_private_output_directory() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("output-path");
        let ready = dir.path().join("ready");
        let script =
            r#"printf started > "$1" && printf '%s' "$1" > "$2" && : > "$3" && exec sleep 30"#;
        let argv = [
            "/bin/sh",
            "-c",
            script,
            "fixture",
            "{out}",
            record.to_str().unwrap(),
            ready.to_str().unwrap(),
        ]
        .map(str::to_owned);
        let timeout = noted_core::limits::ARCHIVE_TIMEOUT;
        // Expire the injected clock only after the helper has written its output and path.
        let result = run(
            &argv,
            &Url::parse("https://site.test/").unwrap(),
            1024,
            || {
                if ready.exists() {
                    Err(ArchiveError::Timeout(timeout))
                } else {
                    Ok(timeout)
                }
            },
        );
        assert!(
            matches!(result, Err(ArchiveError::Timeout(_))),
            "{script}: {result:?}"
        );
        let path = fs::read_to_string(record).unwrap();
        let output_dir = Path::new(&path).parent().unwrap();
        assert!(
            !output_dir.exists(),
            "{script}: {result:?} left {output_dir:?}"
        );
    }
}
