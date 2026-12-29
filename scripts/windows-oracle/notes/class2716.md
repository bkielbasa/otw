---
program: class2716.c
issues: [2716]
prints: "Which window class CreateWindowEx, GetClassInfoEx, UnregisterClass and a dialog's control get for an hInstance (the program's, a DLL's, NULL, no module's, user32's) where one or two modules registered the name, locally, with CS_GLOBALCLASS, with a NULL hInstance or over a built-in class: the class procedure called, the class's and the window's module, the error"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/class2716-windows.txt
---

# class2716: `class2716.c`

One source built twice, as the program and (`/DHELPER`) as a DLL beside it,
`cl /nologo /W3 /MT`, x64 and x86, as `class2716.yml` says, on the
throwaway branch `ci-2716` (deleted), Windows Server 2025 and 2022.

## Runs

- 52463883560 (2026-12-29): whole. The four outputs agree but for two
  things. GetClassInfoEx of a global or built-in class with user32's
  handle says hInstance NULL on Server 2025 x64 and the handle elsewhere.
  In "built in" Server 2022 could not work with the ScrollBar class at all
  (errors 0 and 126), so that section is known of Server 2025 only. The
  kept lines are the x64 run's of Server 2025.

## What Windows does

- A class belongs to the module that registered it (hInstance NULL: the
  program). Two modules can each have one of a name; the two have one
  atom. The same module again is ERROR_CLASS_ALREADY_EXISTS (1410).
- CreateWindowEx gives an hInstance its module's class, else a
  CS_GLOBALCLASS one, else the built-in one; another module's local class
  is ERROR_CANNOT_FIND_WND_CLASS (1407). hInstance NULL finds any module's
  local class, the one registered last. A handle that is no module's can
  have classes of its own. A dialog's controls go by the dialog's
  hInstance.
- GetClassInfoEx is as strict, and with NULL knows the global and the
  built-in classes only. It gives a global or built-in class the hInstance
  it was asked with.
- There is one global class of a name in a process (1410 for a second). A
  local one can be registered before or after it, and over a built-in one,
  and is then that module's alone. (A global one over a built-in: 1410.)
- UnregisterClass takes the module's own (NULL: the program's). With a
  window left, and for a global or built-in class of another module, it is
  ERROR_CLASS_HAS_WINDOWS (1412); with none of the name for this module
  ERROR_CLASS_DOES_NOT_EXIST (1411).
- Whose code makes the call does not matter ("from the dll").

## Why

PeaZip and its dragdropfilesdll.dll are both Lazarus programs and both
register "Window". OTW refused the DLL's class and made its window of the
program's, whose procedure the DLL then called as the process ended, after
the program's own cleanup.
