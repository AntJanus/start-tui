#!/usr/bin/env python3
"""Real-terminal check of Ctrl+C: runs the menu inside a pseudo-terminal, presses Ctrl+C
on every screen and checks that the process ends and the terminal comes back.

Usage: pty_ctrl_c.py <path to the start-tui binary>

Everything runs under a throwaway HOME and PATH, so no real config is read or written.
Unix only.
"""

import fcntl
import os
import pty
import re
import select
import shutil
import signal
import struct
import sys
import tempfile
import termios
import time

CTRL_C = b"\x03"
ENTER = b"\r"
ESCAPE_SEQUENCE = re.compile(rb"\x1b\[[0-9;?]*[A-Za-z]|\x1b[=>]")
LEAVE_ALTERNATE_SCREEN = b"\x1b[?1049l"
SHOW_CURSOR = b"\x1b[?25h"
SHOW_UP_TIMEOUT = 5.0
EXIT_TIMEOUT = 3.0
ROWS, COLUMNS = 40, 120

failures = []


class Screen:
    """Just enough of a terminal to read back what the menu drew: cursor moves, clears and text.

    The menu redraws only the cells that changed, so a title can arrive split by escape
    sequences; replaying them into a grid gives the text a person would see.
    """

    CSI = re.compile(rb"\x1b\[([0-9;?]*)([A-Za-z])")

    def __init__(self, rows=ROWS, columns=COLUMNS):
        self.rows = rows
        self.columns = columns
        self.clear()
        self.row = 0
        self.column = 0

    def clear(self):
        self.grid = [[" "] * self.columns for _ in range(self.rows)]

    def feed(self, data):
        position = 0
        while position < len(data):
            sequence = self.CSI.match(data, position)
            if sequence:
                self.apply(sequence.group(1), sequence.group(2))
                position = sequence.end()
            elif data[position] == 0x1B:
                position += 2
            else:
                end = position
                while end < len(data) and data[end] != 0x1B:
                    end += 1
                self.write(data[position:end].decode(errors="replace"))
                position = end

    def apply(self, parameters, final):
        numbers = [int(part) for part in parameters.split(b";") if part.isdigit()]
        if final == b"H":
            self.row = (numbers[0] if numbers else 1) - 1
            self.column = (numbers[1] if len(numbers) > 1 else 1) - 1
        elif final == b"C":
            self.column += numbers[0] if numbers else 1
        elif final == b"J" and numbers[:1] == [2]:
            self.clear()
        elif final == b"h" and parameters == b"?1049":
            self.clear()

    def write(self, text):
        for character in text:
            if character == "\r":
                self.column = 0
            elif character == "\n":
                self.row = min(self.row + 1, self.rows - 1)
            elif self.row < self.rows and self.column < self.columns:
                self.grid[self.row][self.column] = character
                self.column += 1

    def text(self):
        return "\n".join("".join(row) for row in self.grid)


