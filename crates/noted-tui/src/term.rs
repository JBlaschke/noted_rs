//! The terminal: raw mode and the alternate screen, their restoration on exit, panic and
//! Ctrl-C, suspending for an editor, and the clipboard.

use crossterm::{cursor, execute, terminal};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::sync::{Mutex, Once};

type Cleanup = fn() -> io::Result<()>;
static ACTIVE: Mutex<Option<Cleanup>> = Mutex::new(None);

fn install_hook() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            restore();
            previous(panic);
        }));
    });
}

fn leave_screen() -> io::Result<()> {
    let screen = execute!(
        io::stdout(),
        crossterm::event::DisableBracketedPaste,
        terminal::LeaveAlternateScreen,
        cursor::Show
    );
    let raw = terminal::disable_raw_mode();
    screen.and(raw)
}

/// The terminal in TUI mode. Dropping it restores the terminal.
#[derive(Debug)]
pub struct Term {
    #[cfg(unix)]
    interrupted: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(unix)]
    signals: [signal_hook::SigId; 3],
    finishing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(unix)]
    watch: Option<signal_hook::iterator::Handle>,
}

/// How long the main loop has, after SIGTERM or SIGHUP, to leave through its own path.
#[cfg(unix)]
const TAKE_OVER_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

impl Term {
    /// Enters raw mode and the alternate screen and installs the panic hook.
    pub fn enter() -> io::Result<Term> {
        install_hook();
        #[cfg(unix)]
        let interrupted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        // SIGTERM and SIGHUP (also a closed pane) end `run` through the same path as SIGINT, so
        // that a running `git` is stopped and joined before the process ends.
        #[cfg(unix)]
        let signals = {
            use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
            use signal_hook::low_level::unregister;
            let register = |signal| signal_hook::flag::register(signal, interrupted.clone());
            let int = register(SIGINT)?;
            let terminate = register(SIGTERM).inspect_err(|_| {
                unregister(int);
            })?;
            let hup = register(SIGHUP).inspect_err(|_| {
                unregister(int);
                unregister(terminate);
            })?;
            [int, terminate, hup]
        };
        let mut term = Term {
            #[cfg(unix)]
            signals,
            #[cfg(unix)]
            interrupted,
            finishing: std::sync::Arc::default(),
            #[cfg(unix)]
            watch: None,
        };
        term.resume()?;
        Ok(term)
    }

