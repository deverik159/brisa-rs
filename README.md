<p align="center"><img src="ui/brisa.svg" width="88" alt=""></p>
<h1 align="center">Brisa</h1>
<p align="center">A calm, private toolbox to clean, speed up and personalise Windows, written in Rust.</p>

![Cleaning screen](docs/cleaning.png)

- **Launcher.** Every app in your Start menu, sorted into Games, Apps, Tools and Windows. Type a name and press Enter. Pin favourites; right-click to move an app to another category.
- **Cleaning.** Temporary files, graphics and browser caches, crash dumps, developer caches and the Recycle Bin. You see the size of each one first, and nothing is deleted until you confirm.
- **Uninstall.** Every installed app, desktop or Microsoft Store, with the space it takes. Brisa opens the app's own uninstaller, waits until it and everything it opened have finished, and then shows what it left behind, folder by folder and file by file.
- **Startup.** Everything that opens with Windows, and one switch to turn each thing off. It uses the same switches as Task Manager, so nothing is deleted.
- **Privacy.** 16 Windows settings for ads, tracking and suggestions, explained in one line each. Turning one back gives you the exact value you had.
- **Optimise.** Animations, game recording, things that run in the background and services you may not use, each with what you lose by turning it off. See [what it does and does not do](#what-optimising-does-and-does-not-do).
- **Personalise.** Wallpapers, pointers, icons and colours. Bring your own sets, and get back what you had with one button.
- **Store.** Free, openly licensed wallpapers, pointers and icons (complete sets in 11, Mac and minimal styles among them), each downloaded from its author's page with its author and licence shown.
- **Updates.** New versions of your apps through winget, the Windows package manager. Update one, the ones you tick, or all of them, and exclude those you'd rather leave alone.
- **Drivers.** The drivers your PC has, the devices without one, and the newer ones that Microsoft offers, for any brand.
- **Light.** It draws its own window without using the graphics card.
- **Performance.** Processor, memory, graphics and disk use, with a one-minute chart, plus disk and NVIDIA graphics temperatures. It only reads: no drivers, no fan control, and it stops when you leave the page.
- **Private.** No accounts, no ads, no telemetry. See [when it uses the internet](#when-brisa-uses-the-internet).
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

## What the leftover search does and does not do

- Files and folders go to the **Recycle Bin**, so you can get them back.
- A folder is only suggested when its name matches the app exactly, or when the app told Windows it was installed there. Brisa never suggests a folder that another installed app uses, or one that many apps share.
- Only the app's own folder and its broken shortcuts start ticked. Data and settings start unticked, and so does anything in use.
- It also shows what stays broken in Windows: scheduled tasks, services and uninstall entries that lived in the app's folder, or in its maker's folder, and whose file is gone. These always start unticked.
- It never shows drivers, Windows' own tasks and services, anything whose file still exists, or anything on a disconnected drive. It does not search the rest of the registry.
- Before removing one of those, Brisa saves a copy in `%LOCALAPPDATA%\Brisa-rs\copias`. To bring back a registry entry or a service, open its `.reg` file (a service also needs a restart). To bring back a task, import its `.xml` file in Task Scheduler. If the copy can't be saved, nothing is removed.
- If another app is using a file, Brisa tells you which one and lets you try again after you close it. It never closes anything by itself.
- If something needs administrator rights, Windows asks once, and only for that step.

These rules are in [`src/leftovers.rs`](src/leftovers.rs) and [`src/traces.rs`](src/traces.rs), with their tests.

## What the performance page reads

- Use comes from Windows. Disk temperatures come from the disks themselves, and graphics data from the library that NVIDIA's driver installs. Other graphics cards are not shown yet.
- There is no processor temperature: Windows only gives it to apps that install a low-level driver, and Brisa doesn't.
- Nothing is saved or sent.

The code is in [`src/perf.rs`](src/perf.rs).

## What optimising does and does not do

- The button only turns on what hardly anyone will miss. The rest says what stops working, and you choose.
- Services that are not running use nothing, so turning them off will not make a PC faster; it only stops them from starting.
- Core isolation protects Windows. Turning it off can give a few more frames in some games, so Brisa warns you, asks first and never includes it in the button.
- Windows protects the widgets setting and refuses any other app, even as administrator. Brisa doesn't get around that: it opens the right page in Settings.
- It never touches antivirus, updates, the firewall or the administrator prompt, and there is a test for that.

The list is in [`src/privacy.rs`](src/privacy.rs).

## Where drivers come from

Only from Microsoft, where manufacturers publish them signed:

- **Windows Update**, including the optional ones it doesn't install by itself.
- **[Microsoft Update Catalog](https://www.catalog.update.microsoft.com)**, for the devices Windows Update has nothing for. Brisa looks up each device by its hardware ID and only offers a driver if its record names that device, is for your version of Windows and is newer than yours.

Before installing, Brisa always asks. Then:

1. It downloads the driver. You can stop it at any time.
2. Windows asks for administrator permission.
3. Windows creates a restore point. If it can't, nothing is installed unless you choose to go on without one.
4. Brisa asks Microsoft for the file's SHA-256 again and checks it in a folder only administrators can change.
5. Windows checks the signature and installs it only on devices for which it is better than the current one.

The Catalog can be weeks behind for graphics cards, and some brands publish little there. For the very latest, each graphics card has a button that opens the NVIDIA, AMD or Intel page. Brisa doesn't look those sites up by itself because their terms don't allow it.

The code is in [`src/drivers.rs`](src/drivers.rs) and [`src/catalog.rs`](src/catalog.rs).

## When Brisa uses the internet

Only when you do one of these:

- Open **Store**: it gets the photos from Wikimedia Commons. Downloading a set gets it from GitHub, and Brisa checks its SHA-256 before saving anything.
- Press **Check** in Updates, or tick the box to check every time Brisa opens (off by default). winget makes that connection.
- Press **Check** in Drivers: Microsoft gets the hardware IDs of your devices, which say the model, not who you are. Installing one downloads it from Microsoft.
- Press the version number: it asks GitHub whether there is a newer Brisa. It never downloads or installs it by itself.

## What personalising does and does not do

- Before the first change, Brisa saves what you had. **Restore mine** puts it back.
- **Windows' own** puts the pointers or icons that come with Windows, even if you had others before Brisa. You can still go back to yours afterwards.
- Changing icons writes a `desktop.ini` in your own folders, sets the icon of those folders in the side panel of File Explorer for your account, and changes the icon of your shortcuts. It never changes the programs themselves.
- Changing the icons of every folder and drive needs administrator rights and is off by default.

These rules are in [`src/look.rs`](src/look.rs) and [`src/originals.rs`](src/originals.rs), with their tests.

## Install

Download `brisa.exe` from the [latest release](https://github.com/deverik159/brisa-rs/releases/latest) and open it. Brisa is not signed, so Windows may show "Windows protected your PC". Check the file first:

```powershell
Get-FileHash .\brisa.exe -Algorithm SHA256
```

The result must match `brisa.exe.sha256`. GitHub builds the file from this code; with the GitHub CLI you can check that too: `gh attestation verify brisa.exe --repo deverik159/brisa-rs`.

Brisa keeps your favourites and settings in `%LOCALAPPDATA%\Brisa-rs`. To remove it, delete that folder and the file.

## Build

```
cargo build --release
```

Rust 1.95 or later. The Windows SDK is only needed by Rust's MSVC toolchain; the icon and version data are written by `build.rs`.

`cargo run --features shots -- <folder>` opens every screen off-view, checks it and saves a picture of each one. Add `restos`, `arranque`, `privacidad`, `aspecto`, `tienda`, `versiones` or `rendimiento` after the folder to do the same with the other screens. They work on made-up data and a separate registry key, so your settings stay as they are; `tienda` does use the internet.

## License

[GPL-3.0-or-later](LICENSE). The interface uses [Slint](https://slint.dev) under the GPL.

---

**Español.** Brisa reúne limpieza, desinstalador, lanzador, programas de arranque, privacidad, rendimiento, personalización, tienda de fondos e iconos y actualizaciones para Windows. Es privada, sin anuncios y está hecha en Rust. La interfaz está en español e inglés. Lo que limpia se borra de forma permanente, siempre después de que lo confirmes. Descarga `brisa.exe` desde la [última versión](https://github.com/deverik159/brisa-rs/releases/latest). También existe [la versión original, en C#](https://github.com/deverik159/brisa).
