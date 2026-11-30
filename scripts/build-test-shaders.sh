#!/usr/bin/env bash
# Compile the DXBC interpreter's test shaders (src/win32/d3d11/dxbc/testdata)
# from their HLSL with vkd3d-shader's compiler (no Windows SDK needed):
#     nix-shell -p vkd3d --run scripts/build-test-shaders.sh
# Each NAME.hlsl becomes NAME.dxbc, with the profile its first line names
# ("// ps_5_0: ..."). With ASM=1 the disassembly is printed too.
set -euo pipefail
dir="$(cd "$(dirname "$0")/.." && pwd)/src/win32/d3d11/dxbc/testdata"
for source in "$dir"/*.hlsl; do
    profile="$(head -1 "$source" | sed -n 's|^// \([a-z]s_[0-9]_[0-9]\):.*|\1|p')"
    [[ -n "$profile" ]] || { echo "$source: no profile comment" >&2; exit 1; }
    out="${source%.hlsl}.dxbc"
    vkd3d-compiler -x hlsl -b dxbc-tpf -p "$profile" -e main -o "$out" "$source"
    if [[ "${ASM:-0}" == 1 ]]; then
        echo "== $(basename "$source") ($profile)"
        vkd3d-compiler -x dxbc-tpf -b d3d-asm "$out"
    fi
done
