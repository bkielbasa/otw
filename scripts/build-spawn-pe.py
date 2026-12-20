#!/usr/bin/env python3
"""Build SPAWN.EXE, a tiny 32-bit program for tests of programs starting
programs (CreateProcess).

No cross-compiler is required: machine code, imports and headers are emitted
directly (as for HELLO.EXE). What it does depends on the last letter of its
command line:

- (none of these) starts `C:\\OTW\\SPAWN.EXE c` with its standard output on
  an inheritable pipe, reads the pipe until the child's end breaks it, waits
  for the child and exits with child's exit code * 1000 + the bytes read.
- `c` writes "hello from the child\\r\\n" to its standard output and exits
  with 7.
- `r` starts `C:\\OTW\\SPAWN.EXE w` and exits at once (0; 1 when it could not
  start it): the program it started runs on.
- `w` sleeps a second, writes "the waiter ends" to its standard output
  and exits with 0 (a test sees by that line whether a run waited for
  it: it slept 3 seconds and tests timed the runs, #937).
- `s` spins for good, calling GetTickCount again and again (with the
  bare-metal kernel's OTW_TEST_SPIN=GetTickCount, the first call itself
  loops for good inside OTW's code: #572).
- `t` starts `C:\\OTW\\SPAWN.EXE s`, lets it spin half a second, ends it
  with TerminateProcess(child, 42), waits for it and exits with its exit
  code (42; 1 when it could not start it).
- `k` and `j` end three of their own threads with TerminateThread (#582):
  one that runs its own code for good (`k`: `jmp $`) or sleeps again and
  again (`j`), one that sleeps for good, and one created suspended; they
  end with 3, 4 and 5. Each thread's handle must be signalled within 5 s
  (else exit 0x99); the codes GetExitCodeThread gives make 0x345, and the
  first thread ends itself with TerminateThread(GetCurrentThread(), 0x345):
  the last thread's end ends the process with that code.
- `x` starts a thread that calls GetTickCount and sleeps a millisecond
  again and again, runs its own code a while (2^26 rounds: no call, which
  would wait for the lock that thread keeps) and exits with
  ExitProcess(43) (#583: with
  OTW_TEST_SPIN=SPAWN.EXE:GetTickCount on bare metal the thread loops for
  good inside its first GetTickCount, holding the process's lock).
- `y` starts `C:\\OTW\\SPAWN.EXE x`, waits for it and exits with its exit
  code (43).
- `z` starts `C:\\OTW\\SPAWN.EXE s`, lets it spin half a second, ends its
  thread with TerminateThread(PROCESS_INFORMATION.hThread, 44), waits for
  the process and exits with its exit code (44: its last thread ended).
- `e` starts a thread and ends its first thread with ExitThread(1) (#594):
  the process goes on; the thread sleeps 300 ms, writes "the last thread"
  to its standard output and returns 0x59, the process's exit code.
- `m` and `n` end their first thread from another thread (#594): the
  first opens a handle to itself (OpenThread), starts a thread and sleeps
  for good (`m`) or runs its own code for good (`n`: `jmp $`); the thread
  sleeps 100 ms, ends the first with TerminateThread(handle, 2), waits for
  its handle (else exit 0x99), checks its exit code is 2 (else 0x97),
  writes "the last thread" and returns 0x5A, the process's exit code.
- `q` starts a thread that calls GetTickCount and sleeps a millisecond
  again and again, runs its own code a while, ends the thread with
  TerminateThread(handle, 46), waits for it (else exit 0x99) and exits
  with the code GetExitCodeThread gives (46) (#595: with
  OTW_TEST_SPIN=SPAWN.EXE:GetTickCount on bare metal the thread loops for
  good inside its first GetTickCount, holding the process's lock, and the
  process is given up with 46).
- `p` starts `C:\\OTW\\SPAWN.EXE q`, waits for it and exits with its exit
  code (46).
- `f` waits for good for an event nobody sets (named: another process
  could, so its wait does not succeed for want of anyone to set it),
  exiting with 0x96 should its wait ever return; `g` sleeps for good
  (Sleep(INFINITE) again and again: a program alone sleeps a while at
  most at once).
- `u` and `v` start `C:\\OTW\\SPAWN.EXE f` (`u`) or `g` (`v`), let it
  wait half a second, end it with TerminateProcess(child, 42), wait for
  it (5 s at most, else exit 0x99), end it again with
  TerminateProcess(child, 43) (harmless: it has ended) and exit with its
  exit code (42) (#770: the child's runner unwinds out of its wait).
"""

