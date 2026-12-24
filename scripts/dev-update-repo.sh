#!/usr/bin/env bash
# Publish OTW builds as an update repository on this computer, for test
# machines on the local network to update from (#1769, docs/updates.md,
# "Updating a test machine from your own repository").
#
#   dev-update-repo.sh key
#       Make the development signing key once (never the release key):
#       ~/.local/share/otw-keys/otw-dev-update.pem, mode 600. Prints its
#       public half (64 hex digits) and fingerprint; the private key is
#       never printed.
#   dev-update-repo.sh publish DIR [--from-run RUN_ID [--artifact NAME]]
#                                   [--parts FOLDER] [--name NAME]
#                                   [--kernel-version V] [--app-center-version V]
#       Fill DIR as a repository: the built parts (from FOLDER, from the
#       workflow run's artifact `parts-x86_64` with `gh run download`, or
#       already in DIR), otw-update.json and its .sig signed with the dev
#       key (scripts/make-update-manifest.py), and otw-repo.json (the
#       repository's name and key, for OTW's Add form). The kernel's
#       version is the image's name in the artifact (otw-vVERSION.img.xz)
#       or the artifact's otw-update.json; the App Center's is its
#       programs' version resource (ProductVersion), as OTW reads it.
#   dev-update-repo.sh serve DIR [PORT]
#       Serve DIR on the LAN (all addresses, port 8765 by default):
#       http://<this computer>:PORT/releases is the address to add.
#   dev-update-repo.sh self-test
#       key, publish and serve against dummy files in a scratch folder with
#       a scratch HOME (the real keys are not touched).
#
# Needs bash, python3 and openssl (3.x: Ed25519); gh for --from-run.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
keys="$HOME/.local/share/otw-keys"
key="$keys/otw-dev-update.pem"
port_default=8765
# publish's scratch folder (removed when the script ends).
work=""

die() {
  echo "dev-update-repo: $*" >&2
  exit 1
}

# An openssl with Ed25519 (macOS's LibreSSL has none).
openssl_bin() {
  local candidate
  for candidate in openssl /opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl; do
    if command -v "$candidate" >/dev/null 2>&1 && "$candidate" version 2>/dev/null | grep -q '^OpenSSL [3-9]'; then
      echo "$candidate"
      return
    fi
  done
  die "OpenSSL 3 is needed (Ed25519)"
}

# The public half of the dev key, 64 hex digits.
public_hex() {
  "$(openssl_bin)" pkey -in "$key" -pubout -outform DER | python3 -I -c 'import sys; print(sys.stdin.buffer.read()[-32:].hex())'
}

# "82e0 ada2 8b11 c098": the first 16 hex digits in fours, as OTW shows it.
fingerprint() {
  local hex="$1"
  echo "${hex:0:4} ${hex:4:4} ${hex:8:4} ${hex:12:4}"
}

cmd_key() {
  case "$(basename "$key")" in
    otw-update-signing.pem) die "refusing to use the release key" ;;
  esac
  if [[ ! -f "$key" ]]; then
    mkdir -p "$keys"
    chmod 700 "$keys"
    (umask 077 && "$(openssl_bin)" genpkey -algorithm ed25519 -out "$key")
    chmod 600 "$key"
    echo "Made $key"
  fi
  local hex
  hex="$(public_hex)"
  echo "Public key:  $hex"
  echo "Fingerprint: $(fingerprint "$hex")"
}

# The App Center's version: its program's ProductVersion (the version
# resource OTW reads after installing it).
product_version() {
  python3 -I - "$1" <<'EOF'
import sys
data = open(sys.argv[1], "rb").read()
key = "ProductVersion\0".encode("utf-16-le")
at = data.find(key)
if at < 0:
    sys.exit(f"{sys.argv[1]} has no ProductVersion")
at += len(key)
while data[at:at + 2] == b"\0\0":
    at += 2
end = at
while data[end:end + 2] != b"\0\0":
    end += 2
print(data[at:end].decode("utf-16-le"))
EOF
}

