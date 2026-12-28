use std::io::{self, IsTerminal, Write};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyEventKind};
use start_tui::app;
use start_tui::terminal_watch::{self, Hiccups, Watchdog};
use start_tui::{cli, diagnostics, ui};

/// How long the event loop waits for input when nothing else is due.
const IDLE_WAIT: Duration = Duration::from_millis(100);

/// Turn on the debug log when asked to, and record what was started.
fn start_debug_log(subcommand: Option<&str>) {
    let value = std::env::var_os(diagnostics::DEBUG_ENV_VAR);
    if !diagnostics::debug_requested(value.as_deref()) {
        return;
    }
    if let Err(e) = diagnostics::enable_debug_log() {
        eprintln!("start-tui: debug logging unavailable: {e}");
        return;
    }
    diagnostics::log(|| {
        format!(
            "start version={} os={} arch={} command={}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            diagnostics::loggable_command(subcommand)
        )
    });
}

/// Draw the menu and handle its input until it is closed or chooses a tool to launch. An error is
/// the terminal failing: reading it or drawing on it. A passing hiccup is tried again.
fn run_menu(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut app::App,
    running: &AtomicBool,
) -> io::Result<()> {
    let mut logged_mode = std::mem::discriminant(&app.mode);
    let mut hiccups = Hiccups::default();

    loop {
        if logged_mode != std::mem::discriminant(&app.mode) {
            logged_mode = std::mem::discriminant(&app.mode);
            diagnostics::log(|| format!("mode {:?}", app.mode));
        }
        app.refresh_preview();
        if let Err(error) = terminal.draw(|frame| ui::render(frame, app)) {
            hiccups.try_again(error)?;
            continue;
        }

        // A signal (not a key: raw mode turns Ctrl+C into a key press) closes the menu too, and
        // drops a launch chosen in the same instant.
        if !running.load(Ordering::SeqCst) {
            app.quit_without_launching();
        }
        if app.should_quit {
            return Ok(());
        }

        if app.launch_target.is_some() {
            return Ok(()); // Launch requested
        }

        // Wake early when the preview's version and help are due, not on the next idle tick.
        let ready = match event::poll(app.details.next_wait(Instant::now(), IDLE_WAIT)) {
            Ok(ready) => ready,
            Err(error) => {
                hiccups.try_again(error)?;
                continue;
            }
        };
        if ready {
            match event::read() {
                Ok(Event::Key(key)) => {
                    if key.kind == KeyEventKind::Press {
                        app.handle_key(key);
                    }
                }
                // A resize is handled by the next draw.
                Ok(_) => {}
                Err(error) => {
                    hiccups.try_again(error)?;
                    continue;
                }
            }
        }
        hiccups.clear();
    }
}

