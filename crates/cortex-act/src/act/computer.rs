//! Local Computer Use — screen capture and input injection.
//!
//! Provides five synchronous tools that mirror the remote-node computer-use
//! surface, so the host agent can operate the local desktop directly.
//!
//! | Tool                          | Category | Description                               |
//! |-------------------------------|----------|-------------------------------------------|
//! | `cortex_act_take_screenshot`  | Vision   | Capture display; returns PNG + scale hint |
//! | `cortex_act_capture_sequence` | Vision   | Time-lapse storyboard JPEG                |
//! | `cortex_act_click_mouse`      | Input    | Click at logical screen coordinates       |
//! | `cortex_act_type_keyboard`    | Input    | Type raw Unicode text                     |
//! | `cortex_act_press_key`        | Input    | Send special key with modifiers           |
//!
//! Screenshot results are returned as a JSON array of MCP content items
//! (`[{"type":"image",...}, {"type":"text",...}]`) so that the MCP gateway
//! layer can forward them as proper multi-content tool responses.

use base64::prelude::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

// ── take_screenshot ───────────────────────────────────────────────────────────

/// Capture the specified monitor and return a Base64-encoded PNG plus a
/// logical-coordinates scaling hint.
///
/// Returns a JSON-array string (serialised `Vec<Value>` MCP content items).
pub fn take_screenshot(args: &Value) -> Result<String, String> {
    let monitor_index = args
        .get("monitor_index")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let monitors =
        xcap::Monitor::all().map_err(|e| format!("Monitor enumeration failed: {e}"))?;

    let monitor = monitors
        .into_iter()
        .nth(monitor_index)
        .ok_or_else(|| format!("Monitor index {monitor_index} not found"))?;

    let phys_w = monitor.width();
    let phys_h = monitor.height();
    let scale = monitor.scale_factor();
    let logic_w = ((phys_w as f32) / scale).round() as u32;
    let logic_h = ((phys_h as f32) / scale).round() as u32;

    let rgba_img = monitor
        .capture_image()
        .map_err(|e| format!("Screen capture failed: {e}"))?;

    let mut buf = Vec::new();
    image::DynamicImage::from(rgba_img)
        .write_to(
            &mut std::io::Cursor::new(&mut buf),
            image::ImageFormat::Png,
        )
        .map_err(|e| format!("PNG encoding failed: {e}"))?;

    let encoded = BASE64_STANDARD.encode(&buf);

    let scale_hint = if phys_w != logic_w || phys_h != logic_h {
        format!(
            "[SCALING REQUIRED] Monitor {monitor_index}: physical pixels = {phys_w}×{phys_h}, \
             logical points = {logic_w}×{logic_h} (scale factor ≈ {:.2}). \
             The image you see is {phys_w}×{phys_h} pixels. \
             You MUST map any coordinate you pick in the image to logical space before calling \
             cortex_act_click_mouse. Formula: logical_x = pixel_x × ({logic_w}/{phys_w}), \
             logical_y = pixel_y × ({logic_h}/{phys_h}).",
            phys_w as f32 / logic_w as f32
        )
    } else {
        format!(
            "[No scaling needed] Monitor {monitor_index}: {phys_w}×{phys_h} pixels = \
             {logic_w}×{logic_h} logical points (scale factor 1.0). \
             Coordinates in the image map 1:1 to cortex_act_click_mouse."
        )
    };

    let content = json!([
        { "type": "image", "data": encoded, "mimeType": "image/png" },
        { "type": "text",  "text": scale_hint }
    ]);
    serde_json::to_string(&content).map_err(|e| format!("JSON encode failed: {e}"))
}

// ── capture_sequence ──────────────────────────────────────────────────────────

const STORYBOARD_CELL_W: u32 = 640;
const STORYBOARD_CELL_H: u32 = 360;
const STORYBOARD_MAX_FRAMES: usize = 6;