class Sandbox:
    """A temporary HOME with a config and a PATH of stand-in tools."""

    def __init__(self):
        self.root = tempfile.mkdtemp(prefix="start-tui-pty-")
        self.home = os.path.join(self.root, "home")
        self.bin = os.path.join(self.root, "bin")
        self.marker = os.path.join(self.root, "ran-marker")
        os.makedirs(os.path.join(self.home, ".config", "start-tui"))
        os.makedirs(self.bin)
        # Probed with --help for the preview; a launch has no arguments and leaves a marker.
        self.tool(
            "alpha",
            f'if [ "$#" -eq 0 ]; then echo ran >> "{self.marker}"; fi; echo "alpha help text"',
        )
        # Its --help hangs, so its preview and help are still loading when keys arrive.
        self.tool("slowtool", "sleep 30")
        # A launched tool: takes Ctrl+C itself and says so.
        self.tool(
            "holdtool",
            "[ \"$#\" -gt 0 ] && exit 0; "
            "trap 'echo tool-got-interrupt; exit 7' INT; "
            "while :; do sleep 0.1; done",
        )
        # Saved in the config as "helix", which is not on PATH: Helix's command is hx, so the menu
        # has to find it and launch it as hx. Takes Ctrl+C like holdtool.
        self.marker_hx = os.path.join(self.root, "ran-hx-marker")
        self.tool(
            "hx",
            "[ \"$#\" -gt 0 ] && exit 0; "
            f'echo ran >> "{self.marker_hx}"; '
            "trap 'echo hx-got-interrupt; exit 7' INT; "
            "while :; do sleep 0.1; done",
        )
        # On PATH but not in the config: shows up in the discovered-tools screen.
        self.tool("jq", "echo jq help")
        self.write_config()

    def write_config(self):
        """The menu as first saved. A launch rewrites it with a Recent category, so a scenario
        that must start from the plain menu after one calls this again."""
        apps = [
            {"name": name, "executable": os.path.join(self.bin, name), "category": "Misc",
             "description": "", "ascii_art": ""}
            for name in ("alpha", "slowtool", "holdtool")
        ]
        apps.append(
            {"name": "helix", "executable": "helix", "category": "Misc",
             "description": "", "ascii_art": ""}
        )
        config = {"version": 1, "categories": [{"name": "Misc"}], "apps": apps}
        import json

        with open(os.path.join(self.home, ".config", "start-tui", "config.json"), "w") as handle:
            json.dump(config, handle)

    def tool(self, name, body):
        path = os.path.join(self.bin, name)
        with open(path, "w") as handle:
            handle.write(f"#!/bin/sh\n{body}\n")
        os.chmod(path, 0o755)

    def environment(self):
        return {
            "HOME": self.home,
            "PATH": f"{self.bin}:/usr/bin:/bin",
            "TERM": "xterm-256color",
        }

    def cleanup(self):
        shutil.rmtree(self.root, ignore_errors=True)


class HxOnlySandbox(Sandbox):
    """A throwaway HOME and a PATH holding nothing but a stand-in `hx` (Helix's command), with no
    menu saved yet (a first run) or, with `menu`, one saved menu of made-up tools."""

    def __init__(self, menu=None, history=None, extra_tools=()):
        self.root = tempfile.mkdtemp(prefix="start-tui-pty-hx-")
        self.home = os.path.join(self.root, "home")
        self.bin = os.path.join(self.root, "bin")
        self.marker = os.path.join(self.root, "ran-marker")
        self.marker_hx = os.path.join(self.root, "ran-hx-marker")
        self.config_path = os.path.join(self.home, ".config", "start-tui", "config.json")
        os.makedirs(self.bin)
        os.makedirs(self.home)
        self.tool(
            "hx",
            "[ \"$#\" -gt 0 ] && exit 0; "
            f'echo ran >> "{self.marker_hx}"; '
            "trap 'echo hx-got-interrupt; exit 7' INT; "
            "while :; do sleep 0.1; done",
        )
        for extra in extra_tools:
            self.tool(extra, f'echo "{extra} help"')
        if history is not None:
            # Made up: the real history is never read.
            with open(os.path.join(self.home, ".zsh_history"), "wb") as handle:
                handle.write(history)
        if menu:
            self.tool("alpha", 'echo "alpha help text"')
            import json

            os.makedirs(os.path.dirname(self.config_path))
            with open(self.config_path, "w") as handle:
                json.dump(menu, handle)

    def environment(self):
        return {"HOME": self.home, "PATH": self.bin, "TERM": "xterm-256color"}

    def saved_apps(self):
        import json

        # A first run on macOS saves under Library/Application Support, not ~/.config.
        native = os.path.join(self.home, "Library", "Application Support", "start-tui", "config.json")
        path = self.config_path if os.path.exists(self.config_path) else native
        with open(path) as handle:
            return [(app["name"], app["executable"]) for app in json.load(handle)["apps"]]


