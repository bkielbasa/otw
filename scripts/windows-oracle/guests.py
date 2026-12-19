#!/usr/bin/env python3
"""Run OTW's own guest programs (binaries/guests) on real Windows and keep
what they print, to compare with what OTW's unit tests hold of them. Runs in
the windows-oracle workflow (windows-oracle.yml and README.md here):

    python scripts/windows-oracle/guests.py REPO_DIR OUT_DIR [NAME...]

Each guest runs as OTW ran it in the headless runner (GUESTS: the same folder
layout and command line), with a time limit (LIMIT); OUT_DIR/NAME.txt gets its
exit code and its standard output and error. A guest that fails or hangs
is recorded, not fatal: the step always succeeds. With NAMEs, only those
guests (their output names below) run.
"""

import os
import shutil
import subprocess
import sys

# (output name, program, folder under C:\, command line or None for just
# the program, extra files to put beside it). HOOKS waits for typed input (under
# OTW: OTW_INPUT's script); here it gets none, so it runs into its time limit.
# MIRROR clicks and types for itself when told "self" (SendInput works in
# the runner's session) and saves pictures of the screen (MIRROR-*.BMP).
# USP loads the fonts OTW ships from beside itself, so Windows and OTW
# shape the same font files (an extra given as (name, file in the
# repository) is a copy of that file).
USP_FONTS = [("DejaVuSans.ttf", "fonts/DejaVuSans.ttf"), ("Carlito-Regular.ttf", "fonts/Carlito-Regular.ttf")]
GUESTS = [
    ("WCTOMB", "WCTOMB.EXE", r"OTW\Żółw", None, ["zażółć.txt"]),
    ("WCTOMB32", "WCTOMB32.EXE", r"OTW\Żółw", None, ["zażółć.txt"]),
    ("ARGV32", "ARGV32.EXE", "OTW", r'"C:\OTW\ARGV32.EXE" "a b" c\"d e\\ Żółw.txt', []),
    ("MIRROR", "MIRROR.EXE", "OTW", r'"C:\OTW\MIRROR.EXE" self', []),
    ("MIRROR32", "MIRROR32.EXE", "OTW", r'"C:\OTW\MIRROR32.EXE" self', []),
    # Its last section alone (#843, #845): `guests.py REPO OUT MIRROR-left`.
    ("MIRROR-left", "MIRROR.EXE", "OTW", r'"C:\OTW\MIRROR.EXE" self leftovers', []),
    ("MIRROR32-left", "MIRROR32.EXE", "OTW", r'"C:\OTW\MIRROR32.EXE" self leftovers', []),
    ("USP", "USP.EXE", "OTW", None, USP_FONTS),
    ("USP32", "USP32.EXE", "OTW", None, USP_FONTS),
    # Controls' labels against DrawTextW and TextOutW (#866), in DejaVu Sans.
    ("LABELS", "LABELS.EXE", "OTW", None, USP_FONTS[:1]),
    ("LABELS6", "LABELS6.EXE", "OTW", None, USP_FONTS[:1]),
    ("HOOKS", "HOOKS.EXE", "OTW", None, []),
    ("HOOKS-two", "HOOKS.EXE", "OTW", r'"C:\OTW\HOOKS.EXE" two', []),
    # Drives itself (SendInput works on the runner's session): #840.
    ("HOOKS-inject", "HOOKS.EXE", "OTW", r'"C:\OTW\HOOKS.EXE" inject', []),
    ("HOOKS32-inject", "HOOKS32.EXE", "OTW", r'"C:\OTW\HOOKS32.EXE" inject', []),
]
LIMIT = 300


def run(repo, out_dir, label, exe, folder, command_line, extras):
    folder = os.path.join("C:\\", folder)
    os.makedirs(folder, exist_ok=True)
    path = os.path.join(folder, exe)
    shutil.copyfile(os.path.join(repo, "binaries", "guests", exe), path)
    for extra in extras:
        if isinstance(extra, tuple):
            shutil.copyfile(os.path.join(repo, *extra[1].split("/")), os.path.join(folder, extra[0]))
            continue
        with open(os.path.join(folder, extra), "wb") as f:
            f.write(b"x")
    header = [f"program: {path}", f"command line: {command_line or path}"]
    name = os.path.join(out_dir, label)
    # Output to files, not pipes: a program it starts may keep a pipe open
    # after it is killed.
    with open(name + ".stdout", "wb") as out, open(name + ".stderr", "wb") as err:
        try:
            child = subprocess.Popen(command_line or [path], cwd=folder, stdout=out, stderr=err, stdin=subprocess.DEVNULL)
            try:
                code = child.wait(timeout=LIMIT)
                header.append(f"exit code: {code} (0x{code & 0xFFFFFFFF:08x})")
            except subprocess.TimeoutExpired:
                subprocess.run(["taskkill", "/F", "/T", "/PID", str(child.pid)], capture_output=True)
                child.wait(timeout=30)
                header.append(f"exit code: timed out after {LIMIT} s")
        except OSError as error:
            header.append(f"exit code: did not start: {error}")
    with open(name + ".txt", "wb") as f:
        f.write(("\n".join(header) + "\n--- stdout ---\n").encode())
        for part, title in ((".stdout", b"\n--- stderr ---\n"), (".stderr", b"")):
            with open(name + part, "rb") as g:
                f.write(g.read())
            f.write(title)
            os.remove(name + part)
    for picture in sorted(os.listdir(folder)):
        if picture.startswith("MIRROR") and picture.endswith(".BMP"):
            shutil.move(os.path.join(folder, picture), f"{name}-{picture}")
    print(header[-1], label, flush=True)


def main():
    repo, out_dir = sys.argv[1], sys.argv[2]
    os.makedirs(out_dir, exist_ok=True)
    only = sys.argv[3:]
    for label, exe, folder, command_line, extras in GUESTS:
        if only and label not in only:
            continue
        try:
            run(repo, out_dir, label, exe, folder, command_line, extras)
        except Exception as error:  # record it and go on to the next guest
            print(f"{label}: {error!r}", flush=True)
            with open(os.path.join(out_dir, label + ".txt"), "w", encoding="utf-8") as f:
                f.write(f"error: {error!r}\n")


if __name__ == "__main__":
    main()
