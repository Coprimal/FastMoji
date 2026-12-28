#!/usr/bin/env python3
"""End-to-end check of FastMoji on X11: types into a GTK window through a virtual X server.

    cargo build -p fastmoji-linux && python3 linux/tests/x11_smoke.py [path/to/fastmoji]

Needs xvfb, xdotool, openbox, xclip, dbus, at-spi2-core and python3-gi (GTK 3). Uses its own X
server, D-Bus session and temporary home, so it never touches your desktop or settings.
"""

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HOST = """
import sys, gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk
out, wm_class = sys.argv[1:]
Gtk.Window.set_default_icon_name("x")
win = Gtk.Window(title="host")
win.set_wmclass(wm_class, wm_class)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
def save(entry, name):
    with open(out + "." + name, "w") as f: f.write(entry.get_text())
for name in ("plain", "password"):
    entry = Gtk.Entry(visibility=name == "plain")
    entry.connect("changed", save, name)
    save(entry, name)
    box.add(entry)
win.add(box)
win.set_default_size(300, 100)
win.move(100, 100)
win.connect("destroy", Gtk.main_quit)
win.show_all()
Gtk.main()
"""


def run(*args, **kwargs):
    return subprocess.run(args, check=True, capture_output=True, text=True, **kwargs).stdout.strip()


class Session:
    def __init__(self, binary, home):
        self.binary, self.home = binary, home
        self.processes = []
        self.failures = 0
        self.app = None

    def spawn(self, *args):
        process = subprocess.Popen(args)
        self.processes.append(process)
        return process

    def start(self, **settings):
        """(Re)starts FastMoji with these settings."""
        self.stop()
        config = self.home / "config/fastmoji"
        config.mkdir(parents=True, exist_ok=True)
        (config / "settings.json").write_text(json.dumps({"welcomeShown": True, **settings}))
        self.app = self.spawn(self.binary, "--background")
        time.sleep(1.2)
        self.focus("host")

    def stop(self):
        if self.app:
            run(self.binary, "--quit")
            self.app.wait(5)
            self.app = None

    def focus(self, name):
        run("xdotool", "search", "--sync", "--onlyvisible", "--name", f"^{name}$", "windowactivate", "--sync")

    def field(self, name="plain"):
        """Focuses an empty field, through a click like a user would."""
        run("xdotool", "mousemove", "200", "138" if name == "plain" else "175", "click", "1")
        run("xdotool", "key", "ctrl+a", "BackSpace")
        run("xdotool", "mousemove", "600", "600")
        time.sleep(1.1)  # An idle gap: the trigger may start.
        self.name = name

    def type(self, text, delay=40):
        run("xdotool", "type", "--delay", str(delay), "--", text)

    def key(self, *keys):
        run("xdotool", "key", "--delay", "40", *keys)

    def text(self):
        return Path(f"{self.home}/host.{self.name}").read_text()

    def expect(self, what, expected, actual=None):
        deadline = time.time() + 2
        while True:
            got = self.text() if actual is None else actual()
            if got == expected or time.time() > deadline:
                break
            time.sleep(0.05)
        ok = got == expected
        self.failures += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {what}" + ("" if ok else f": expected {expected!r}, got {got!r}"))

    def windows(self, visible=True):
        """Number of FastMoji picker windows on screen."""
        found = subprocess.run(
            ["xdotool", "search", "--onlyvisible", "--name", "^FastMoji$"], capture_output=True, text=True
        )
        return len(found.stdout.split())

    def panel_position(self):
        window = run("xdotool", "search", "--onlyvisible", "--name", "^FastMoji$")
        geometry = dict(l.split("=") for l in run("xdotool", "getwindowgeometry", "--shell", window).splitlines())
        return int(geometry["X"]), int(geometry["Y"])

    def screenshot(self, name):
        directory = os.environ.get("FASTMOJI_SCREENSHOTS")
        if directory:
            subprocess.run(["import", "-window", "root", f"{directory}/{name}.png"], check=False)


def clipboard():
    return subprocess.run(
        ["xclip", "-o", "-selection", "clipboard"], capture_output=True, text=True, timeout=5
    ).stdout


