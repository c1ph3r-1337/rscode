#!/usr/bin/env python3
"""Record a REAL smooth animated full-workspace-1 demo GIF of rscode for README.md.

Uses continuous `grim -t ppm` streaming (~15 FPS) piped straight into `ffmpeg`
so Hyprland opening animations, live Rust typing, cursor blinks, popups,
tab toggles, Finder match cycling, and theme switches are all smoothly animated.

Usage:
    ./scripts/record_demo_gif.py               # writes assets/rscode-demo.gif
    ./scripts/record_demo_gif.py --keep-mp4    # also keeps /tmp/rscode_demo.mp4
    ./scripts/record_demo_gif.py --fps 12 --width 900
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT_GIF = REPO_ROOT / "assets" / "rscode-demo.gif"
TEMP_MP4 = Path("/tmp/rscode_demo.mp4")
TEMP_PALETTE = Path("/tmp/rscode_demo_palette.png")
DEMO_DIR = Path("/tmp/rscode_demo_proj")
CONFIG_PATH = Path.home() / ".config" / "rscode-custom" / "config.json"
RSCODE_BIN = Path.home() / ".local" / "bin" / "rscode"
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
    time.sleep(0.35)


def release_mods() -> None:
    run(["wtype", "-m", "ctrl", "-m", "shift", "-m", "alt", "-m", "logo"])
    time.sleep(0.05)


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
        time.sleep(0.1)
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
    time.sleep(0.32)
    release_mods()


def press(key_name: str, pid: int, wait_s: float = 0.16) -> None:
    assert_focused(pid)
    run(["wtype", "-k", key_name])
    time.sleep(wait_s)


def type_human(text: str, pid: int, delay_ms: int = 55) -> None:
    """Type visibly at human speed so every character appears in the video."""
    assert_focused(pid)
    run(["wtype", "-d", str(delay_ms), text])
    time.sleep(0.22)


def palette_cmd(query: str, pid: int, delay_ms: int = 42, hold_after: float = 0.55) -> None:
    """Open Command Palette via `Ctrl+P` + `>` (avoids global Ctrl+Shift compositor binds)."""
    ctrl_key("p", pid)
    type_human(f">{query}", pid, delay_ms=delay_ms)
    time.sleep(0.22)
    press("Return", pid, wait_s=hold_after)


def quick_open(query: str, pid: int, delay_ms: int = 50) -> None:
    ctrl_key("p", pid)
    if query:
        type_human(query, pid, delay_ms=delay_ms)
    time.sleep(0.25)


class ContinuousRecorder:
    """Captures raw PPM frames via `grim` at target FPS straight into an ffmpeg pipe."""

    def __init__(self, geom: str, fps: int, out_mp4: Path) -> None:
        self.geom = geom
        self.fps = fps
        self.out_mp4 = out_mp4
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self.frames = 0
        self.error: Exception | None = None
        self._ffmpeg: subprocess.Popen | None = None

    def start(self) -> None:
        self._ffmpeg = subprocess.Popen(
            [
                "ffmpeg", "-y", "-loglevel", "error",
                "-f", "image2pipe", "-vcodec", "ppm", "-framerate", str(self.fps), "-i", "-",
                "-c:v", "libx264", "-preset", "ultrafast", "-crf", "18", "-pix_fmt", "yuv420p",
                str(self.out_mp4),
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        self._thread = threading.Thread(target=self._loop, daemon=True)
        self._thread.start()

    def _loop(self) -> None:
        assert self._ffmpeg is not None and self._ffmpeg.stdin is not None
        interval = 1.0 / self.fps
        next_t = time.monotonic()
        try:
            while not self._stop.is_set():
                r = subprocess.run(
                    ["grim", "-t", "ppm", "-g", self.geom, "-"],
                    check=True,
                    capture_output=True,
                )
                self._ffmpeg.stdin.write(r.stdout)
                self.frames += 1
                next_t += interval
                sleep_s = next_t - time.monotonic()
                if sleep_s > 0:
                    time.sleep(sleep_s)
                else:
                    next_t = time.monotonic()
        except Exception as exc:
            self.error = exc

    def stop(self) -> None:
        self._stop.set()
        if self._thread is not None:
            self._thread.join(timeout=5)
        if self._ffmpeg is not None:
            if self._ffmpeg.stdin is not None:
                try:
                    self._ffmpeg.stdin.close()
                except Exception:
                    pass
            stderr = b""
            if self._ffmpeg.stderr is not None:
                stderr = self._ffmpeg.stderr.read()
            rc = self._ffmpeg.wait(timeout=30)
            if rc != 0:
                raise RuntimeError(f"ffmpeg capture failed (rc={rc}): {stderr.decode(errors='replace')}")
        if self.error is not None:
            raise RuntimeError(f"recorder loop failed: {self.error}")


def mp4_to_gif(mp4: Path, out_gif: Path, gif_fps: int, width: int) -> None:
    vf = f"fps={gif_fps},scale={width}:-1:flags=lanczos"
    r1 = run([
        "ffmpeg", "-y", "-loglevel", "error", "-i", str(mp4),
        "-vf", f"{vf},palettegen=max_colors=128:stats_mode=diff",
        str(TEMP_PALETTE),
    ])
    if r1.returncode != 0:
        raise RuntimeError(f"ffmpeg palettegen failed:\n{r1.stderr}")

    r2 = run([
        "ffmpeg", "-y", "-loglevel", "error", "-i", str(mp4), "-i", str(TEMP_PALETTE),
        "-lavfi", f"{vf} [x]; [x][1:v] paletteuse=dither=bayer:bayer_scale=3",
        "-loop", "0",
        str(out_gif),
    ])
    if r2.returncode != 0:
        raise RuntimeError(f"ffmpeg paletteuse failed:\n{r2.stderr}")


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


def main() -> int:
    parser = argparse.ArgumentParser(description="Record smooth full-WS1 animated GIF of rscode")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT_GIF)
    parser.add_argument("--capture-fps", type=int, default=15, help="grim capture rate (default 15)")
    parser.add_argument("--gif-fps", type=int, default=12, help="output GIF fps (default 12)")
    parser.add_argument("--width", type=int, default=860, help="output GIF width in px (default 860)")
    parser.add_argument("--keep-mp4", action="store_true", help="keep /tmp/rscode_demo.mp4")
    args = parser.parse_args()

    if not RSCODE_BIN.is_file():
        print(f"ERROR: rscode binary not found at {RSCODE_BIN}", file=sys.stderr)
        return 1
    for tool in ("hyprctl", "grim", "wtype", "ffmpeg"):
        if shutil.which(tool) is None:
            print(f"ERROR: required tool not found: {tool}", file=sys.stderr)
            return 1

    setup_demo_project()
    orig_config_bytes = CONFIG_PATH.read_bytes() if CONFIG_PATH.exists() else None
    orig_ws = active_window().get("workspace", {}).get("id", 3)
    proc: subprocess.Popen | None = None
    recorder: ContinuousRecorder | None = None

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
        print(f"Recording LIVE full workspace {TARGET_WS} ({ws_geom}) @ {args.capture_fps} FPS...", flush=True)

        recorder = ContinuousRecorder(ws_geom, args.capture_fps, TEMP_MP4)
        recorder.start()
        time.sleep(0.35)

        # 1. Open rscode fresh on workspace 1 (captures real Hyprland popin animation + greeter!)
        proc = subprocess.Popen(
            [str(RSCODE_BIN)],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        wait_for_rscode(proc.pid)
        time.sleep(1.3)
        close_proc(proc)
        time.sleep(0.45)

        # 2. Launch rscode directly on demo project (`multi_tab=false`, `status_bar=false`)
        proc = subprocess.Popen(
            [str(RSCODE_BIN), str(DEMO_DIR / "src" / "main.rs")],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        wait_for_rscode(proc.pid)
        pid = proc.pid
        time.sleep(1.4)

        # 3. LIVE typing inside Rust editor! Move down to inside fn main() and add a line.
        for _ in range(19):
            press("Down", pid, wait_s=0.05)
        press("End", pid, wait_s=0.1)
        press("Return", pid, wait_s=0.15)
        type_human('let msg = "Hello, RSCode!";', pid, delay_ms=52)
        press("Return", pid, wait_s=0.15)
        type_human('println!("{msg}");', pid, delay_ms=52)
        time.sleep(0.9)

        # 4. Quick Open (live typing!) -> open lib.rs in single-tab mode
        quick_open("lib.rs", pid, delay_ms=65)
        press("Return", pid, wait_s=0.9)

        # 5. Toggle Multiple Tabs ON & switch back to main.rs (shows tab bar appear live!)
        palette_cmd("Toggle Multiple Tabs", pid, hold_after=0.5)
        quick_open("main.rs", pid, delay_ms=55)
        press("Return", pid, wait_s=0.8)

        # 6. Toggle Status Bar ON (shows status bar appear live!)
        palette_cmd("Toggle Status Bar", pid, hold_after=0.8)

        # 7. Live Finder typing + match cycling!
        ctrl_key("f", pid)
        type_human("player", pid, delay_ms=60)
        time.sleep(0.3)
        press("Return", pid, wait_s=0.4)
        press("Return", pid, wait_s=0.4)
        press("Escape", pid, wait_s=0.25)
        press("Right", pid, wait_s=0.15)

        # 8. Bottom Panel open & close
        palette_cmd("Toggle Integrated Terminal", pid, hold_after=1.1)
        palette_cmd("Toggle Integrated Terminal", pid, hold_after=0.4)

        # 9. Extensions & Themes Sidebar + live theme cycling
        palette_cmd("Extensions", pid, hold_after=1.0)
        for theme_query in [
            "Theme: Default",
            "Theme: Tokyo Night",
            "Theme: Catppuccin Mocha",
            "Theme: Rose Pine",
            "Theme: Material Ocean Green",
        ]:
            palette_cmd(theme_query, pid, delay_ms=38, hold_after=0.75)

        # 10. Toggle Multiple Tabs & Status Bar back OFF cleanly
        palette_cmd("Toggle Multiple Tabs", pid, delay_ms=38, hold_after=0.45)
        palette_cmd("Toggle Status Bar", pid, delay_ms=38, hold_after=0.8)

        t_frames = recorder.frames
        recorder.stop()
        recorder = None
        print(f"Captured {t_frames} live frames -> encoding GIF ({args.gif_fps} FPS, {args.width}px)...", flush=True)

        mp4_to_gif(TEMP_MP4, args.out, args.gif_fps, args.width)
        size_mb = args.out.stat().st_size / (1024 * 1024)
        print(f"[DONE] Wrote {args.out} ({size_mb:.2f} MiB, {t_frames} raw frames)", flush=True)
        return 0

    finally:
        release_mods()
        if recorder is not None:
            try:
                recorder.stop()
            except Exception:
                pass
        close_proc(proc)
        if orig_config_bytes is not None:
            CONFIG_PATH.write_bytes(orig_config_bytes)
        shutil.rmtree(DEMO_DIR, ignore_errors=True)
        TEMP_PALETTE.unlink(missing_ok=True)
        if not args.keep_mp4:
            TEMP_MP4.unlink(missing_ok=True)
        focus_ws(orig_ws)
        print(f"Restored config.json and workspace {orig_ws}", flush=True)


if __name__ == "__main__":
    raise SystemExit(main())
