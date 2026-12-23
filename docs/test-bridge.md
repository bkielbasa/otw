# The test bridge

The test bridge (#1787) lets a developer on the same local network read
and drive a machine running OTW: what goes wrong on a real test laptop can
be watched, measured and reproduced from the developer's PC, without a
serial port, a camera or a hand on the keyboard.

From the developer's PC, `scripts/otw-remote.py HOST COMMAND`:

| Command | What it does |
|---|---|
| `hello` | the machine's boot nonce, the last counter it took, its kernel version |
| `log [--follow] [--since N]` | the kernel log (what goes to the serial port; the last 256 KiB are kept), and with `--follow` what comes after |
| `stats` | kernel version, uptime, each processor's idle/kernel/user time, kernel memory, lost input bytes, the About page's Network and Display text, and the processes: id, name, user and kernel seconds, system calls, threads, reserved address ranges |
| `shot FILE.png` | the screen as the last frame showed it (without the pointer) |
| `key NAME...` | keys, as a keyboard sends them: `enter`, `esc`, `tab`, `f5`, `up`, `win+r`, `ctrl+alt+del`, `alt+f4`, `a` |
| `type TEXT` | text, as a US keyboard types it (the machine's layout turns the keys into characters) |
| `move DX DY`, `moveto X Y` | the pointer, by pixels or to a point on the screen |
| `click [left\|right\|middle] [double]` | a click where the pointer is |
| `run "C:\path\prog.exe args"` | a command line, as the logged-on user typing it into Run would start it |
| `get C:\path FILE` | a file the logged-on user may read (16 MiB at most): crash reports, logs |

Keys and the mouse enter where a USB keyboard's and mouse's do: the
desktop takes them as the hardware's (Ctrl+Alt+Del included).

## What it risks

It is a door into the machine. Anyone who has the secret and is on the
same local network controls the session: they see the screen, read the
log and the files the logged-on user may read, type and click as that
user, and start programs as that user. They cannot get an
administrator's rights over the network: `run` starts programs
unelevated, and a program that needs an administrator shows its User
Account Control prompt at the machine, where someone must answer it
(or the developer, by keys they send on purpose, sees and answers it like
anyone at the keyboard would).

The secret sits on the stick's boot partition (`\EFI\OTW\BRIDGE.TXT`) in
the clear: whoever has the stick in their hands has the secret. Use the
bridge on test machines and test sticks only, never on a stick with
anything private on it, and remove it when the testing is done.

The traffic is not encrypted: someone on the network sees the screen,
the log and the files as they are sent. They cannot change requests or
answers, or send their own, without the secret.

## How it is kept shut

- Off by default. The kernel listens only when `\EFI\OTW\BRIDGE.TXT` is on
  the partition it started from and holds a valid secret (64 hex digits)
  at its start. There is no way to switch it on over the network, and no
  Settings switch. Release images never have the file: the release
  workflow fails if one does.
- While it is on, the notification area shows an icon (a computer) whose
  tip says "Test bridge is on: this computer can be controlled from the
  local network", and Settings → About has a "Test bridge" line with the
  requests served and refused.
- Only the card's own subnet: connection requests from any other address
  are dropped by the network card's filter before the stack takes them.
- One connection at a time, one request each; the request must arrive
  within 10 seconds, its head is at most 8 KiB and its body 64 KiB;
  anything else is refused before it is looked at further.
- Every request is signed: HMAC-SHA256 under the secret over its method,
  path, the boot's nonce, a counter and the SHA-256 of its body. The
  kernel compares the MAC in constant time, takes a counter only if it is
  above the last it took, and only with the nonce of this start (made
  anew at every start), so a request recorded once cannot be sent again,
  not even after a restart. The secret itself never crosses the network.
- Every answer to a signed request is signed too, over its status, the
  request it answers and its body: the script checks it, so it knows it
  talks to the machine that has the secret and that nothing changed on
  the way. (`hello` takes a fresh random challenge, so an old answer to
  it does not pass either.)

The protocol, in `baremetal/src/bridge/proto.rs`:

```text
POST /type HTTP/1.1
X-OTW-Boot: <this start's nonce, 16 hex digits; "-" for /hello>
X-OTW-Counter: <above the last taken; 0 for /hello>
X-OTW-MAC: HMAC(secret, "otw-bridge-1 request\n" method "\n" path "\n" boot "\n" counter "\n" hex(sha256(body)))
Content-Length: <n>

<body>
```

```text
HTTP/1.1 200 OK
X-OTW-MAC: HMAC(secret, "otw-bridge-1 response\n" status "\n" method "\n" path "\n" boot "\n" counter "\n" hex(sha256(body)))
Content-Length: <n>

<body>
```

## Setting it up

1. Write an OTW image to a USB stick as usual, then mount the stick's
   boot partition (the FAT one with the `EFI` folder; on Linux the
   desktop mounts it at `/run/media/$USER/...` or
   `sudo mount /dev/sdX1 /mnt`).
2. Make the secret and write the file:

   ```sh
   scripts/otw-remote.py setup /run/media/$USER/ESP --name laptop
   sync; umount /run/media/$USER/ESP
   ```

   The secret is kept in `~/.local/share/otw-keys/otw-bridge-laptop.key`
   (mode 600) and on the stick; the script never prints it. Running
   `setup` again for the same name keeps the secret (another stick for the
   same machine); `--new` makes a new one.
3. Boot the laptop from the stick and log on. The bridge icon shows in
   the notification area; Settings → Network (or About) shows the
   machine's address.
4. From the developer's PC on the same network:

   ```sh
   scripts/otw-remote.py --name laptop 192.168.1.50 hello
   scripts/otw-remote.py --name laptop 192.168.1.50 stats
   scripts/otw-remote.py --name laptop 192.168.1.50 log --follow
   scripts/otw-remote.py --name laptop 192.168.1.50 shot screen.png
   ```

For a test image: `OTW_BRIDGE_SECRET_FILE=<file> scripts/build-os-image.sh`
places that file as `BRIDGE.TXT` (make the file with `setup` on a scratch
folder with an `EFI` folder in it). In QEMU's user networking the host is
10.0.2.2, inside the VM's subnet: `VM_HOSTFWD=tcp::7787-:7787
scripts/run-os.sh`, then `scripts/otw-remote.py 127.0.0.1 ...`.

## Removing it

Delete `\EFI\OTW\BRIDGE.TXT` from the stick's boot partition (or write the
image again): at its next start the machine listens no more and the icon
is gone. Delete the key file on the PC
(`~/.local/share/otw-keys/otw-bridge-NAME.key`) to forget the secret.
