#!/bin/sh
# Build only the bundled parser in an independent environment on macOS.
set -eu
umask 077
dest=$1
case "$dest" in
  /*) ;;
  *) echo 'Use an absolute, new private directory.' >&2; exit 1;;
esac
here=$(cd "$(dirname "$0")" && pwd -P)
mkdir "$dest"
dest=$(cd "$dest" && pwd -P)
python3 -I -B -m venv --without-pip "$dest"
export PYO3_PYTHON="$dest/bin/python3"
export CARGO_TARGET_DIR="$dest/build"
cargo build --offline --locked --release -j 8 --manifest-path "$here/syntax/Cargo.toml"
site=$("$PYO3_PYTHON" -I -B -c 'import sysconfig; print(sysconfig.get_path("platlib"))')
cp "$CARGO_TARGET_DIR/release/lib_reader_syntax.dylib" "$site/_reader_syntax.abi3.so"
"$PYO3_PYTHON" -I -B -c 'import _reader_syntax as parser
view = parser.analyze("/* note */ read(); // tail", "js")
assert view is not None and view[0] == "read();" and view[1] == parser.analyze("read();", "js")[1]'

