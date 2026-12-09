<p align="center">
  <img src="assets/organazio-pi.svg" width="240" alt="Organazio PI Edition — blue-and-white handwritten π mark">
</p>

<h1 align="center">Organazio · PI Edition</h1>
<p align="center">A small native tiling window manager for Windows.</p>

Organazio tiles windows on every monitor of the current Windows virtual desktop. Neighbors adapt when you resize a window, individual windows can be moved to a floating layer, and the free part of a cell becomes the MagicPlace launcher. The program is written in Rust with Win32 and DWM and uses real virtual desktops through `IVirtualDesktopManager`, with no webview or custom compositor.

**Current release: 1.3.14.**

## Installation and launch

Windows 11 x64 is required. Builds are available in [Releases](https://github.com/dotliberty/Organazio/releases).

- **Installer** `Organazio-Setup-<version>.exe`: choose a folder and launch options, then click **Install**. The default is `%LOCALAPPDATA%\Programs\Organazio`, no administrator rights required. Any writable local folder works; protected system folders, network paths, and junction/symlink paths are not supported.
- **Portable**: run `organazio-<version>-windows-x64.exe` directly, without installation.

**The program starts moving eligible windows immediately — save your work first.** Do not run it alongside GlazeWM, Komorebi, or another tiling window manager. A second Organazio instance will not start. Administrator rights are not needed; windows with a higher integrity level are not managed. The EXE is not signed, so SmartScreen may warn you — if in doubt, review the sources or build the program yourself.

A logo appears on startup. It disappears after a second of successful layout checks; if an application rejects its size or the current desktop cannot be determined, the logo stays. You can move the problematic window out of the grid or exit the program.

The **Updates** button checks the latest public GitHub Release. Built-in updates require a signed manifest and do not remove the SmartScreen warning.

## Controls

| Shortcut | Action |
|---|---|
| Alt+H | Show / hide the menu at the cursor |
| Alt+Arrows, Alt+J/K/L | Move focus |
| Alt+Shift+Arrows, Alt+Shift+H/J/K/L | Swap windows |
| Alt+Shift+Space | Toggle floating / tiled mode |
| Alt+T | Return a floating window to the grid |
| Alt+F | Maximize / restore the Windows window |
| Alt+M | Minimize the current window |
| Alt+Shift+P | Pause / resume |
| Alt+Shift+Q | Send a normal window close request |
| Alt+Shift+E | Exit Organazio |
| Win+Ctrl+Left/Right | Switch Windows desktop |
| Win+Tab | Open Task View |

The menu (**Alt+H**) contains **Keys**, **Pause / Resume**, **Updates**, and **Exit**. **Esc** hides the interface without exiting the program. The interface follows the Windows light / dark theme and system language (English or Russian).

## Window layout

- Each monitor uses its own work area; an incomplete last row fills the available width.
- Window order and proportions are stored separately for each virtual desktop and monitor.
- Minimized, maximized, hidden, tool, and non-resizable windows are not tiled automatically.
- Alt+T and dragging a window border change proportions; neighbors adapt after you release the mouse.
- Pause leaves windows in place; exit keeps their last sizes and positions.

### Floating windows and MagicPlace

**Alt+Shift+Space** removes a window from the grid and centers it; press it again or use **Alt+T** to return the window to the grid.

If you shrink a tiled window past an outer edge with no neighbor, a **Magic Board** appears in the free part of its cell: a logo, an app strip, and the date. Use **+** to add local Start menu shortcuts; clicking an icon launches the app and assigns its new window to the board rectangle. On a monitor with no visible windows, the board appears automatically. The app list is stored in `%LOCALAPPDATA%\Organazio\magic-place-apps.json`.

## Limitations

Windows has no atomic "check desktop and move window" operation, so switching desktops, animations, and pinned windows can cause delays. Compatibility is not guaranteed with every application's minimum sizes, elevated windows, mixed DPI, or Explorer restarts. Layout is not saved between runs; there are no user exclusion lists or key rebinding. Force-terminating the process does not guarantee restoration of original window layers.

The installer creates an autostart entry when the checkbox is selected. For a portable copy, add a shortcut to the EXE in `shell:startup` manually.

## Building

Rust stable and Visual Studio Build Tools with the Windows SDK are required:

```powershell
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
.\target\release\organazio.exe
```

The installer requires NSIS 3 (a global installation is optional):

```powershell
.\installer\build.ps1 -Cargo (Get-Command cargo).Source -MakeNsis 'C:\Tools\nsis\makensis.exe'
```

A debug candidate is built by default; add `-Profile release` for a release build. GNU (`stable-x86_64-pc-windows-gnu`) builds are supported too: when the DWM import library is missing, the LLVM linker from the toolchain is used.

## License

[MIT](LICENSE). Copyright © 2026 dotliberty. The project is independent of GlazeWM and is not affiliated with it.
