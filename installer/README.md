# LarvaPHP NSIS installer

`larva-php-panel.nsi` builds `larva-php-setup.exe` — a component-based
installer (Android-style): the core is always installed, each bundled PHP
embed runtime is a selectable component, and the VC++ runtime is carried
along so a clean machine works offline.

## Components

| Section            | Contents                                              |
|--------------------|-------------------------------------------------------|
| LarvaPHP Core      | `larva-php.exe`, `larva-php-panel.exe`, VC++ redist, directories, default site (required) |
| PHP 8.3 embed      | `php/8.3/**` → `$INSTDIR\php\8.3`                     |
| PHP 8.4 embed      | `php/8.4/**` → `$INSTDIR\php\8.4`                     |
| Windows services   | `service install` for panel + main server             |
| MySQL / shortcuts  | optional extras                                       |

Activation rule: **the last selected PHP section wins.** Sections run in
declaration order (8.3, then 8.4), so selecting both makes 8.4 active.
Activating a version copies its top-level runtime DLLs (including
`php8.dll`) into `$INSTDIR` — the embedded shim loads `php8.dll` from the
executable's directory — writes `extension_dir` into `$INSTDIR\php.ini`
and records the version in `$INSTDIR\php.active`.

## Staging the build inputs (not in git)

Everything below `installer/php/` and `installer/redist/` is gitignored
because it is third-party binary payload. Stage it before `makensis`:

```powershell
# PHP embed runtimes: copy from an installed PHP, excluding dev headers
robocopy "C:\Program Files\PHP\current" installer\php\8.3 /E /XD dev

# A version not installed locally: official NTS zip from windows.php.net
Expand-Archive php-8.4.29-nts-Win32-vs17-x64.zip -DestinationPath installer\php\8.4
# the zip ships no php.ini: derive one from php.ini-production and enable
# the same extension set as the 8.3 php.ini (extension= / zend_extension=opcache)

# VC++ 2015-2022 runtime (required by php8.dll)
Invoke-WebRequest https://aka.ms/vs/17/release/vc_redist.x64.exe -OutFile installer\redist\vc_redist.x64.exe
```

Also copy the freshly built binaries next to the script
(`larva-php.exe`, `larva-php-panel.exe`) — `installer/*.exe` is ignored by
git for exactly that reason.

A missing `php/<ver>/php8.dll` simply drops that component from the
installer (makensis fails loudly if a bundle is missing, so a component can
never ship empty); a missing redist is skipped with
`File /nonfatal`.

## Build

```powershell
makensis larva-php-panel.nsi
```

## Repair / re-install

The installer is also the repair tool: re-running it rewrites the service
entries (the binaries register themselves via `service install`), restores
`$INSTDIR\php8.dll` from the bundled version and refreshes `php.ini`.
The panel re-checks these dependencies on every start and offers the same
fixes from the dashboard when something is missing.