def scenarios(s):
    s.start(emoticonsEnabled=True, textArrowsEnabled=True, customAliases=[{"alias": "shrug", "text": "¯\\_(ツ)_/¯"}])

    s.field()
    s.type("hi ::smile")
    s.expect("inline panel opens", 1, s.windows)
    s.expect("below the caret, not at the pointer", True, lambda: s.panel_position()[0] < 190)
    s.screenshot("inline")
    s.key("Return")
    s.expect("Enter picks", "hi 😄")
    s.expect("inline panel closes", 0, s.windows)
    s.type(" ::heart:")
    s.expect("::alias: inserts at once", "hi 😄 ❤️")
    s.type(" ::shrug: ok")
    s.expect("custom alias, typing on", "hi 😄 ❤️ ¯\\_(ツ)_/¯ ok")

    s.field()
    s.type("::smile: and on", delay=12)
    s.expect("fast typing right after", "😄 and on")

    s.field()
    s.type("std::vec ::")
    s.key("Right", "Tab")
    s.expect("arrows and Tab", "std::vec ❤️")  # The second of "Frequently Used".
    s.type(" ::zz")
    s.key("Escape")
    s.expect("Escape keeps the text", "std::vec ❤️ ::zz")
    s.expect("Escape closes", 0, s.windows)

    s.field()
    s.type(":) a -> b :D, <3 ")
    s.expect("conversions", "🙂 a → b 😃, ❤️ ")
    s.key("BackSpace")
    s.expect("Backspace undoes one", "🙂 a → b 😃, <3")

    s.field("password")
    s.type("::smile: :) ::smile")
    s.key("Return")
    s.expect("password fields are left alone", "::smile: :) ::smile")
    s.expect("and open nothing", 0, s.windows)

    s.field()
    s.key("super+semicolon")
    s.expect("hotkey opens the picker", 1, s.windows)
    s.type("cuoi")
    time.sleep(0.2)
    s.screenshot("hotkey-search")
    s.key("ctrl+a", "BackSpace")
    s.type("rocket")
    s.key("Return")
    s.expect("hotkey picker inserts", "🚀")
    s.key("super+semicolon")
    s.expect("hotkey opens again", 1, s.windows)
    time.sleep(0.2)
    s.screenshot("hotkey-browse")
    s.key("super+semicolon")
    s.expect("hotkey closes", 0, s.windows)

    s.start(insertionMethod="paste", hotkeyAction="insertAndCopy", skinTone="medium")
    subprocess.run(["xclip", "-selection", "clipboard"], input="precious", text=True, check=True)
    s.field()
    s.type("a ::wave:")
    s.expect("paste, with a skin tone", "a 👋🏽")
    time.sleep(0.9)
    s.expect("clipboard restored", "precious", clipboard)
    s.key("super+semicolon")
    time.sleep(0.4)
    s.type("tada")
    s.key("Return")
    s.expect("insert and copy", "a 👋🏽🎉")
    s.expect("the copy stays", "🎉", clipboard)

    s.start(ignoredApps=["Hostapp"], emoticonsEnabled=True)
    s.field()
    s.type("::smile: :) ")
    s.expect("ignored app", "::smile: :) ", None)
    s.key("super+semicolon")
    s.expect("no picker there", 0, s.windows)

    s.start()
    run(s.binary, "--pause")
    s.field()
    s.type("::smile: ")
    s.expect("paused", "::smile: ")
    run(s.binary, "--resume")
    s.type("::smile: ")
    s.expect("resumed", "::smile: 😄 ")

    run(s.binary)
    time.sleep(0.5)
    s.screenshot("settings")
    settings = ["xdotool", "search", "--onlyvisible", "--name", "^FastMoji Settings$"]
    count = lambda: len(subprocess.run(settings, capture_output=True, text=True).stdout.split())
    s.expect("a second launch opens Settings", 1, count)
    s.stop()


def main():
    binary = os.path.abspath(
        sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parents[2] / "target/debug/fastmoji"
    )
    if "FASTMOJI_SMOKE" not in os.environ:
        with tempfile.TemporaryDirectory(prefix="fastmoji-smoke-") as home:
            env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY", "XMODIFIERS")}
            env |= {"FASTMOJI_SMOKE": home, "GDK_BACKEND": "x11", "GTK_IM_MODULE": "", "QT_IM_MODULE": ""}
            env |= {f"XDG_{k.upper()}_HOME": f"{home}/{k}" for k in ("config", "data", "cache")}
            command = ["xvfb-run", "-a", "-s", "-screen 0 1280x800x24", "dbus-run-session", "--"]
            sys.exit(subprocess.run([*command, sys.executable, __file__, binary], env=env).returncode)

    session = Session(binary, Path(os.environ["FASTMOJI_SMOKE"]))
    try:
        session.spawn("openbox")
        time.sleep(0.5)
        session.spawn(sys.executable, "-c", HOST, str(session.home / "host"), "Hostapp")
        scenarios(session)
    finally:
        for process in session.processes:
            process.terminate()
    print(f"{session.failures} failure(s)")
    sys.exit(bool(session.failures))


if __name__ == "__main__":
    main()
