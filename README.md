# start-tui

A start menu for your terminal. Browse and launch CLI apps from a ranger-style,
three-column TUI instead of typing out commands from memory — sub-200ms startup,
single binary, no daemon.

![start-tui demo: moving through categories and tools in a three-column terminal layout, searching every tool, then switching themes](demo.gif)

It is developed and used on macOS, and the automated checks also run on Linux. **Windows is untested**: the code
compiles there, but nobody has used it yet.

## Install

Ready-built archives for macOS and x86_64 Linux are on the
[releases page](https://github.com/AntJanus/start-tui/releases); see "Release archives and Homebrew".

To build from a copy of this source you need Rust 1.88 or newer (`rustup` is the easiest way to get it).

```bash
cargo install --path .   # installs to ~/.cargo/bin
```

Or build without installing:

```bash
cargo build --release
# binary at ./target/release/start-tui
```

### Linux

Building also needs a C linker, which Rust uses for the final step: `build-essential` on Debian and
Ubuntu, `gcc` on Fedora, `base-devel` on Arch.

Pick where the binary should live:

| Location | For | Command |
|---|---|---|
| `~/.local/bin` | just you, no root | `make install PREFIX="$HOME/.local"` |
| `/usr/local/bin` | every user | `make build && sudo install -Dm755 target/release/start-tui /usr/local/bin/start-tui` |
| `~/.cargo/bin` | just you, kept with other Rust tools | `cargo install --path .` |

For `/usr/local/bin`, build as yourself and use `sudo` only for the copy as shown: `sudo make install`
would run the build as root, where a `rustup` install of `cargo` usually isn't on the `PATH`.
`make install` copies the binary cargo reports having built, so it installs the fresh build even when
`CARGO_TARGET_DIR` or `build.target-dir` moves cargo's output away from `./target`; if the build fails it
installs nothing.

If your shell then says `start-tui: command not found`, the directory isn't on your `PATH`. For
`~/.local/bin`:

```bash
# bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.bashrc
# zsh
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
# fish
fish_add_path ~/.local/bin
```

Open a new terminal and check with `command -v start-tui`. To remove it again, run
`make uninstall PREFIX="$HOME/.local"`, `sudo rm /usr/local/bin/start-tui`, or
`cargo uninstall start-tui`.

### Release archives and Homebrew

Each tagged release carries archives for Apple silicon and Intel Macs and for x86_64 Linux,
plus a `SHA256SUMS` file. The Linux binary is built on Ubuntu 22.04 (glibc 2.35), so on an older
distribution, a musl one such as Alpine, or an ARM machine, build from source instead.

To install the Linux archive, run this in the directory you downloaded it and `SHA256SUMS` to:

```bash
sha256sum --ignore-missing -c SHA256SUMS
tar -xzf start-tui-v<version>-x86_64-unknown-linux-gnu.tar.gz
install -Dm755 start-tui-v<version>-x86_64-unknown-linux-gnu/start-tui ~/.local/bin/start-tui
```

`packaging/homebrew/start-tui.rb.in` is the template for a Homebrew formula. There is no Homebrew tap yet, and
the template's version, URL and checksums are placeholders, so it can't be installed as it is.

To build the archive for your own platform locally (nothing is uploaded):

```bash
make dist   # dist/start-tui-v<version>-<target>.tar.gz plus a .sha256 file
```

## Features

- **Three-column Miller layout** — categories on the left, apps in the center, preview on the right
- **Vim-style navigation** — `hjkl`, `g`/`G`, plus arrow keys
- **Smart metadata** — auto-fills descriptions from a built-in database of 134 tools, man pages, or `--help` output
- **Auto-categorization** — new apps are placed into categories based on their description
- **Rich preview** — installed tools show their version and the top of `--help`, and `H` opens all of it in a scrollable pane; missing tools show the install command for your package manager, with that manager's own package name, and the project link
- **A starter menu that fits you** — the first run lists the tools it knows that are installed, the ones you run most often first (see "First run")
- **Add/delete apps interactively** — `a` to add, `d` to delete, with confirmation prompts
- **Responsive** — collapses to two columns on narrow terminals
- **Fast** — single binary, sub-200ms startup
- **Crash-safe config** — atomic writes prevent corruption
- **Local failure reports** — crash reports and an opt-in debug log; nothing is sent anywhere

## Usage

```bash
start-tui
```

The left column holds your categories and, when there is something to put in them, two more groups:

- **Recent**, at the top: up to ten tools you have launched from the menu, the latest and most used first.
- **Suggested**, at the bottom: tools start-tui knows that you don't have, each with how to install it.
  Nothing is ever installed for you.

### Keybindings

| Key | Action |
|---|---|
| `h` / `l` / `Left` / `Right` | Switch between categories and apps |
| `j` / `k` / `Up` / `Down` | Navigate within a pane |
| `g` / `G` | Jump to the first / last item, in the categories too |
| `Enter` | Launch selected app |
| `H` | Read the selected tool's full `--help` |
| `/` | Search all apps |
| `a` | Add a new app |
| `s` | Browse installed tools that are not in the menu yet |
| `d` / `Delete` | Delete selected app, after confirmation (apps pane only) |
| `T` | Switch to the next theme |
| `q` / `Esc` / `Ctrl+C` | Quit |

If the terminal window is closed (or the connection drops), the menu notices and ends by itself within a
fraction of a second, with exit status 0; a change you had just made is saved whole or not at all. A tool
the menu launched is left alone: it keeps running, or stops on its own hangup, as it would anyway.

Holding `Ctrl` with any other letter does nothing in the menu, so a stray `Ctrl+D` can't start a delete.

Dialogs have their own keys. `Ctrl+C` quits the menu from any of them, and the bar at the bottom of the
screen always lists the keys that work where you are:

| Dialog | Keys |
|---|---|
| Full help (`H`) | `Up` / `Down` / `j` / `k` to scroll, `g` / `G` for the top and bottom, `PageUp` / `PageDown`, `Esc` / `q` to close |
| Search (`/`) | Type to filter, `Up` / `Down` to move, `Enter` to launch, `Esc` to close |
| Discovered tools (`s`) | `Up` / `Down` / `j` / `k` to move, `Enter` to add right away, `Esc` / `q` to close |
| Command name (`a`) | `Enter` to look it up, `Esc` to cancel |
| Confirm add or update | `y` / `Enter` to accept, `n` / `Esc` to cancel |
| Confirm delete | `y` to delete, `n` / `Esc` to cancel |

Search ignores case and matches letters in order against each app's name and description, so `lg`
finds `lazygit`. Every letter you type goes into the search, `j` and `k` included.

The themes are `default`, `dracula`, `tokyo-night`, `catppuccin-mocha` and `nord`. Your choice is
saved in the config.

### Commands

These run without opening the menu:

| Command | What it does |
|---|---|
| `start-tui add <command>` | Add a tool that is on your `PATH`, without asking for confirmation |
| `start-tui remove <command>` | Remove an app by its name or command, and its category if that leaves it empty |
| `start-tui list` | Print your apps by category |
| `start-tui set-args <tool> -- <args...>` | Set the arguments passed when the menu launches the tool, replacing any earlier ones |
| `start-tui get-args <tool>` | Show a tool's launch arguments |
| `start-tui clear-args <tool>` | Remove a tool's launch arguments |
| `start-tui set-theme <name>` | Choose a theme |
| `start-tui help` (or `--help`, `-h`) | Print usage |
| `start-tui --version` (or `-V`) | Print `start-tui <version>` and exit; reads no menu and opens no terminal |

`add` finds those tools the same way: `start-tui add helix` works when only `hx` is installed, and saves `hx` as the command to run.

For example, `start-tui set-args nvim -- --clean` makes the menu launch `nvim --clean`. The three `args`
commands take the app of that name, or the one that runs that command when no app has the name.

`add` and `remove` compare `<command>` with both an app's name and its command (`executable` in the
config), so they also know the apps added in the menu or found on first run. `add htop` says `htop`
is already there instead of saving it twice, and so does `add hx` when Helix is in the menu. `remove htop` removes the app named `htop`; if no app
has that name, it removes every app whose command is `htop`.

