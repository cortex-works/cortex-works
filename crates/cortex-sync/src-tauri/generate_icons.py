#!/usr/bin/env python3
"""
generate_icons.py — Generate CortexSync icons (pure Python, zero dependencies).

Design (master):
  • Deep-navy background circle  (#1a1a2e → #0d0d1a radial gradient)
  • Sync-ring: two 180° arcs — purple (#8B5CF6) top half, blue (#3B82F6) bottom
  • Soft glow halo around the ring
  • Clean white centre disc
  • Template tray icon: white arc/'C' shape on transparent bg (22 × 22)

After running this script, regenerate the full .icns / .ico set with:

    cd src-tauri
    cargo tauri icon icons/icon.png
"""

import array
import math
import os
import struct
import zlib


# ─────────────────────────────────────────────────────────────────────────────
# Minimal PNG encoder (no external deps)
# ─────────────────────────────────────────────────────────────────────────────

def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    return struct.pack(">I", len(data)) + tag + data + crc


def rgba_to_png(pixels_rgba: bytes, width: int, height: int) -> bytes:
    """Encode raw RGBA bytes (row-major) into a valid PNG bytestring."""
    row_bytes = width * 4
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # filter type = None
        raw.extend(pixels_rgba[y * row_bytes : (y + 1) * row_bytes])
    compressed = zlib.compress(bytes(raw), 9)
    ihdr_data = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr_data)
        + _png_chunk(b"IDAT", compressed)
        + _png_chunk(b"IEND", b"")
    )


# ─────────────────────────────────────────────────────────────────────────────
# Maths helpers
# ─────────────────────────────────────────────────────────────────────────────

def smoothstep(lo: float, hi: float, x: float) -> float:
    if hi == lo:
        return 1.0 if x >= hi else 0.0
    t = max(0.0, min(1.0, (x - lo) / (hi - lo)))
    return t * t * (3.0 - 2.0 * t)


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def clamp8(v: float) -> int:
    return max(0, min(255, int(v + 0.5)))


def alpha_over(dst_r, dst_g, dst_b, dst_a, src_r, src_g, src_b, src_a):
    """Porter-Duff 'source over' compositing — values 0-255."""
    sa = src_a / 255.0
    da = dst_a / 255.0
    out_a = sa + da * (1.0 - sa)
    if out_a < 1e-6:
        return 0, 0, 0, 0
    inv = 1.0 / out_a
    r = (src_r * sa + dst_r * da * (1.0 - sa)) * inv
    g = (src_g * sa + dst_g * da * (1.0 - sa)) * inv
    b = (src_b * sa + dst_b * da * (1.0 - sa)) * inv
    return clamp8(r), clamp8(g), clamp8(b), clamp8(out_a * 255)


# ─────────────────────────────────────────────────────────────────────────────
# Master icon renderer
# ─────────────────────────────────────────────────────────────────────────────

def render_cortex_icon(size: int = 512) -> bytes:
    """
    Render the CortexSync app icon into raw RGBA bytes (size × size × 4).

    Layers (back to front):
        1. Deep-navy radial-gradient disc
        2. Dual-hue sync ring + soft glow halo
        3. White centre disc
    """
    cx = size / 2.0
    cy = size / 2.0
    S = float(size)

    bg_r       = S * 0.490
    ring_outer = S * 0.445
    ring_inner = S * 0.330
    glow_outer = S * 0.468
    glow_inner = S * 0.305
    disc_r     = S * 0.115

    BG_CTR = (26,  26,  46)
    BG_EDG = (11,  11,  22)
    PURPLE = (139, 92, 246)
    BLUE   = ( 59, 130, 246)
    WHITE  = (255, 255, 255)

    buf = array.array("B", b"\x00" * (size * size * 4))

    for yi in range(size):
        for xi in range(size):
            dx = xi - cx
            dy = yi - cy
            dist = math.hypot(dx, dy)
            angle = math.degrees(math.atan2(dy, dx)) % 360

            r, g, b, a = 0, 0, 0, 0

            # ── background disc ───────────────────────────────────────────────
            bg_a = smoothstep(bg_r + 1.5, bg_r - 1.5, dist)
            if bg_a > 0:
                t = min(1.0, dist / bg_r)
                br = lerp(BG_CTR[0], BG_EDG[0], t)
                bg = lerp(BG_CTR[1], BG_EDG[1], t)
                bb = lerp(BG_CTR[2], BG_EDG[2], t)
                r, g, b, a = alpha_over(r, g, b, a,
                                        clamp8(br), clamp8(bg), clamp8(bb),
                                        clamp8(bg_a * 255))

            # ── sync ring + glow ──────────────────────────────────────────────
            gap = 14.0  # degrees of colour cross-fade at seam
            if angle < gap:
                th = angle / gap
                rc = lerp(BLUE[0], PURPLE[0], th)  # blue→purple at 0°
                gc = lerp(BLUE[1], PURPLE[1], th)
                bc = lerp(BLUE[2], PURPLE[2], th)
            elif angle < 180:
                rc, gc, bc = PURPLE
            elif angle < 180 + gap:
                th = (angle - 180) / gap
                rc = lerp(PURPLE[0], BLUE[0], th)
                gc = lerp(PURPLE[1], BLUE[1], th)
                bc = lerp(PURPLE[2], BLUE[2], th)
            else:
                rc, gc, bc = BLUE

            ring = (
                smoothstep(ring_outer + 2, ring_outer - 2, dist)
                * smoothstep(ring_inner - 2, ring_inner + 2, dist)
            )
            glow = (
                smoothstep(glow_outer + 2, glow_outer - 2, dist)
                * smoothstep(glow_inner - 2, glow_inner + 2, dist)
            ) * 0.32

            combined = min(1.0, ring + glow)
            if combined > 0:
                r, g, b, a = alpha_over(r, g, b, a,
                                        clamp8(rc), clamp8(gc), clamp8(bc),
                                        clamp8(combined * 255))

            # ── white centre disc ─────────────────────────────────────────────
            disc = smoothstep(disc_r + 1.5, disc_r - 1.5, dist)
            if disc > 0:
                r, g, b, a = alpha_over(r, g, b, a,
                                        255, 255, 255,
                                        clamp8(disc * 255))

            idx = (yi * size + xi) * 4
            buf[idx]     = r
            buf[idx + 1] = g
            buf[idx + 2] = b
            buf[idx + 3] = a

    return bytes(buf)


