#!/usr/bin/env bash
# Compile the DXBC interpreter's test shaders (crates/otw-shader/src/dxbc/testdata)
# from their HLSL with vkd3d-shader's compiler (no Windows SDK needed):
#     nix-shell -p vkd3d --run scripts/build-test-shaders.sh
# Each NAME.hlsl becomes NAME.dxbc, with the profile its first line names
# ("// ps_5_0: ..."). With ASM=1 vkd3d's disassembly of each is written to
# crates/otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/vkd3d/NAME.asm too: D3DDisassemble's
# tests compare OTW's listing with it (d3dcompiler::disasm_tests).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$root/crates/otw-shader/src/dxbc/testdata"
for source in "$dir"/*.hlsl; do
    profile="$(head -1 "$source" | sed -n 's|^// \([a-z]s_[0-9]_[0-9]\):.*|\1|p')"
    [[ -n "$profile" ]] || { echo "$source: no profile comment" >&2; exit 1; }
    out="${source%.hlsl}.dxbc"
    vkd3d-compiler -x hlsl -b dxbc-tpf -p "$profile" -e main -o "$out" "$source"
    if [[ "${ASM:-0}" == 1 ]]; then
        name="$(basename "$source" .hlsl)"
        vkd3d-compiler -x dxbc-tpf -b d3d-asm "$out" | sed '/^[[:space:]]*$/d' > "$root/crates/otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/vkd3d/$name.asm"
    fi
done
