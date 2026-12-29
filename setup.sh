#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TINYASR_DIR="${SCRIPT_DIR}/../tinyasr"

if [ ! -d "${TINYASR_DIR}" ]; then
  echo "Cloning dkaraush/tinyasr source (without all 1.3 GB of models)..."
  git clone --depth=1 --filter=blob:none --no-checkout https://github.com/dkaraush/tinyasr.git "${TINYASR_DIR}"
  git -C "${TINYASR_DIR}" sparse-checkout init --cone
  git -C "${TINYASR_DIR}" sparse-checkout set src include
  git -C "${TINYASR_DIR}" checkout
fi

if [[ "$(uname -s)" == "Linux" ]]; then
  echo "Ensuring Linux build libraries are available..."
  echo "On Ubuntu/Debian:"
  echo "  sudo apt-get install -y libasound2-dev libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev libxtst-dev libxdo-dev libxkbcommon-dev pkg-config libssl-dev xdotool xclip"
fi

echo "Building tinyasr-voice (release)..."
cargo build --release --manifest-path "${SCRIPT_DIR}/Cargo.toml"
echo "Done! Binary: ${SCRIPT_DIR}/target/release/tinyasr-voice"