If `config.json` holds two apps of one name, the first one is used and the others are ignored. The
file is left as it is until start-tui next saves it, for example when you launch a tool or change the
theme, and that save removes the extra copies.

### Adding an app

Press `a`, type the command name (e.g. `htop`), and start-tui will:

1. Verify the executable exists in your `PATH`. A tool installed under another command name is found too: `fd` and `bat` as `fdfind` and `batcat` on Debian and Ubuntu, Helix as `hx`, Kakoune as `kak`, Nushell as `nu`, MOC as `mocp`, ImageMagick as `magick`. The menu then launches that name and says `runs as hx` in the preview
2. Pull a description from its built-in database, man page, or `--help`. The tool is never run with `-h`, which some tools treat as a command. The `--help` run gets no input and is stopped after 1.5 seconds; a tool that never finishes or rejects `--help` is added without a description
3. Auto-assign a category
4. Show a preview for confirmation

### First run

With no `config.json` yet, the menu starts with the tools from its built-in database that are on your
`PATH`, under the command found (`hx` for Helix, `fdfind` for fd on Debian). Those you actually run come
first, most used first; tools you never run keep the database order, and the list never gets shorter for
it. A menu that already exists is never reordered.

How often you run a tool is counted from your shell history on this machine: `~/.zsh_history`,
`~/.bash_history` and, on Windows, PowerShell's. Each history entry counts the command word of every
command in it: after `|`, `&&`, `;`, `sudo`, `env` and `VAR=value` prefixes, and through a path
(`/usr/local/bin/rg`). A tool named only as an argument or in a commit message does not count. It does
not follow aliases (`g` for `git`), or tools started by other tools (`xargs`, `watch`, `ssh host`), and
it only reads the last 1 MiB of each file (roughly the latest 25,000 commands), so a very long history
costs nothing extra. A history that is missing, unreadable or partly garbled just leaves the list in
database order; zsh's escaped bytes (curly quotes, accents) are read correctly, and a line that cannot be
read costs only itself. Nothing from the history is stored, printed or sent anywhere: only the order of
the tools it produces is kept, and the history is not opened at all when fewer than two of the tools are
installed. `HISTFILE` is not consulted.

