# Default apps and Open with

Which program opens a kind of file (`.txt`) or a kind of link (`mailto`,
`http`), who may change it, and where it is kept (#2440, #2441).

## Where it is kept

OTW keeps the user's choice where Windows keeps it, so that programs which
read it find it:

- a kind of file: `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.ext\UserChoice`, value `ProgId`;
- a kind of link: `HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\scheme\UserChoice`, value `ProgId`.

Windows writes a `Hash` next to `ProgId` and ignores a choice whose hash is
wrong (measured: `scripts/windows-oracle/notes/assoc2440.md`). **OTW does
not need the hash**: it reads `ProgId` and opens with that class, whoever
wrote it. It still writes a valid hash with its own choices, because
programs (Firefox) check it before they believe they are the default.

## The lookup

`otw-win32-core`'s `win32::assoc_defaults` is the one place that answers:

1. the user's choice (above), when its class still has a program;
2. for a kind of file, the class of its extension, `HKCU\Software\Classes`
   over `HKLM\SOFTWARE\Classes`, else a class its `OpenWithProgids` names;
   for a kind of link that has a class, the class the one registered
   application names for it, else its own (with its `URL Protocol`);
3. nothing: the Open with picker asks.

A class that only `OpenWithProgids` names does not take a kind that opens
without a class: one `WIN.INI` pairs with a program (`.txt` with Notepad),
or a picture, which the shell's viewer shows.

The candidates the picker and Settings offer for a kind come from
`RegisteredApplications` (each application's `Capabilities\FileAssociations`
and `URLAssociations`), the kind's `OpenWithProgids` and `OpenWithList`,
`Clients\StartMenuInternet` and `Clients\Mail` (a client with a command for
the link but no class gets a class in the user's classes when it is
chosen), and, for a file, `Applications\x.exe` and the programs installed.

`ShellExecute`, the Run box and a double click on a file open through
`win32::assoc`, which asks `assoc_defaults::opening_class` (#2461), as
`assoc_defaults::current` does.

## The Open with picker

`src/shell/open_with/`. It is shown

- when a file or link is opened that nothing opens (a double click, the Run
  box, a program's `ShellExecute`, a notification's link);
- by "Open with", "Choose another program..." on a file in a folder window;
- by `OpenWith.exe FILE` (#2463), the command `AssocQueryString` names for
  a kind nothing opens: OTW's own program in `System32` and `SysWOW64`
  (`win32::openwith`), which waits while the picker is up and exits with 0
  when a program was chosen, else 1;
- by `rundll32 shell32.dll,OpenAs_RunDLL FILE` and `SHOpenWithDialog`;
- by "Choose another program..." in Settings' Default apps.

It lists the programs registered for the kind first, then the others, each
with its icon and name, and has "Look for a program in the App Center" and
"Always use this program to open ...". OK starts the program with the file
or link; with the box ticked the program is the kind's default from then
on. The box is ticked at first when nothing opens the kind, and not when
the file opens already. `SHOpenWithDialog` without `OAIF_EXEC` and Default
apps ask for the choice only: nothing is started and the choice is kept.

## Settings, Apps, Default apps

`src/shell/default_apps.rs`. The rows, in this order: the web browser, the
mail program, the kinds of link, the kinds of file; each shows the program
that opens it now. The browser and the mail program are chosen among the
programs that registered as one, and choosing one makes it the default for
every kind it registered for (`http`, `https`, `.htm`, `.html`; `mailto`).
The other rows list the kind's programs and "Choose another program...".

`ms-settings:defaultapps` and
`IApplicationAssociationRegistrationUI::LaunchAdvancedAssociationUI` open
the page. No program can make itself the default: `SetAppAsDefault` and
`SetAppAsDefaultAll` write nothing, as on Windows 10 and later. A browser
or mail program that registers is offered once, by a notification that
opens the page.

## What programs are answered

`AssocQueryStringA/W`, `SHAssocEnumHandlers`,
`SHAssocEnumHandlersForProtocolByApplication` and
`IApplicationAssociationRegistration` answer as Windows was measured to
(`crates/otw-win32-shell/src/win32/assocapi.rs`, `appassoc.rs`; the kept
lines are replayed by their tests).
