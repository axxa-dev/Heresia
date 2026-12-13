#!/usr/bin/env bash
# Use Visual Studio's matching Clang, headers and libclang, not the runner's older standalone LLVM.
set -euo pipefail
python -m pip install --disable-pip-version-check ninja==1.13.0
vs=$("/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' -property installationPath | tr -d '\r')
test -n "$vs"
llvm="$vs\\VC\\Tools\\Llvm\\x64"
"$(cygpath -u "$llvm")/bin/clang-cl.exe" --version
test -f "$(cygpath -u "$llvm")/bin/libclang.dll"
echo "$llvm\bin" >> "$GITHUB_PATH"
{
    echo "LLVM_HOME=$llvm"
    echo "LIBCLANG_PATH=$llvm\bin"
    echo "SKIA_NINJA_COMMAND=$(python -c 'import ninja, os; print(os.path.join(ninja.BIN_DIR, "ninja.exe"))')"
    # Keep generated Skia paths below Windows' path limit.
    echo 'CARGO_TARGET_DIR=C:\t'
} >> "$GITHUB_ENV"
