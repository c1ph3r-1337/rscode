#!/usr/bin/env python3
"""Record a full-workspace-1 demo GIF of rscode for README.md.

- Starts with `multi_tab = false` and `status_bar_visible = false`.
- Launches rscode cleanly on workspace 1 (first showing the start screen, then
  opening an isolated /tmp/rscode_demo_proj with auto_save disabled).
- Captures the entire workspace 1 monitor (floating rscode + wallpaper + bar).
- Restores ~/.config/rscode-custom/config.json and original workspace on exit.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
OUT_GIF = REPO_ROOT / "assets" / "rscode-demo.gif"
WORK_DIR = Path("/tmp/rscode_ws1_demo_frames")
DEMO_DIR = Path("/tmp/rscode_demo_proj")
CONFIG_PATH = Path.home() / ".config" / "rscode-custom" / "config.json"
RSCode_BIN = Path.home() / ".local" / "bin" / "rscode"
TARGET_WS = 1


def run(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, check=False, capture_output=True, text=True)


def active_window() -> dict:
    r = run(["hyprctl", "activewindow", "-j"])
    try:
        return json.loads(r.stdout)
    except Exception:
        return {}


def workspace_monitor_geom(ws_id: int) -> str:
    """Return logical `x,y wxh` geometry of the monitor hosting workspace `ws_id`."""
    r = run(["hyprctl", "monitors", "-j"])
    monitors = json.loads(r.stdout)
    chosen = next(
        (m for m in monitors if m.get("activeWorkspace", {}).get("id") == ws_id),
        monitors[0],
    )
    x = int(chosen["x"])
    y = int(chosen["y"])
    scale = float(chosen.get("scale", 1.0))
    w = int(round(chosen["width"] / scale))
    h = int(round(chosen["height"] / scale))
    return f"{x},{y} {w}x{h}"


def focus_ws(ws_id: int) -> None:
    run(["hyprctl", "eval", f"hl.dispatch(hl.dsp.focus({{ workspace = {ws_id} }}))"])
    time.sleep(0.4)


def release_mods() -> None:
    run(["wtype", "-m", "ctrl", "-m", "shift", "-m", "alt", "-m", "logo"])
    time.sleep(0.08)


def close_proc(proc: subprocess.Popen | None) -> None:
    if proc is not None and proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()


def wait_for_rscode(pid: int, timeout_s: float = 8.0) -> None:
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        w = active_window()
        if w.get("class") == "rscode" and w.get("pid") == pid:
            return
        time.sleep(0.2)
    raise RuntimeError(f"Timed out waiting for rscode pid={pid} to focus on workspace {TARGET_WS}")


def assert_focused(pid: int) -> None:
    w = active_window()
    if w.get("class") != "rscode" or w.get("pid") != pid:
        raise RuntimeError(
            f"Focus moved away from demo rscode (pid={pid}); got class={w.get('class')} pid={w.get('pid')}"
        )


def ctrl_key(key_name: str, pid: int) -> None:
    assert_focused(pid)
    run(["wtype", "-M", "ctrl", key_name, "-m", "ctrl"])
    time.sleep(0.45)
    release_mods()


def press(key_name: str, pid: int) -> None:
    assert_focused(pid)
    run(["wtype", "-k", key_name])
    time.sleep(0.22)


def type_text(text: str, pid: int) -> None:
    assert_focused(pid)
    run(["wtype", "-d", "22", text])
    time.sleep(0.30)


def palette_cmd(query: str, pid: int) -> None:
    """Use Quick Open (`Ctrl+P`) + `>` to avoid global Ctrl+Shift compositor binds."""
    ctrl_key("p", pid)
    type_text(f">{query}", pid)
    time.sleep(0.25)
    press("Return", pid)
    time.sleep(0.6)


def quick_open(query: str, pid: int) -> None:
    ctrl_key("p", pid)
    type_text(query, pid)
    time.sleep(0.3)


def setup_demo_project() -> None:
    if DEMO_DIR.exists():
        shutil.rmtree(DEMO_DIR)
    (DEMO_DIR / "src").mkdir(parents=True)
    (DEMO_DIR / "Cargo.toml").write_text(
        """[package]