from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "binaries" / "guests" / "SPAWN.EXE"

IMAGE_BASE = 0x40_0000
PE_OFFSET = 0x80
SECTION_RVA = 0x1000
SECTION_RAW = 0x200
SECTION_SIZE = 0x2000
SIZE_OF_IMAGE = 0x3000
SIZE_OF_HEADERS = 0x200

CODE = 0x000
CHILD_LINE = 0x1000
WAITER_LINE = 0x1020
MESSAGE = 0x1040
SPINNER_LINE = 0x1060
SECURITY = 0x1080    # SECURITY_ATTRIBUTES: inheritable
STARTUP = 0x1090     # STARTUPINFO with standard handles
PLAIN = 0x10E0       # STARTUPINFO without
INFO = 0x1130        # PROCESS_INFORMATION
READ_END = 0x1140
WRITE_END = 0x1144
READ = 0x1148
TOTAL = 0x114C
EXIT = 0x1150
HANDLES = 0x1160     # the threads `k` and `j` end
CODES = 0x1170       # their exit codes
START1 = 0x117C      # where the first of them starts
EXITER_LINE = 0x1180
QUITTER_LINE = 0x11A0
LAST_TEXT = 0x11C0
BUFFER = 0x1200
EVENT_LINE = 0x1280     # `u`'s child
SLEEPER_LINE = 0x12A0   # `v`'s
CHILD_PTR = 0x12C0      # the command line `u` or `v` starts
EVENT_NAME = 0x12D0     # `f`'s event
WAITER_TEXT = 0x12F0    # what `w` writes as it ends
IMPORTS = 0x1400

FUNCTIONS = [
    "GetCommandLineA", "GetStdHandle", "WriteFile", "ExitProcess", "CreatePipe", "SetHandleInformation",
    "CreateProcessA", "CloseHandle", "ReadFile", "WaitForSingleObject", "GetExitCodeProcess", "Sleep",
    "TerminateProcess", "GetTickCount", "CreateThread", "TerminateThread", "GetExitCodeThread",
    "ExitThread", "OpenThread", "GetCurrentThreadId", "CreateEventA",
]
TEXT = b"hello from the child\r\n"
LAST = b"the last thread\r\n"
WAITER = b"the waiter ends\r\n"


def va(offset: int) -> int:
    return IMAGE_BASE + SECTION_RVA + offset


def u32(value: int) -> bytes:
    return struct.pack("<I", value & 0xFFFFFFFF)


def iat(name: str) -> int:
    # The import address table follows the descriptors and the names table.
    return va(IMPORTS + 0x40 + 4 * (len(FUNCTIONS) + 1) + 4 * FUNCTIONS.index(name))


