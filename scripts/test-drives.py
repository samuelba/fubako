#!/usr/bin/python3
"""Runs the test of drives against a made-up service that tells of them, so none is touched.

  scripts/test-drives.py

Its drive appears a moment after the start. The first time it is to be unmounted, a program still
uses it. Needs PyGObject and dbus-run-session.
"""

import os
import subprocess
import sys
import tempfile

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
TEST = ["cargo", "test", "-q", "-p", "fubako-core", "--test", "drives"]
if sys.argv[1:] != ["--session"]:
    subprocess.run([*TEST, "--no-run"], check=True)
    session = ["dbus-run-session", "--", sys.executable, os.path.abspath(__file__), "--session"]
    with tempfile.TemporaryDirectory() as runtime:
        own = {**os.environ, "XDG_RUNTIME_DIR": runtime, "GVFS_DISABLE_FUSE": "1"}
        sys.exit(subprocess.run(["timeout", "60", *session], env=own).returncode)

NAME = "org.gtk.vfs.UDisks2VolumeMonitor"
PATH = "/org/gtk/Private/RemoteVolumeMonitor"
INTERFACE = "org.gtk.Private.RemoteVolumeMonitor"
DRIVES = "a(ssssbbbbbbbbuasa{ss}sa{sv})"
VOLUMES = "a(ssssssbbssa{ss}sa{sv})"
MOUNT = "(ssssssbsassa{sv})"
XML = f"""<node><interface name="{INTERFACE}">
<method name="IsSupported"><arg type="b" direction="out"/></method>
<method name="List"><arg type="{DRIVES}" direction="out"/><arg type="{VOLUMES}" direction="out"/>
<arg type="a{MOUNT}" direction="out"/></method>
<method name="MountUnmount"><arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="u" direction="in"/><arg type="s" direction="in"/></method>
<method name="MountOpReply"><arg type="s" direction="in"/><arg type="i" direction="in"/>
<arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="b" direction="in"/></method>
</interface></node>"""
STICK = ("m1", "Stick", "drive-removable-media-usb", "drive-removable-media-usb", "",
         "file:///nowhere/stick", True, "", [], "", {})

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
loop = GLib.MainLoop()
mounts, waiting, tests = [], [], []
status = 1


def tell(signal, kind, *values):
    bus.emit_signal(None, PATH, INTERFACE, signal, GLib.Variant(kind, (NAME, *values)))


def called(_bus, _sender, _path, _interface, method, arguments, call):
    if method == "IsSupported":
        call.return_value(GLib.Variant("(b)", (True,)))
    elif method == "List":
        call.return_value(GLib.Variant(f"({DRIVES}{VOLUMES}a{MOUNT})", ([], [], mounts)))
    elif method == "MountUnmount" and not waiting:
        waiting.append(call)
        operation = arguments.unpack()[3]
        words = "The drive is busy\nA program uses it"
        choices = ["Unmount Anyway", "Cancel"]
        tell("MountOpShowProcesses", "(sssaias)", operation, words, [1], choices)
    elif method == "MountOpReply":
        call.return_value(None)
        handled = Gio.IOErrorEnum.FAILED_HANDLED
        waiting[0].return_error_literal(Gio.io_error_quark(), handled, "Given up")
    else:
        call.return_value(None)
        mounts.clear()
        tell("MountRemoved", f"(ss{MOUNT})", "m1", STICK)


def plug_in():
    mounts.append(STICK)
    tell("MountAdded", f"(ss{MOUNT})", "m1", STICK)


def ended(process, result):
    global status
    status = 0 if process.wait_finish(result) and process.get_successful() else 1
    loop.quit()


def start(*_):
    flags = Gio.SubprocessFlags.NONE
    tests.append(Gio.Subprocess.new([*TEST, "--", "--ignored"], flags))
    tests[0].wait_async(None, ended)
    GLib.timeout_add_seconds(3, plug_in)


bus.register_object(PATH, Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], called, None, None)
Gio.bus_own_name_on_connection(bus, NAME, Gio.BusNameOwnerFlags.NONE, start, None)
loop.run()
sys.exit(status)
