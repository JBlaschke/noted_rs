use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use url::Url;

use crate::ArchiveError;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod supervision {
    use super::*;
    use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
    use std::os::unix::process::CommandExt;

    pub(super) fn configure(command: &mut Command) {
        command.process_group(0);
    }

    pub(super) fn exited(child: &mut Child) -> std::io::Result<bool> {
        // Keep even an exited leader waitable: its PID cannot be reused as another group ID.
        let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        let pid = Pid::from_child(child);
        Ok(rustix::io::retry_on_intr(|| waitid(WaitId::Pid(pid), options))?.is_some())
    }

    pub(super) fn stop(child: &mut Child) -> std::io::Result<()> {
        stop_with(child, |group| {
            rustix::io::retry_on_intr(|| kill_process_group(group, Signal::KILL))
        })
    }

    fn stop_with(
        child: &mut Child,
        kill_group: impl FnOnce(Pid) -> rustix::io::Result<()>,
    ) -> std::io::Result<()> {
        // Check that the leader is still our child before addressing its group.
        exited(child)?;
        match kill_group(Pid::from_child(child)) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
            #[cfg(target_os = "macos")]
            Err(rustix::io::Errno::PERM) => verify_denied_group_kill(child),
            Err(err) => Err(err.into()),
        }
    }

    #[cfg(target_os = "macos")]
    fn verify_denied_group_kill(child: &mut Child) -> std::io::Result<()> {
        // The leader may have exited between waitid and kill. Darwin reports EPERM
        // for a zombie-only group, but also for live members we cannot signal.
        let group = Pid::from_child(child);
        if !exited(child)? {
            // Group kill can miss an exiting leader before waitid reports it. Make
            // sure we can stop the child itself before entering a blocking wait.
            match rustix::io::retry_on_intr(|| rustix::process::kill_process(group, Signal::KILL)) {
                Ok(()) | Err(rustix::io::Errno::SRCH) => (),
                Err(err) => return Err(err.into()),
            }
        }
        child.wait()?;
        // Only query after reaping: the ID is no longer ours to signal. If the
        // group disappeared with the leader, there is nothing left to stop.
        if rustix::process::getpriority_pgrp(Some(group)) == Err(rustix::io::Errno::SRCH) {
            return Ok(());
        }
        Err(rustix::io::Errno::PERM.into())
    }

    #[cfg(all(test, target_os = "macos"))]
    mod tests {
        use super::*;

        #[test]
        fn leader_exits_between_ownership_check_and_denied_group_kill() {
            for keep_worker in [false, true] {
                let mut reader = Command::new("/bin/sh");
                reader
                    .args(["-c", "read line; exit 23"])
                    .stdin(Stdio::piped());
                configure(&mut reader);
                let mut leader = reader.spawn().unwrap();
                let worker = keep_worker.then(|| {
                    reader
                        .process_group(Pid::from_child(&leader).as_raw_pid())
                        .spawn()
                        .unwrap()
                });
                let input = leader.stdin.take().unwrap();
                assert!(!exited(&mut leader).unwrap());
                let result = stop_with(&mut leader, |pid| {
                    drop(input);
                    let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
                    rustix::io::retry_on_intr(|| waitid(WaitId::Pid(pid), options)).unwrap();
                    Err(rustix::io::Errno::PERM)
                });
                if let Some(mut worker) = worker {
                    worker.wait().unwrap(); // Closes the worker's stdin.
                    assert_eq!(result.unwrap_err().kind(), ErrorKind::PermissionDenied);
                } else {
                    result.unwrap();
                }
                assert_eq!(leader.wait().unwrap().code(), Some(23));
            }
        }

        #[test]
        fn denied_group_kill_before_leader_is_waitable() {
            use std::os::unix::process::ExitStatusExt;

            let mut reader = Command::new("/bin/sh");
            reader.args(["-c", "read line"]).stdin(Stdio::piped());
            configure(&mut reader);
            let mut leader = reader.spawn().unwrap();
            stop_with(&mut leader, |_| Err(rustix::io::Errno::PERM)).unwrap();
            assert_eq!(leader.wait().unwrap().signal(), Some(Signal::KILL.as_raw()));
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod supervision {
    use super::*;
    pub(super) fn configure(_: &mut Command) {}
    pub(super) fn exited(child: &mut Child) -> std::io::Result<bool> {
        Ok(child.try_wait()?.is_some())
    }
    pub(super) fn stop(child: &mut Child) -> std::io::Result<()> {
        child.kill()
    }
}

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
    supervision::configure(&mut command);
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
            if supervision::exited(&mut child)? {
                return Ok(());
            }
            std::thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    })();
    supervision::stop(&mut child)?;
    let status = child.wait()?;
    result?;
    if !status.success() {
        return Err(ArchiveError::Command(status.to_string()));
    }
    let meta = fs::symlink_metadata(&output).map_err(|e| ArchiveError::Command(e.to_string()))?;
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
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::Path;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn wrapper_workers_release_their_pipe_on_timeout_oversize_and_leader_failure() {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        use std::time::Instant;

        for case in ["timeout", "oversize", "failed leader"] {
            let dir = tempfile::tempdir().unwrap();
            let fifo = dir.path().join("worker-pipe");
            assert!(
                Command::new("mkfifo")
                    .arg(&fifo)
                    .status()
                    .unwrap()
                    .success()
            );
            let pipe = fs::OpenOptions::new()
                .read(true)
                .custom_flags(OFlags::NONBLOCK.bits() as i32)
                .open(&fifo)
                .unwrap();
            // The background worker owns the pipe until killed. EOF proves that it closed,
            // even on hosts where an orphan's zombie PID is not promptly reaped by init.
            let script = r#"
                (exec 3>"$2"; printf R >&3; : > "$2.ready";
                 if [ "$3" = oversize ]; then printf extra > "$1"; fi; exec sleep 30) &
                if [ "$3" = 'failed leader' ]; then
                    while [ ! -f "$2.ready" ]; do sleep 0.01; done
                    exit 23
                fi
                wait"#;
            let argv = [
                "/bin/sh",
                "-c",
                script,
                "fixture",
                "{out}",
                fifo.to_str().unwrap(),
                case,
            ]
            .map(str::to_owned);
            let timeout = noted_core::limits::ARCHIVE_TIMEOUT;
            let start = Instant::now();
            let result = run(&argv, &Url::parse("https://site.test/").unwrap(), 1, || {
                if case == "timeout" && (&pipe).read(&mut [0]).unwrap_or(0) == 1 {
                    return Err(ArchiveError::Timeout(timeout));
                }
                timeout
                    .checked_sub(start.elapsed())
                    .ok_or_else(|| ArchiveError::Command("worker did not start".into()))
            });
            match case {
                "failed leader" => assert!(
                    matches!(&result,Err(ArchiveError::Command(reason)) if reason.contains("23")),
                    "{case}: {result:?}"
                ),
                "timeout" => assert!(
                    matches!(result, Err(ArchiveError::Timeout(_))),
                    "{case}: {result:?}"
                ),
                _ => assert!(
                    matches!(result, Err(ArchiveError::TooLarge { limit: 1 })),
                    "{case}: {result:?}"
                ),
            }
            let stop = Instant::now();
            loop {
                match (&pipe).read(&mut [0]) {
                    Ok(0) => break,
                    Ok(_) => continue,
                    Err(e)
                        if e.kind() == ErrorKind::WouldBlock
                            && stop.elapsed() < Duration::from_secs(3) =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    other => {
                        panic!("{case}: worker still holds its pipe or read failed: {other:?}")
                    }
                }
            }
        }
    }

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
