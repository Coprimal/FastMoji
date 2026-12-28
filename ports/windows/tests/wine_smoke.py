#!/usr/bin/env python3
"""End-to-end check of the Windows port under Wine, on a virtual X server.

    cargo build -p fastmoji-windows --target x86_64-pc-windows-gnu
    python3 windows/tests/wine_smoke.py [path/to/fastmoji.exe]

Needs wine, mingw-w64, xvfb, xdotool and openbox. Uses a Wine prefix of its own: FASTMOJI_WINEPREFIX
if set (kept, so later runs start faster), else a temporary one. Wine is not Windows: this covers the
hook, typing, clipboard and windows, not real apps, UI Automation providers or color fonts.
"""

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def run(*args, **kwargs):
    return subprocess.run(args, check=True, capture_output=True, text=True, **kwargs).stdout.strip()


class Session:
    def __init__(self, exe, home):
        self.exe, self.home, self.failures = exe, home, 0
        self.name = "plain"

    def wine(self, *args):
        return subprocess.Popen(["wine", *map(str, args)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def start(self, **settings):
        """(Re)starts FastMoji with these settings."""
        self.command("--quit")
        time.sleep(0.5)
        self.settings_path.parent.mkdir(parents=True, exist_ok=True)
        self.settings_path.write_text(json.dumps({"welcomeShown": True, **settings}))
        self.wine(self.exe, "--background")
        time.sleep(2.5)

    def command(self, argument):
        self.wine(self.exe, argument).wait(20)

    def field(self, name="plain"):
        positions = Path(f"{self.home}/host.positions").read_text().splitlines()
        run("xdotool", "mousemove", *positions[name == "password"].split(), "click", "1")
        time.sleep(0.2)
        # Twice as often as needed at most: Wine's edit control deletes half an emoji at a time.
        self.key("End", *["BackSpace"] * (len(self.text(name).encode("utf-16-le")) // 2))
        self.expect_empty(name)
        run("xdotool", "mousemove", "700", "600")
        time.sleep(1.1)  # An idle gap: the trigger may start.
        self.name = name

    def expect_empty(self, name):
        if self.text(name):
            raise SystemExit(f"cannot clear the {name} field: {self.text(name)!r}")

    def type(self, text, delay=40):
        run("xdotool", "type", "--delay", str(delay), "--", text)

    def type_in_picker(self, text):
        """X11 does not know that Wine focused the picker: keys sent through it would miss."""
        self.wine(self.home / "wine_host.exe", "--type", text).wait(20)

    def key(self, *keys):
        if keys:
            run("xdotool", "key", "--delay", "30", *keys)

    def text(self, name=None):
        return Path(f"{self.home}/host.{name or self.name}").read_text()

    def expect(self, what, expected, actual=None):
        deadline = time.time() + 3
        while True:
            got = (actual or self.text)()
            if got == expected or time.time() > deadline:
                break
            time.sleep(0.05)
        ok = got == expected
        self.failures += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {what}" + ("" if ok else f": expected {expected!r}, got {got!r}"), flush=True)

    def windows(self, title="^FastMoji$"):
        """Number of FastMoji windows on screen, leaving out the empty hidden one."""
        command = ["xdotool", "search", "--onlyvisible", "--name", title]
        found = subprocess.run(command, capture_output=True, text=True).stdout.split()
        sizes = [run("xdotool", "getwindowgeometry", "--shell", w) for w in found]
        return sum("WIDTH=360" in s or "Settings" in title for s in sizes)

    def screenshot(self, name):
        directory = os.environ.get("FASTMOJI_SCREENSHOTS")
        if directory:
            time.sleep(0.4)
            subprocess.run(["import", "-window", "root", f"{directory}/{name}.png"], check=False)


def scenarios(s):
    s.start(emoticonsEnabled=True, textArrowsEnabled=True, customAliases=[{"alias": "shrug", "text": "¯\\_(ツ)_/¯"}])
    s.field()
    s.type("hi ::smile")
    s.expect("inline panel opens", 1, s.windows)
    s.screenshot("wine-inline")
    s.key("Return")
    s.expect("Enter picks", "hi 😄")
    s.expect("inline panel closes", 0, s.windows)
    s.type(" ::heart:")
    s.expect("::alias: inserts at once", "hi 😄 ❤️")
    # Unlike Windows, Wine lets the next key overtake what the hook types, so wait for it.
    s.type(" ::shrug:")
    s.expect("custom alias", "hi 😄 ❤️ ¯\\_(ツ)_/¯")
    s.type(" ok")
    s.expect("typing on", "hi 😄 ❤️ ¯\\_(ツ)_/¯ ok")

    s.field()
    s.type("std::vec ::sm")
    time.sleep(0.5)
    s.key("Escape")
    s.expect("Escape keeps the text", "std::vec ::sm")
    s.expect("Escape closes", 0, s.windows)

    s.field()
    s.type(":) a <3 b :D, ")
    s.expect("conversions", "🙂 a ❤️ b 😃, ")
    s.type("->")
    s.expect("arrows convert at once", "🙂 a ❤️ b 😃, →")
    # Wine's edit control deletes half an emoji, so undo an arrow.
    s.key("BackSpace")
    s.expect("Backspace undoes one", "🙂 a ❤️ b 😃, ->")

    s.field("password")
    s.type("::smile: :) ::smile")
    s.expect("password fields are left alone", "::smile: :) ::smile")
    s.expect("and open nothing", 0, s.windows)

    s.field()
    s.key("ctrl+semicolon")
    s.expect("hotkey opens the picker", 1, s.windows)
    s.screenshot("wine-hotkey")
    s.type_in_picker("rocket")
    s.screenshot("wine-search")
    s.type_in_picker("\n")
    s.expect("hotkey picker inserts", "🚀")
    s.key("ctrl+semicolon")
    s.expect("hotkey opens again", 1, s.windows)
    s.key("ctrl+semicolon")
    s.expect("hotkey closes", 0, s.windows)

    s.start(insertionMethod="paste", skinTone="medium")
    s.field()
    s.type("a ::wave:")
    s.expect("paste, with a skin tone", "a 👋🏽")

    s.start(ignoredApps=["WINE_HOST.exe"])
    s.field()
    s.type("::smile: ")
    s.key("ctrl+semicolon")
    s.expect("ignored app", "::smile: ")
    s.expect("no picker there", 0, s.windows)

    s.command("--settings")
    s.expect("a second launch opens Settings", 1, lambda: s.windows("^FastMoji Settings$"))
    s.screenshot("wine-settings")
    s.command("--quit")


def main():
    root = Path(__file__).parents[2]
    target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")) / "x86_64-pc-windows-gnu"
    exe = Path(sys.argv[1] if len(sys.argv) > 1 else target / "debug/fastmoji.exe").resolve()
    if "FASTMOJI_SMOKE" not in os.environ:
        with tempfile.TemporaryDirectory(prefix="fastmoji-smoke-") as home:
            source = Path(__file__).with_name("wine_host.c")
            run("x86_64-w64-mingw32-gcc", "-mwindows", "-o", f"{home}/wine_host.exe", str(source))
            env = {k: v for k, v in os.environ.items() if k != "WAYLAND_DISPLAY"}
            env |= {"FASTMOJI_SMOKE": home, "WINEDEBUG": os.environ.get("WINEDEBUG", "-all")}
            env["WINEPREFIX"] = os.environ.get("FASTMOJI_WINEPREFIX", f"{home}/prefix")
            env["WINEDLLOVERRIDES"] = "mscoree,mshtml="  # Don't offer to download them.
            command = ["xvfb-run", "-a", "-s", "-screen 0 1280x800x24", sys.executable, __file__, str(exe)]
            sys.exit(subprocess.run(command, env=env).returncode)

    s = Session(exe, Path(os.environ["FASTMOJI_SMOKE"]))
    window_manager = subprocess.Popen(["openbox"], stderr=subprocess.DEVNULL)
    try:
        appdata = run("wine", "cmd", "/c", "echo %APPDATA%", stdin=subprocess.DEVNULL)
        s.settings_path = Path(run("winepath", "-u", appdata)) / "FastMoji/settings.json"
        s.wine(s.home / "wine_host.exe", run("winepath", "-w", f"{s.home}/host"))
        run("xdotool", "search", "--sync", "--onlyvisible", "--name", "^host$")
        time.sleep(1)
        scenarios(s)
    finally:
        subprocess.run(["wineserver", "-k"], check=False)
        window_manager.terminate()
    print(f"{s.failures} failure(s)")
    sys.exit(bool(s.failures))


if __name__ == "__main__":
    main()