    pub(crate) fn interrupted(&self) -> bool {
        #[cfg(unix)]
        {
            self.interrupted.load(std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// Says that the main loop has ended and is shutting down by itself.
    pub(crate) fn finishing(&self) {
        self.finishing
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Starts the thread that ends the process when SIGTERM or SIGHUP finds the main loop stuck.
    ///
    /// crossterm's `poll` spins for ever once the terminal is gone (it reads end-of-file again
    /// and again), so a flag that the loop checks is never seen then. When the loop has not
    /// started to finish one second after the signal, `stop` is called (it must stop what
    /// runs and wait for it), the terminal is restored and the process exits with 128 plus the
    /// signal, unless the terminal is suspended for an editor (then it only stops what runs and waits
    /// for the loop). A failure to start the thread is not fatal: the flag still works for a live terminal.
    #[cfg(unix)]
    pub(crate) fn watch(&mut self, stop: impl FnOnce() + Send + 'static) {
        use signal_hook::consts::{SIGHUP, SIGTERM};
        let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGHUP]) else {
            return;
        };
        let handle = signals.handle();
        let finishing = self.finishing.clone();
        let spawned = std::thread::Builder::new()
            .name("noted-signals".into())
            .spawn(move || {
                if let Some(signal) = signals.forever().next() {
                    take_over(
                        signal,
                        &finishing,
                        TAKE_OVER_AFTER,
                        is_active,
                        stop,
                        |code| {
                            restore();
                            std::process::exit(code)
                        },
                    );
                }
            });
        if spawned.is_ok() {
            self.watch = Some(handle);
        } else {
            handle.close();
        }
    }

    /// Leaves TUI mode for a while (to run an editor).
    pub fn suspend(&mut self) -> io::Result<()> {
        deactivate()
    }

    /// Enters TUI mode again after [`Term::suspend`].
    pub fn resume(&mut self) -> io::Result<()> {
        terminal::enable_raw_mode()?;
        *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(leave_screen);
        if let Err(err) = execute!(
            io::stdout(),
            terminal::EnterAlternateScreen,
            crossterm::event::EnableBracketedPaste,
            cursor::Hide
        ) {
            restore();
            return Err(err);
        }
        Ok(())
    }
}

/// The body of the signal thread after `signal` arrived.
///
/// It returns as soon as the main loop has begun to finish. Once `grace` has passed, `stop` is
/// called (once), also while the terminal is suspended for an editor. A suspended terminal is not
/// a stuck loop: the main thread waits for the editor and then quits by itself, so the process is
/// ended (`exit` with 128 plus the signal) only when the terminal has been in TUI mode for a
/// whole `grace` without the loop finishing.
#[cfg(unix)]
fn take_over(
    signal: i32,
    finishing: &std::sync::atomic::AtomicBool,
    grace: std::time::Duration,
    active: impl Fn() -> bool,
    stop: impl FnOnce(),
    exit: impl FnOnce(i32),
) {
    use std::time::Instant;
    let begun = Instant::now();
    let mut stop = Some(stop);
    let mut active_since = Some(begun);
    loop {
        if finishing.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        if active() {
            let since = *active_since.get_or_insert(now);
            if now.duration_since(since) >= grace {
                if let Some(stop) = stop.take() {
                    stop();
                }
                exit(128 + signal);
                return;
            }
        } else {
            active_since = None;
            if now.duration_since(begun) >= grace
                && let Some(stop) = stop.take()
            {
                stop();
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Whether the terminal is in TUI mode now. Tests use it to see that a panic restored it.
pub fn is_active() -> bool {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Restores the terminal if it is in TUI mode. Safe to call twice; the panic hook calls it.
pub fn restore() {
    let _ = deactivate();
}

fn deactivate() -> io::Result<()> {
    let cleanup = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).take();
    cleanup.map_or(Ok(()), |cleanup| cleanup())
}

impl Drop for Term {
    fn drop(&mut self) {
        restore();
        #[cfg(unix)]
        if let Some(handle) = self.watch.take() {
            handle.close();
        }
        #[cfg(unix)]
        for id in self.signals {
            signal_hook::low_level::unregister(id);
        }
    }
}

/// The escape sequence that puts `text` on the clipboard (OSC 52).
pub fn osc52(text: &str) -> String {
    use crossterm::Command;
    let mut sequence = String::new();
    // Writing a command to a String cannot fail.
    let _ =
        crossterm::clipboard::CopyToClipboard::to_clipboard_from(text).write_ansi(&mut sequence);
    sequence
}

/// A private working directory outside the synced documents; removed on a normal editor exit.
pub fn draft_directory(store: &noted_core::Store) -> io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("draft-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir_in(store.dir().join(".noted"))
}

/// Persist the exact unsaved text in a private recovery directory.
pub fn write_draft(store: &noted_core::Store, text: &str) -> io::Result<std::path::PathBuf> {
    use std::io::Write;
    let dir = draft_directory(store)?;
    let path = dir.path().join("body.md");
    let mut f = std::fs::File::create_new(&path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    let _ = dir.keep();
    Ok(path)
}

/// Retains a rejected editor file in place and includes its recovery path in the error.
pub fn retain_draft(dir: tempfile::TempDir, path: &Path, error: anyhow::Error) -> anyhow::Error {
    let directory = dir.keep();
    let sync = || -> io::Result<()> {
        let file = std::fs::File::open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.sync_all()?;
        #[cfg(unix)]
        {
            std::fs::File::open(&directory)?.sync_all()?;
            std::fs::File::open(directory.join(".."))?.sync_all()?;
        }
        Ok(())
    };
    let message = match sync() {
        Ok(()) => format!("draft retained at {}", path.display()),
        Err(e) => format!("could not flush retained draft at {}: {e}", path.display()),
    };
    error.context(message)
}

/// Selects `$VISUAL`, `$EDITOR` or `vi` and builds its argv without invoking a shell.
pub fn editor_command(visual: Option<&OsStr>, editor: Option<&OsStr>) -> io::Result<Vec<OsString>> {
    let value = [visual, editor]
        .into_iter()
        .flatten()
        .find(|v| !v.to_string_lossy().trim().is_empty())
        .unwrap_or(OsStr::new("vi"));
    let Some(text) = value.to_str().filter(|_| !Path::new(value).is_file()) else {
        return Ok(vec![value.to_owned()]);
    };
    let mut args = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    for c in text.chars() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if quote.is_none() && c.is_whitespace() {
            if started {
                args.push(OsString::from(std::mem::take(&mut word)));
                started = false;
            }
            continue;
        } else {
            word.push(c);
        }
        started = true;
    }
    if quote.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unclosed quote in editor command",
        ));
    }
    if started {
        args.push(word.into());
    }
    Ok(args)
}

/// Runs the editor on a file and waits for it. The caller has suspended the terminal.
pub fn run_editor(path: &Path) -> io::Result<()> {
    let cmd = editor_command(
        std::env::var_os("VISUAL").as_deref(),
        std::env::var_os("EDITOR").as_deref(),
    )?;
    let status = std::process::Command::new(&cmd[0])
        .args(&cmd[1..])
        .arg(path)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("editor exited with {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn panic_inside_view_restores_terminal_before_unwind() {
        static RESTORED: AtomicUsize = AtomicUsize::new(0);
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
        let state = crate::State::default();
        install_hook();
        *ACTIVE.lock().unwrap() = Some(|| {
            RESTORED.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        assert!(is_active());
        let mut view_returned = false;
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            terminal
                .draw(|frame| {
                    // Fault injection: the drawing area exists, but has no backing cells.
                    frame.buffer_mut().content.clear();
                    crate::view(&state, frame);
                    view_returned = true;
                })
                .unwrap();
        }));
        assert!(panic.is_err());
        assert!(!view_returned);
        assert!(!is_active());
        restore();
        assert_eq!(RESTORED.load(Ordering::SeqCst), 1);
    }
}

#[cfg(all(test, unix))]
mod take_over_tests {
    use super::take_over;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
    use std::time::Duration;

    const GRACE: Duration = Duration::from_millis(60);

    #[test]
    fn a_stuck_loop_is_taken_over_after_the_grace() {
        let finishing = AtomicBool::new(false);
        let stopped = AtomicUsize::new(0);
        let code = AtomicI32::new(0);
        take_over(
            1,
            &finishing,
            GRACE,
            || true,
            || {
                assert_eq!(code.load(Ordering::SeqCst), 0, "stop comes before exit");
                stopped.fetch_add(1, Ordering::SeqCst);
            },
            |c| code.store(c, Ordering::SeqCst),
        );
        assert_eq!(stopped.load(Ordering::SeqCst), 1);
        assert_eq!(code.load(Ordering::SeqCst), 129);
    }

    #[test]
    fn a_loop_that_is_finishing_is_left_alone() {
        let finishing = AtomicBool::new(true);
        take_over(
            15,
            &finishing,
            GRACE,
            || true,
            || panic!("the loop was finishing"),
            |_| panic!("the loop was finishing"),
        );
        let late = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(20));
                late.store(true, Ordering::Relaxed);
            });
            take_over(
                15,
                &late,
                Duration::from_millis(2000),
                || true,
                || panic!("the loop began to finish within the grace"),
                |_| panic!("the loop began to finish within the grace"),
            );
        });
    }

    #[test]
    fn a_suspended_terminal_stops_git_once_and_waits_for_the_loop() {
        let finishing = AtomicBool::new(false);
        let stopped = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(GRACE * 5);
                assert_eq!(stopped.load(Ordering::SeqCst), 1, "git was stopped by now");
                finishing.store(true, Ordering::Relaxed);
            });
            take_over(
                15,
                &finishing,
                GRACE,
                || false,
                || {
                    stopped.fetch_add(1, Ordering::SeqCst);
                },
                |_| panic!("a suspended terminal is not a stuck loop"),
            );
        });
        assert_eq!(stopped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_terminal_that_is_active_again_for_a_whole_grace_is_taken_over() {
        let finishing = AtomicBool::new(false);
        let begun = std::time::Instant::now();
        let stopped = AtomicUsize::new(0);
        let code = AtomicI32::new(0);
        // Suspended for 3 graces, then active again and never finishing.
        take_over(
            15,
            &finishing,
            GRACE,
            || begun.elapsed() > GRACE * 3,
            || {
                stopped.fetch_add(1, Ordering::SeqCst);
            },
            |c| code.store(c, Ordering::SeqCst),
        );
        assert!(begun.elapsed() >= GRACE * 4, "a whole grace of activity");
        assert_eq!(stopped.load(Ordering::SeqCst), 1, "stop is called once");
        assert_eq!(code.load(Ordering::SeqCst), 143);
    }

    #[test]
    fn an_editor_that_ends_within_the_grace_leaves_git_to_the_normal_path() {
        let finishing = AtomicBool::new(false);
        let begun = std::time::Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(GRACE / 2);
                finishing.store(true, Ordering::Relaxed);
            });
            take_over(
                15,
                &finishing,
                GRACE,
                || begun.elapsed() > GRACE * 10,
                || panic!("the loop finished within the grace"),
                |_| panic!("the loop finished within the grace"),
            );
        });
    }
}