/// Capture a time-lapse sequence and stitch the frames into a single storyboard
/// JPEG. This preserves temporal UI context in one vision token.
///
/// Returns a JSON-array string (serialised `Vec<Value>` MCP content items).
pub fn capture_sequence(args: &Value) -> Result<String, String> {
    let duration_secs = args
        .get("duration_secs")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .min(5)
        .max(1) as u32;

    let interval_ms = args
        .get("interval_ms")
        .and_then(Value::as_u64)
        .unwrap_or(1000)
        .max(200) as u32;

    let monitor_index = args
        .get("monitor_index")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let total_duration_ms = (duration_secs * 1000) as u64;
    let interval_u64 = interval_ms as u64;
    let requested_frame_count = (total_duration_ms / interval_u64 + 1) as usize;
    let storyboard_frames = requested_frame_count.min(STORYBOARD_MAX_FRAMES).max(1);

    let schedule_ms: Vec<u64> = if storyboard_frames == 1 {
        vec![0]
    } else {
        (0..storyboard_frames)
            .map(|idx| (idx as u64 * total_duration_ms) / (storyboard_frames as u64 - 1))
            .collect()
    };

    let mut frames: Vec<(image::RgbaImage, f32)> = Vec::with_capacity(schedule_ms.len());
    let start = Instant::now();

    for (frame_idx, offset_ms) in schedule_ms.iter().copied().enumerate() {
        if frame_idx > 0 {
            let elapsed = start.elapsed().as_millis() as u64;
            if elapsed < offset_ms {
                std::thread::sleep(Duration::from_millis(offset_ms - elapsed));
            }
        }

        let frame = (|| -> Result<image::RgbaImage, String> {
            let monitors = xcap::Monitor::all()
                .map_err(|e| format!("Monitor enumeration: {e}"))?;
            let monitor = monitors
                .into_iter()
                .nth(monitor_index)
                .ok_or_else(|| format!("Monitor {monitor_index} not found"))?;

            let rgba = monitor
                .capture_image()
                .map_err(|e| format!("Screen capture: {e}"))?;

            let dyn_img = image::DynamicImage::from(rgba);
            Ok(dyn_img
                .thumbnail(STORYBOARD_CELL_W, STORYBOARD_CELL_H)
                .to_rgba8())
        })();

        match frame {
            Ok(f) => frames.push((f, start.elapsed().as_secs_f32())),
            Err(e) => {
                tracing::warn!(frame = frame_idx, error = %e, "frame capture failed; skipping");
            }
        }
    }

    if frames.is_empty() {
        return Err(format!(
            "capture_sequence: all {requested_frame_count} frame captures failed"
        ));
    }

    let captured = frames.len();
    let (cols, rows) = match captured {
        1 => (1_u32, 1_u32),
        2 => (2, 1),
        3 | 4 => (2, 2),
        _ => (3, ((captured as u32) + 2) / 3),
    };

    let width = cols * STORYBOARD_CELL_W;
    let height = rows * STORYBOARD_CELL_H;
    let mut canvas =
        image::RgbaImage::from_pixel(width, height, image::Rgba([20, 20, 20, 255]));

    for (index, (frame, _)) in frames.into_iter().enumerate() {
        let col = (index as u32) % cols;
        let row = (index as u32) / cols;
        let x =
            col * STORYBOARD_CELL_W + (STORYBOARD_CELL_W.saturating_sub(frame.width())) / 2;
        let y =
            row * STORYBOARD_CELL_H + (STORYBOARD_CELL_H.saturating_sub(frame.height())) / 2;
        image::imageops::overlay(&mut canvas, &frame, i64::from(x), i64::from(y));
    }

    let mut buf = Vec::new();
    let rgb = image::DynamicImage::ImageRgba8(canvas).to_rgb8();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80);
    encoder
        .encode_image(&image::DynamicImage::ImageRgb8(rgb))
        .map_err(|e| format!("Storyboard JPEG encode: {e}"))?;

    let elapsed = start.elapsed();
    let encoded = BASE64_STANDARD.encode(&buf);
    let summary = format!(
        "Captured {captured}/{requested_frame_count} timeline samples over {:.1}s \
         (requested interval {interval_ms} ms, monitor {monitor_index}). \
         Returned one storyboard JPEG in a {cols}×{rows} grid with cells scaled to ≤{}×{} px. \
         This single composite image preserves temporal UI state changes with one vision payload.",
        elapsed.as_secs_f32(),
        STORYBOARD_CELL_W,
        STORYBOARD_CELL_H
    );

    let content = json!([
        { "type": "image", "data": encoded, "mimeType": "image/jpeg" },
        { "type": "text",  "text": summary }
    ]);
    serde_json::to_string(&content).map_err(|e| format!("JSON encode failed: {e}"))
}

