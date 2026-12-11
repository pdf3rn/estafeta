#!/bin/sh
# Instala Estafeta para el usuario actual: binario, ícono y acceso en el menú.
set -e
raiz="$(cd "$(dirname "$0")/../.." && pwd)"
datos="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$HOME/.local/bin" "$datos/applications"
bin="${CARGO_TARGET_DIR:-$raiz/target}/release/estafeta"
[ -x "$bin" ] || { echo "No encuentro $bin. Compilá antes con: cargo build --release"; exit 1; }
install -m 755 "$bin" "$HOME/.local/bin/estafeta"
for t in 16 24 32 48 64 128 256 512; do
  mkdir -p "$datos/icons/hicolor/${t}x${t}/apps"
  install -m 644 "$raiz/crates/estafeta-gpui/assets/icon/estafeta-$t.png" \
    "$datos/icons/hicolor/${t}x${t}/apps/dev.estafeta.Estafeta.png"
done
mkdir -p "$datos/icons/hicolor/scalable/apps"
install -m 644 "$raiz/crates/estafeta-gpui/assets/icon/estafeta.svg" \
  "$datos/icons/hicolor/scalable/apps/dev.estafeta.Estafeta.svg"
install -m 644 "$raiz/packaging/linux/dev.estafeta.Estafeta.desktop" "$datos/applications/"
command -v update-desktop-database >/dev/null && update-desktop-database "$datos/applications" || true
[ -f "$datos/icons/hicolor/index.theme" ] && command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$datos/icons/hicolor" || true
echo "Listo: Estafeta ya aparece en el menú de aplicaciones."
