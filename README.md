<p align="center"><img src="packaging/umbrella-monitor.svg" width="96" alt=""></p>

# Umbrella Monitor

**A fast, efficient and feature-packed system monitor for Linux.** It opens in about 0.12 seconds, uses less than half the memory of KDE System Monitor, and still gives you a dashboard you arrange yourself, full process control, services, startup apps, hardware details, history and alerts.

Written in Rust with Slint. Runs natively on Wayland and X11.

![Overview with live tiles and the process list](docs/screenshots/overview.png)

## Benchmark

Compared with KDE System Monitor 6.8.4, the default on KDE Plasma:

| | Umbrella Monitor | KDE System Monitor | |
|---|---|---|---|
| **Time to open** (median of 8) | **0.12 s** | 0.41 s | **3.4× faster** |
| CPU time in the first 3 seconds | 0.33 s | 1.06 s | 69% less |
| **Memory** (proportional, PSS) | **66 MB** | 144 MB | **54% less** |
| Memory including shared libraries (RSS) | 120 MB | 292 MB | 59% less |
| CPU while open (whole processor) | 0.20% | 0.27% | about a quarter less |

<details><summary>How this was measured</summary>

Version 0.1.0, release build, on one computer with KDE Plasma on Wayland. Both programs used fresh settings and showed their default page.

- **Time to open:** from launch until the window hands its first picture to the desktop. Runs alternated between the programs. These are warm starts; the first start after a reboot was not measured. It does not show when every reading has filled in.
- **Memory:** one reading after both had been open for 45 seconds. KDE's figures include its helper `ksystemstats` (10 MB PSS, 39 MB RSS). Umbrella Monitor grows slightly as you open more pages, to about 122 MB RSS in a separate test.
- **CPU while open:** one 25-second reading at the default 1-second interval, so treat that gap as small.

Results on other computers will differ.
</details>

## Features

- **Your own dashboard:** drag, resize, add, duplicate, recolour and rename live tiles, with undo. Line, area, bar, meter, gauge, number and per-core graphs. Seven layouts are included, and you can save, import and export your own.
- **Processes:** grouped by app, as a tree or as a flat list, with heat colours and choosable columns. End, force stop, suspend, change priority or processor affinity, view properties, run new tasks.
- **Performance:** detailed graphs for processor, graphics, memory, drives and network, from 30 seconds to 24 hours.
- **Hardware:** full details you can copy or export, without serial numbers.
- **Startup apps, services and users:** manage what starts, read service logs, see who uses what.
- **History and diagnostics:** optional local recording with CSV and JSON export.
- **Alerts:** your own limits, durations and pauses, with desktop notifications.
- **Mini monitor and tray icon** for when the main window is closed.
- **Themes:** dark, light or following the system, with accent and graph colours, text size and density.

Everything stays on your computer.

| | |
|---|---|
| ![Graphics card details](docs/screenshots/performance.png) | ![Process list](docs/screenshots/processes.png) |
| ![Customizing the dashboard](docs/screenshots/customize.png) | ![Light theme](docs/screenshots/light.png) |

<sub>The screenshots show an invented computer with sample data.</sub>

## Install

**AppImage:** download it from the [latest release](https://github.com/RichUmbrella/umbrella-monitor/releases/latest), make it executable and open it. It needs glibc 2.43 or newer (for example Fedora 45). On older systems, build from source.

**From source:** you need Rust 1.95 or newer (see [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md)).

```bash
git clone https://github.com/RichUmbrella/umbrella-monitor.git
cd umbrella-monitor
scripts/install.sh
```

This installs for your user in `~/.local`, with an entry in the application launcher. No administrator rights are needed.

`scripts/uninstall.sh` removes it. Settings and recordings stay unless you add `--purge`. `scripts/build-appimage.sh` makes the AppImage; build it on the oldest distribution you want to support.

## Permissions

The program never runs as root. Actions that need more rights ask through Polkit, one action at a time. Commands are started directly with fixed arguments, never through a shell.

## Known limits

- Linux does not let one user read another user's disk, network or graphics use per process. Those cells show `N/A`.
- Per-process network counts TCP only.
- "Keep above other windows" works on X11. Wayland does not let programs ask for it; in KDE, right-click the title bar or use a window rule.
- AMD graphics are tested. NVIDIA (through its own library) and Intel are implemented but not tested on real hardware.
- A reading the hardware does not offer is shown as unavailable, never estimated.

## Files

| What | Where |
|---|---|
| Settings and layouts | `~/.config/umbrella-monitor/config.json` |
| Recorded history | `~/.local/share/umbrella-monitor/history/` |

## Code

| Folder | Purpose |
|---|---|
| `src/sys/` | Readings: processor, graphics, memory, disks, network, sensors, processes |
| `src/os/` | Services, startup apps, users, hardware facts, process actions |
| `src/ui/` | Connects the readings to the window, tray and mini monitor |
| `src/*.rs` | Dashboard grid, settings, history, alerts, diagnostics |
| `ui/` | The interface, in Slint |
| `profiles/` | The included layouts as files, for import or as examples |

**Add a reading:** call `m.add(id, name, device, category, unit, max)` in a module in `src/sys/`, or `m.missing(...)` with the reason when it is not there. It then appears in the tile library, alerts and history by itself. **Add new hardware:** write a module with a `sample` function and call it in `src/sys/sampler.rs`. **Add a layout:** extend `PRESETS` and `preset` in `src/config.rs`.

The screenshots come from `cargo run --features demo`, which replaces all readings with an invented computer. Normal builds do not contain it.

`cargo test` runs the checks. `umbrella-monitor --dump` prints one set of readings.

License: GPL-3.0-or-later.