// ── type_keyboard ─────────────────────────────────────────────────────────────

/// Type a Unicode text string using the OS keyboard input system.
pub fn type_keyboard(args: &Value) -> Result<String, String> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required parameter: text".to_string())?
        .to_owned();

    let press_enter = args
        .get("press_enter")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|e| format!("Enigo init: {e:?}"))?;

    enigo
        .text(&text)
        .map_err(|e| format!("Keyboard type error: {e:?}"))?;

    if press_enter {
        enigo
            .key(Key::Return, Direction::Click)
            .map_err(|e| format!("Return key error: {e:?}"))?;
    }

    Ok("Text input sent successfully.".to_string())
}

// ── press_key ─────────────────────────────────────────────────────────────────

/// Send a special key with optional modifier keys (e.g. Ctrl+C, Cmd+S, arrow keys).
pub fn press_key(args: &Value) -> Result<String, String> {
    let key_str = args
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| "Missing required parameter: key".to_string())?
        .to_owned();

    let modifiers: Vec<String> = args
        .get("modifiers")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let key_label = key_str.clone();
    let mod_label = modifiers.join("+");

    use enigo::{Direction, Enigo, Keyboard, Settings};
    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|e| format!("Enigo init: {e:?}"))?;

    for modifier in &modifiers {
        let mk = parse_key(modifier)?;
        enigo
            .key(mk, Direction::Press)
            .map_err(|e| format!("Modifier press error: {e:?}"))?;
    }

    let target = parse_key(&key_str)?;
    enigo
        .key(target, Direction::Click)
        .map_err(|e| format!("Key click error: {e:?}"))?;

    for modifier in modifiers.iter().rev() {
        let mk = parse_key(modifier)?;
        enigo
            .key(mk, Direction::Release)
            .map_err(|e| format!("Modifier release error: {e:?}"))?;
    }

    let desc = if mod_label.is_empty() {
        format!("Pressed key: {key_label}")
    } else {
        format!("Pressed key combo: {mod_label}+{key_label}")
    };
    Ok(desc)
}

// ── click_mouse ───────────────────────────────────────────────────────────────

/// Move the cursor to logical screen coordinates and perform a mouse click.
pub fn click_mouse(args: &Value) -> Result<String, String> {
    let x = args
        .get("x")
        .and_then(Value::as_i64)
        .ok_or_else(|| "Missing required parameter: x".to_string())? as i32;

    let y = args
        .get("y")
        .and_then(Value::as_i64)
        .ok_or_else(|| "Missing required parameter: y".to_string())? as i32;

    let button_str = args
        .get("button")
        .and_then(Value::as_str)
        .unwrap_or("left")
        .to_owned();

    let label = button_str.clone();

    use enigo::{Button, Coordinate, Direction, Enigo, Mouse, Settings};
    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|e| format!("Enigo init: {e:?}"))?;

    let button = match button_str.as_str() {
        "right" => Button::Right,
        "middle" => Button::Middle,
        _ => Button::Left,
    };

    enigo
        .move_mouse(x, y, Coordinate::Abs)
        .map_err(|e| format!("Mouse move error: {e:?}"))?;

    enigo
        .button(button, Direction::Click)
        .map_err(|e| format!("Mouse click error: {e:?}"))?;

    Ok(format!("Clicked {label} button at logical ({x}, {y})."))
}

// ── os_list_windows ─────────────────────────────────────────────────────────

/// Return a JSON array of all open desktop windows with their geometry and IDs.
pub fn list_windows(_args: &Value) -> Result<String, String> {
    let windows =
        xcap::Window::all().map_err(|e| format!("Window enumeration failed: {e}"))?;

    let items: Vec<Value> = windows
        .into_iter()
        .enumerate()
        .map(|(idx, w)| {
            json!({
                "window_id":  idx,
                "title":      w.title(),
                "app_name":   w.app_name(),
                "x":          w.x(),
                "y":          w.y(),
                "width":      w.width(),
                "height":     w.height(),
                "is_minimized": w.is_minimized(),
            })
        })
        .collect();

    serde_json::to_string_pretty(&items).map_err(|e| format!("JSON encode failed: {e}"))
}

// ── os_take_screenshot ────────────────────────────────────────────────────────

