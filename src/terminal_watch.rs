//! Noticing that the terminal window is gone.
//!
//! crossterm reads the terminal in a loop that has no way out: once the window closes, a read
//! returns end of input (or an error) at once and forever, and the loop swallows both and tries
//! again without ever looking at its timeout. `event::poll` therefore never returns and the menu
//! spins on a processor. The menu cannot notice from its own thread, so [`Watchdog`] does it
//! from another: it asks the terminal whether it has hung up, without reading anything, and when
//! it has (or the menu was told to stop and does not) it puts the terminal back and ends the
//! process itself.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// How often the watcher looks, when nothing wakes it sooner: a hangup does.
const TICK: Duration = Duration::from_millis(100);
/// How long the menu has to leave by itself after being told to stop (Ctrl+C is a key, but a
/// signal only sets a flag), before the watcher ends the process for it.
const STOP_GRACE: Duration = Duration::from_secs(1);

/// Whether a failed read or write of the terminal is a passing hiccup, to be tried again, and
/// not the loss of the terminal: a signal arrived in the middle of the call, or the call had
/// nothing to do yet.
#[must_use]
pub fn is_passing_hiccup(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    )
}

/// How many failed reads or draws in a row that look like hiccups are tried again before they are
/// taken for a terminal that does not work.
const MAX_HICCUPS_IN_A_ROW: u32 = 1_000;

/// Counts hiccups of the terminal, so that one is tried again but a stream of them is a failure.
#[derive(Default)]
pub struct Hiccups {
    in_a_row: u32,
}

impl Hiccups {
    /// A read or draw failed with `error`: `Ok` to try again, `Err(error)` when the terminal is
    /// lost (the error is no hiccup, or hiccups have come without a break).
    ///
    /// # Errors
    ///
    /// Gives `error` back when it is not worth trying again.
    pub fn try_again(&mut self, error: io::Error) -> io::Result<()> {
        self.in_a_row += 1;
        if is_passing_hiccup(&error) && self.in_a_row <= MAX_HICCUPS_IN_A_ROW {
            Ok(())
        } else {
            Err(error)
        }
    }

    /// A read or draw worked: the next hiccup is the first again.
    pub fn clear(&mut self) {
        self.in_a_row = 0;
    }
}

/// Ends the process when the terminal is gone or the menu cannot leave on its own.
///
/// Exactly one of the menu's own thread and the watcher gets to end the process: whoever first
/// takes the exit with [`Watchdog::disarm`] (the menu) or the same step inside the watcher.
pub struct Watchdog {
    /// True until the menu leaves by itself or the watcher takes over the exit.
    menu_owns_exit: Arc<AtomicBool>,
}

impl Watchdog {
    /// Start watching. `running` is cleared by the signal handler when the process is told to
    /// stop (Ctrl+C from outside, `SIGTERM`, `SIGHUP`).
    #[must_use]
    pub fn start(running: Arc<AtomicBool>) -> Self {
        let menu_owns_exit = Arc::new(AtomicBool::new(true));
        let owner = Arc::clone(&menu_owns_exit);
        // A watcher that cannot start leaves the menu as it was; it is not worth a crash.
        let _ = thread::Builder::new()
            .name("terminal-watch".to_string())
            .spawn(move || watch(&running, &owner));
        Self { menu_owns_exit }
    }

    /// The menu is leaving its loop by itself. Returns `false` when the watcher has already
    /// taken the exit: the process is about to end, so the menu must not carry on (it should
    /// wait; see [`wait_for_exit`]).
    #[must_use]
    pub fn disarm(&self) -> bool {
        self.menu_owns_exit.swap(false, Ordering::SeqCst)
    }
}

/// Wait for the watcher to end the process, which it is already doing.
pub fn wait_for_exit() -> ! {
    loop {
        thread::park();
    }
}

fn watch(running: &AtomicBool, menu_owns_exit: &AtomicBool) {
    let mut told_to_stop_at: Option<Instant> = None;
    loop {
        if !menu_owns_exit.load(Ordering::SeqCst) {
            return;
        }
        if terminal_hung_up(TICK) {
            crate::diagnostics::log(|| "terminal hung up".to_string());
            leave_if_menu_has_not(menu_owns_exit);
            return;
        }
        if running.load(Ordering::SeqCst) {
            told_to_stop_at = None;
        } else if told_to_stop_at.get_or_insert_with(Instant::now).elapsed() >= STOP_GRACE {
            crate::diagnostics::log(|| "menu did not stop when told to".to_string());
            leave_if_menu_has_not(menu_owns_exit);
            return;
        }
    }
}

/// End the process here, unless the menu got there first.
fn leave_if_menu_has_not(menu_owns_exit: &AtomicBool) {
    if !menu_owns_exit.swap(false, Ordering::SeqCst) {
        return;
    }
    // A change being saved right now finishes first: the save holds this lock, and the file
    // is replaced whole or not at all. Nothing else is kept in memory to lose.
    let _saves_done = crate::config::wait_for_saves();
    restore_terminal();
    std::process::exit(0);
}

