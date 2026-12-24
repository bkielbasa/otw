#!/usr/bin/env bash
# Publish programs as an App Center repository from this computer, for OTW
# machines on the local network to install from (#1803, docs/app-center.md,
# "Publishing a repository").
#
#   dev-app-repo.sh key
#       Make the signing key once: ~/.local/share/otw-keys/otw-dev-apps.pem,
#       mode 600. Prints its public half (64 hex digits) and fingerprint;
#       the private key is never printed.
#   dev-app-repo.sh add DIR INSTALLER [--id ID] [--name NAME] [--version V]
#                   [--publisher P] [--arch x64|x86|arm64]
#                   [--kind exe|inno|nullsoft|msi|zip|portable]
#                   [--silent SWITCHES] [--exe PATH-IN-ZIP] [--alias NAME]
#                   [--description TEXT] [--homepage URL] [--license TEXT]
#                   [--product-code KEY]
#       Copy INSTALLER into DIR/files and list it in DIR/programs.json (the
#       repository's unsigned working list; the same id and architecture
#       replace what was there). The kind comes from the file's name when
#       not given (.zip: a portable zip, its first .exe unless --exe; .msi;
#       .exe needs --silent or --kind inno|nullsoft).
#   dev-app-repo.sh publish DIR [--name NAME]
#       Write DIR/index.json from programs.json (format 1, the serial one
#       more than the last), sign it (DIR/index.sig, Ed25519 over its exact
#       bytes) and DIR/otw-apps.json (the repository's name and key, for
#       the App Center's "Get key").
#   dev-app-repo.sh sign DIR [--key PEM] [--name NAME]
#       Sign DIR/index.json as it is (DIR/index.sig) and write
#       DIR/otw-apps.json, with the key above or the one --key names: what
#       publish does after writing the index, for an index made another way
#       (scripts/catalogue.py sign, OTW's own catalogue, #1804).
#   dev-app-repo.sh serve DIR [PORT]
#       Serve DIR on the LAN (all addresses, port 8766 by default):
#       http://<this computer>:PORT is the address to add.
#   dev-app-repo.sh self-test
#       key, add and publish a made-up program in a scratch folder with a
#       scratch HOME (the real keys are not touched); the signature checked
#       with openssl, a changed index refused. No network.
#
# Needs bash, python3 and openssl 3 (Ed25519).
set -euo pipefail

keys="$HOME/.local/share/otw-keys"
key="$keys/otw-dev-apps.pem"
port_default=8766

die() {
  echo "dev-app-repo: $*" >&2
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

# The public half of the key, 64 hex digits.
public_hex() {
  "$(openssl_bin)" pkey -in "$key" -pubout -outform DER | python3 -I -c 'import sys; print(sys.stdin.buffer.read()[-32:].hex())'
}

# The key's fingerprint as the App Center shows it: the SHA-256 of the
# key, in sixteen groups of four.
fingerprint() {
  python3 -I -c 'import hashlib, sys; h = hashlib.sha256(bytes.fromhex(sys.argv[1])).hexdigest(); print(" ".join(h[i:i + 4] for i in range(0, 64, 4)))' "$1"
}

cmd_key() {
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

cmd_add() {
  local dir="" installer="" id="" name="" version="" publisher="" arch="x64" kind="" silent="" exe="" alias="" description="" homepage="" license="" product_code=""
  while (($#)); do
    case "$1" in
      --id) id="$2"; shift 2 ;;
      --name) name="$2"; shift 2 ;;
      --version) version="$2"; shift 2 ;;
      --publisher) publisher="$2"; shift 2 ;;
      --arch) arch="$2"; shift 2 ;;
      --kind) kind="$2"; shift 2 ;;
      --silent) silent="$2"; shift 2 ;;
      --exe) exe="$2"; shift 2 ;;
      --alias) alias="$2"; shift 2 ;;
      --description) description="$2"; shift 2 ;;
      --homepage) homepage="$2"; shift 2 ;;
      --license) license="$2"; shift 2 ;;
      --product-code) product_code="$2"; shift 2 ;;
      -*) die "unknown option $1" ;;
      *)
        if [[ -z "$dir" ]]; then dir="$1"; elif [[ -z "$installer" ]]; then installer="$1"; else die "add takes DIR and INSTALLER"; fi
        shift ;;
    esac
  done
  [[ -n "$dir" && -n "$installer" ]] || die "usage: add DIR INSTALLER [--id ID] [--name NAME] [--version V] ..."
  [[ -f "$installer" ]] || die "no file $installer"
  mkdir -p "$dir/files"
  local file
  file="$(basename "$installer")"
  [[ "$file" =~ ^[A-Za-z0-9._+-]+$ ]] || die "the installer's name may have only letters, digits and . _ + -: $file"
  cp "$installer" "$dir/files/$file"
  python3 -I - "$dir" "$file" "$id" "$name" "$version" "$publisher" "$arch" "$kind" "$silent" "$exe" "$alias" "$description" "$homepage" "$license" "$product_code" <<'EOF'
