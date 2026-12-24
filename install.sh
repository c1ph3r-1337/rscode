#!/usr/bin/env sh
set -eu

DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
ICON_DIR="${HOME}/.local/share/icons/hicolor/512x512/apps"
APP_DIR="${HOME}/.local/share/applications"

mkdir -p "${BIN_DIR}" "${ICON_DIR}" "${APP_DIR}"

cp "${DIR}/rscode" "${BIN_DIR}/.rscode.new"
chmod 0755 "${BIN_DIR}/.rscode.new"
mv -f "${BIN_DIR}/.rscode.new" "${BIN_DIR}/rscode"

if [ -f "${DIR}/assets/rscode-logo.png" ]; then
  cp "${DIR}/assets/rscode-logo.png" "${ICON_DIR}/rscode-local.png"
fi

cat > "${APP_DIR}/rscode.desktop" <<EOF
[Desktop Entry]
Name=RSCode (Custom)
Comment=Fast native Rust GPUI code editor
Exec=${BIN_DIR}/rscode %F
Icon=${ICON_DIR}/rscode-local.png
Terminal=false
Type=Application
Categories=Development;IDE;TextEditor;
EOF

echo "Installed rscode to ${BIN_DIR}/rscode"