# A development kernel's version, as build.rs wrote it into the kernel
# (OTW_BUILD_VERSION, "0.5.0+dev.520.gabc1234"): when the image is in it
# exactly once (a kernel built by hand, without an image named after it).
efi_version() {
  python3 -I - "$1" <<'EOF'
import re, struct, sys, zlib
data = open(sys.argv[1], "rb").read()
# A packed kernel (#1782, the image's and the release's): the kernel is
# deflated after the "OTWPACK1" header of its section.
at = data.find(b"OTWPACK1")
if at >= 0:
    size, packed = struct.unpack_from("<II", data, at + 8)
    data = zlib.decompress(data[at + 24:at + 24 + packed], -15)
found = set(re.findall(rb"(?<![0-9.])\d+\.\d+\.\d+\+dev\.\d+\.g[0-9a-f]{7,40}(?![0-9a-z])", data))
if len(found) == 1:
    print(found.pop().decode())
EOF
}

# A part's version from a manifest that came with the parts.
manifest_version() {
  python3 -I - "$1" "$2" <<'EOF'
import json, sys
for part in json.load(open(sys.argv[1])).get("parts", []):
    if part.get("id") == sys.argv[2]:
        print(part["version"])
EOF
}

cmd_publish() {
  local dir="" parts="" run="" artifact="parts-x86_64" name="" kernel_version="" app_version=""
  while (($#)); do
    case "$1" in
      --from-run) run="$2"; shift 2 ;;
      --artifact) artifact="$2"; shift 2 ;;
      --parts) parts="$2"; shift 2 ;;
      --name) name="$2"; shift 2 ;;
      --kernel-version) kernel_version="$2"; shift 2 ;;
      --app-center-version) app_version="$2"; shift 2 ;;
      -*) die "unknown option $1" ;;
      *) [[ -z "$dir" ]] || die "one DIR"; dir="$1"; shift ;;
    esac
  done
  [[ -n "$dir" ]] || die "usage: publish DIR [--from-run RUN_ID] [--parts FOLDER]"
  [[ -f "$key" ]] || die "no dev key yet: run '$0 key' first"
  mkdir -p "$dir"
  dir="$(cd "$dir" && pwd)"
  work="$(mktemp -d "${TMPDIR:-/tmp}/dev-update-repo.XXXXXX")"
  trap 'rm -rf "$work"' EXIT
  if [[ -n "$run" ]]; then
    gh run download "$run" -n "$artifact" -D "$work/parts"
    parts="$work/parts"
  fi
  [[ -n "$parts" ]] || parts="$dir"
  parts="$(cd "$parts" && pwd)"

  # The versions, from the build.
  if [[ -z "$kernel_version" && -f "$parts/otw-update.json" ]]; then
    kernel_version="$(manifest_version "$parts/otw-update.json" kernel)"
  fi
  [[ -f "$parts/otw-kernel.efi" ]] || die "no otw-kernel.efi in $parts"
  if [[ -z "$kernel_version" ]]; then
    local image
    image="$(cd "$parts" && ls otw-v*.img.xz 2>/dev/null | grep -v -- '-aarch64\.img\.xz$' | head -1 || true)"
    if [[ -n "$image" ]]; then
      kernel_version="${image#otw-v}"
      kernel_version="${kernel_version%.img.xz}"
    else
      kernel_version="$(efi_version "$parts/otw-kernel.efi")"
    fi
    [[ -n "$kernel_version" ]] || die "the kernel's version is not in $parts (no otw-vVERSION.img.xz, no otw-update.json, no one development version in otw-kernel.efi): give --kernel-version"
  fi

  # The parts' files into the repository (what a previous publish left
  # goes).
  local files=(otw-kernel.efi otw-kernel.sym app-center.exe app-center-gui.exe otw-update.exe libunwind.dll)
  local f
  if [[ "$parts" != "$dir" ]]; then
    for f in "${files[@]}" otw-update.json otw-update.json.sig otw-repo.json; do
      rm -f "$dir/$f"
    done
    for f in "${files[@]}"; do
      [[ -f "$parts/$f" ]] && cp "$parts/$f" "$dir/$f"
    done
  fi
  # An ESP of 40 MiB (every image before #1782) takes only a packed kernel
  # (otw-kernel-packed.efi beside the kernel build.rs made, or otw-disk
  # pack-kernel).
  if ! LC_ALL=C grep -qa OTWPACK1 "$dir/otw-kernel.efi"; then
    echo "dev-update-repo: otw-kernel.efi is not packed: a machine with a 40 MiB boot partition cannot install it (use otw-kernel-packed.efi)" >&2
  fi
  local kernel_part=(--part kernel OTW "$kernel_version" "$dir/otw-kernel.efi")
  [[ -f "$dir/otw-kernel.sym" ]] && kernel_part+=("$dir/otw-kernel.sym")
  local app_part=()
  if [[ -f "$dir/app-center.exe" && -f "$dir/app-center-gui.exe" && -f "$dir/otw-update.exe" && -f "$dir/libunwind.dll" ]]; then
    if [[ -z "$app_version" && -f "$parts/otw-update.json" ]]; then
      app_version="$(manifest_version "$parts/otw-update.json" app-center)"
    fi
    [[ -n "$app_version" ]] || app_version="$(product_version "$dir/app-center.exe")"
    app_part=(--part app-center "App Center" "$app_version" "$dir/app-center.exe" "$dir/app-center-gui.exe" "$dir/otw-update.exe" "$dir/libunwind.dll")
  else
    echo "dev-update-repo: no complete App Center among the parts: the kernel alone" >&2
  fi

  # A release's name may not have "+" (as the release workflow names it).
  local release="v${kernel_version//+/-}"
  [[ -n "$name" ]] || name="OTW builds on $(hostname -s 2>/dev/null || hostname)"
  printf 'A development build: OTW %s, published %s.\n' "$kernel_version" "$(date -u +%Y-%m-%dT%H:%MZ)" > "$work/notes.md"
  python3 -I "$here/make-update-manifest.py" --release "$release" --key "$key" --out "$dir" \
    --notes-file "$work/notes.md" "${kernel_part[@]}" ${app_part[@]+"${app_part[@]}"}
  local hex
  hex="$(public_hex)"
  python3 -I -c 'import json, sys; print(json.dumps({"name": sys.argv[1], "key": sys.argv[2]}))' "$name" "$hex" > "$dir/otw-repo.json"
  echo "Published OTW $kernel_version${app_version:+, App Center $app_version} in $dir as release $release"
  echo "Repository:  $name"
  echo "Public key:  $hex"
  echo "Fingerprint: $(fingerprint "$hex")"
  echo "Serve it:    $0 serve $dir"
}

