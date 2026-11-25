#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

# wasm-bindgen's CLI must match the library in Cargo.lock exactly.
bindgen_version="$(awk '/^name = "wasm-bindgen"$/ { found=1; next } found && /^version = / { gsub(/"/, "", $3); print $3; exit }' Cargo.lock)"
if ! command -v wasm-bindgen >/dev/null 2>&1 ||
    [[ "$(wasm-bindgen --version)" != "wasm-bindgen $bindgen_version" ]]; then
    echo "Install the matching web tools first:" >&2
    echo "  rustup target add wasm32-unknown-unknown" >&2
    echo "  cargo install wasm-bindgen-cli --version $bindgen_version --locked" >&2
    exit 1
fi

# Optional diagnostic features, e.g. ./scripts/build-web.sh --features perf.
cargo build --locked --profile wasm-release --target wasm32-unknown-unknown "$@"
target_dir="${CARGO_TARGET_DIR:-target}"
output="$target_dir/web"
mkdir -p "$output"
wasm-bindgen --target web --no-typescript --out-name vimmer \
    --out-dir "$output" "$target_dir/wasm32-unknown-unknown/wasm-release/vimmer.wasm"
cp web/index.html "$output/index.html"
python3 - "$output" <<'PY'
import gzip
from pathlib import Path
import shutil
import subprocess
import sys

output = Path(sys.argv[1])
brotli = shutil.which("brotli")
for name in ("index.html", "vimmer.js", "vimmer_bg.wasm"):
    path = output / name
    data = path.read_bytes()
    compressed = gzip.compress(data, compresslevel=9, mtime=0)
    temporary = output / (name + ".gz.tmp")
    temporary.write_bytes(compressed)
    temporary.replace(output / (name + ".gz"))
    sizes = f"{name}: raw={len(data):,}, gzip={len(compressed):,} bytes"
    if brotli:
        temporary = output / (name + ".br.tmp")
        subprocess.run([brotli, "-q", "6", "-f", "-n", "-o", str(temporary), str(path)], check=True)
        temporary.replace(output / (name + ".br"))
        sizes += f", brotli={((output / (name + '.br')).stat().st_size):,} bytes"
    else:
        (output / (name + ".br")).unlink(missing_ok=True)
    print(sizes)
if not brotli:
    print("Brotli CLI not installed; gzip is available. Install brotli for .br sidecars.")
PY
echo "Built $output"
echo "Play: python3 scripts/serve-web.py --directory \"$output\""
