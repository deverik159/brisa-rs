<p align="center"><img src="ui/brisa.svg" width="88" alt=""></p>
<h1 align="center">Brisa</h1>
<p align="center">A calm, private cleaner and app launcher for Windows, written in Rust.</p>

![Cleaning screen](docs/cleaning.png)

- **Launcher.** Every app in your Start menu, sorted into Games, Apps, Tools and Windows. Type a name and press Enter. Pin favourites; right-click to move an app to another category.
- **Cleaning.** Temporary files, graphics and browser caches, crash dumps, developer caches and the Recycle Bin. You see the size of each one first, and nothing is deleted until you confirm.
- **Private.** No accounts, no ads, no telemetry. Brisa makes no network connections.
- **One file.** No installer. English and Spanish, light and dark, keyboard and screen reader support. It respects the Windows setting that turns animations off.

This is an early version. Create a restore point before you use it for the first time.

## What cleaning does and does not do

- What it cleans is **deleted permanently**, without going to the Recycle Bin.
- It never touches documents, passwords, browser history or sessions.
- It never follows links or junctions, and refuses to work on system or personal folders even if a rule were wrong.
- Temporary files are only removed when everything inside the same folder is over a day old and nothing is in use.
- Browsers and apps must be closed; Brisa tells you which one to close and skips it otherwise.
- Some Windows items need administrator rights. Brisa starts without them and only asks if you press the button.

The rules are all in [`src/clean.rs`](src/clean.rs), with their tests.

## Install

**There is no download yet.** Until the first release, [build it yourself](#build).

Once there is one, download `brisa.exe` from the latest release and open it. Brisa is not signed, so Windows may show "Windows protected your PC". Check the file first:

```powershell
Get-FileHash .\brisa.exe -Algorithm SHA256
```

The result must match `brisa.exe.sha256`.

Brisa keeps your favourites and settings in `%LOCALAPPDATA%\Brisa-rs`. To remove it, delete that folder and the file.

## Build

```
cargo build --release
```

Rust 1.95 or later. The Windows SDK is only needed by Rust's MSVC toolchain; the icon and version data are written by `build.rs`.

`cargo run --features shots -- <folder>` opens every screen off-view, checks it and saves a picture of each one.

## License

[GPL-3.0-or-later](LICENSE). The interface uses [Slint](https://slint.dev) under the GPL.

---

**Español.** Brisa es un limpiador y lanzador de programas para Windows, privado y sin anuncios, hecho en Rust. La interfaz está en español e inglés. Lo que limpia se borra de forma permanente, siempre después de que lo confirmes. Todavía no hay descarga. [La versión original, en C#](https://github.com/deverik159/brisa), ya se puede descargar y tiene más funciones.