/// Capture a monitor or specific window, downscale to 720p, encode as JPEG,
/// and return an MCP multi-content item array (image + text summary).
pub fn os_take_screenshot(args: &Value) -> Result<String, String> {
    let monitor_index = args
        .get("monitor_index")
        .and_then(Value::as_u64)
        .map(|v| v as usize);

    let window_id = args
        .get("window_id")
        .and_then(Value::as_u64)
        .map(|v| v as usize);

    let (rgba_img, label): (image::RgbaImage, String) = if let Some(wid) = window_id {
        // Window capture.
        let windows =
            xcap::Window::all().map_err(|e| format!("Window enumeration failed: {e}"))?;
        let window = windows
            .into_iter()
            .nth(wid)
            .ok_or_else(|| format!("Window ID {wid} not found"))?;
        let title = window.title().to_string();
        let img = window
            .capture_image()
            .map_err(|e| format!("Window capture failed: {e}"))?;
        (img, format!("window:{wid} '{title}'"))
    } else {
        // Monitor capture.
        let mon_idx = monitor_index.unwrap_or(0);
        let monitors =
            xcap::Monitor::all().map_err(|e| format!("Monitor enumeration failed: {e}"))?;
        let monitor = monitors
            .into_iter()
            .nth(mon_idx)
            .ok_or_else(|| format!("Monitor index {mon_idx} not found"))?;
        let img = monitor
            .capture_image()
            .map_err(|e| format!("Screen capture failed: {e}"))?;
        (img, format!("monitor:{mon_idx}"))
    };

    // Downscale to at most 1280×720 to save LLM vision tokens.
    let dyn_img = image::DynamicImage::from(rgba_img);
    let thumb = dyn_img.thumbnail(1280, 720);
    let (out_w, out_h) = (thumb.width(), thumb.height());

    let mut buf = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 85);
    encoder
        .encode_image(&thumb)
        .map_err(|e| format!("JPEG encoding failed: {e}"))?;

    let encoded = BASE64_STANDARD.encode(&buf);
    let summary = format!(
        "Screenshot of {label}: {out_w}×{out_h} px (JPEG, ≤720p). \
         Use window_id or monitor_index to target a specific surface."
    );

    let content = json!([
        {{ "type": "image", "data": encoded, "mimeType": "image/jpeg" }},
        {{ "type": "text",  "text": summary }}
    ]);
    serde_json::to_string(&content).map_err(|e| format!("JSON encode failed: {e}"))
}

// ── os_mouse_macro ────────────────────────────────────────────────────────────

