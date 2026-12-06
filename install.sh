#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_SRC="$ROOT_DIR/target/release/rscode"
BIN_DST="$HOME/.local/bin/rscode"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
APP_DIR="$HOME/.local/share/applications"

if [ ! -f "$BIN_SRC" ]; then
    cargo build --release -p vsc_app --manifest-path "$ROOT_DIR/Cargo.toml"
fi

mkdir -p "$HOME/.local/bin" "$ICON_DIR" "$APP_DIR"
install -m 755 "$BIN_SRC" "$BIN_DST"
install -m 644 "$ROOT_DIR/assets/rscode.svg" "$ICON_DIR/rscode.svg"

cat > "$APP_DIR/rscode.desktop" <<EOF
[Desktop Entry]
Version=1.0
Type=Application
Name=rscode
GenericName=Code Editor
Comment=Minimal 120fps pure-Rust code editor powered by GPUI
TryExec=$BIN_DST
Exec=$BIN_DST %F
Icon=rscode
Terminal=false
StartupNotify=true
StartupWMClass=rscode
Categories=Development;IDE;TextEditor;
Keywords=code;editor;rust;vscode;gpui;
MimeType=text/plain;application/x-zerosize;
Actions=NewWorkspace;

[Desktop Action NewWorkspace]
Exec=$BIN_DST %F
Name=Open a new workspace
EOF

chmod 644 "$APP_DIR/rscode.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed rscode to $BIN_DST and $APP_DIR/rscode.desktop"
