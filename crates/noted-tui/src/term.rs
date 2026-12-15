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
    signal: signal_hook::SigId,
}

impl Term {
    /// Enters raw mode and the alternate screen and installs the panic hook.
    pub fn enter() -> io::Result<Term> {
        install_hook();
        #[cfg(unix)]
        let interrupted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut term = Term {
            #[cfg(unix)]
            signal: signal_hook::flag::register(signal_hook::consts::SIGINT, interrupted.clone())?,
            #[cfg(unix)]
            interrupted,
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
        signal_hook::low_level::unregister(self.signal);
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
