"""The method order of WinRT interfaces' vtables (#2772), as vtbl584.py
reads it from the Windows SDK's C declarations, for the headers named:
    vtbl2772.py INCLUDE_ROOT HEADER[,HEADER...] INTERFACE..."""
import glob, os, re, sys

root, names, want = sys.argv[1], sys.argv[2].split(","), sys.argv[3:]
seen = set()
for name in names:
    found = [h for h in glob.glob(os.path.join(root, "**", name), recursive=True) if "cppwinrt" not in h]
    if not found:
        print("no", name)
        continue
    text = open(sorted(found)[-1], encoding="utf-8", errors="replace").read()
    for m in re.finditer(r"typedef struct (__x_ABI_C\w+?|I\w+?)Vtbl\s*\{(.*?)\}\s*\1Vtbl;", text, re.S):
        iface = m.group(1).split("_C")[-1]
        if iface in want and iface not in seen:
            seen.add(iface)
            print(iface, " ".join(re.findall(r"\(\s*STDMETHODCALLTYPE\s*\*\s*(\w+)\s*\)", m.group(2))))