### Configuration

Your apps, theme and launch history are kept in `config.json`, in this folder:

| System | Folder |
|---|---|
| macOS | `~/.config/start-tui/` if `config.json` is already there, otherwise `~/Library/Application Support/start-tui/` |
| Linux | `~/.config/start-tui/` (`XDG_CONFIG_HOME` is not read) |
| Windows | `%USERPROFILE%\.config\start-tui\` |

```json
{
  "version": 1,
  "categories": [
    { "name": "Editors" },
    { "name": "System" }
  ],
  "apps": [
    {
      "name": "vim",
      "executable": "vim",
      "category": "Editors",
      "description": "Terminal-based text editor",
      "ascii_art": "",
      "args": ["--clean"]
    }
  ],
  "theme_name": "default"
}
```

If the file can't be read, for example after a typo, the menu says which line is wrong and leaves the file
alone. Only the keys that quit work until it is fixed.

## When something goes wrong

**Crash report.** If the menu or any command (`add`, `list`, ...) crashes, it writes `crash.log`,
replacing the last one, in a folder of your own:

| System | Folder |
|---|---|
| macOS | `~/Library/Caches/start-tui/` |
| Linux | `~/.local/state/start-tui/` (`$XDG_STATE_HOME/start-tui/` if set) |
| Windows | `%LOCALAPPDATA%\start-tui\` |

It holds the version, build type, system, time, uptime, thread, terminal size, the place in the code
that failed and a backtrace; a command has no terminal, so its size reads `unknown`. Arguments and
environment variables are never written, and a message put together while running is left out of the
file because it can quote your data; it is still printed in the terminal. A command whose output is
closed by the reader (`start-tui list | head -1`) just stops: that is not a crash.

**Debug log.** Off unless you ask for it:

```bash
START_TUI_DEBUG=1 start-tui
```

It appends to `debug.log` in the folder that holds `config.json` (see Configuration): startup, config
loads and saves, screen changes, launches and exit codes. It records tool names and counts, never
tool arguments, typed text or environment variable values. Once the file passes 1 MB, the next start
moves it to `debug.log.1`, replacing the previous one.

Both files stay on your machine. Read them before attaching them to a bug report: file paths in a
backtrace can include your user name.

## Startup time

`cargo test` includes a check that fails when the menu takes more than 200 ms to go from reading its
config to drawing its first screen. It uses a temporary home folder, not yours, and does not run on
Windows. To see the measured times:

```bash
cargo test --lib startup -- --nocapture
```

## Working on it

```bash
make build   # release build
make test    # cargo test
make lint    # clippy, with warnings as errors
make fmt     # checks formatting without rewriting; run `cargo fmt` to fix
make clean   # removes the target folder
```

## Built with

- [Rust](https://www.rust-lang.org/) (2024 edition)
- [ratatui](https://ratatui.rs/) — TUI framework
- [crossterm](https://github.com/crossterm-rs/crossterm) — terminal backend

## License

MIT