fn main() -> io::Result<()> {
    // First of all, even before the arguments are read (an argument that is not text crashes
    // that): a crash of any command saves a report, not only a crash of the menu.
    diagnostics::install_crash_hook();

    // Dispatch CLI subcommands before TUI init
    let args: Vec<String> = std::env::args().collect();
    // Then the version, which asks nothing of the config, the debug log or the terminal.
    if matches!(args.get(1).map(String::as_str), Some("--version" | "-V")) {
        println!("{}", cli::version_line());
        return Ok(());
    }
    start_debug_log(args.get(1).map(String::as_str));
    if args.len() >= 2 {
        match args[1].as_str() {
            "add" => {
                if args.len() < 3 {
                    eprintln!("Usage: start-tui add <command>");
                    std::process::exit(1);
                }
                cli::cli_add(&args[2]);
                return Ok(());
            }
            "remove" => {
                if args.len() < 3 {
                    eprintln!("Usage: start-tui remove <command>");
                    std::process::exit(1);
                }
                cli::cli_remove(&args[2]);
                return Ok(());
            }
            "list" => {
                cli::cli_list();
                return Ok(());
            }
            "set-args" => {
                if args.len() < 3 {
                    eprintln!("Usage: start-tui set-args <tool> [-- <args...>]");
                    std::process::exit(1);
                }
                let tool_name = &args[2];
                // Everything after an optional "--" separator becomes the args list
                let extra_args: Vec<String> =
                    if let Some(sep_pos) = args.iter().position(|a| a == "--") {
                        args[sep_pos + 1..].to_vec()
                    } else {
                        args[3..].to_vec()
                    };
                cli::cli_set_args(tool_name, &extra_args);
                return Ok(());
            }
            "get-args" => {
                if args.len() < 3 {
                    eprintln!("Usage: start-tui get-args <tool>");
                    std::process::exit(1);
                }
                cli::cli_get_args(&args[2]);
                return Ok(());
            }
            "clear-args" => {
                if args.len() < 3 {
                    eprintln!("Usage: start-tui clear-args <tool>");
                    std::process::exit(1);
                }
                cli::cli_clear_args(&args[2]);
                return Ok(());
            }
            "set-theme" => {
                if args.len() < 3 {
                    eprintln!("Usage: start-tui set-theme <name>");
                    std::process::exit(1);
                }
                cli::cli_set_theme(&args[2]);
                return Ok(());
            }
            "help" | "--help" | "-h" => {
                cli::print_usage();
                return Ok(());
            }
            _ => {
                eprintln!("Unknown command: {}", args[1]);
                cli::print_usage();
                std::process::exit(1);
            }
        }
    }

    // Check if stdout is a terminal (only for TUI path)
    if !io::stdout().is_terminal() {
        eprintln!("Error: start-tui requires a TTY");
        std::process::exit(1);
    }

    // Setup Ctrl+C handler
    let running = Arc::new(AtomicBool::new(true));
    let running_clone = Arc::clone(&running);
    ctrlc::set_handler(move || {
        running_clone.store(false, Ordering::SeqCst);
    })
    .expect("Failed to set Ctrl+C handler");

    // Enter raw mode and alternate screen. From here a crash puts the terminal back.
    diagnostics::mark_terminal_taken();
    let mut terminal = match ratatui::try_init() {
        Ok(terminal) => terminal,
        Err(error) => {
            // The window can be gone already, or the terminal unusable: leave, do not crash.
            terminal_watch::restore_terminal();
            diagnostics::log(|| format!("terminal init failed kind={:?}", error.kind()));
            let _ = writeln!(io::stderr(), "start-tui: cannot use the terminal ({error})");
            std::process::exit(1);
        }
    };

    // Load the config into the app state
    let mut app = app::App::load();
    diagnostics::log(|| {
        let size = ratatui::crossterm::terminal::size().ok();
        format!("tui ready size={size:?}")
    });
    // From here a hung-up terminal ends the process even while the loop below is stuck in
    // crossterm's read (see `terminal_watch`).
    let watchdog = Watchdog::start(Arc::clone(&running));
    let outcome = run_menu(&mut terminal, &mut app, &running);
    if !watchdog.disarm() {
        // The terminal hung up and the watcher is already ending the process.
        terminal_watch::wait_for_exit();
    }

    // Restore terminal
    terminal_watch::restore_terminal();
    diagnostics::log(|| {
        let interrupted = !running.load(Ordering::SeqCst);
        format!(
            "tui closed interrupted={interrupted} launching={}",
            app.launch_target.is_some()
        )
    });

    // The terminal could not be read or drawn on: it is gone or broken, so leave rather than loop.
    if let Err(error) = outcome {
        let window_gone = !running.load(Ordering::SeqCst) || terminal_watch::has_hung_up();
        diagnostics::log(|| {
            format!(
                "terminal failed kind={:?} window_gone={window_gone}",
                error.kind()
            )
        });
        if window_gone {
            // Nobody is there to tell, and closing a window is an ordinary way to end.
            std::process::exit(0);
        }
        // `writeln!` and not `eprintln!`: stderr may be broken too, and `eprintln!` would panic.
        let _ = writeln!(io::stderr(), "start-tui: lost the terminal ({error})");
        std::process::exit(1);
    }

    // Launch app if requested
    if let Some(ref executable) = app.launch_target {
        let extra_args = &app.launch_args;
        let name = diagnostics::loggable_name(executable);
        diagnostics::log(|| format!("launch tool={name} extra_args={}", extra_args.len()));

        match Command::new(executable).args(extra_args).status() {
            Ok(status) => {
                diagnostics::log(|| format!("tool={name} exited code={:?}", status.code()));
                std::process::exit(status.code().unwrap_or(0));
            }
            Err(e) => {
                diagnostics::log(|| format!("launch failed tool={name} kind={:?}", e.kind()));
                eprintln!("Failed to launch '{}': {}", executable, e);
                std::process::exit(1);
            }
        }
    }

    Ok(())
}
