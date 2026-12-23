"""Exercise the two clients and offline agent CLIs in one disposable Core."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import select
import shutil
import subprocess as sp
import tempfile
import time
import unicodedata


NAMES = ("shell", "codex", "pi")
LINE = "SAMPLE 中文文本 END"
CODE = "    return 42;"


def require(ok, what):
    if not ok:
        raise RuntimeError(what)


def columns(text):
    # Our synthetic selection lines contain ASCII and full-width Chinese.
    return sum(2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in text)


def wait(check, what, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.08)
    raise TimeoutError(what)


class Fixture:
    def __init__(self, root, *, disposable_desktop=False):
        self.root = root
        self.clipboard = disposable_desktop
        self.socket = root / "core.sock"
        self.mux = root / "mux.sock"
        proxy = "http://127.0.0.1:1"
        self.env = dict(
            HOME=str(root), PATH=os.environ["PATH"], TERM="xterm-256color",
            LANG="en_US.UTF-8", SHELL="/bin/sh", ZDOTDIR=str(root),
            XDG_STATE_HOME=str(root), XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
            HC_SESSION=root.name, HC_SOCKET=str(self.socket),
            CODEX_HOME=str(root / "codex"), PI_CODING_AGENT_DIR=str(root / "pi"),
            PI_OFFLINE="1", DO_NOT_TRACK="1", HTTP_PROXY=proxy, HTTPS_PROXY=proxy,
            ALL_PROXY=proxy, NO_PROXY="127.0.0.1,localhost",
        )
        (root / "codex").mkdir()
        (root / "pi").mkdir()
        # No credentials or provider. Both real CLIs only execute local ! commands.
        (root / "codex/config.toml").write_text(f'''model_provider = "local"
model = "gpt-5.4"
cli_auth_credentials_store = "file"
check_for_update_on_startup = false
[analytics]
enabled = false
[feedback]
enabled = false
[model_providers.local]
name = "No listener"
base_url = "{proxy}/v1"
wire_api = "responses"
requires_openai_auth = false
env_key = "HERDRLET_MISSING_KEY"
request_max_retries = 0
stream_max_retries = 0
''')

    def run(self, *args):
        return sp.check_output(args, cwd=self.root, env=self.env, timeout=20, text=True)

    def hc(self, *args):
        return self.run("hc", *args)

    def get(self, name):
        return json.loads(self.hc("get", name))

    def read(self, name):
        return self.hc("read", name)

    def identities(self):
        return [(t["address"], t["pid"], t["created_ms"]) for t in map(self.get, NAMES)]

    def grid(self, name):
        term = self.get(name)
        return term["cols"], term["rows"]

    def reset_clipboard(self):
        require(self.clipboard, "A personal pasteboard must not be used")
        # A previous successful copy cannot pass a second time.
        sp.run(["pbcopy"], env=self.env, input=b"before-drag", check=True, timeout=5)

    def expect_clipboard(self, label, wanted):
        require(self.clipboard, "A personal pasteboard must not be used")

        def read():
            # Do not translate line endings.
            return sp.check_output(["pbpaste"], env=self.env, timeout=5).decode("utf-8")

        try:
            wait(lambda: read() == wanted, f"{label} clipboard mismatch", 5)
        except TimeoutError:
            actual = read()
            mismatch = next((i for i, (a, b) in enumerate(zip(wanted, actual)) if a != b),
                            min(len(wanted), len(actual)))
            print(f"{label} expected {len(wanted)} chars, got {len(actual)}, "
                  f"first difference at offset {mismatch}", flush=True)
            raise
        print(f"PASS {label} exact copy ({len(wanted)} characters)", flush=True)

    def launch(self, name, program, *args):
        folder = self.root / ("q-" + name)
        folder.mkdir()
        (folder / "answer.sh").write_text(
            f"echo '{name.upper()}_{LINE}'\nsleep 0.5\necho '{CODE}'\necho 'second_line_456'\n"
        )
        self.hc("run", "--bg", "--no-parent", "--cwd", folder, "--name", name,
                "--", shutil.which(program), *args)

    def ready(self, name):
        text = self.read(name).lower()
        if "trust" in text and "continue" in text:
            self.hc("keys", name, "enter")
            time.sleep(0.5)
            return False
        labels = ("for shortcuts", "ask codex") if name == "codex" else ("pi v", "/login", "hotkeys")
        return any(label in text for label in labels) and "loading" not in text

    def start(self):
        for program in ("hc", "codex", "pi"):
            print(self.run(program, "--version").strip(), flush=True)
        self.hc("server", "start")
        require(self.socket.is_socket() and json.loads(self.hc("ls"))["terminals"] == [],
                "Expected a new empty private Core")
        self.launch("shell", "/bin/sh", "-i")
        self.launch("codex", "codex", "--strict-config", "--sandbox", "read-only")
        self.launch("pi", "pi", "--offline", "--no-tools", "--no-context-files", "--no-mcp",
                    "--no-session", "--no-extensions", "--no-skills", "--no-themes",
                    "--no-prompt-templates")
        for name in ("codex", "pi"):
            wait(lambda: self.ready(name), f"{name} startup", 60)
        self.hc("send", "shell", "echo SHELL_$(expr 3 + 4)")
        wait(lambda: "SHELL_7" in self.read("shell"), "shell ready")
        self.original = self.identities()

    def stop(self):
        if self.mux.is_socket():
            sp.run(["tmux", "-S", self.mux, "kill-server"], env=self.env,
                   stderr=sp.DEVNULL, timeout=5)
        if self.socket.is_socket():
            self.hc("server", "stop")


class Tui:
    def __init__(self, fixture, binary):
        self.f = fixture
        self.binary = binary

    def tm(self, *args):
        return self.f.run("tmux", "-f", "/dev/null", "-S", self.f.mux, *args)

    def pane(self):
        return self.tm("capture-pane", "-p", "-t", "trial")

    def expect(self, marker):
        wait(lambda: marker in self.pane(), f"TUI display {marker!r}")

    def send(self, chars):
        self.tm("send-keys", "-t", "trial", "-H", *(f"{b:02x}" for b in chars.encode()))

    def open(self):
        self.tm("new-session", "-d", "-x", "112", "-y", "35", "-s", "trial",
                self.binary, "--socket", self.f.socket)
        for label in ("q-shell", ">_ q-codex", "π q-pi"):
            self.expect(label)

    def select(self, name):
        rows = self.pane().splitlines()
        y = next(i + 1 for i, line in enumerate(rows) if "q-" + name in line[:31])
        self.send(f"\033[<0;10;{y}M\033[<0;10;{y}m")
        wait(lambda: self.f.grid(name)[0] < 112, f"TUI attaching {name}")

    def close(self):
        self.tm("set-option", "-w", "-t", "trial", "remain-on-exit", "on")
        self.tm("send-keys", "-t", "trial", "F10")
        wait(lambda: self.tm("display", "-p", "-t", "trial", "#{pane_dead}").strip() == "1",
             "F10 exit")
        require(self.tm("display", "-p", "-t", "trial", "#{pane_dead_status}").strip() == "0",
                "TUI did not exit successfully")
        self.tm("kill-session", "-t", "trial")
        require(self.f.identities() == self.f.original, "Terminals changed after F10")

    def sample(self, name):
        if name != "shell":
            self.select(name)
            self.expect("OpenAI Codex" if name == "codex" else "/login")
        if name == "pi":
            self.send("/hotkeys")
            self.expect("/hotkeys")
            self.send("\r")
            self.expect("excluded from context")
            self.wheel(64)
            self.expect("Jump to latest message")
            self.wheel(65)
            self.expect("excluded from context")
        command = ("" if name == "shell" else "!") + "sh answer.sh"
        self.send(command)
        self.expect("sh answer.sh")
        if name != "shell":
            require("!sh answer.sh" in self.f.read(name).replace("! ", "!"),
                    f"{name} local shell prefix missing")
        # Codex treats Enter during a burst of typed text as a pasted newline.
        time.sleep(0.4)
        self.send("\r")
        self.expect(name.upper() + "_" + LINE)
        self.expect("second_line_456")
        self.expect(CODE)

    def wheel(self, code):
        self.send(f"\033[<{code};65;12M" * 5)

    def selection(self, name):
        # Pi copies on mouse-up. Do not even start its drag on a personal desktop.
        if name == "pi" and not self.f.clipboard:
            return
        text = name.upper() + "_" + LINE
        row, line = next((y, s) for y, s in enumerate(self.pane().splitlines(), 1) if text in s)
        start = columns(line.partition(text)[0]) + 1
        # With the same reports in hc attach, Codex excludes the right
        # boundary. Pi includes the last cell under the pointer.
        end = start + columns(text) - (0 if name == "codex" else 1)
        if self.f.clipboard:
            self.f.reset_clipboard()
        # SGR mouse reports in the outer terminal's one-based cell coordinates.
        for button, x, kind in [(0, start, "M"), (32, (start + end) // 2, "M"),
                                (32, end, "M"), (0, end, "m")]:
            self.send(f"\033[<{button};{x};{row}{kind}")
            time.sleep(0.05)
        if name == "codex":
            self.expect("copy ·")
            # Check the highlighted text even on a personal Mac. The prompt
            # also appears when the last character is outside the selection.
            selected = re.compile(r"\x1b\[[\d;:]*m" + re.escape(text) + r"\x1b\[")
            wait(lambda: selected.search(self.tm("capture-pane", "-ep", "-t", "trial")),
                 "Codex did not highlight the complete sample", 3)
            self.send("\x03" if self.f.clipboard else "\x1b")
            wait(lambda: "copy ·" not in self.pane(), "TUI Codex selection did not clear")
        if self.f.clipboard:
            self.f.expect_clipboard(f"TUI {name}", text)

    def check(self):
        self.open()
        self.select("shell")
        self.expect("SHELL_7")
        self.send("printf 'HIST-%03d\\n' $(seq 1 100)\r")
        self.expect("HIST-100")
        self.wheel(64)
        wait(lambda: "HIST-100" not in self.pane() and "HIST-080" in self.pane(), "wheel up")
        self.wheel(65)
        self.expect("HIST-100")
        self.sample("shell")
        for name in ("codex", "pi"):
            self.sample(name)
            self.selection(name)
            if name == "codex":
                self.tm("send-keys", "-t", "trial", "F2")
                self.expect("Warnings")
                self.tm("send-keys", "-t", "trial", "Escape")
                wait(lambda: "Warnings" not in self.pane(), "Codex dismiss F2")
            turn = self.f.get(name).get("turn")
            draft = name + "Draft中文🐈"
            self.send(f"\033[200~{draft}\nnextXYZ\033[201~")
            self.expect(draft)
            self.expect("nextXYZ")
            self.send("\x7f")
            wait(lambda: "nextXYZ" not in self.pane() and "nextXY" in self.pane(),
                 f"{name} backspace")
            text = self.f.read(name)
            require(text.count(draft) == text.count("nextXY") == 1 and "nextXYZ" not in text,
                    f"{name} paste duplicated or corrupted")
            require(self.f.get(name).get("turn") == turn, f"{name} paste was submitted")
            print(f"PASS TUI {name} output, multiline paste and backspace", flush=True)
        old = self.f.grid("pi")
        self.tm("resize-window", "-t", "trial", "-x", "102", "-y", "30")
        wait(lambda: self.f.grid("pi")[0] < old[0] and self.f.grid("pi")[1] < old[1], "resize")
        self.expect("piDraft中文🐈")
        self.close()
        self.open()
        for name, other in (("codex", "pi"), ("pi", "codex")):
            self.select(name)
            self.expect(name + "Draft中文🐈")
            self.expect("nextXY")
            require(other + "Draft" not in self.pane(), "Stale text crossed attachments")
        self.send("\033[1;2Q")  # Shift+F2
        wait(lambda: len(json.loads(self.f.hc("ls"))["terminals"]) == 4, "Shift+F2 new shell")
        self.close()
        print("PASS TUI scroll, F2, Shift+F2, resize, switch, F10 and reattach", flush=True)
        print(("PASS" if self.f.clipboard else "NOT RUN") + " TUI clipboard (Codex, Pi)")


class Mac:
    """AppKit receives NSEvents inside a test-only build of the desktop binary."""

    def __init__(self, fixture, binary):
        self.f = fixture
        self.binary = binary
        self.clipboard = fixture.clipboard

    def step(self, *args):
        require(self.proc.poll() is None, "Mac GUI exited early")
        print(*args, file=self.proc.stdin, flush=True)
        require(select.select([self.proc.stdout], [], [], 5)[0], "AppKit driver stalled")
        reply = self.proc.stdout.readline().strip()
        if args[0] in ("window", "terminal"):
            return None if reply == "waiting" else tuple(map(float, reply.split()))
        if args[0] == "find":
            return reply == "yes"
        require(reply == "ok", f"AppKit driver could not send {args[0]} ({reply!r})")

    def key(self, char, cmd=False):
        codes = {"1": 18, "2": 19, "3": 20, "4": 21, "=": 24, "0": 29,
                 "f": 3, "c": 8, "v": 9, "\x1b": 53}
        self.step("key", codes[char], char, int(cmd))

    def sidebar(self):
        # The PTY can have the correct grid while the native clip view
        # still hides the first columns. Inspect both after the resize.
        def toggle(x):
            self.step("point", 1, x, 18, 0)
            time.sleep(0.05)
            self.step("point", 2, x, 18, 0)

        initial = self.f.grid("shell")
        self.step("resize", 1260, 776)
        wait(lambda: self.f.grid("shell")[0] > 112, "Mac wide terminal")
        original = self.f.grid("shell")
        rect = wait(lambda: self.step("terminal"), "Mac terminal frame")
        require(rect[0] > 100 and rect[2] == 0, f"Mac initial frame {rect}")
        toggle(201)
        wait(lambda: self.f.grid("shell")[0] > original[0], "Mac hide sidebar")
        expanded = self.step("terminal")
        require(expanded[0] < rect[0] and expanded[1] > rect[1], f"Mac expanded frame {expanded}")
        # A full-screen program can leave its hidden cursor at the right
        # edge. The focused input follows it while the old grid is wider.
        self.f.hc("send", "shell", r"printf '\033[?1049h\033[?25l\033[2J\033[999;999H\033[4DEDGE!'; "
                  r"read -r reply; printf '\033[?25h\033[?1049l'")
        wait(lambda: self.f.read("shell").rstrip().endswith("EDGE!"), "Mac right edge")
        time.sleep(0.1)
        toggle(98)
        wait(lambda: self.f.grid("shell") == original, "Mac show sidebar")
        restored = self.step("terminal")
        require(restored == rect, f"Mac restored frame {restored}, expected {rect}")
        self.f.hc("keys", "shell", "enter")
        self.step("resize", self.width, self.height)
        wait(lambda: self.f.grid("shell") == initial, "Mac restore window")
        print("PASS Mac sidebar restores the visible terminal and grid", flush=True)

    def select(self, name):
        self.key(str(NAMES.index(name) + 1), True)
        wait(lambda: self.f.grid(name)[0] < 112, f"Mac GUI attaching {name}")
        wait(lambda: name.upper() + "_" + LINE in self.f.read(name), f"{name} redraw")
        # The agent redraws after SIGWINCH and Core then sends the updated frame.
        time.sleep(0.25)
        if name != "shell":
            require(name + "Draft中文🐈" in self.f.read(name), f"{name} draft on GUI attach")

    def drag(self, name, start, end=None, *, reverse=False, shift=False):
        screen = self.f.read(name).splitlines()
        cols, rows = self.f.grid(name)
        # Default sidebar, padding, title and footer. Positions are relative
        # to the window's content, never global display or cursor coordinates.
        cw = (self.width - 248) / cols
        ch = (self.height - 73) // rows

        def cell(text, last):
            y, line = next((i, s) for i, s in enumerate(screen) if text in s)
            prefix = line[:line.index(text)] + (text if last else "")
            x = columns(prefix)
            require(y < rows and x <= cols, f"{name} output outside grid")
            # Only a Codex-owned selection ends at the next cell. Keep
            # this CLI-specific choice out of the terminal binding.
            inclusive = last and (name != "codex" or shift)
            return 238 + (x + (-0.32 if inclusive else 0.32)) * cw, 46 + (y + 0.5) * ch

        a, b = cell(start, False), cell(end or start, True)
        if reverse:
            a, b = b, a
        print(f"Mac {name} drag {cols}x{rows} shift={shift} reverse={reverse}", flush=True)
        self.step("point", 1, *a, int(shift))
        # Exercise a release beyond the last movement. Both local selection
        # and programs that finalize on mouse-up need the full range.
        for i in range(1, 12):
            time.sleep(0.018)
            x, y = (p + (q - p) * i / 12 for p, q in zip(a, b))
            self.step("point", 6, x, y, int(shift))
        time.sleep(0.018)
        self.step("point", 2, *b, int(shift))

    def compose(self, name):
        def suffix():
            return [line.partition("nextXY")[2].rstrip()
                    for line in self.f.read(name).splitlines() if "nextXY" in line]

        self.key("4")
        wait(lambda: suffix() == ["4"], f"{name} GUI typing")
        # Drive AppKit's text input client, without changing the system input source.
        for text in ("nih", "ni", "", "nihao"):
            self.step("mark", text)
            time.sleep(0.1)
            require(suffix() == ["4"], f"{name} sent unconfirmed text")
        self.step("commit", "你好")
        wait(lambda: suffix() == ["4你好"], f"{name} Chinese commit")
        print(f"PASS Mac {name} composition, cancel and commit", flush=True)

    def copy(self, name, start, end=None, *, reverse=False, shift=False, expected=None):
        if self.clipboard:
            self.f.reset_clipboard()
        self.drag(name, start, end, reverse=reverse, shift=shift)
        if name == "codex" and not shift:
            wait(lambda: "copy ·" in self.f.read(name), "Codex did not retain mouse selection")
        if self.clipboard:
            if name != "pi":
                self.key("c", True)
            self.f.expect_clipboard(f"Mac {name}", expected or start)
        elif name == "codex" and not shift:
            self.key("\x1b")
        if name == "codex" and not shift:
            wait(lambda: "copy ·" not in self.f.read(name), "Codex selection did not clear")

    def paste(self, name, expected):
        turn = self.f.get(name).get("turn")
        lines = expected.splitlines()
        before = self.f.read(name)
        self.key("v", True)
        wait(lambda: self.f.read(name).count(lines[-1]) > before.count(lines[-1]), f"{name} paste")
        time.sleep(0.2)
        after = self.f.read(name)
        require(all(after.count(line) == before.count(line) + 1 for line in lines),
                f"{name} incomplete or duplicate paste")
        if name == "shell":
            require(after.rstrip().endswith(expected), "Shell paste left the prompt")
        else:
            # Codex prefixes each visible input line with a left margin.
            margin = next(s.partition("nextXY")[0] for s in before.splitlines() if "nextXY" in s)
            draft = "nextXY4你好" + ("\n" + margin).join(lines)
            require(draft in after, f"{name} paste changed the draft or indentation")
        require(self.f.get(name).get("turn") == turn, f"{name} paste was submitted")
        print(f"PASS Mac {name} paste once without submitting", flush=True)

    def check(self):
        with sp.Popen([self.binary, "--socket", self.f.socket], env=self.f.env, cwd=self.f.root,
                      stdin=sp.PIPE, stdout=sp.PIPE, text=True) as self.proc:
            try:
                self.width, self.height = wait(lambda: self.step("window"), "AppKit window")
                # The first window precedes the async catalog snapshot.
                time.sleep(0.5)
                self.exercise()
                print("close", file=self.proc.stdin, flush=True)
                require(self.proc.wait(timeout=6) == 0, "Mac GUI close")
            finally:
                if self.proc.poll() is None:
                    self.proc.terminate()
                    try:
                        self.proc.wait(timeout=3)
                    except sp.TimeoutExpired:
                        self.proc.kill()
        require(self.f.identities() == self.f.original, "Terminals changed after GUI close")

    def exercise(self):
        self.select("shell")
        self.sidebar()
        if self.clipboard:
            self.copy("shell", "SHELL_" + LINE)
            self.paste("shell", "SHELL_" + LINE)
        self.select("codex")
        original = self.f.grid("codex")
        self.key("=", True)
        wait(lambda: self.f.grid("codex")[0] < original[0], "Mac zoom")
        self.key("0", True)
        wait(lambda: self.f.grid("codex") == original, "Mac zoom reset")
        self.compose("codex")
        first, last = "CODEX_" + LINE, "second_line_456"
        self.copy("codex", first, shift=True)
        self.copy("codex", last)
        self.key("f", True)
        wait(lambda: self.step("find"), "Find did not take keyboard focus")
        self.copy("codex", last, reverse=True)
        require(not self.step("find"), "Find kept focus after the first drag")
        for reverse in (False, True):
            self.copy("codex", first, last, reverse=reverse, expected=f"{first}\n{CODE}\n{last}")
        if self.clipboard:
            self.paste("codex", f"{first}\n{CODE}\n{last}")
        print("PASS Mac Codex zoom, Shift to plain drag, Find, forward and backward selection", flush=True)
        self.select("pi")
        self.compose("pi")
        if self.clipboard:
            self.copy("pi", "PI_" + LINE)
            self.paste("pi", "PI_" + LINE)
        self.select("codex")
        # A draft in Core alone cannot prove the GUI switched its input route.
        self.key("4")
        tail = last if self.clipboard else "nextXY4你好"
        wait(lambda: tail + "4" in self.f.read("codex"), "Codex input on return")
        pi_tail = "nextXY4你好" + ("PI_" + LINE if self.clipboard else "")
        require(any(line.rstrip().endswith(pi_tail) for line in self.f.read("pi").splitlines()),
                "Pi draft changed after switching to Codex")
        print("PASS Mac Pi input, switch and draft persistence", flush=True)
        print(("PASS" if self.clipboard else "NOT RUN") + " Mac GUI clipboard (shell, Codex, Pi)")


def build(folder, binding):
    # Keep the test driver out of the usual binary, even on an interrupted build.
    project = Path(__file__).resolve().parents[1]
    for name in ("src", "assets"):
        (folder / name).symlink_to(project / name)
    shutil.copyfile(project / "Cargo.lock", folder / "Cargo.lock")
    name = "herdrlet-agent-check"
    manifest = folder / "Cargo.toml"
    toml = (project / "Cargo.toml").read_text()
    toml += f'\n[[bin]]\nname = "{name}"\npath = "src/main.rs"\n'
    # macOS keeps hundreds of split debug objects per temporary build.
    # Disable them only for the test binary, leaving dependency builds alone.
    toml += '\n[profile.dev.package.herdrlet]\ndebug = 0\n'
    if binding:
        toml += '\n[patch."https://github.com/minifish-org/nsh-ghostty"]\n'
        toml += 'nsh-ghostty = {path = ' + json.dumps(str(binding.resolve())) + '}\n'
    manifest.write_text(toml)
    target = Path(os.environ.get("CARGO_TARGET_DIR", project / "target")).resolve()
    common = ["--manifest-path", manifest, "--target-dir", target, "--bin", name]
    # Only the override needs a new lockfile. Never run either crate's Rust
    # tests here. The all-feature suite already exercises the NSH TUI backend.
    if binding:
        metadata = json.loads(sp.check_output([
            "cargo", "metadata", "--manifest-path", manifest, "--format-version", "1",
            "--offline", "--filter-platform", "aarch64-apple-darwin",
        ], cwd=project))
        dep, = [p for p in metadata["packages"] if p["name"] == "nsh-ghostty"]
        require(Path(dep["manifest_path"]).parent.samefile(binding), "Binding override was ignored")
        print("Using", dep["id"], flush=True)
        common.append("--offline")
    sp.run(["cargo", "build", *common, "--locked", "--no-default-features", "--features", "tui"],
           cwd=project, check=True)
    tui = shutil.copy2(target / "debug" / name, folder / "tui")
    driver = folder / "window.o"
    sp.run(["xcrun", "clang", "-Wall", "-Werror", "-fobjc-arc", "-c", "scripts/agent-window.m",
            "-o", driver], cwd=project, check=True)
    # rustc links from the temporary package root. Key the link argument
    # by object content so a random directory doesn't create a new target.
    driver = driver.rename(folder / (hashlib.sha256(driver.read_bytes()).hexdigest() + ".o"))
    sp.run(["cargo", "rustc", *common, "--locked", "--", "-C", f"link-arg={driver.name}"],
           cwd=project, check=True)
    return tui, shutil.copy2(target / "debug" / name, folder / "gui")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binding", type=Path, help="check a local nsh-ghostty checkout offline")
    parser.add_argument("--disposable-desktop", action="store_true",
                        help="only on a disposable Mac login! Replaces the system clipboard")
    args = parser.parse_args()
    for tool in ("hc", "codex", "pi", "tmux", "xcrun"):
        require(shutil.which(tool), f"NOT RUN missing {tool}")
    if args.binding:
        require((args.binding / "Cargo.toml").is_file(), "Missing binding checkout")
    with tempfile.TemporaryDirectory(prefix="herdr-build-") as build_root:
        tui, gui = build(Path(build_root), args.binding)
        with tempfile.TemporaryDirectory(prefix="herdr-agents-", dir="/tmp") as home:
            fixture = Fixture(Path(home), disposable_desktop=args.disposable_desktop)
            try:
                fixture.start()
                Tui(fixture, tui).check()
                Mac(fixture, gui).check()
            finally:
                fixture.stop()


if __name__ == "__main__":
    main()
