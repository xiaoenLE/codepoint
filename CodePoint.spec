# -*- mode: python ; coding: utf-8 -*-
import argparse
import os
import subprocess
from pathlib import Path
from PyInstaller.utils.hooks import copy_metadata

parser = argparse.ArgumentParser()
parser.add_argument('--onedir', action='store_true')
args = parser.parse_args()


cargo = Path("build/native/cargo/bin/cargo.exe")
env = dict(os.environ)
if cargo.exists():
    env.update(PATH=str(cargo.parent.resolve()) + os.pathsep + env["PATH"],
               CARGO_HOME=str(cargo.parents[1].resolve()),
               RUSTUP_HOME=str(Path("build/native/rustup").resolve()))
subprocess.run([str(cargo) if cargo.exists() else "cargo", "build", "--release", "--locked",
                "--manifest-path", "native/Cargo.toml", "--target-dir", "build/native/target"],
               env=env, check=True)

a = Analysis(
    ['main.py'],
    pathex=['.'],
    binaries=[('build/native/target/release/translation.dll', 'native')],
    datas=[('build/icon.ico', 'build'), ('codepoint/ui/brand.png', 'codepoint/ui')] + copy_metadata('pillow'),
    hiddenimports=['winrt.windows.foundation', 'winrt.windows.foundation.collections',
                   'winrt.windows.globalization'],
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=['numpy'],  # Pillow 可选依赖，截图只使用 RGB 字节和 ImageDraw。
    noarchive=False,
    optimize=0,
)
pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    [] if args.onedir else a.binaries,
    [] if args.onedir else a.datas,
    [],
    exclude_binaries=args.onedir,
    name='CodePoint',
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=not args.onedir,
    upx_exclude=[],
    runtime_tmpdir=None,
    console=False,
    disable_windowed_traceback=False,
    argv_emulation=False,
    target_arch=None,
    codesign_identity=None,
    entitlements_file=None,
    version='build/version_info.txt',
    icon=['build/icon.ico'],
)

if args.onedir:
    # Windows 10+ supplies UCRT and its API sets. Keep the separate VC runtime.
    binaries = [entry for entry in a.binaries
                if entry[0].lower() != 'ucrtbase.dll'
                and not entry[0].lower().startswith('api-ms-win-')]
    coll = COLLECT(exe, binaries, a.datas, name='CodePoint', upx=False)