import hashlib, json, os, re, sys, zipfile
(dir_, file, id_, name, version, publisher, arch, kind, silent, exe, alias, description,
 homepage, license_, product_code) = sys.argv[1:]
path = os.path.join(dir_, "files", file)
stem = re.sub(r"[^A-Za-z0-9._+-]", "", os.path.splitext(file)[0]) or "program"
lower = file.lower()
if not kind:
    if lower.endswith(".zip"):
        kind = "zip"
    elif lower.endswith(".msi"):
        kind = "msi"
    elif lower.endswith(".exe"):
        kind = "exe"
    else:
        sys.exit("dev-app-repo: give --kind for " + file)
if kind not in ("exe", "inno", "nullsoft", "msi", "zip", "portable"):
    sys.exit("dev-app-repo: --kind is exe, inno, nullsoft, msi, zip or portable")
if kind == "exe" and not silent:
    sys.exit("dev-app-repo: an exe needs --silent (its switches to install unattended), or --kind inno|nullsoft")
if arch not in ("x64", "x86", "arm64"):
    sys.exit("dev-app-repo: --arch is x64, x86 or arm64")
installer = {"arch": arch, "url": "files/" + file, "size": os.path.getsize(path),
             "sha256": hashlib.sha256(open(path, "rb").read()).hexdigest(), "kind": kind}
if kind == "zip":
    with zipfile.ZipFile(path) as z:
        names = [n for n in z.namelist() if n.lower().endswith(".exe")]
    if not exe:
        if not names:
            sys.exit("dev-app-repo: the zip has no .exe; give --exe")
        exe = names[0]
    elif exe not in names:
        sys.exit(f"dev-app-repo: {exe} is not in the zip (it has {', '.join(names) or 'no .exe'})")
    installer["exe"] = exe
if alias:
    installer["alias"] = alias
if silent:
    installer["silent"] = silent
if kind in ("zip", "portable"):
    installer["scope"] = "user"
id_ = id_ or stem
for value, what in ((id_, "--id"), (version or "1.0", "--version")):
    if not re.fullmatch(r"[A-Za-z0-9_+-][A-Za-z0-9._+-]{0,127}", value):
        sys.exit(f"dev-app-repo: {what} may have only letters, digits and . _ + -")
program = {"id": id_, "name": name or id_, "publisher": publisher or "Unknown", "version": version or "1.0",
           "installers": [installer]}
for key, value in (("description", description), ("homepage", homepage), ("license", license_)):
    if value:
        program[key] = value
if product_code:
    program["uninstall"] = {"product_code": product_code}
listing = os.path.join(dir_, "programs.json")
programs = json.load(open(listing)) if os.path.exists(listing) else []
for p in programs:
    if p["id"].lower() == id_.lower():
        p.update({k: v for k, v in program.items() if k != "installers"})
        p["installers"] = [i for i in p["installers"] if i["arch"] != arch] + [installer]
        break
else:
    programs.append(program)
with open(listing + ".tmp", "w") as f:
    json.dump(programs, f, indent=2)
os.replace(listing + ".tmp", listing)
print(f"Added {id_} {program['version']} ({arch}, {kind}) to {listing}: publish to sign it")
EOF
}

cmd_publish() {
  local dir="" name=""
  while (($#)); do
    case "$1" in
      --name) name="$2"; shift 2 ;;
      -*) die "unknown option $1" ;;
      *) [[ -z "$dir" ]] || die "one DIR"; dir="$1"; shift ;;
    esac
  done
  [[ -n "$dir" ]] || die "usage: publish DIR [--name NAME]"
  [[ -f "$key" ]] || die "no key yet: run '$0 key' first"
  [[ -f "$dir/programs.json" ]] || die "$dir has no programs yet: run '$0 add $dir INSTALLER' first"
  [[ -n "$name" ]] || name="$(python3 -I -c 'import json, sys
try:
    print(json.load(open(sys.argv[1]))["name"])
