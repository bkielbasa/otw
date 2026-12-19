"""The method order of WinRT interfaces' vtables (#1014), as vtbl584.py
but from the headers named: `vtbl1014.py INCLUDE header.h,... IFoo ...`
(windows.foundation.h for IPropertyValue)."""
import glob, os, re, sys

root, names, want = sys.argv[1], sys.argv[2].split(","), sys.argv[3:]
headers = []
for name in names:
    headers += [h for h in glob.glob(os.path.join(root, "**", name), recursive=True) if "cppwinrt" not in h][-1:]
print("headers", headers)
seen = set()
for path in headers:
    text = open(path, encoding="utf-8", errors="replace").read()
    for m in re.finditer(r"typedef struct (__x_ABI_C\w+?)Vtbl\s*\{(.*?)\}\s*\1Vtbl;", text, re.S):
        iface = m.group(1).split("_C")[-1]
        if iface not in want or iface in seen:
            continue
        seen.add(iface)
        names = re.findall(r"\(\s*STDMETHODCALLTYPE\s*\*\s*(\w+)\s*\)", m.group(2))
        print(iface, " ".join(names))
