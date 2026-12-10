#!/bin/sh
# Installs OpenStitch for the current user (no administrator password needed):
#   program  -> ~/.local/bin/openstitch
#   menu     -> ~/.local/share/applications/openstitch.desktop
#   icon     -> ~/.local/share/icons/hicolor/scalable/apps/openstitch.svg
# Run it from the unpacked release folder:  ./install.sh
# Remove with:                               ./install.sh --remover
set -eu

here=$(cd "$(dirname "$0")" && pwd)
bin_dir="${HOME}/.local/bin"
data="${XDG_DATA_HOME:-${HOME}/.local/share}"
app_dir="${data}/applications"
icon_dir="${data}/icons/hicolor/scalable/apps"

if [ "${1:-}" = "--remover" ]; then
    rm -f "${bin_dir}/openstitch" "${app_dir}/openstitch.desktop" "${icon_dir}/openstitch.svg"
    echo "OpenStitch removido (suas configurações em ~/.config/openstitch ficaram)."
    exit 0
fi

[ -x "${here}/openstitch" ] || { echo "Não achei o programa 'openstitch' nesta pasta." >&2; exit 1; }

mkdir -p "${bin_dir}" "${app_dir}" "${icon_dir}"
install -m 755 "${here}/openstitch" "${bin_dir}/openstitch"
install -m 644 "${here}/assets/openstitch.svg" "${icon_dir}/openstitch.svg"
sed "s|^Exec=openstitch|Exec=${bin_dir}/openstitch|" "${here}/assets/openstitch.desktop" > "${app_dir}/openstitch.desktop"
chmod 644 "${app_dir}/openstitch.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "${app_dir}" || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t "${data}/icons/hicolor" || true

echo "OpenStitch instalado em ${bin_dir}/openstitch e no menu de aplicativos."
case ":${PATH}:" in
    *":${bin_dir}:"*) ;;
    *) echo "Dica: ${bin_dir} não está no PATH; para usar no terminal, acrescente-o." ;;
esac
echo "Para ligar um agente de IA, veja docs/AGENTES.md."