except Exception:
    print("")' "$dir/otw-apps.json")"
  [[ -n "$name" ]] || name="Apps on $(hostname -s 2>/dev/null || hostname)"
  local hex
  hex="$(public_hex)"
  python3 -I - "$dir" "$name" "$hex" <<'EOF'
import json, os, sys
dir_, name, key = sys.argv[1:]
serial = 0
try:
    serial = int(json.load(open(os.path.join(dir_, "index.json")))["serial"])
except Exception:
    pass
index = {"format": 1, "serial": serial + 1, "name": name, "programs": json.load(open(os.path.join(dir_, "programs.json")))}
with open(os.path.join(dir_, "index.json.tmp"), "w") as f:
    json.dump(index, f, indent=1)
    f.write("\n")
print(f"Index serial {serial + 1}: {len(index['programs'])} program(s)")
EOF
  sign_index "$dir/index.json.tmp" "$dir/index.sig.tmp"
  mv "$dir/index.json.tmp" "$dir/index.json"
  mv "$dir/index.sig.tmp" "$dir/index.sig"
  write_info "$dir" "$name" "$hex"
  echo "Published $dir"
  echo "Repository:  $name"
  echo "Public key:  $hex"
  echo "Fingerprint: $(fingerprint "$hex")"
  echo "Serve it:    $0 serve $dir"
}

# Ed25519 over the exact bytes of index file $1, into $2 (64 bytes).
sign_index() {
  "$(openssl_bin)" pkeyutl -sign -inkey "$key" -rawin -in "$1" -out "$2"
  [[ "$(wc -c <"$2" | tr -d ' ')" == 64 ]] || die "the signature of $1 is not 64 bytes"
}

# What the repository says about itself: its name and public key.
write_info() {
  python3 -I -c 'import json, sys
with open(sys.argv[1], "w") as f:
    json.dump({"name": sys.argv[2], "key": sys.argv[3]}, f)
    f.write("\n")' "$1/otw-apps.json" "$2" "$3"
}

cmd_sign() {
  local dir="" name=""
  while (($#)); do
    case "$1" in
      --key) key="$2"; shift 2 ;;
      --name) name="$2"; shift 2 ;;
      -*) die "unknown option $1" ;;
      *) [[ -z "$dir" ]] || die "one DIR"; dir="$1"; shift ;;
    esac
  done
  [[ -n "$dir" ]] || die "usage: sign DIR [--key PEM] [--name NAME]"
  [[ -f "$key" ]] || die "no key $key"
  [[ -f "$dir/index.json" ]] || die "$dir has no index.json to sign"
  [[ -n "$name" ]] || name="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("name") or "")' "$dir/index.json")"
  [[ -n "$name" ]] || die "give --name: the index has none"
  local hex
  hex="$(public_hex)"
  sign_index "$dir/index.json" "$dir/index.sig.tmp"
  mv "$dir/index.sig.tmp" "$dir/index.sig"
  write_info "$dir" "$name" "$hex"
  echo "Signed $dir/index.json"
  echo "Repository:  $name"
  echo "Public key:  $hex"
  echo "Fingerprint: $(fingerprint "$hex")"
}

cmd_serve() {
  local dir="${1:?usage: serve DIR [PORT]}" port="${2:-$port_default}"
  [[ -f "$dir/index.sig" ]] || die "$dir is not published yet: run '$0 publish $dir' first"
  local address
  address="$(hostname -I 2>/dev/null | awk '{print $1}' || true)"
  [[ -n "$address" ]] || address="$(ipconfig getifaddr en0 2>/dev/null || echo '<this computer>')"
  echo "Add this repository in the App Center (Repositories > Add a repository...):"
  echo "  Address: http://$address:$port"
  echo "  Key fingerprint to compare: $(fingerprint "$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["key"])' "$dir/otw-apps.json")")"
  exec python3 -I -m http.server --bind 0.0.0.0 --directory "$dir" "$port"
}