class Code:
    def __init__(self):
        self.bytes = bytearray()
        self.labels = {}
        self.fixups = []  # (position of rel32, label)
        self.absolute = []  # (position of an address, label)

    def emit(self, data: bytes) -> None:
        self.bytes += data

    def label(self, name: str) -> None:
        self.labels[name] = len(self.bytes)

    def jump(self, opcode: bytes, label: str) -> None:
        self.emit(opcode)
        self.fixups.append((len(self.bytes), label))
        self.emit(b"\0\0\0\0")

    def push(self, value: int) -> None:
        self.emit(b"\x68" + u32(value))

    def push_label(self, label: str) -> None:
        self.emit(b"\x68")
        self.absolute.append((len(self.bytes), label))
        self.emit(b"\0\0\0\0")

    def store_label(self, address: int, label: str) -> None:
        self.emit(b"\xc7\x05" + u32(address))  # mov dword [address], label
        self.absolute.append((len(self.bytes), label))
        self.emit(b"\0\0\0\0")

    def push_at(self, address: int) -> None:
        self.emit(b"\xff\x35" + u32(address))  # push dword [address]

    def call(self, name: str, *args, at: tuple = ()) -> None:
        """Call `name` with `args` (values, or labels: their addresses)
        last to first; `at`: argument indexes whose value is read from
        that address instead."""
        for index in reversed(range(len(args))):
            if isinstance(args[index], str):
                self.push_label(args[index])
            elif index in at:
                self.push_at(args[index])
            else:
                self.push(args[index])
        self.emit(b"\xff\x15" + u32(iat(name)))

    def finish(self) -> bytes:
        for position, label in self.fixups:
            self.bytes[position:position + 4] = u32(self.labels[label] - (position + 4))
        for position, label in self.absolute:
            self.bytes[position:position + 4] = u32(va(CODE + self.labels[label]))
        return bytes(self.bytes)


