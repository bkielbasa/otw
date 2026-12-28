---
program: assoc2440.c
issues: [2440, 2441]
prints: "what Windows answers a program about default programs: AssocQueryStringA/W (command, executable, friendly document and application names; buffer rules), SHAssocEnumHandlers and SHAssocEnumHandlersForProtocolByApplication, and IApplicationAssociationRegistration's QueryCurrentDefault, QueryAppIsDefault, QueryAppIsDefaultAll, SetAppAsDefault, SetAppAsDefaultAll and IApplicationAssociationRegistrationUI::LaunchAdvancedAssociationUI"
kept_as:
  - crates/otw-win32-shell/src/win32/testdata/assoc2440-windows.txt
---

# assoc2440: `assoc2440.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `assoc2440.c` (`cl /nologo /W3 assoc2440.c shell32.lib advapi32.lib user32.lib ole32.lib shlwapi.lib uuid.lib`, x86 and x64; workflow `assoc2440.yml`, branch `ci-2440`, `windows-2025` and `windows-2022`), run as `assoc2440.exe %RUNNER_TEMP%\a2440w` | `query WHAT "ASSOC" verb V flags F room N` with the A and the W call's result, size and text; `handlers "EXT" recommended` or `all` and `protocol handlers "SCHEME"` with the result, the count and each handler's path, name and whether it is recommended; `current KIND "ASSOC"` at the machine's, the effective and the user's level; `is default`, `set default` and `page "APP"` (LaunchAdvancedAssociationUI) with the result; `choice "ASSOC"` with the `UserChoice` found afterwards | `crates/otw-win32-shell/src/win32/testdata/assoc2440-windows.txt` (the 64-bit `windows-2025` output without its `#` lines and without the queries repeated after SetAppAsDefault; the work folder written `<W>`) |

The probe makes its own classes, extensions (`.a40` to `.a48`), schemes
(`a40link`, `a41link`) and two registered applications under
`HKEY_CURRENT_USER`, with programs in its own folder, and removes them. It
is read-only towards the runner's real defaults: `SetAppAsDefault` and
`SetAppAsDefaultAll` are called for the probe's own application and
associations only, and `ClearUserAssociations` (which would remove the
runner user's choices) is not called at all.

Runs 51948521388 and 51948781367 (2026-12-26): Windows Server 2025 and
2022, 32-bit and 64-bit, the same lines but the one naming the build.

## AssocQueryString

- An extension, a class or a scheme that is registered: `ASSOCSTR_COMMAND`
  is the verb's command, `ASSOCSTR_EXECUTABLE` its program,
  `ASSOCSTR_FRIENDLYDOCNAME` the class's default value (else "EXT File"),
  `ASSOCSTR_FRIENDLYAPPNAME` the `FriendlyAppName` of
  `Applications\x.exe`, else the program's file name without `.exe`.
- An extension nothing is registered for (also one that only a registered
  application's capabilities or an `OpenWithList` names): S_OK, the command
  `C:\Windows\system32\OpenWith.exe "%1"`, the application "Pick an app",
  the document "A41 File". With `ASSOCF_INIT_IGNOREUNKNOWN` (0x400):
  0x80070483 (ERROR_NO_ASSOCIATION).
- A class whose program is gone: the command as written, the executable
  0x800401F5 (CO_E_APPNOTFOUND), the application name 0x80070483.
- A name or a scheme that is no class: 0x80070483. A class without a
  default value, asked by its name for its document name: 0x80070002. A
  verb the class does not have: 0x80070483.
- An extension with `OpenWithProgids` only opens as that class.
- A `UserChoice` without a valid `Hash` is ignored.
- A scheme with a class of its own that exactly one registered application
  names a class for: the application's class answers. An extension in the
  same position: the extension's own class answers; both are handlers.
- Buffers. W: no buffer gives S_FALSE and the size with the terminator; a
  buffer too small gives 0x8007007A, the text cut to fit and the size
  needed; with `ASSOCF_NOTRUNCATE` (0x20) E_POINTER and nothing written. A:
  no buffer gives S_FALSE and twice that size; a buffer too small gives
  S_OK, the text cut, the size the room. No size pointer, a NULL or an
  empty association: E_INVALIDARG.

## SHAssocEnumHandlers

- `ASSOC_FILTER_RECOMMENDED`: the class's program, the classes of
  `OpenWithProgids`, the programs of `OpenWithList`, the classes that
  registered applications name in their capabilities. A class whose program
  is gone is counted and has no name.
- No filter: those, then `Applications\*`, not recommended.
- An extension without its dot, or empty: S_OK and nothing.
- `SHAssocEnumHandlersForProtocolByApplication`: 0x80070483 when the scheme
  has no key (also when an application's capabilities name it); else the
  program of the application's class for it.

## IApplicationAssociationRegistration

- `QueryCurrentDefault`: `AL_MACHINE` is the machine's classes alone,
  `AL_USER` the user's choice alone (0x80070483 for all of the probe's);
  an extension without its dot is E_INVALIDARG at those two.
  `AL_EFFECTIVE` is the class that opens it, by the rules above; the type
  (`AT_FILEEXTENSION`, `AT_URLPROTOCOL`) makes no difference there.
- `QueryAppIsDefault`, `QueryAppIsDefaultAll`: S_OK and TRUE, whatever is
  asked, also for an application that never registered.
- `SetAppAsDefault`: 0x80070483 for an association the application
  registered, E_FAIL for one it did not; nothing is written either way.
  `SetAppAsDefaultAll`: S_OK for a registered application, 0x80070002 for
  an unknown one; nothing is written.
- `LaunchAdvancedAssociationUI`: E_INVALIDARG, for a registered and an
  unknown application alike. The runner has no desktop to show Settings
  on, so what it does for a user is not measured; OTW opens Settings'
  Default apps for a registered application.

Not measured: `ClearUserAssociations` (see above), `SHOpenWithDialog` and
`OpenAs_RunDLL` (they show a window and wait for the user), and
`IAssocHandler::MakeDefault` and `Invoke`.