/// Put the terminal back as it was (cooked mode, main screen, cursor shown). Says nothing when it
/// cannot: with the window gone there is nowhere to say it, and `ratatui::restore` prints its
/// complaint with `eprintln!`, which panics when stderr is gone too.
pub fn restore_terminal() {
    let _ = ratatui::try_restore();
    // ratatui shows the cursor only when its `Terminal` is dropped, and `process::exit` drops
    // nothing. A launched tool would start, and leave the shell, without a cursor.
    let _ = ratatui::crossterm::execute!(io::stdout(), ratatui::crossterm::cursor::Show);
}

/// Whether the terminal has hung up right now: its window is gone.
#[must_use]
pub fn has_hung_up() -> bool {
    terminal_hung_up(Duration::ZERO)
}

/// Wait up to `wait` for the terminal to hang up. Nothing is read from it.
#[cfg(unix)]
fn terminal_hung_up(wait: Duration) -> bool {
    use std::os::fd::AsFd;

    // Only the terminal the menu reads: crossterm reads standard input when that is a terminal.
    // Where it is not, it opens /dev/tty, and macOS cannot poll that, so nothing is watched
    // and only the signal path above applies.
    hung_up(io::stdin().as_fd(), wait)
}

#[cfg(unix)]
fn hung_up(input: std::os::fd::BorrowedFd<'_>, wait: Duration) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::Errno;

    match rustix::termios::tcgetattr(input) {
        Ok(_) => {}
        // Linux answers every question about a terminal whose window closed with this error, so
        // `is_terminal` would say it is no terminal and the loss would never be noticed.
        Err(Errno::IO) => return true,
        Err(_) => {
            thread::sleep(wait);
            return false;
        }
    }
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: i64::try_from(wait.as_nanos()).unwrap_or(0),
    };
    // Ask for input as well: macOS reports a hangup only to a poll that asks for something.
    let mut fds = [PollFd::new(&input, PollFlags::IN)];
    match poll(&mut fds, Some(&timeout)) {
        Ok(_) => fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR),
        // A signal in the middle of the call, or no answer: not a reason to leave.
        Err(_) => false,
    }
}

#[cfg(not(unix))]
fn terminal_hung_up(wait: Duration) -> bool {
    thread::sleep(wait);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hiccups_are_tried_again_until_they_never_stop() {
        let mut hiccups = Hiccups::default();
        for _ in 0..MAX_HICCUPS_IN_A_ROW {
            hiccups
                .try_again(io::Error::from(io::ErrorKind::Interrupted))
                .unwrap();
        }
        let error = hiccups
            .try_again(io::Error::from(io::ErrorKind::Interrupted))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);

        // A good read in between starts the count again.
        hiccups.clear();
        hiccups
            .try_again(io::Error::from(io::ErrorKind::Interrupted))
            .unwrap();
        // A real failure is never tried again.
        let lost = hiccups
            .try_again(io::Error::from_raw_os_error(5))
            .unwrap_err();
        assert_eq!(lost.raw_os_error(), Some(5));
    }

    #[test]
    fn test_an_interrupted_or_not_ready_read_is_a_hiccup_and_the_rest_are_not() {
        for kind in [io::ErrorKind::Interrupted, io::ErrorKind::WouldBlock] {
            assert!(is_passing_hiccup(&io::Error::from(kind)), "{kind:?}");
        }
        for kind in [
            io::ErrorKind::UnexpectedEof,
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::Other,
        ] {
            assert!(!is_passing_hiccup(&io::Error::from(kind)), "{kind:?}");
        }
        // The raw error a read of a gone terminal fails with.
        assert!(!is_passing_hiccup(&io::Error::from_raw_os_error(5)));
    }
}

#[cfg(all(test, unix))]
mod window_tests {
    use super::*;
    use rustix::fs::{Mode, OFlags, open};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use std::io::Write;
    use std::os::fd::AsFd;

    /// A pseudo-terminal pair: (master, slave). The slave is what a program reads as its terminal.
    fn pty() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let name = ptsname(&master, Vec::new()).unwrap();
        let slave = open(
            name.as_c_str(),
            OFlags::RDWR | OFlags::NOCTTY,
            Mode::empty(),
        )
        .unwrap();
        (master, slave)
    }

    #[test]
    fn test_a_terminal_whose_window_is_open_has_not_hung_up() {
        let (master, slave) = pty();
        assert!(!hung_up(slave.as_fd(), Duration::ZERO));
        // Typed keys waiting to be read are not a hangup either.
        let mut master_file = std::fs::File::from(master.try_clone().unwrap());
        master_file.write_all(b"jjj").unwrap();
        assert!(!hung_up(slave.as_fd(), Duration::ZERO));
    }

    #[test]
    fn test_a_terminal_whose_window_closed_has_hung_up_even_with_keys_waiting() {
        let (master, slave) = pty();
        let mut master_file = std::fs::File::from(master);
        master_file.write_all(b"jjj").unwrap();
        drop(master_file);
        assert!(hung_up(slave.as_fd(), Duration::ZERO));
    }

    #[test]
    fn test_an_input_that_is_not_a_terminal_never_counts_as_a_hangup() {
        // A pipe whose other end is closed reports a hangup too, but it is no window.
        let (reader, writer) = std::io::pipe().unwrap();
        drop(writer);
        assert!(!hung_up(reader.as_fd(), Duration::ZERO));
    }
}