def build_code() -> bytes:
    c = Code()
    # The last letter of the command line chooses what to do.
    c.call("GetCommandLineA")
    c.emit(b"\x89\xc6")              # mov esi, eax
    c.label("scan")
    c.emit(b"\x80\x3e\x00")          # cmp byte [esi], 0
    c.emit(b"\x74\x03")              # je +3
    c.emit(b"\x46")                  # inc esi
    c.emit(b"\xeb\xf8")              # jmp scan
    c.emit(b"\x0f\xb6\x46\xff")      # movzx eax, byte [esi-1]
    c.emit(b"\x3c" + b"c")
    c.jump(b"\x0f\x84", "child")
    c.emit(b"\x3c" + b"r")
    c.jump(b"\x0f\x84", "runner")
    c.emit(b"\x3c" + b"w")
    c.jump(b"\x0f\x84", "waiter")
    c.emit(b"\x3c" + b"s")
    c.jump(b"\x0f\x84", "spinner")
    c.emit(b"\x3c" + b"t")
    c.jump(b"\x0f\x84", "terminator")
    c.emit(b"\x3c" + b"k")
    c.jump(b"\x0f\x84", "kill_spinning")
    c.emit(b"\x3c" + b"j")
    c.jump(b"\x0f\x84", "kill_sleeping")
    c.emit(b"\x3c" + b"x")
    c.jump(b"\x0f\x84", "exiter")
    c.emit(b"\x3c" + b"y")
    c.jump(b"\x0f\x84", "exiter_parent")
    c.emit(b"\x3c" + b"z")
    c.jump(b"\x0f\x84", "thread_terminator")
    c.emit(b"\x3c" + b"e")
    c.jump(b"\x0f\x84", "first_exits")
    c.emit(b"\x3c" + b"m")
    c.jump(b"\x0f\x84", "first_ended_sleeping")
    c.emit(b"\x3c" + b"n")
    c.jump(b"\x0f\x84", "first_ended_spinning")
    c.emit(b"\x3c" + b"q")
    c.jump(b"\x0f\x84", "ticker_ender")
    c.emit(b"\x3c" + b"p")
    c.jump(b"\x0f\x84", "ticker_ender_parent")
    c.emit(b"\x3c" + b"f")
    c.jump(b"\x0f\x84", "event_waiter")
    c.emit(b"\x3c" + b"g")
    c.jump(b"\x0f\x84", "sleeper")
    c.emit(b"\x3c" + b"u")
    c.jump(b"\x0f\x84", "end_event_waiter")
    c.emit(b"\x3c" + b"v")
    c.jump(b"\x0f\x84", "end_sleeper")

    # The parent: the child's output through a pipe.
    c.call("CreatePipe", va(READ_END), va(WRITE_END), va(SECURITY), 0)
    c.call("SetHandleInformation", va(READ_END), 1, 0, at=(0,))
    c.emit(b"\xa1" + u32(va(WRITE_END)))            # mov eax, [write end]
    c.emit(b"\xa3" + u32(va(STARTUP + 60)))         # hStdOutput
    c.emit(b"\xa3" + u32(va(STARTUP + 64)))         # hStdError
    c.call("CreateProcessA", 0, va(CHILD_LINE), 0, 0, 1, 0, 0, 0, va(STARTUP), va(INFO))
    c.call("CloseHandle", va(WRITE_END), at=(0,))
    c.label("read")
    c.call("ReadFile", va(READ_END), va(BUFFER), 0x40, va(READ), 0, at=(0,))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.jump(b"\x0f\x84", "read_all")
    c.emit(b"\xa1" + u32(va(READ)))                 # mov eax, [read]
    c.emit(b"\x01\x05" + u32(va(TOTAL)))            # add [total], eax
    c.jump(b"\xe9", "read")
    c.label("read_all")
    c.call("WaitForSingleObject", va(INFO), 0xFFFFFFFF, at=(0,))
    c.call("GetExitCodeProcess", va(INFO), va(EXIT), at=(0,))
    c.emit(b"\xa1" + u32(va(EXIT)))                 # mov eax, [exit]
    c.emit(b"\x69\xc0" + u32(1000))                 # imul eax, eax, 1000
    c.emit(b"\x03\x05" + u32(va(TOTAL)))            # add eax, [total]
    c.emit(b"\x50")                                 # push eax
    c.emit(b"\xff\x15" + u32(iat("ExitProcess")))

    # The child: a line on its standard output.
    c.label("child")
    c.call("GetStdHandle", 0xFFFFFFF5)
    c.emit(b"\x6a\x00")                             # push 0
    c.push(va(READ))
    c.push(len(TEXT))
    c.push(va(MESSAGE))
    c.emit(b"\x50")                                 # push eax (the handle)
    c.emit(b"\xff\x15" + u32(iat("WriteFile")))
    c.call("ExitProcess", 7)

    # Start a program and go.
    c.label("runner")
    c.call("CreateProcessA", 0, va(WAITER_LINE), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.emit(b"\x0f\x94\xc0")                         # sete al
    c.emit(b"\x0f\xb6\xc0")                         # movzx eax, al
    c.emit(b"\x50")                                 # push eax
    c.emit(b"\xff\x15" + u32(iat("ExitProcess")))

    # A program that takes its time: 20 sleeps of 50 ms (a program alone
    # sleeps no longer than that at once), then a line as it ends.
    c.label("waiter")
    c.emit(b"\xbb" + u32(20))                       # mov ebx, 20
    c.label("sleep")
    c.call("Sleep", 50)
    c.emit(b"\x4b")                                 # dec ebx
    c.jump(b"\x0f\x85", "sleep")                    # jne sleep
    c.call("GetStdHandle", 0xFFFFFFF5)
    c.emit(b"\x6a\x00")                             # push 0
    c.push(va(READ))
    c.push(len(WAITER))
    c.push(va(WAITER_TEXT))
    c.emit(b"\x50")                                 # push eax (the handle)
    c.emit(b"\xff\x15" + u32(iat("WriteFile")))
    c.call("ExitProcess", 0)

    # A program that never ends of itself (#572).
    c.label("spinner")
    c.call("GetTickCount")
    c.jump(b"\xe9", "spinner")

    # End a spinning program from outside (#572).
    c.label("terminator")
    c.call("CreateProcessA", 0, va(SPINNER_LINE), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.jump(b"\x0f\x84", "no_child")
    c.call("Sleep", 500)
    c.call("TerminateProcess", va(INFO), 42, at=(0,))
    c.call("WaitForSingleObject", va(INFO), 0xFFFFFFFF, at=(0,))
    c.call("GetExitCodeProcess", va(INFO), va(EXIT), at=(0,))
    c.call("ExitProcess", va(EXIT), at=(0,))
    c.label("no_child")
    c.call("ExitProcess", 1)

    # End threads of its own with TerminateThread (#582): the first runs
    # its own code for good (k) or sleeps again and again (j).
    c.label("kill_spinning")
    c.store_label(va(START1), "own_code_thread")
    c.jump(b"\xe9", "killer")
    c.label("kill_sleeping")
    c.store_label(va(START1), "sleeping_thread")
    c.label("killer")
    c.call("CreateThread", 0, 0, va(START1), 0, 0, 0, at=(2,))
    c.emit(b"\xa3" + u32(va(HANDLES)))             # mov [handles], eax
    c.call("CreateThread", 0, 0, "waiting_thread", 0, 0, 0)
    c.emit(b"\xa3" + u32(va(HANDLES + 4)))
    c.call("CreateThread", 0, 0, "waiting_thread", 0, 4, 0)  # CREATE_SUSPENDED
    c.emit(b"\xa3" + u32(va(HANDLES + 8)))
    c.call("Sleep", 300)
    for index in range(3):
        c.call("TerminateThread", va(HANDLES + 4 * index), 3 + index, at=(0,))
    for index in range(3):
        c.call("WaitForSingleObject", va(HANDLES + 4 * index), 5000, at=(0,))
        c.emit(b"\x85\xc0")                         # test eax, eax
        c.jump(b"\x0f\x85", "not_ended")
        c.call("GetExitCodeThread", va(HANDLES + 4 * index), va(CODES + 4 * index), at=(0,))
    c.emit(b"\xa1" + u32(va(CODES)))                # mov eax, [codes]
    c.emit(b"\xc1\xe0\x04")                        # shl eax, 4
    c.emit(b"\x0b\x05" + u32(va(CODES + 4)))        # or eax, [codes + 4]
    c.emit(b"\xc1\xe0\x04")                        # shl eax, 4
    c.emit(b"\x0b\x05" + u32(va(CODES + 8)))        # or eax, [codes + 8]
    c.emit(b"\x50")                                 # push eax
    c.push(0xFFFFFFFE)                              # GetCurrentThread()
    c.emit(b"\xff\x15" + u32(iat("TerminateThread")))
    c.call("ExitProcess", 0x98)                     # (never: it ended)
    c.label("not_ended")
    c.call("ExitProcess", 0x99)

    c.label("own_code_thread")
    c.emit(b"\xeb\xfe")                             # jmp $
    c.label("sleeping_thread")
    c.call("Sleep", 1)
    c.jump(b"\xe9", "sleeping_thread")
    c.label("waiting_thread")
    c.call("Sleep", 0xFFFFFFFF)
    c.emit(b"\xc2\x04\x00")                        # ret 4

    # ExitProcess while another thread is in its calls (#583).
    c.label("exiter")
    c.call("CreateThread", 0, 0, "ticking_thread", 0, 0, 0)
    # A while in its own code, not in a call (one would wait for the
    # lock the other thread keeps on bare metal).
    c.emit(b"\xb9" + u32(0x4000000))               # mov ecx, 0x4000000
    c.label("busy")
    c.emit(b"\x49")                                 # dec ecx
    c.jump(b"\x0f\x85", "busy")                    # jne busy
    c.call("ExitProcess", 43)
    c.label("ticking_thread")
    c.call("GetTickCount")
    c.call("Sleep", 1)
    c.jump(b"\xe9", "ticking_thread")

    # Start `x` and exit with its exit code (#583).
    c.label("exiter_parent")
    c.call("CreateProcessA", 0, va(EXITER_LINE), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.jump(b"\x0f\x84", "no_child")
    c.jump(b"\xe9", "wait_child")

    # End a spinning program's thread from outside (#582).
    c.label("thread_terminator")
    c.call("CreateProcessA", 0, va(SPINNER_LINE), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO))
    c.emit(b"\x85\xc0")                             # test eax, eax
    c.jump(b"\x0f\x84", "no_child")
    c.call("Sleep", 500)
    c.call("TerminateThread", va(INFO + 4), 44, at=(0,))
    c.label("wait_child")
    c.call("WaitForSingleObject", va(INFO), 0xFFFFFFFF, at=(0,))
    c.call("GetExitCodeProcess", va(INFO), va(EXIT), at=(0,))
    c.call("ExitProcess", va(EXIT), at=(0,))

    # The first thread ends with ExitThread while another runs (#594).
    c.label("first_exits")
    c.call("CreateThread", 0, 0, "last_thread", 0, 0, 0)
    c.call("ExitThread", 1)
    c.label("last_thread")
    c.call("Sleep", 300)
    c.emit(b"\xb8" + u32(0x59))                    # mov eax, 0x59
    c.label("say_last")
    # Write "the last thread" and return eax (kept in ebx).
    c.emit(b"\x53")                                # push ebx
    c.emit(b"\x89\xc3")                            # mov ebx, eax
    c.call("GetStdHandle", 0xFFFFFFF5)
    c.emit(b"\x6a\x00")                            # push 0
    c.push(va(READ))
    c.push(len(LAST))
    c.push(va(LAST_TEXT))
    c.emit(b"\x50")                                # push eax (the handle)
    c.emit(b"\xff\x15" + u32(iat("WriteFile")))
    c.emit(b"\x89\xd8")                            # mov eax, ebx
    c.emit(b"\x5b")                                # pop ebx
    c.emit(b"\xc2\x04\x00")                        # ret 4

    # Another thread ends the first with TerminateThread (#594): the first
    # sleeps for good (m) or runs its own code for good (n).
    c.label("first_ended_sleeping")
    c.store_label(va(START1), "first_sleeps")
    c.jump(b"\xe9", "first_ended")
    c.label("first_ended_spinning")
    c.store_label(va(START1), "first_spins")
    c.label("first_ended")
    c.call("GetCurrentThreadId")
    c.emit(b"\x50")                                # push eax (its id)
    c.push(0)
    c.push(0x1FFFFF)                                # THREAD_ALL_ACCESS
    c.emit(b"\xff\x15" + u32(iat("OpenThread")))
    c.emit(b"\xa3" + u32(va(HANDLES)))             # mov [handles], eax
    c.call("CreateThread", 0, 0, "first_ender", 0, 0, 0)
    c.emit(b"\xff\x25" + u32(va(START1)))          # jmp [start1]
    c.label("first_sleeps")
    c.call("Sleep", 0xFFFFFFFF)
    c.jump(b"\xe9", "first_sleeps")
    c.label("first_spins")
    c.emit(b"\xeb\xfe")                            # jmp $
    c.label("first_ender")
    c.call("Sleep", 100)
    c.call("TerminateThread", va(HANDLES), 2, at=(0,))
    c.call("WaitForSingleObject", va(HANDLES), 5000, at=(0,))
    c.emit(b"\x85\xc0")                            # test eax, eax
    c.jump(b"\x0f\x85", "not_ended")
    c.call("GetExitCodeThread", va(HANDLES), va(CODES), at=(0,))
    c.emit(b"\x83\x3d" + u32(va(CODES)) + b"\x02")  # cmp dword [codes], 2
    c.jump(b"\x0f\x85", "wrong_code")
    c.emit(b"\xb8" + u32(0x5A))                    # mov eax, 0x5A
    c.jump(b"\xe9", "say_last")
    c.label("wrong_code")
    c.call("ExitProcess", 0x97)

    # TerminateThread on a thread of its own in its calls (#595).
    c.label("ticker_ender")
    c.call("CreateThread", 0, 0, "ticking_thread", 0, 0, 0)
    c.emit(b"\xa3" + u32(va(HANDLES)))             # mov [handles], eax
    c.emit(b"\xb9" + u32(0x4000000))               # mov ecx, 0x4000000
    c.label("busy_q")
    c.emit(b"\x49")                                 # dec ecx
    c.jump(b"\x0f\x85", "busy_q")                  # jne busy_q
    c.call("TerminateThread", va(HANDLES), 46, at=(0,))
    c.call("WaitForSingleObject", va(HANDLES), 5000, at=(0,))
    c.emit(b"\x85\xc0")                            # test eax, eax
    c.jump(b"\x0f\x85", "not_ended")
    c.call("GetExitCodeThread", va(HANDLES), va(CODES), at=(0,))
    c.call("ExitProcess", va(CODES), at=(0,))

    # Start `q` and exit with its exit code (#595).
    c.label("ticker_ender_parent")
    c.call("CreateProcessA", 0, va(QUITTER_LINE), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO))
    c.emit(b"\x85\xc0")                            # test eax, eax
    c.jump(b"\x0f\x84", "no_child")
    c.jump(b"\xe9", "wait_child")

    # Programs that wait for good (#770): for a named event nobody sets (f), in
    # Sleep(INFINITE) (g).
    c.label("event_waiter")
    c.call("CreateEventA", 0, 1, 0, va(EVENT_NAME))
    c.push(0xFFFFFFFF)
    c.emit(b"\x50")                                # push eax (the event)
    c.emit(b"\xff\x15" + u32(iat("WaitForSingleObject")))
    c.call("ExitProcess", 0x96)
    c.label("sleeper")
    c.call("Sleep", 0xFFFFFFFF)
    c.jump(b"\xe9", "sleeper")

    # End a waiting program from outside, twice (#770).
    c.label("end_event_waiter")
    c.emit(b"\xc7\x05" + u32(va(CHILD_PTR)) + u32(va(EVENT_LINE)))
    c.jump(b"\xe9", "end_waiter")
    c.label("end_sleeper")
    c.emit(b"\xc7\x05" + u32(va(CHILD_PTR)) + u32(va(SLEEPER_LINE)))
    c.label("end_waiter")
    c.call("CreateProcessA", 0, va(CHILD_PTR), 0, 0, 0, 0, 0, 0, va(PLAIN), va(INFO), at=(1,))
    c.emit(b"\x85\xc0")                            # test eax, eax
    c.jump(b"\x0f\x84", "no_child")
    c.call("Sleep", 500)
    c.call("TerminateProcess", va(INFO), 42, at=(0,))
    c.call("WaitForSingleObject", va(INFO), 5000, at=(0,))
    c.emit(b"\x85\xc0")                            # test eax, eax
    c.jump(b"\x0f\x85", "not_ended")
    c.call("TerminateProcess", va(INFO), 43, at=(0,))
    c.call("GetExitCodeProcess", va(INFO), va(EXIT), at=(0,))
    c.call("ExitProcess", va(EXIT), at=(0,))
    return c.finish()


def build_section() -> bytes:
    s = bytearray(SECTION_SIZE)
    code = build_code()
    assert len(code) <= CHILD_LINE, len(code)
    s[CODE:CODE + len(code)] = code
    for offset, text in [(CHILD_LINE, b"C:\\OTW\\SPAWN.EXE c\0"), (WAITER_LINE, b"C:\\OTW\\SPAWN.EXE w\0"), (MESSAGE, TEXT), (SPINNER_LINE, b"C:\\OTW\\SPAWN.EXE s\0"), (EXITER_LINE, b"C:\\OTW\\SPAWN.EXE x\0"), (QUITTER_LINE, b"C:\\OTW\\SPAWN.EXE q\0"), (LAST_TEXT, LAST), (EVENT_LINE, b"C:\\OTW\\SPAWN.EXE f\0"), (SLEEPER_LINE, b"C:\\OTW\\SPAWN.EXE g\0"), (EVENT_NAME, b"otw-770-nobody-sets\0"), (WAITER_TEXT, WAITER)]:
        s[offset:offset + len(text)] = text
    s[SECURITY:SECURITY + 12] = struct.pack("<III", 12, 0, 1)
    s[STARTUP:STARTUP + 4] = u32(68)
    s[STARTUP + 44:STARTUP + 48] = u32(0x100)  # STARTF_USESTDHANDLES
    s[PLAIN:PLAIN + 4] = u32(68)

    # Imports: one descriptor (and the null one), the names table, the
    # address table, then the hint/name entries and the DLL's name.
    names_table = IMPORTS + 0x40
    address_table = names_table + 4 * (len(FUNCTIONS) + 1)
    hints = address_table + 4 * (len(FUNCTIONS) + 1)
    at = hints
    for index, name in enumerate(FUNCTIONS):
        entry = SECTION_RVA + at
        s[names_table + 4 * index:names_table + 4 * index + 4] = u32(entry)
        s[address_table + 4 * index:address_table + 4 * index + 4] = u32(entry)
        blob = struct.pack("<H", index) + name.encode() + b"\0"
        blob += b"\0" * (len(blob) % 2)
        s[at:at + len(blob)] = blob
        at += len(blob)
    dll = at
    s[dll:dll + 13] = b"KERNEL32.dll\0"
    assert dll + 13 <= SECTION_SIZE
    s[IMPORTS:IMPORTS + 20] = struct.pack("<IIIII", SECTION_RVA + names_table, 0, 0, SECTION_RVA + dll, SECTION_RVA + address_table)
    return bytes(s)


def build_pe() -> bytes:
    header = bytearray(SIZE_OF_HEADERS)
    header[0:2] = b"MZ"
    struct.pack_into("<I", header, 0x3C, PE_OFFSET)
    at = PE_OFFSET
    header[at:at + 4] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", header, at + 4, 0x014C, 1, 0, 0, 0, 0xE0, 0x0102)
    optional = at + 24
    struct.pack_into("<H", header, optional, 0x010B)
    struct.pack_into("<I", header, optional + 16, SECTION_RVA + CODE)
    struct.pack_into("<I", header, optional + 20, SECTION_RVA)
    struct.pack_into("<I", header, optional + 28, IMAGE_BASE)
    struct.pack_into("<II", header, optional + 32, 0x1000, 0x200)
    struct.pack_into("<H", header, optional + 40, 4)
    struct.pack_into("<H", header, optional + 48, 4)
    struct.pack_into("<II", header, optional + 56, SIZE_OF_IMAGE, SIZE_OF_HEADERS)
    struct.pack_into("<H", header, optional + 68, 3)  # console
    struct.pack_into("<IIII", header, optional + 72, 0x10_0000, 0x1000, 0x10_0000, 0x1000)
    struct.pack_into("<I", header, optional + 92, 16)
    struct.pack_into("<II", header, optional + 96 + 8, SECTION_RVA + IMPORTS, 40)
    section = optional + 0xE0
    struct.pack_into("<8sIIIIIIHHI", header, section, b".text\0\0\0", SECTION_SIZE, SECTION_RVA, SECTION_SIZE, SECTION_RAW, 0, 0, 0, 0, 0xE0000060)
    return bytes(header) + build_section()


def main() -> None:
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    pe = build_pe()
    OUTPUT.write_bytes(pe)
    print(f"wrote {OUTPUT.relative_to(ROOT)} ({len(pe)} bytes)")


if __name__ == "__main__":
    main()