cmd_serve() {
  local dir="${1:?usage: serve DIR [PORT]}" port="${2:-$port_default}"
  [[ -f "$dir/otw-update.json" ]] || die "$dir is not published yet: run '$0 publish $dir' first"
  local address
  address="$(hostname -I 2>/dev/null | awk '{print $1}' || true)"
  [[ -n "$address" ]] || address="$(ipconfig getifaddr en0 2>/dev/null || echo '<this computer>')"
  echo "Add this repository on the test machine (Settings > Updates > Add a repository...):"
  echo "  Address: http://$address:$port/releases"
  echo "  Key fingerprint to compare: $(fingerprint "$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["key"])' "$dir/otw-repo.json")")"
  exec python3 -I "$here/fake-release-server.py" "$port" "$dir"
}

cmd_self_test() {
  local scratch
  scratch="$(mktemp -d "${TMPDIR:-/tmp}/dev-update-repo-test.XXXXXX")"
  # Global: the EXIT trap runs after this function has returned.
  server=""
  # shellcheck disable=SC2064
  trap "if [[ -n \"\${server:-}\" ]]; then kill \"\$server\" 2>/dev/null || true; fi; rm -rf '$scratch'" EXIT
  export HOME="$scratch/home"
  keys="$HOME/.local/share/otw-keys"
  key="$keys/otw-dev-update.pem"
  mkdir -p "$HOME" "$scratch/parts"
  local out first
  out="$(cmd_key)"
  first="$(sed -n 's/^Public key:  //p' <<<"$out")"
  [[ "$first" =~ ^[0-9a-f]{64}$ ]] || die "self-test: no public key in: $out"
  [[ "$(stat -c %a "$key" 2>/dev/null || stat -f %Lp "$key")" == 600 ]] || die "self-test: the key is not mode 600"
  grep -q PRIVATE <<<"$out" && die "self-test: the private key was printed"
  [[ "$(cmd_key | sed -n 's/^Public key:  //p')" == "$first" ]] || die "self-test: a second 'key' made another key"
  # Dummy parts, as the artifact has them.
  local p="$scratch/parts"
  printf 'MZ dummy kernel' > "$p/otw-kernel.efi"
  : > "$p/otw-v0.5.0+dev.520.gabc1234.img.xz"
  : > "$p/otw-v0.5.0+dev.520.gabc1234-aarch64.img.xz"
  python3 -I -c 'import sys; open(sys.argv[1], "wb").write(b"MZ" + "ProductVersion\0".encode("utf-16-le") + b"\0\0" + "0.3.1\0".encode("utf-16-le"))' "$p/app-center.exe"
  for f in app-center-gui.exe otw-update.exe libunwind.dll; do printf 'dummy %s' "$f" > "$p/$f"; done
  (cmd_publish "$scratch/repo" --parts "$p" --name "Self test") >/dev/null
  local repo="$scratch/repo"
  python3 -I - "$repo" "$first" <<'EOF'
import json, sys
repo, key = sys.argv[1], sys.argv[2]
m = json.load(open(f"{repo}/otw-update.json"))
versions = {p["id"]: p["version"] for p in m["parts"]}
assert m["release"] == "v0.5.0-dev.520.gabc1234", m["release"]
assert versions == {"kernel": "0.5.0+dev.520.gabc1234", "app-center": "0.3.1"}, versions
assert json.load(open(f"{repo}/otw-repo.json")) == {"name": "Self test", "key": key}
EOF
  # A kernel built by hand (no image): its version from the kernel itself;
  # nothing to read it from: refused.
  mkdir -p "$scratch/parts2"
  printf 'MZ\0OTW 0.5.0+dev.521.gdef5678\0x' > "$scratch/parts2/otw-kernel.efi"
  (cmd_publish "$scratch/repo2" --parts "$scratch/parts2") >/dev/null 2>&1
  [[ "$(manifest_version "$scratch/repo2/otw-update.json" kernel)" == 0.5.0+dev.521.gdef5678 ]] || die "self-test: the kernel's own version was not read"
  printf 'MZ no version' > "$scratch/parts2/otw-kernel.efi"
  if (cmd_publish "$scratch/repo3" --parts "$scratch/parts2") >/dev/null 2>&1; then
    die "self-test: a kernel of no known version was published"
  fi
  # The signature, checked as OTW checks it.
  printf '302a300506032b6570032100%s' "$first" | python3 -I -c 'import sys; sys.stdout.buffer.write(bytes.fromhex(sys.stdin.read()))' > "$scratch/pub.der"
  "$(openssl_bin)" pkeyutl -verify -pubin -keyform DER -inkey "$scratch/pub.der" -rawin -in "$repo/otw-update.json" -sigfile "$repo/otw-update.json.sig" >/dev/null \
    || die "self-test: the signature does not verify"
  # Served: the manifest (through the redirect), the description, a client
  # that goes away does not stop it.
  local port
  port="$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
  python3 -I "$here/fake-release-server.py" "$port" "$repo" >"$scratch/server.log" 2>&1 &
  server=$!
  if ! python3 -I - "$port" "$first" <<'EOF'
import json, socket, sys, time, urllib.request
port, key = int(sys.argv[1]), sys.argv[2]
base = f"http://127.0.0.1:{port}/releases"
# Straight to the server, whatever proxy this computer has.
urllib.request.install_opener(urllib.request.build_opener(urllib.request.ProxyHandler({})))


def raw(path):
    with socket.create_connection(("127.0.0.1", port)) as s:
        s.sendall(f"GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n".encode())
        answer = b""
        while chunk := s.recv(65536):
            answer += chunk
    return answer.split(b" ", 2)[1].decode()


for _ in range(50):
    try:
        socket.create_connection(("127.0.0.1", port), 0.2).close()
        break
    except OSError:
        time.sleep(0.1)
manifest = urllib.request.urlopen(f"{base}/latest/download/otw-update.json").read()
assert json.loads(manifest)["release"] == "v0.5.0-dev.520.gabc1234"
assert json.loads(urllib.request.urlopen(f"{base}/otw-repo.json").read())["key"] == key
s = socket.create_connection(("127.0.0.1", port))
s.sendall(b"GET /releases/download/v0.5.0-dev.520.gabc1234/otw-kernel.efi HTTP/1.1\r\nHost: x\r\n\r\n")
s.close()
assert urllib.request.urlopen(f"{base}/download/v0.5.0-dev.520.gabc1234/otw-kernel.efi").read() == b"MZ dummy kernel"
assert raw("/releases/download/v0.5.0-dev.520.gabc1234/../otw-repo.json") == "404", "a path outside the release was served"
assert raw("/releases/download/v0.5.0-dev.520.gabc1234/.hidden") == "404"
assert raw("/releases/download/v9.9.9/otw-kernel.efi") == "404", "another release"
EOF
  then
    die "self-test: serving failed (the server's log: $(tr '\n' ' ' <"$scratch/server.log"))"
  fi
  # A newer build published into the same folder while the server runs
  # (#1918): served under its own release at once, no restart.
  printf 'MZ newer kernel' > "$p/otw-kernel.efi"
  rm -f "$p"/otw-v*.img.xz
  : > "$p/otw-v0.5.0+dev.530.gfed4321.img.xz"
  (cmd_publish "$repo" --parts "$p" --name "Self test") >/dev/null
  if ! python3 -I - "$port" <<'EOF'
import json, sys, urllib.error, urllib.request
port = int(sys.argv[1])
base = f"http://127.0.0.1:{port}/releases"
urllib.request.install_opener(urllib.request.build_opener(urllib.request.ProxyHandler({})))
latest = urllib.request.urlopen(f"{base}/latest/download/otw-update.json")
assert latest.geturl().endswith("/releases/download/v0.5.0-dev.530.gfed4321/otw-update.json"), latest.geturl()
assert json.loads(latest.read())["release"] == "v0.5.0-dev.530.gfed4321"
kernel = urllib.request.urlopen(f"{base}/latest/download/otw-kernel.efi")
assert kernel.geturl().endswith("/v0.5.0-dev.530.gfed4321/otw-kernel.efi"), kernel.geturl()
assert kernel.read() == b"MZ newer kernel"
try:
    urllib.request.urlopen(f"{base}/download/v0.5.0-dev.520.gabc1234/otw-kernel.efi")
    raise AssertionError("the replaced release is still served")
except urllib.error.HTTPError as error:
    assert error.code == 404, error.code
EOF
  then
    die "self-test: a second publish was not served (the server's log: $(tr '\n' ' ' <"$scratch/server.log"))"
  fi
  echo "dev-update-repo self-test: ok"
}

case "${1:-}" in
  key) shift; cmd_key "$@" ;;
  publish) shift; cmd_publish "$@" ;;
  serve) shift; cmd_serve "$@" ;;
  self-test) shift; cmd_self_test "$@" ;;
  *) sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
