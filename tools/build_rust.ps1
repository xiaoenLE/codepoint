param(
    [string]$BuildRoot = 'D:\CodePointBuild',
    [string]$Iscc = 'ISCC.exe',
    [switch]$PortableOnly
)

$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    if (Test-Path -LiteralPath "$BuildRoot\cargo\bin\cargo.exe") {
        $env:CARGO_HOME = "$BuildRoot\cargo"
        $env:RUSTUP_HOME = "$BuildRoot\rustup"
        $env:Path = "$env:CARGO_HOME\bin;$env:Path"
    }
    $env:CARGO_TARGET_DIR = Join-Path $BuildRoot 'target'
    $manifest = 'rust-app/Cargo.toml'
    $version = [regex]::Match((Get-Content -LiteralPath $manifest -Raw), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if (-not $version) { throw 'Unable to read Rust version' }
    $pythonVersion = Get-Content -LiteralPath 'codepoint/__init__.py' | Select-String '__version__'
    if ($pythonVersion -notmatch [regex]::Escape('"' + $version + '"')) {
        throw 'Update codepoint/__init__.py before packaging.'
    }
    if ((Get-Content -LiteralPath 'build/version_info.txt' -Raw) -notmatch [regex]::Escape("u'$version.0'")) {
        throw 'Update build/version_info.txt before packaging.'
    }
    $env:CODEPOINT_RAPIDOCR_BUNDLE = [IO.Path]::GetFullPath((Join-Path $BuildRoot 'rapidocr-v6-tiny-a18'))
    & "$PSScriptRoot/prepare_rapidocr.ps1" -Directory $env:CODEPOINT_RAPIDOCR_BUNDLE
    cargo build --release --locked --manifest-path $manifest --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Rust build failed' }
    $native = (Resolve-Path -LiteralPath (Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\release\codepoint.exe')).Path
    $selftest = Start-Process -FilePath $native -ArgumentList '--selftest' -WindowStyle Hidden -Wait -PassThru
    if ($selftest.ExitCode -ne 0) { throw "Self-test failed with exit code $($selftest.ExitCode)" }
    New-Item -ItemType Directory -Path dist -Force | Out-Null
    $portable = "dist/CodePoint-$version-Portable-x64.exe"
    Copy-Item -LiteralPath $native -Destination $portable -Force
    Get-Item -LiteralPath $portable | Select-Object FullName, Length
    if (!$PortableOnly) {
        if ($Iscc -eq 'ISCC.exe' -and !(Get-Command $Iscc -CommandType Application -ErrorAction SilentlyContinue)) {
            $Iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
        }
        $compiler = (Get-Command $Iscc -CommandType Application).Source
        & $compiler /Qp "/DAppVersion=$version" "/DRustExe=$native" 'build/CodePointRust.iss'
        if ($LASTEXITCODE -ne 0) { throw 'Inno Setup build failed' }
        Get-Item -LiteralPath "dist/CodePoint-$version-Setup-x64.exe" | Select-Object FullName, Length
    }
} finally {
    Pop-Location
}

