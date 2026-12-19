"""The method order of WinRT interfaces' vtables (#584), from the C
declarations in the Windows SDK's headers: prints each interface's
methods in slot order (names only)."""
import glob, os, re, sys

want = sys.argv[2:]
root = sys.argv[1]
headers = []
for name in ("windows.ui.notifications.h", "windows.data.xml.dom.h"):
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
