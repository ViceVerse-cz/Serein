#!/bin/sh
# Build tools only; downloads are pinned by both version and SHA-256.
set -eu
test "$(uname -s)" = Linux
case "$(uname -m)" in
  x86_64)
    tool_arch=x86_64
    tool_hash=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
    runtime_hash=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64)
    tool_arch=aarch64
    tool_hash=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
    runtime_hash=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  *)
    printf '%s\n' "Unsupported AppImage host architecture: $(uname -m)" >&2
    exit 1
    ;;
esac
mkdir -p target/appimage-tools
cd target/appimage-tools
curl --proto '=https' --tlsv1.2 --fail --location --retry 3 \
  "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-$tool_arch.AppImage" \
  --output appimagetool.download
printf '%s\n' "$tool_hash  appimagetool.download" | sha256sum --check
mv appimagetool.download appimagetool
chmod 755 appimagetool
curl --proto '=https' --tlsv1.2 --fail --location --retry 3 \
  "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$tool_arch" \
  --output "runtime-$tool_arch.download"
printf '%s\n' "$runtime_hash  runtime-$tool_arch.download" | sha256sum --check
mv "runtime-$tool_arch.download" "runtime-$tool_arch"