# ─────────────────────────────────────────────────────────────────────────────
# Tray template icon — white arc ('C' shape) on transparent bg
# ─────────────────────────────────────────────────────────────────────────────

def render_tray_icon(size: int = 22) -> bytes:
    """
    White arc opening to the right on a transparent background.
    Used as a macOS menu-bar template image (icon_as_template = true).
    """
    cx_ = size / 2.0
    cy_ = size / 2.0
    s   = float(size)

    outer_r  = s * 0.44
    inner_r  = s * 0.26
    gap_half = 36.0  # degrees — gap centred at 0° (right side)

    buf = array.array("B", b"\x00" * (size * size * 4))

    for yi in range(size):
        for xi in range(size):
            dx   = xi - cx_
            dy   = yi - cy_
            dist = math.hypot(dx, dy)
            ang  = math.degrees(math.atan2(dy, dx)) % 360

            ring = (
                smoothstep(outer_r + 1.0, outer_r - 1.0, dist)
                * smoothstep(inner_r - 1.0, inner_r + 1.0, dist)
            )
            if ring < 0.01:
                continue

            # Fade out near gap edges
            if ang < gap_half:
                ring *= 1.0 - smoothstep(gap_half - 8.0, gap_half, ang)
            elif ang > 360 - gap_half:
                ring *= 1.0 - smoothstep(360 - gap_half, 360 - gap_half + 8.0, ang)

            if ring < 0.01:
                continue

            idx = (yi * size + xi) * 4
            buf[idx]     = 255
            buf[idx + 1] = 255
            buf[idx + 2] = 255
            buf[idx + 3] = clamp8(ring * 255)

    return bytes(buf)


# ─────────────────────────────────────────────────────────────────────────────
# Box-filter downscaler
# ─────────────────────────────────────────────────────────────────────────────

def downscale(src: bytes, src_sz: int, dst_sz: int) -> bytes:
    scale = src_sz / dst_sz
    dst = array.array("B", b"\x00" * (dst_sz * dst_sz * 4))
    for dy in range(dst_sz):
        for dx in range(dst_sz):
            sx0 = int(dx * scale)
            sy0 = int(dy * scale)
            sx1 = int((dx + 1) * scale)
            sy1 = int((dy + 1) * scale)
            sr = sg = sb = sa = 0
            n  = 0
            for isy in range(sy0, min(src_sz, sy1 + 1)):
                for isx in range(sx0, min(src_sz, sx1 + 1)):
                    i = (isy * src_sz + isx) * 4
                    sr += src[i]; sg += src[i+1]; sb += src[i+2]; sa += src[i+3]
                    n  += 1
            if n:
                i = (dy * dst_sz + dx) * 4
                dst[i]   = sr // n
                dst[i+1] = sg // n
                dst[i+2] = sb // n
                dst[i+3] = sa // n
    return bytes(dst)


# ─────────────────────────────────────────────────────────────────────────────
# Entry point
# ─────────────────────────────────────────────────────────────────────────────

def main():
    target_dir = os.path.join(os.path.dirname(os.path.abspath(__file__)), "icons")
    os.makedirs(target_dir, exist_ok=True)

    # Render master
    master_size = 512
    print(f"Rendering master icon ({master_size}×{master_size})… (~10 s)")
    master_buf = render_cortex_icon(master_size)
    master_png = rgba_to_png(master_buf, master_size, master_size)

    icon_path = os.path.join(target_dir, "icon.png")
    with open(icon_path, "wb") as fh:
        fh.write(master_png)
    print(f"  wrote {icon_path}  [{master_size}×{master_size}]")

    # Downscaled bundle sizes
    for px, fname in [
        (32,  "32x32.png"),
        (64,  "64x64.png"),
        (128, "128x128.png"),
        (256, "128x128@2x.png"),
    ]:
        buf = downscale(master_buf, master_size, px)
        path = os.path.join(target_dir, fname)
        with open(path, "wb") as fh:
            fh.write(rgba_to_png(buf, px, px))
        print(f"  wrote {path}")

    # Placeholder .icns / .ico so Tauri compiles during development
    for fname in ("icon.icns", "icon.ico"):
        path = os.path.join(target_dir, fname)
        if not os.path.exists(path):
            with open(path, "wb") as fh:
                fh.write(master_png)
            print(f"  wrote {path}  (placeholder — run `cargo tauri icon` to fix)")

    # Tray template icon
    print("Rendering tray icon (22×22)…")
    tray_buf = render_tray_icon(22)
    tray_path = os.path.join(target_dir, "tray.png")
    with open(tray_path, "wb") as fh:
        fh.write(rgba_to_png(tray_buf, 22, 22))
    print(f"  wrote {tray_path}")

    print("\n✅  Icons generated.")
    print("\nFor production-quality .icns / .ico bundles, run:")
    print("    cargo tauri icon icons/icon.png")


if __name__ == "__main__":
    main()