cmd_self_test() {
  local scratch
  scratch="$(mktemp -d "${TMPDIR:-/tmp}/dev-app-repo-test.XXXXXX")"
  # shellcheck disable=SC2064
  trap "rm -rf '$scratch'" EXIT
  export HOME="$scratch/home"
  keys="$HOME/.local/share/otw-keys"
  key="$keys/otw-dev-apps.pem"
  mkdir -p "$HOME"
  local out first
  out="$(cmd_key)"
  first="$(sed -n 's/^Public key:  //p' <<<"$out")"
  [[ "$first" =~ ^[0-9a-f]{64}$ ]] || die "self-test: no public key in: $out"
  [[ "$(stat -c %a "$key" 2>/dev/null || stat -f %Lp "$key")" == 600 ]] || die "self-test: the key is not mode 600"
  grep -q PRIVATE <<<"$out" && die "self-test: the private key was printed"
  [[ "$(cmd_key | sed -n 's/^Public key:  //p')" == "$first" ]] || die "self-test: a second 'key' made another key"
  [[ "$(sed -n 's/^Fingerprint: //p' <<<"$out" | wc -w)" == 16 ]] || die "self-test: the fingerprint is not sixteen groups"
  # A made-up program: a zip with an "exe" in a folder.
  python3 -I -c 'import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    z.writestr("readme.txt", "test")
    z.writestr("bin/tool.exe", b"MZ made-up tool")' "$scratch/tool-1.0.zip"
  local repo="$scratch/repo"
  (cmd_add "$repo" "$scratch/tool-1.0.zip" --id Test.Tool --name "Test Tool" --version 1.0 --publisher Tester --alias tool) >/dev/null
  if (cmd_add "$repo" "$scratch/tool-1.0.zip" --exe nothere.exe) >/dev/null 2>&1; then
    die "self-test: an exe not in the zip was taken"
  fi
  (cmd_publish "$repo" --name "Self test") >/dev/null
  (cmd_publish "$repo") >/dev/null
  python3 -I - "$repo" "$first" <<'EOF'
import hashlib, json, sys
repo, key = sys.argv[1], sys.argv[2]
index = json.load(open(f"{repo}/index.json"))
assert index["format"] == 1 and index["serial"] == 2, index
assert index["name"] == "Self test", index["name"]
[p] = index["programs"]
assert (p["id"], p["version"], p["publisher"]) == ("Test.Tool", "1.0", "Tester"), p
[i] = p["installers"]
data = open(f"{repo}/{i['url']}", "rb").read()
assert i["sha256"] == hashlib.sha256(data).hexdigest() and i["size"] == len(data)
assert (i["kind"], i["exe"], i["alias"], i["arch"]) == ("zip", "bin/tool.exe", "tool", "x64"), i
assert json.load(open(f"{repo}/otw-apps.json")) == {"name": "Self test", "key": key}
assert len(open(f"{repo}/index.sig", "rb").read()) == 64
EOF
  # The signature, checked as the App Center checks it (Ed25519 over the
  # exact bytes, the key from otw-apps.json); a changed index fails.
  printf '302a300506032b6570032100%s' "$first" | python3 -I -c 'import sys; sys.stdout.buffer.write(bytes.fromhex(sys.stdin.read()))' > "$scratch/pub.der"
  "$(openssl_bin)" pkeyutl -verify -pubin -keyform DER -inkey "$scratch/pub.der" -rawin -in "$repo/index.json" -sigfile "$repo/index.sig" >/dev/null \
    || die "self-test: the signature does not verify"
  sed 's/"1.0"/"1.1"/' "$repo/index.json" > "$scratch/changed.json"
  if "$(openssl_bin)" pkeyutl -verify -pubin -keyform DER -inkey "$scratch/pub.der" -rawin -in "$scratch/changed.json" -sigfile "$repo/index.sig" >/dev/null 2>&1; then
    die "self-test: a changed index verified"
  fi
  # sign on the index as it is gives the same signature (Ed25519 is
  # deterministic) and the same otw-apps.json; a key file named.
  cp "$repo/index.sig" "$scratch/first.sig"
  cp "$key" "$scratch/other.pem"
  (cmd_sign "$repo" --key "$scratch/other.pem") >/dev/null
  cmp -s "$repo/index.sig" "$scratch/first.sig" || die "self-test: sign gave another signature"
  python3 -I -c 'import json, sys; assert json.load(open(sys.argv[1])) == {"name": "Self test", "key": sys.argv[2]}' "$repo/otw-apps.json" "$first" \
    || die "self-test: sign wrote another otw-apps.json"
  echo "dev-app-repo self-test: ok"
}

case "${1:-}" in
  key) shift; cmd_key "$@" ;;
  add) shift; cmd_add "$@" ;;
  publish) shift; cmd_publish "$@" ;;
  sign) shift; cmd_sign "$@" ;;
  serve) shift; cmd_serve "$@" ;;
  self-test) shift; cmd_self_test "$@" ;;
  *) sed -n '2,39p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
