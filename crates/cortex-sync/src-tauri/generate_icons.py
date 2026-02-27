"""
generate_icons.py — Create minimal placeholder PNG icons for CortexSync Desktop.

These are flat white-filled PNGs that satisfy tauri-build's icon validation
during development.  Replace with real artwork before shipping:

    cargo tauri icon path/to/app-icon-1024.png

That command regenerates all sizes under src-tauri/icons/ including .icns and
.ico.  Also copy (or redesign) icons/tray.png as a 22×22 monochrome template
image for the macOS menu-bar slot.
"""

import struct
import zlib
import os


def make_png(width: int, height: int, rgba=(255, 255, 255, 255)) -> bytes:
    """Generate a minimal flat-colour RGBA PNG."""
    raw_row = bytes(rgba) * width
    scanlines = b"".join(b"\x00" + raw_row for _ in range(height))
    compressed = zlib.compress(scanlines, 9)

    def chunk(tag: bytes, data: bytes) -> bytes:
        length = struct.pack(">I", len(data))
        crc = struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        return length + tag + data + crc

    header = b"\x89PNG\r\n\x1a\n"
    ihdr = chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
    idat = chunk(b"IDAT", compressed)
    iend = chunk(b"IEND", b"")
    return header + ihdr + idat + iend


def main():
    target_dir = os.path.join(os.path.dirname(__file__), "icons")
    os.makedirs(target_dir, exist_ok=True)

    sizes = [(16, "16x16"), (32, "32x32"), (64, "64x64"), (128, "128x128")]
    for size, name in sizes:
        path = os.path.join(target_dir, f"{name}.png")
        with open(path, "wb") as fh:
            fh.write(make_png(size, size))
        print(f"  wrote {path}")

    # High-DPI bundle variant
    path = os.path.join(target_dir, "128x128@2x.png")
    with open(path, "wb") as fh:
        fh.write(make_png(256, 256))
    print(f"  wrote {path}")

    # Default fallback loaded by generate_context!()
    path = os.path.join(target_dir, "icon.png")
    with open(path, "wb") as fh:
        fh.write(make_png(128, 128))
    print(f"  wrote {path}")

    # Tray icon — 32×32 placeholder (ideal: 22×22 monochrome for macOS)
    path = os.path.join(target_dir, "tray.png")
    with open(path, "wb") as fh:
        fh.write(make_png(32, 32))
    print(f"  wrote {path}")

    # macOS .icns  — placeholder PNG content (cargo tauri icon will overwrite)
    path = os.path.join(target_dir, "icon.icns")
    with open(path, "wb") as fh:
        fh.write(make_png(128, 128))
    print(f"  wrote {path}  (placeholder — run `cargo tauri icon` to generate real .icns)")

    # Windows .ico — placeholder PNG content (cargo tauri icon will overwrite)
    path = os.path.join(target_dir, "icon.ico")
    with open(path, "wb") as fh:
        fh.write(make_png(32, 32))
    print(f"  wrote {path}  (placeholder — run `cargo tauri icon` to generate real .ico)")


if __name__ == "__main__":
    main()
    print("\nDone.  Replace with real artwork via:  cargo tauri icon <source.png>")
