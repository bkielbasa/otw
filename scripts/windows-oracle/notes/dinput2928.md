---
program: dinput2928.c
issues: [2928]
prints: "What DirectInput8Create and IDirectInput8 answer on a machine without a game controller: versions, interfaces, modules, reference counts, the devices of each class, devices that are not there, Initialize, and the class made by CoCreateInstance"
kept_as:
  - crates/otw-win32-com/src/win32/testdata/dinput2928-windows.txt
---

# dinput2928: `dinput2928.c`

`cl /nologo /W3 /MT dinput2928.c dinput8.lib dxguid.lib ole32.lib
user32.lib`, x64 and x86, as `dinput2928.yml` says, on the throwaway branch
`ci-2928` (deleted), Windows Server 2025 and 2022. All four print the same.
Run 52637071333. Kept: every line but those of the system mouse and
keyboard, IDirectInputJoyConfig8, the control panel's bad window and the
class made by CoCreateInstance, which OTW does not have.

What it showed:

- A class without a device lists nothing and is success; a class or type
  that is none, a flag that is none and no callback are E_INVALIDARG.
- A version below 0x0800 is 0x80070481, one above it 0x8007047E, 0 is
  0x80070015; no module, or an address without one, is E_INVALIDARG.
- The wide and the narrow interface are two pointers of one object;
  IUnknown is the wide one's.
- A device that is not there is REGDB_E_CLASSNOTREG, to make and to ask
  after.
- The mouse (type 0x112) and the keyboard (0x413) are listed for
  DI8DEVCLASS_ALL, in that order, on a machine with nobody at it.
- The class made by CoCreateInstance answers 0x80070015 to EnumDevices
  until Initialize.