def as_zsh_writes(text):
    """The bytes zsh saves for `text`: 0x83 and the byte XOR 32 for each byte it keeps for itself
    (0x83 to 0x9f), which is how a curly quote stops being valid UTF-8 in the file."""
    out = bytearray()
    for byte in text.encode():
        if byte == 0 or 0x83 <= byte <= 0x9F:
            out += bytes([0x83, byte ^ 32])
        else:
            out.append(byte)
    return bytes(out)


def drain(master_fd, buffer, seconds):
    """Read whatever the terminal prints for up to `seconds`; returns False at end of output."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        ready, _, _ = select.select([master_fd], [], [], 0.05)
        if not ready:
            continue
        try:
            chunk = os.read(master_fd, 65536)
        except OSError:
            return False
        if not chunk:
            return False
        buffer.extend(chunk)
    return True


def wait_for(master_fd, buffer, needle, timeout):
    deadline = time.monotonic() + timeout
    while needle not in buffer and time.monotonic() < deadline:
        if not drain(master_fd, buffer, 0.05):
            break
    return needle in buffer


def run_scenario(
    binary, sandbox, name, keys, expect_screen=b"alpha", how="key", reached=None, gone=None,
    size=(ROWS, COLUMNS),
):
    """Start the menu, type `keys` (a list of (bytes, pause) pairs), then interrupt it.

    `how` is "key" (Ctrl+C typed into the terminal), "signal" (SIGINT sent to the process) or
    "hup" (SIGHUP sent to it).
    Fails unless the text `reached` (one string, or a tuple that must all show) is on screen
    first and the text `gone` is not. The terminal is `size` rows by columns. Returns the output
    and the seconds the menu took to end after the interrupt.
    """
    for marker in (sandbox.marker, sandbox.marker_hx):
        if os.path.exists(marker):
            os.remove(marker)
    # Absolute paths: a sandbox's PATH may hold nothing but its stand-in tools.
    # The shell gets Ctrl+C too when a launched tool owns the terminal: Linux's sh would then end
    # without printing the status, so it catches the signal (its children do not inherit that).
    shell_line = f'trap : INT; "$1"; echo "EXIT=$?"; /bin/stty -a'
    pid, master_fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", size[0], size[1], 0, 0))
        os.execvpe("/bin/sh", ["sh", "-c", shell_line, "sh", binary], sandbox.environment())
    output = bytearray()
    try:
        if not wait_for(master_fd, output, expect_screen, SHOW_UP_TIMEOUT):
            raise AssertionError(f"{name}: the menu never drew {expect_screen!r}")
        drain(master_fd, output, 0.3)

        raw_now = not (termios.tcgetattr(master_fd)[3] & termios.ICANON)
        if not raw_now:
            raise AssertionError(f"{name}: the terminal was not in raw mode while the menu ran")

        for keystrokes, pause in keys:
            os.write(master_fd, keystrokes)
            drain(master_fd, output, pause)

        if reached:
            screen = Screen(*size)
            screen.feed(bytes(output))
            for needle in reached if isinstance(reached, tuple) else (reached,):
                assert needle in screen.text(), (
                    f"{name}: never got to the screen with {needle!r}; the menu showed:\n"
                    + screen.text().rstrip()
                )
            assert gone is None or gone not in screen.text(), (
                f"{name}: {gone!r} was still on screen; the menu showed:\n"
                + screen.text().rstrip()
            )

        started = time.monotonic()
        if how == "key":
            os.write(master_fd, CTRL_C)
        else:
            # The menu is the shell's child: signal that process, not the shell.
            child_pid = int(os.popen(f"pgrep -P {pid} -x start-tui").read().split()[0])
            os.kill(child_pid, signal.SIGHUP if how == "hup" else signal.SIGINT)
        if not wait_for(master_fd, output, b"EXIT=", EXIT_TIMEOUT):
            raise AssertionError(f"{name}: the menu was still running {EXIT_TIMEOUT}s after Ctrl+C")
        elapsed = time.monotonic() - started
        drain(master_fd, output, 0.3)
        return bytes(output), elapsed
    finally:
        # The shell and the menu share one process group: stop both, whatever went wrong.
        try:
            os.killpg(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):  # already gone (macOS: only a zombie left)
            pass
        try:
            os.waitpid(pid, 0)
        except ChildProcessError:
            pass
        os.close(master_fd)


def check_terminal_restored(name, output, expect_exit, launched=False):
    text_after_exit = output.split(b"EXIT=", 1)
    exit_code = int(re.match(rb"\d+", text_after_exit[1]).group())
    assert exit_code == expect_exit, f"{name}: exit status {exit_code}, expected {expect_exit}"

    before_exit = text_after_exit[0]
    assert LEAVE_ALTERNATE_SCREEN in before_exit, f"{name}: the alternate screen was not left"
    leave_at = before_exit.rindex(LEAVE_ALTERNATE_SCREEN)
    assert before_exit.rindex(b"\x1b[?1049h") < leave_at, f"{name}: entered the screen after leaving"
    hidden_at = before_exit.rindex(b"\x1b[?25l")
    shown_at = before_exit.find(SHOW_CURSOR, hidden_at)
    assert shown_at >= 0, f"{name}: the cursor stayed hidden"
    if launched:
        tool_output = before_exit.find(b"-got-interrupt")
        assert shown_at < tool_output, f"{name}: the tool started without a cursor"
    else:
        leftover = ESCAPE_SEQUENCE.sub(b"", before_exit[leave_at:]).strip()
        assert leftover == b"", f"{name}: text printed after the menu closed: {leftover!r}"

    stty = text_after_exit[1].decode(errors="replace")
    # macOS and Linux lay `stty -a` out differently; both print a flag that is off as `-flag`.
    flags = stty.replace(";", " ").split()
    assert any(flag in flags for flag in ("icanon", "-icanon")), f"{name}: no stty output"
    assert "icanon" in flags and "echo" in flags, f"{name}: terminal left in raw mode: {flags}"


def first_run_checks(binary, typed):
    """Starter list and discovered-tools browser for a tool whose command is not its name."""
    only_alpha = {
        "version": 1,
        "categories": [{"name": "Misc"}],
        "apps": [{"name": "alpha", "executable": "alpha", "category": "Misc",
                  "description": "", "ascii_art": ""}],
    }

    name = "first run with only hx lists helix and saves the command found"
    sandbox = HxOnlySandbox()
    try:
        output, elapsed = run_scenario(
            binary, sandbox, name, [typed("l")], expect_screen=b"Categories",
            reached=("helix", "Editors"), gone="(not found)",
        )
        check_terminal_restored(name, output, expect_exit=0)
        assert sandbox.saved_apps() == [("helix", "hx")], sandbox.saved_apps()
        print(f"  PASS: {name} (ended {elapsed:.2f}s after Ctrl+C)")
    except AssertionError as problem:
        failures.append(str(problem))
        print(f"  FAIL: {problem}")
    finally:
        sandbox.cleanup()

    # The tools you run come first, and an accented, curly-quoted command in the history does not
    # hide the rest of it. Without any history the same two tools keep the database order.
    name = "first run lists the tool the history shows you run first"
    history = as_zsh_writes(
        ": 1700000000:0;echo \u201ccaf\u00e9\u201d \u2019htop\u2019\n"
        ": 1700000001:0;htop\n: 1700000002:0;sudo htop\n: 1700000003:0;hx a\n"
    )
    try:
        history.decode()
        raise AssertionError(f"{name}: the made-up history is plain UTF-8")
    except UnicodeDecodeError:
        pass
    for label, given, expected in (
        ("without a history", None, [("helix", "hx"), ("htop", "htop")]),
        ("with one", history, [("htop", "htop"), ("helix", "hx")]),
    ):
        sandbox = HxOnlySandbox(history=given, extra_tools=("htop",))
        try:
            output, elapsed = run_scenario(
                binary, sandbox, f"{name} {label}", [], expect_screen=b"Categories",
                reached=("System", "Editors"),
            )
            check_terminal_restored(f"{name} {label}", output, expect_exit=0)
            assert sandbox.saved_apps() == expected, f"{name} {label}: {sandbox.saved_apps()}"
            print(f"  PASS: {name} {label} (ended {elapsed:.2f}s after Ctrl+C)")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")
        finally:
            sandbox.cleanup()

    name = "first run with only hx launches helix as hx"
    sandbox = HxOnlySandbox()
    try:
        output, elapsed = run_scenario(
            binary, sandbox, name, [typed("l"), (ENTER, 0.6)], expect_screen=b"Categories"
        )
        assert os.path.exists(sandbox.marker_hx), f"{name}: hx was never run"
        assert b"hx-got-interrupt" in output, f"{name}: hx did not receive Ctrl+C"
        check_terminal_restored(name, output, expect_exit=7, launched=True)
        print(f"  PASS: {name}")
    except AssertionError as problem:
        failures.append(str(problem))
        print(f"  FAIL: {problem}")
    finally:
        sandbox.cleanup()

    # The browser says which command it found, and adding from it saves that command.
    name = "browser lists helix as runs as hx and adds it as hx"
    sandbox = HxOnlySandbox(menu=only_alpha)
    try:
        before = open(sandbox.config_path, "rb").read()
        output, elapsed = run_scenario(
            binary, sandbox, name, [typed("s")],
            reached=("Discovered Tools", "helix (runs as hx)"),
        )
        check_terminal_restored(name, output, expect_exit=0)
        assert open(sandbox.config_path, "rb").read() == before, f"{name}: the menu was rewritten"
        output, elapsed = run_scenario(
            binary, sandbox, name, [typed("s"), (ENTER, 0.4), typed("j"), typed("l")],
            reached=("helix", "hx"), gone="(not found)",
        )
        check_terminal_restored(name, output, expect_exit=0)
        assert sandbox.saved_apps() == [("alpha", "alpha"), ("helix", "hx")], sandbox.saved_apps()
        print(f"  PASS: {name} (ended {elapsed:.2f}s after Ctrl+C)")
    except AssertionError as problem:
        failures.append(str(problem))
        print(f"  FAIL: {problem}")
    finally:
        sandbox.cleanup()

    # A menu that already has Helix (saved as `helix`): the browser does not offer it again.
    name = "browser does not offer helix again when the menu has it"
    sandbox = HxOnlySandbox(
        menu={**only_alpha, "apps": only_alpha["apps"] + [
            {"name": "helix", "executable": "helix", "category": "Misc",
             "description": "", "ascii_art": ""}]}
    )
    try:
        before = open(sandbox.config_path, "rb").read()
        output, elapsed = run_scenario(binary, sandbox, name, [typed("l"), typed("j")],
                                       reached=("helix",))
        check_terminal_restored(name, output, expect_exit=0)
        assert open(sandbox.config_path, "rb").read() == before, f"{name}: the menu was rewritten"
        print(f"  PASS: {name} (ended {elapsed:.2f}s after Ctrl+C)")
    except AssertionError as problem:
        failures.append(str(problem))
        print(f"  FAIL: {problem}")
    finally:
        sandbox.cleanup()


GONE_TIMEOUT = 2.0
# A menu that spins on a dead terminal burns a whole processor; one that leaves does not.
CPU_LIMIT = 0.3


def start_menu(binary, sandbox, size=(ROWS, COLUMNS), ignore_hup=False, wait_for_screen=True):
    """Start the menu as the only process in the terminal (no shell around it), so that its own
    exit status and processor time can be read. Returns (pid, master_fd, output)."""
    pid, master_fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", size[0], size[1], 0, 0))
        if ignore_hup:
            signal.signal(signal.SIGHUP, signal.SIG_IGN)
        os.execve(binary, [binary], sandbox.environment())
    output = bytearray()
    if wait_for_screen and not wait_for(master_fd, output, b"\x1b[?1049h", SHOW_UP_TIMEOUT):
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
        raise AssertionError("the menu never took the terminal")
    drain(master_fd, output, 0.3)
    return pid, master_fd, output


def wait_gone(pid, timeout):
    """(wait status, processor seconds, seconds waited) once the process ends, or (None, ...) if it
    is still running after `timeout`; a process left running is killed."""
    started = time.monotonic()
    while time.monotonic() - started < timeout:
        done, status, usage = os.wait4(pid, os.WNOHANG)
        if done:
            return status, usage.ru_utime + usage.ru_stime, time.monotonic() - started
        time.sleep(0.01)
    os.kill(pid, signal.SIGKILL)
    _, _, usage = os.wait4(pid, 0)
    return None, usage.ru_utime + usage.ru_stime, time.monotonic() - started


def window_closed_checks(binary):
    """The terminal window goes away: the menu must end by itself, quickly and without a spin."""
    sandbox = Sandbox()
    try:
        cases = [
            ("window closed", {}, "default"),
            ("window closed, SIGHUP ignored", {"ignore_hup": True}, "default"),
            ("window closed, 80x24", {"size": (24, 80)}, "default"),
            # A window of no size draws nothing, so a failing write never gives the loss away:
            # only the hung-up terminal does.
            ("window of no size closed", {"size": (0, 0)}, "none"),
            ("window of no size closed, SIGHUP ignored",
             {"size": (0, 0), "ignore_hup": True}, "none"),
        ]
        for name, options, _ in cases:
            try:
                pid, master_fd, _ = start_menu(binary, sandbox, **options)
                os.close(master_fd)
                status, cpu, waited = wait_gone(pid, GONE_TIMEOUT)
                assert status is not None, f"{name}: still running {GONE_TIMEOUT}s after the window closed"
                assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, (
                    f"{name}: ended with wait status {status}, expected a clean exit 0"
                )
                assert cpu < CPU_LIMIT, f"{name}: used {cpu:.2f}s of processor time"
                print(f"  PASS: {name} (gone after {waited:.2f}s, {cpu:.2f}s of processor)")
            except AssertionError as problem:
                failures.append(str(problem))
                print(f"  FAIL: {problem}")

        # SIGHUP alone, the window still there: the menu closes and puts the terminal back.
        name = "SIGHUP from outside"
        try:
            output, elapsed = run_scenario(binary, sandbox, name, [], how="hup")
            check_terminal_restored(name, output, expect_exit=0)
            print(f"  PASS: {name} (ended {elapsed:.2f}s after the signal)")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")

        # The last change survives: T cycles the theme and saves at once, then the window goes.
        name = "the last change is saved whole when the window closes"
        try:
            config_path = os.path.join(sandbox.home, ".config", "start-tui", "config.json")
            import json

            changed = 0
            for attempt in range(12):
                sandbox.write_config()
                pid, master_fd, _ = start_menu(binary, sandbox)
                presses = 1 + attempt % 4
                os.write(master_fd, b"T" * presses)
                time.sleep(0.002 * attempt)
                os.close(master_fd)
                status, cpu, waited = wait_gone(pid, GONE_TIMEOUT)
                assert status is not None, f"{name}: still running after the window closed"
                with open(config_path) as handle:
                    saved = json.load(handle)  # a half-written file would not parse
                leftovers = sorted(os.listdir(os.path.dirname(config_path)))
                assert leftovers == ["config.json"], f"{name}: files left behind: {leftovers}"
                # At least the first press had been seen when the window went, or none was.
                assert saved.get("theme_name", "default") in ("default", "dracula", "tokyo-night",
                                               "catppuccin-mocha", "nord"), saved.get("theme_name")
                changed += saved.get("theme_name", "default") != "default"
            # The test means nothing if no press ever got saved before the window went.
            assert changed > 0, f"{name}: no theme change was saved in 12 tries"
            print(f"  PASS: {name}")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")

        # A tool the menu launched is not the menu's to stop: it ignores the hangup, runs on, and
        # the menu waits for it and ends with the tool's own status, as it always did.
        name = "a launched tool is left running when the window closes"
        try:
            # The tool runs until it is told to finish, so a slow machine changes nothing.
            started_marker, finish_marker, done_marker = (
                os.path.join(sandbox.root, f"tool-{stage}") for stage in ("started", "finish", "finished")
            )
            sandbox.tool(
                "holdtool",
                f"[ \"$#\" -gt 0 ] && exit 0; trap '' HUP; echo up > '{started_marker}'; "
                f"while [ ! -e '{finish_marker}' ]; do sleep 0.05; done; echo done > '{done_marker}'; exit 5",
            )
            pid, master_fd, output = start_menu(binary, sandbox)
            for keystrokes in (b"l", b"j", b"j", ENTER):
                os.write(master_fd, keystrokes)
                drain(master_fd, output, 0.2)
            deadline = time.monotonic() + SHOW_UP_TIMEOUT
            while not os.path.exists(started_marker) and time.monotonic() < deadline:
                drain(master_fd, output, 0.05)
            assert os.path.exists(started_marker), f"{name}: the tool never started"
            os.close(master_fd)
            time.sleep(0.5)
            still_there, _, _ = os.wait4(pid, os.WNOHANG)
            with open(finish_marker, "w"):
                pass
            assert still_there == 0, f"{name}: the menu left while its tool was still running"
            status, cpu, waited = wait_gone(pid, 4.0)
            assert status is not None, f"{name}: the menu never ended"
            assert os.path.exists(done_marker), f"{name}: the tool was stopped before it finished"
            assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 5, (
                f"{name}: wait status {status}, expected the tool's exit 5"
            )
            print(f"  PASS: {name}")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")
        finally:
            sandbox.write_config()

        # Hiccups that are not a loss: a resize and a stop and continue leave the menu running.
        name = "a resize and a stop and continue do not end the menu"
        try:
            pid, master_fd, output = start_menu(binary, sandbox)
            for rows, columns in ((30, 100), (40, 120), (24, 80), (40, 120)):
                fcntl.ioctl(master_fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
                drain(master_fd, output, 0.15)
            os.kill(pid, signal.SIGSTOP)
            time.sleep(0.2)
            os.kill(pid, signal.SIGCONT)
            drain(master_fd, output, 0.5)
            done, _, _ = os.wait4(pid, os.WNOHANG)
            assert done == 0, f"{name}: the menu ended"
            os.write(master_fd, CTRL_C)
            drain(master_fd, output, 0.3)
            status, _, _ = wait_gone(pid, GONE_TIMEOUT)
            assert status is not None and os.WEXITSTATUS(status) == 0, (
                f"{name}: Ctrl+C no longer ends it normally ({status})"
            )
            os.close(master_fd)
            print(f"  PASS: {name}")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")
    finally:
        sandbox.cleanup()


def main():
    binary = os.path.abspath(sys.argv[1])
    sandbox = Sandbox()
    typed = lambda text: (text.encode(), 0.15)
    # name, keys typed before Ctrl+C, text that must be on screen when Ctrl+C is pressed
    scenarios = [
        ("normal", [], "Categories"),
        ("search", [typed("/"), typed("alpha")], "Search: alpha_"),
        ("search with a result highlighted", [typed("/"), typed("al")], "Search: al_"),
        ("add prompt", [typed("a"), typed("al")], "Add Application"),
        ("add confirmation", [typed("a"), typed("jq"), (ENTER, 0.4)], "Add Application - Confirm"),
        ("delete confirmation", [typed("l"), typed("d")], "Confirm Delete"),
        ("discovered tools", [typed("s")], "Discovered Tools"),
        ("full help", [typed("l"), typed("H")], "alpha --help"),
        ("tool still loading", [typed("l"), typed("j")], "Reading version and help..."),
        ("full help still loading", [typed("l"), typed("j"), typed("H")], "Reading help..."),
        # Saved as helix, found as hx: the preview says so without launching anything.
        ("tool found under another name", [typed("l"), typed("j"), typed("j"), typed("j")],
         ("helix", "runs as hx")),
    ]
    try:
        for name, keys, reached in scenarios:
            try:
                output, elapsed = run_scenario(binary, sandbox, name, keys, reached=reached)
                check_terminal_restored(name, output, expect_exit=0)
                assert not os.path.exists(sandbox.marker), f"{name}: a tool was launched"
                assert not os.path.exists(sandbox.marker_hx), f"{name}: a tool was launched"
                print(f"  PASS: {name} (ended {elapsed:.2f}s after Ctrl+C)")
            except AssertionError as problem:
                failures.append(str(problem))
                print(f"  FAIL: {problem}")

        # G on the categories column goes to the last row, Suggested (tools not on the sandbox
        # PATH): the apps column must switch to them, and g must bring Misc's tools back.
        for name, keys, reached, gone in [
            ("G shows the last category's apps", [typed("G")], "(not found)", "alpha"),
            ("g shows the first category's apps again", [typed("G"), typed("g")], "alpha", "(not found)"),
        ]:
            try:
                output, elapsed = run_scenario(
                    binary, sandbox, name, keys, reached=reached, gone=gone
                )
                check_terminal_restored(name, output, expect_exit=0)
                print(f"  PASS: {name} (ended {elapsed:.2f}s after Ctrl+C)")
            except AssertionError as problem:
                failures.append(str(problem))
                print(f"  FAIL: {problem}")

        # Every key fits the bottom bar of an 80-column terminal: whole keys on each row.
        for name, keys, rows in [
            (
                "80 columns: the bar lists every key of the menu",
                [],
                (
                    "hjkl/arrows move  g/G top/end  Enter launch  / search  a add  d/Del delete",
                    "s discover  H help  T theme  q/Esc/^C quit",
                ),
            ),
            (
                "80 columns: the bar lists every key of search",
                [typed("/")],
                ("type to search  Up/Down move  Enter launch  Esc close  ^C quit",),
            ),
        ]:
            try:
                output, elapsed = run_scenario(
                    binary, sandbox, name, keys, reached=rows, size=(24, 80)
                )
                check_terminal_restored(name, output, expect_exit=0)
                print(f"  PASS: {name} (ended {elapsed:.2f}s after Ctrl+C)")
            except AssertionError as problem:
                failures.append(str(problem))
                print(f"  FAIL: {problem}")

        name = "SIGINT from outside"
        try:
            output, elapsed = run_scenario(binary, sandbox, name, [], how="signal")
            check_terminal_restored(name, output, expect_exit=0)
            print(f"  PASS: {name} (ended {elapsed:.2f}s after the signal)")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")

        # A launched tool owns Ctrl+C: the tool takes it and the menu ends with the tool's status.
        name = "launched tool keeps Ctrl+C"
        try:
            keys = [typed("l"), typed("j"), typed("j"), (ENTER, 0.6)]
            output, elapsed = run_scenario(binary, sandbox, name, keys)
            assert b"tool-got-interrupt" in output, f"{name}: the tool did not receive Ctrl+C"
            # The tool's own output follows the menu, so text after it is not checked here.
            check_terminal_restored(name, output, expect_exit=7, launched=True)
            print(f"  PASS: {name}")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")

        # Enter on a tool saved as "helix" runs hx, the command it was found under.
        name = "tool found under another name is launched as that name"
        try:
            sandbox.write_config()
            keys = [typed("l"), typed("j"), typed("j"), typed("j"), (ENTER, 0.6)]
            output, elapsed = run_scenario(binary, sandbox, name, keys)
            assert os.path.exists(sandbox.marker_hx), f"{name}: hx was never run"
            assert b"hx-got-interrupt" in output, f"{name}: hx did not receive Ctrl+C"
            check_terminal_restored(name, output, expect_exit=7, launched=True)
            print(f"  PASS: {name}")
        except AssertionError as problem:
            failures.append(str(problem))
            print(f"  FAIL: {problem}")
        first_run_checks(binary, typed)
        window_closed_checks(binary)
    finally:
        sandbox.cleanup()

    if failures:
        print(f"{len(failures)} pty check(s) failed")
        sys.exit(1)
    print("All pty checks passed")


if __name__ == "__main__":
    main()
