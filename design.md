# Umbrella Monitor: design
2026-12-26. Describes what is built.

- **Goal:** an improved Windows 11 Task Manager for Linux: accurate, light, and arranged by the user.
- **Choice:** Rust + Slint. Native Wayland, one small program, no web engine.
- **Look:** solid dark surfaces, thin borders, one colour per kind of hardware, 7 to 10 px corners. No glass, glow or gradients. A light theme uses darker value colours so they stay readable.
- **One sampler thread** reads the system and sends a snapshot; the window asks only for the values it draws. Hidden pages cost nothing.
- **Honest readings:** a missing sensor is listed with the reason. Nothing is estimated or simulated.
- **Safety:** PID and start time are compared before every action, so a reused PID is never hit. Critical processes are protected, destructive actions ask first, and Polkit handles extra rights.
- **Dashboard:** 12-column grid; moving or resizing pushes neighbours without overlap (property-tested). Included layouts are never overwritten, only covered by a saved copy.