/// Execute a sequence of mouse/keyboard actions in one call.
///
/// Each action object has a required `"type"` field:
///
/// | type     | extra fields                            |
/// |----------|-----------------------------------------|
/// | `move`   | `x: i32`, `y: i32`                      |
/// | `click`  | `x: i32`, `y: i32`, `button?: str`      |
/// | `scroll` | `x: i32`, `y: i32`, `dx?: i64`, `dy?: i64` |
/// | `type`   | `text: str`                             |
/// | `press`  | `key: str`, `modifiers?: [str]`         |
/// | `delay`  | `ms: u64`                               |
pub fn mouse_macro(args: &Value) -> Result<String, String> {
    use enigo::{Button, Coordinate, Direction, Enigo, Keyboard, Mouse, Settings};

    let actions = args
        .get("actions")
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing required parameter: actions (array)".to_string())?;

    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|e| format!("Enigo init: {e:?}"))?;

    let mut log: Vec<String> = Vec::with_capacity(actions.len());

    for (i, act) in actions.iter().enumerate() {
        let kind = act
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("");

        match kind {
            "move" => {
                let x = act.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
                let y = act.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
                enigo
                    .move_mouse(x, y, Coordinate::Abs)
                    .map_err(|e| format!("step {i} move: {e:?}"))?;
                log.push(format!("move ({x},{y})"));
            }
            "click" => {
                let x = act.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
                let y = act.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
                let btn = match act.get("button").and_then(Value::as_str).unwrap_or("left") {
                    "right"  => Button::Right,
                    "middle" => Button::Middle,
                    _        => Button::Left,
                };
                enigo
                    .move_mouse(x, y, Coordinate::Abs)
                    .map_err(|e| format!("step {i} click-move: {e:?}"))?;
                enigo
                    .button(btn, Direction::Click)
                    .map_err(|e| format!("step {i} click: {e:?}"))?;
                log.push(format!("click ({x},{y})"));
            }
            "scroll" => {
                let x  = act.get("x") .and_then(Value::as_i64).unwrap_or(0) as i32;
                let y  = act.get("y") .and_then(Value::as_i64).unwrap_or(0) as i32;
                let dx = act.get("dx").and_then(Value::as_i64).unwrap_or(0) as i32;
                let dy = act.get("dy").and_then(Value::as_i64).unwrap_or(-3) as i32;
                enigo
                    .move_mouse(x, y, Coordinate::Abs)
                    .map_err(|e| format!("step {i} scroll-move: {e:?}"))?;
                enigo
                    .scroll(dy, enigo::Axis::Vertical)
                    .map_err(|e| format!("step {i} scroll-y: {e:?}"))?;
                if dx != 0 {
                    enigo
                        .scroll(dx, enigo::Axis::Horizontal)
                        .map_err(|e| format!("step {i} scroll-x: {e:?}"))?;
                }
                log.push(format!("scroll ({x},{y}) dx={dx} dy={dy}"));
            }
            "type" => {
                let text = act
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("step {i} type: missing 'text'"))?;
                enigo
                    .text(text)
                    .map_err(|e| format!("step {i} type: {e:?}"))?;
                log.push(format!("type {:?}", text.chars().take(20).collect::<String>()));
            }
            "press" => {
                let key_str = act
                    .get("key")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("step {i} press: missing 'key'"))?;
                let modifiers: Vec<&str> = act
                    .get("modifiers")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();

                for m in &modifiers {
                    enigo
                        .key(parse_key(m)?, Direction::Press)
                        .map_err(|e| format!("step {i} mod-press: {e:?}"))?;
                }
                enigo
                    .key(parse_key(key_str)?, Direction::Click)
                    .map_err(|e| format!("step {i} key-click: {e:?}"))?;
                for m in modifiers.iter().rev() {
                    enigo
                        .key(parse_key(m)?, Direction::Release)
                        .map_err(|e| format!("step {i} mod-release: {e:?}"))?;
                }
                log.push(format!("press {key_str}"));
            }
            "delay" => {
                let ms = act.get("ms").and_then(Value::as_u64).unwrap_or(100);
                std::thread::sleep(std::time::Duration::from_millis(ms));
                log.push(format!("delay {ms}ms"));
            }
            other => {
                return Err(format!(
                    "step {i}: unknown action type '{}'. Valid: move, click, scroll, type, press, delay",
                    other
                ));
            }
        }
    }

    Ok(format!("Macro executed {} steps: {}", log.len(), log.join(" → ")))
}

// ── parse_key (shared helper) ────────────────────────────────────────────────

fn parse_key(name: &str) -> Result<enigo::Key, String> {
    use enigo::Key;
    let k = match name {
        // Modifiers
        "Control" | "Ctrl" => Key::Control,
        "Shift" => Key::Shift,
        "Alt" | "Option" => Key::Alt,
        "Meta" | "Cmd" | "Super" | "Win" => Key::Meta,
        // Navigation
        "Return" | "Enter" => Key::Return,
        "Backspace" => Key::Backspace,
        "Tab" => Key::Tab,
        "Escape" | "Esc" => Key::Escape,
        "Space" => Key::Space,
        "Delete" | "Del" => Key::Delete,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "UpArrow" | "Up" => Key::UpArrow,
        "DownArrow" | "Down" => Key::DownArrow,
        "LeftArrow" | "Left" => Key::LeftArrow,
        "RightArrow" | "Right" => Key::RightArrow,
        // Function keys
        "F1" => Key::F1,
        "F2" => Key::F2,
        "F3" => Key::F3,
        "F4" => Key::F4,
        "F5" => Key::F5,
        "F6" => Key::F6,
        "F7" => Key::F7,
        "F8" => Key::F8,
        "F9" => Key::F9,
        "F10" => Key::F10,
        "F11" => Key::F11,
        "F12" => Key::F12,
        // Single character — delegate to Unicode key
        s if s.chars().count() == 1 => Key::Unicode(s.chars().next().unwrap()),
        other => {
            return Err(format!(
                "Unknown key name: '{other}'. Check the tool schema for valid values."
            ))
        }
    };
    Ok(k)
}
