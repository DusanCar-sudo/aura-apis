#!/usr/bin/env bash
set -euo pipefail
usage='Usage: aura-install {apis|harness|zeroframe|all}'
case "${1:-}" in
  apis) repo=aura-apis; revision=568f86801c09a38eaf81467a209dee627cbe09a3 ;;
  harness) repo=aura-harness; revision=5c3e071144aaa4d1a90e831cb3f80b470ac7cc85 ;;
  zeroframe) repo=aura-specops-v; revision=66b441d0caa2d0a9eebafe92033a87d89de2cecc ;;
  all) for app in apis harness zeroframe; do "$0" "$app"; done; exit ;;
  --help|-h) echo "$usage"; exit ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
command -v cargo >/dev/null || { echo 'Install Rust and Cargo before running this installer.' >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git -C "$work" init -q
git -C "$work" fetch -q --depth=1 "https://github.com/DusanCar-sudo/$repo.git" "$revision"
git -C "$work" checkout -q --detach FETCH_HEAD
cd "$work"
export CARGO_TARGET_DIR="$work/target"
if [[ "$1" == apis ]]; then
  cargo build --locked --release --workspace
  for binary in apis aura-core aura-holder aura-app; do
    dest=$binary
    [[ $binary != aura-app ]] || dest=aura-apis
    install -Dm755 "target/release/$binary" "$HOME/.local/bin/$dest"
  done
else
  bash scripts/install.sh
fi
