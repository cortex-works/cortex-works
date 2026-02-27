#!/usr/bin/env python3
"""Generate minimal placeholder Tauri icons."""
import struct, zlib, os

def make_png(w, h, r=124, g=106, b=247):
    def chunk(tag, data):
        c = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", c)
    sig = b'\x89PNG\r\n\x1a\n'
    # color type 6 = RGBA (required by Tauri)
    ihdr = chunk(b'IHDR', struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
    raw = b''
    for _ in range(h):
        raw += b'\x00' + bytes([r, g, b, 255] * w)  # RGBA — fully opaque
    idat = chunk(b'IDAT', zlib.compress(raw))
    iend = chunk(b'IEND', b'')
    return sig + ihdr + idat + iend

base = os.path.join(os.path.dirname(__file__), "icons")
os.makedirs(base, exist_ok=True)

for name, sz in [("32x32.png", 32), ("128x128.png", 128), ("128x128@2x.png", 256), ("icon.png", 512)]:
    with open(os.path.join(base, name), "wb") as f:
        f.write(make_png(sz, sz))
    print(f"wrote {name}")

# Do NOT generate a stub icon.icns — Tauri on macOS dev mode embeds the raw
# bytes and passes them to NSImage, which panics on an invalid ICNS.
# We list icon.png in tauri.conf.json instead (NSImage can parse PNG fine).

# Minimal valid ICO (1-image, 16x16, 32bpp stub)
ico_header  = b'\x00\x00\x01\x00\x01\x00'
ico_entry   = b'\x10\x10\x00\x00\x01\x00\x20\x00' + struct.pack("<II", 40, 22)
bmp_header  = struct.pack("<IiiHHIIiiII", 40, 16, 32, 1, 32, 0, 0, 0, 0, 0, 0)
with open(os.path.join(base, "icon.ico"), "wb") as f:
    f.write(ico_header + ico_entry + bmp_header)
print("wrote icon.ico")
print("All icons generated.")
