# Dependencies

## To build
- Rust 1.95 or newer with Cargo, and a C linker (`gcc`)
- Fontconfig headers: Fedora `fontconfig-devel`, Debian/Ubuntu `libfontconfig-dev`, Arch `fontconfig`

Cargo downloads the Rust libraries, with versions fixed in `Cargo.lock`:

| Library | For |
|---|---|
| slint | Window and drawing |
| zbus | systemd, logind, notifications and file dialogs |
| ksni | Tray icon |
| nvml-wrapper | NVIDIA readings; loads NVIDIA's library only if it is there |
| serde, serde_json | Settings and layouts |
| libc | Process control |

## To run
Required: a Wayland or X11 desktop, fontconfig. The Inter font is used when installed, otherwise the system font.

Optional; without them only the named part is missing:

| Program | For |
|---|---|
| Polkit with `pkexec` | Actions that need administrator rights |
| systemd | Services page and its logs |
| xdg-desktop-portal | Import and export dialogs |
| `lm_sensors` or kernel drivers | More temperatures and fans |
| `taskset`, `renice`, `kill` | Changing other users' processes |
| UDisks2 | Drive health |