name = "rscode-demo"
version = "0.1.0"
edition = "2024"

[dependencies]
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
"""
    )
    (DEMO_DIR / "src" / "main.rs").write_text(
        """use std::fmt;

struct Player {
    name: String,
    score: u32,
}

impl fmt::Display for Player {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.name, self.score)
    }
}

fn main() {
    let mut player = Player {
        name: String::from("Ferris"),
        score: 42,
    };
    player.score += 58;
    println!("Welcome, {player}! Ready to code in Rust.");
}
"""
    )
    (DEMO_DIR / "src" / "lib.rs").write_text(
        """pub fn clamp_score(score: u32, max: u32) -> u32 {
    if score > max {
        max
    } else {
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_above_max() {
        assert_eq!(clamp_score(150, 100), 100);
    }
}
"""
    )


def encode_gif(frames: list[tuple[Path, float]], out_gif: Path) -> None:
    manifest = WORK_DIR / "frames.txt"
    with manifest.open("w") as f:
        for p, d in frames:
            f.write(f"file '{p}'\n")
            f.write(f"duration {d}\n")
        f.write(f"file '{frames[-1][0]}'\n")

    palette = WORK_DIR / "palette.png"
    vf = "fps=4,scale=1080:-1:flags=lanczos"
    r1 = run(
        [
            "ffmpeg", "-y", "-f", "concat", "-safe", "0", "-i", str(manifest),
            "-vf", f"{vf},palettegen=max_colors=128:stats_mode=diff",
            str(palette),
        ]
    )
    if r1.returncode != 0:
        raise RuntimeError(f"ffmpeg palettegen failed:\n{r1.stderr}")

    r2 = run(
        [
            "ffmpeg", "-y", "-f", "concat", "-safe", "0", "-i", str(manifest),
            "-i", str(palette),
            "-lavfi", f"{vf} [x]; [x][1:v] paletteuse=dither=bayer:bayer_scale=3",
            "-loop", "0",
            str(out_gif),
        ]
    )
    if r2.returncode != 0:
        raise RuntimeError(f"ffmpeg paletteuse failed:\n{r2.stderr}")


def main() -> int:
    if not RSCode_BIN.is_file():
        print(f"ERROR: rscode binary not found at {RSCode_BIN}", file=sys.stderr)
        return 1
    for tool in ("hyprctl", "grim", "wtype", "ffmpeg"):
        if shutil.which(tool) is None:
            print(f"ERROR: required tool not found: {tool}", file=sys.stderr)
            return 1

    if WORK_DIR.exists():
        shutil.rmtree(WORK_DIR)
    WORK_DIR.mkdir(parents=True)
    setup_demo_project()

    orig_config_bytes = CONFIG_PATH.read_bytes() if CONFIG_PATH.exists() else None
    orig_ws = active_window().get("workspace", {}).get("id", 3)
    proc: subprocess.Popen | None = None
    frames: list[tuple[Path, float]] = []

    def snap(name: str, hold_s: float, pid: int, wait_s: float = 0.5) -> None:
        time.sleep(wait_s)
        assert_focused(pid)
        geom = workspace_monitor_geom(TARGET_WS)
        out = WORK_DIR / f"{len(frames):02d}_{name}.png"
        r = run(["grim", "-g", geom, str(out)])
        if r.returncode != 0 or not out.exists():
            raise RuntimeError(f"grim failed: {r.stderr}")
        frames.append((out, hold_s))
        print(f"[SNAP] {out.name} ({geom}) hold={hold_s:.1f}s", flush=True)

    try:
        # Start with BOTH multiple tabs and status bar OFF (and auto_save OFF for safety).
        cfg = json.loads(orig_config_bytes.decode()) if orig_config_bytes else {}
        cfg["multi_tab"] = False
        cfg["status_bar_visible"] = False
        cfg["auto_save"] = False
        cfg["theme"] = "Material Ocean Green"
        CONFIG_PATH.parent.mkdir(parents=True, exist_ok=True)
        CONFIG_PATH.write_text(json.dumps(cfg, indent=2))

        focus_ws(TARGET_WS)
        ws_geom = workspace_monitor_geom(TARGET_WS)
        print(f"Recording full workspace {TARGET_WS} ({ws_geom})...", flush=True)

        # 1. Open rscode fresh on workspace 1 (Start Screen / Greeter)
        proc = subprocess.Popen(
            [str(RSCode_BIN)],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        wait_for_rscode(proc.pid)
        snap("greeter_ws1", 1.8, proc.pid, wait_s=0.9)
        close_proc(proc)
        time.sleep(0.35)

        # 2. Open rscode directly on demo project (`multi_tab=false`, `status_bar=false`)
        proc = subprocess.Popen(
            [str(RSCode_BIN), str(DEMO_DIR / "src" / "main.rs")],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        wait_for_rscode(proc.pid)
        pid = proc.pid
        snap("rust_minimal", 2.0, pid, wait_s=1.4)

        # 3. Quick Open -> open lib.rs
        quick_open("", pid)
        snap("quick_open", 1.3, pid, wait_s=0.4)
        type_text("lib.rs", pid)
        press("Return", pid)
        snap("lib_rs_single_tab", 1.4, pid, wait_s=0.6)

        # 4. Toggle Multiple Tabs & Status Bar ON via Command Palette
        palette_cmd("Toggle Multiple Tabs", pid)
        quick_open("main.rs", pid)
        press("Return", pid)
        snap("multi_tab_on", 1.4, pid, wait_s=0.6)

        palette_cmd("Toggle Status Bar", pid)
        snap("status_bar_on", 1.4, pid, wait_s=0.5)

        # 5. Find in file
        ctrl_key("f", pid)
        type_text("player", pid)
        snap("finder", 1.7, pid, wait_s=0.4)
        press("Escape", pid)
        press("Right", pid)

        # 6. Bottom Panel (Output / Problems / References / LSP Log / Terminal)
        palette_cmd("Toggle Integrated Terminal", pid)
        snap("bottom_panel", 2.0, pid, wait_s=0.6)
        palette_cmd("Toggle Integrated Terminal", pid)

        # 7. Extensions & Themes Sidebar
        palette_cmd("Extensions", pid)
        snap("extensions_sidebar", 1.9, pid, wait_s=0.55)

        # 8. Command Palette theme picker
        ctrl_key("p", pid)
        type_text(">Theme:", pid)
        snap("palette_themes", 1.4, pid, wait_s=0.35)
        press("Escape", pid)

        # 9. Live Theme Switching
        for theme_query, slug in [
            ("Theme: Default", "theme_default"),
            ("Theme: Tokyo Night", "theme_tokyo"),
            ("Theme: Catppuccin Mocha", "theme_catppuccin"),
            ("Theme: Rose Pine", "theme_rose_pine"),
            ("Theme: Material Ocean Green", "theme_green"),
        ]:
            palette_cmd(theme_query, pid)
            snap(slug, 1.5, pid, wait_s=0.5)

        # 10. Toggle Multiple Tabs & Status Bar back OFF
        palette_cmd("Toggle Multiple Tabs", pid)
        palette_cmd("Toggle Status Bar", pid)
        snap("final_clean", 1.6, pid, wait_s=0.5)

        encode_gif(frames, OUT_GIF)
        print(
            f"[DONE] Wrote {OUT_GIF} ({OUT_GIF.stat().st_size / 1024:.1f} KiB, {len(frames)} scenes)",
            flush=True,
        )
        return 0

    finally:
        release_mods()
        close_proc(proc)
        if orig_config_bytes is not None:
            CONFIG_PATH.write_bytes(orig_config_bytes)
        shutil.rmtree(DEMO_DIR, ignore_errors=True)
        focus_ws(orig_ws)
        print(f"Restored config.json and workspace {orig_ws}", flush=True)


if __name__ == "__main__":
    raise SystemExit(main())
