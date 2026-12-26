#!/usr/bin/env python3
"""Draws the outline icon set and the logo as SVG files into ui/icons and packaging."""
import pathlib
root = pathlib.Path(__file__).resolve().parent.parent
out = root / "ui/icons"
P = {
 "overview": "M4 10.5 12 4l8 6.5V19a1 1 0 0 1-1 1h-4.5v-6h-5v6H5a1 1 0 0 1-1-1z",
 "processes": "M5.5 4.5h13a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18V6a1.5 1.5 0 0 1 1.5-1.5zM4 9h16M7.5 12.5h5M7.5 16h9",
 "performance": "M5.5 4.5h13a1.5 1.5 0 0 1 1.5 1.5v12a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18V6a1.5 1.5 0 0 1 1.5-1.5zM7 14.5l3-4 3 3 4-5",
 "hardware": "M8 7h8a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM10 10h4v4h-4zM10 7V4M14 7V4M10 20v-3M14 20v-3M7 10H4M7 14H4M20 10h-3M20 14h-3",
 "startup": "M9.5 14.5c-1-1-1-1-1-1C10 9 13 5 19.500 4.500 19 11 15 14 10.500 15.500zM9 10.500H6L4 13.500l4 .5M13.500 15v3l-3 2-.5-4M6.500 16.500c-1.500.5-2 3-2 3s2.500-.5 3-2M14.500 9.500h.01",
 "users": "M9 11.500a3.500 3.500 0 1 0 0-7 3.500 3.500 0 0 0 0 7zM3 19.500c0-3.500 2.500-5.500 6-5.500s6 2 6 5.500zM15.500 5a3.200 3.200 0 0 1 0 6.200M17.500 14.300c2.200.6 3.500 2.300 3.500 5.200h-2.500",
 "details": "M9 6h11M9 12h11M9 18h11M4.500 6h.01M4.500 12h.01M4.500 18h.01",
 "services": "M12 4l8 4-8 4-8-4zM4 12l8 4 8-4M4 16l8 4 8-4",
 "history": "M4.500 9A8 8 0 1 1 4 12.500M4 5v4.500h4.500M12 8v4.500l3 2",
 "alerts": "M6 16.500V11a6 6 0 0 1 12 0v5.500l1.500 1.500h-15zM10 20.500h4",
 "settings": "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM10.300 4h3.400l.5 2.300 1.700 1 2.300-.7 1.700 2.900-1.700 1.600v1.900l1.700 1.600-1.700 2.900-2.300-.7-1.700 1-.5 2.300h-3.400l-.5-2.300-1.700-1-2.300.7-1.700-2.900 1.700-1.600v-1.900L4.100 9.500l1.700-2.900 2.300.7 1.700-1z",
 "menu": "M4 6.500h16M4 12h16M4 17.500h16",
 "search": "M10.500 17a6.500 6.500 0 1 0 0-13 6.500 6.500 0 0 0 0 13zM15.300 15.300 20 20",
 "min": "M6 12h12", "max": "M7 6.500h10a.5.5 0 0 1 .5.5v10a.5.5 0 0 1-.5.5H7a.5.5 0 0 1-.5-.5V7a.5.5 0 0 1 .5-.5z",
 "restore": "M6.500 9h8.500v8.500H6.500zM9 9V6.500h8.500V15H15", "close": "M6.500 6.500l11 11M17.500 6.500l-11 11",
 "plus": "M12 5v14M5 12h14", "check": "M5 12.500l4.500 4.500L19 7.500", "undo": "M8 5 4.500 8.500 8 12M4.500 8.500H14a5 5 0 0 1 0 10H9",
 "redo": "M16 5l3.500 3.500L16 12M19.500 8.500H10a5 5 0 0 0 0 10h5", "dots": "M6 12h.01M12 12h.01M18 12h.01",
 "right": "M9.500 6l6 6-6 6", "down": "M6 9.500l6 6 6-6", "arrow-down": "M12 5v14M6.500 13.500 12 19l5.500-5.500", "arrow-up": "M12 19V5M6.500 10.500 12 5l5.500 5.500",
 "grip": "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01", "resize": "M19 9 9 19M19 14.500 14.500 19",
 "run": "M5.500 4.500h13A1.500 1.500 0 0 1 20 6v12a1.500 1.500 0 0 1-1.500 1.500h-13A1.500 1.500 0 0 1 4 18V6a1.500 1.500 0 0 1 1.500-1.500zM4 8.500h16M12 11v6M9 14h6",
 "end": "M12 20a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM6.500 17.500l11-11", "pin": "M9 4h6M10 4v6l-3 4h10l-3-4V4M12 14v6",
 "copy": "M9 9h10v10H9zM15 9V5H5v10h4", "export": "M12 15V4M8 8l4-4 4 4M5 14v5h14v-5", "import": "M12 4v11M8 11l4 4 4-4M5 14v5h14v-5",
 "folder": "M4 18V6h5.500l2 2.500H20V18z", "trash": "M5 7h14M9.500 7V4.500h5V7M7 7l1 12.500h8L17 7", "play": "M8 5.500l10 6.500-10 6.500z", "stop": "M7 7h10v10H7z",
 "restart": "M19.500 12a7.500 7.500 0 1 1-2.200-5.300L19.500 9M19.500 4.500V9H15", "lock": "M6.500 11h11v8.500h-11zM8.500 11V8a3.500 3.500 0 0 1 7 0v3",
 "unlock": "M6.500 11h11v8.500h-11zM8.500 11V8a3.500 3.500 0 0 1 6.800-1", "edit": "M5 19l.7-3.700L15.500 5.500l3 3L8.700 18.300z", "info": "M12 20a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM12 11v5M12 8h.01",
 "warn": "M12 4.500 21 19.500H3zM12 10v4.500M12 17h.01", "cpu": "M8 7h8a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM10 7V4M14 7V4M10 20v-3M14 20v-3M7 10H4M7 14H4M20 10h-3M20 14h-3",
 "gpu": "M4 5v14M4 7h16v9H4M9 14a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5zM15.500 14a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5zM7 16v2.500h6V16",
 "memory": "M4 8h16v8H4zM7.500 11v2M11 11v2M14.500 11v2M17 16v2M12 16v2M7 16v2", "disk": "M4 7h16v10H4zM4 13.500h16M16.500 15.300h.01", "network": "M9 4h6v5H9zM4 15h6v5H4zM14 15h6v5h-6zM12 9v3M7 15v-3h10v3",
 "board": "M4.500 4.500h15v15h-15zM8 8h5v5H8zM16 8v5M8 16h8", "display": "M4 5h16v11H4zM12 16v3.500M8.500 19.500h7", "usb": "M12 20V4M9.500 6.500 12 4l2.500 2.500M12 16l-4.500-2.500V11M12 13l4.500-2.500V8.500M7.500 11h.01M16.500 8h.01",
 "audio": "M5 9.500v5h3l4.500 4v-13L8 9.500zM15.500 9a4 4 0 0 1 0 6M18 6.500a8 8 0 0 1 0 11", "battery": "M4 8h14v8H4zM20.500 11v2M7 11v2M10 11v2", "sensor": "M10 14V6a2 2 0 0 1 4 0v8a4 4 0 1 1-4 0zM12 10v7",
 "system": "M5 5h14v10H5zM3.500 19h17", "sliders": "M4 7h9M17 7h3M15 9.200a2.200 2.200 0 1 0 0-4.400 2.200 2.200 0 0 0 0 4.400zM4 17h3M11 17h9M9 19.200a2.200 2.200 0 1 0 0-4.400 2.200 2.200 0 0 0 0 4.400z",
 "activity": "M3.500 12.500H8L10.500 5.500l4 13 2-6h4", "mini": "M4 5.500h16v13H4zM12 11.500h5.500v4H12z", "save": "M5 5h11l3 3v11H5zM8.500 5v4.500h6V5M8 19v-5.500h8V19",
 "suspended": "M9 7v10M15 7v10", "tile": "M4.500 4.500h6v6h-6zM13.500 4.500h6v6h-6zM4.500 13.500h6v6h-6zM13.500 13.500h6v6h-6z",
}
out.mkdir(parents=True, exist_ok=True)
fat = {"dots", "grip"}
for n, d in P.items():
    w = 2.6 if n in fat else 1.5
    (out / f"{n}.svg").write_text(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"><path d="{d}"/></svg>\n')

# Logo: a canopy with a heartbeat cut out of it. The cut keeps its shape down to 16 px.
CANOPY = "M32 7C16.500 7 5 18.500 5 34c0 1.500 1.800 2 2.800.900C10 32.500 12.200 31.500 14.800 31.500c3 0 5.700 1.300 7.700 3.700.700.800 1.800.800 2.500 0 1.900-2.400 4.400-3.700 7-3.700s5.100 1.300 7 3.700c.700.800 1.800.800 2.500 0 2-2.400 4.700-3.700 7.700-3.700 2.600 0 4.800 1 7 3.400 1 1.100 2.800.600 2.800-.900C59 18.500 47.500 7 32 7z"
def logo(c, cut=4.2):
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><mask id="m"><rect width="64" height="64" fill="#fff"/><path d="M2 24.500H22L27 14.500 34.500 29.500 38.500 21 40.500 24.500H62" fill="none" stroke="#000" stroke-width="{cut}" stroke-linejoin="round"/></mask></defs><path d="{CANOPY}" fill="{c}" mask="url(#m)"/><path d="M32 36v14.500c0 4 5.800 4 5.800 0" fill="none" stroke="{c}" stroke-width="4.200" stroke-linecap="round"/></svg>\n'''
(out / "logo.svg").write_text(logo("#58C7FF"))
app = logo("#58C7FF").replace('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">', '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect x="1" y="1" width="62" height="62" rx="14" fill="#1B1C20" stroke="#3A3D42"/><g transform="translate(9.600 9.600) scale(.7)">', 1).replace("</svg>", "</g></svg>")
(root / "packaging/umbrella-monitor.svg").write_text(app)
