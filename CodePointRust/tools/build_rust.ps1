param(
    [string]$BuildRoot = 'D:\CodePointBuild',
    [string]$Iscc = 'ISCC.exe',
    [switch]$PortableOnly,
    [switch]$Lite
)

$ErrorActionPreference = 'Stop'
$previousBundle = $env:CODEPOINT_RAPIDOCR_BUNDLE
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    if (Test-Path -LiteralPath "$BuildRoot\cargo\bin\cargo.exe") {
        $env:CARGO_HOME = "$BuildRoot\cargo"
        $env:RUSTUP_HOME = "$BuildRoot\rustup"
        $env:Path = "$env:CARGO_HOME\bin;$env:Path"
    }
    $env:CARGO_TARGET_DIR = Join-Path $BuildRoot 'target'
    $manifest = 'Cargo.toml'
    $version = [regex]::Match((Get-Content -LiteralPath $manifest -Raw), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if (-not $version) { throw 'Unable to read Rust version' }
    $edition = if ($Lite) { '-Lite' } else { '' }
    $prefix = "CodePoint-$version$edition"
    if (-not $env:RC_PATH) {
        $rc = Get-ChildItem -LiteralPath 'C:\Program Files (x86)\Windows Kits\10\bin' -Filter rc.exe -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\rc\.exe$' } |
            Sort-Object FullName -Descending | Select-Object -First 1
        if ($rc) { $env:RC_PATH = $rc.FullName }
    }
    if ($Lite) {
        Remove-Item Env:CODEPOINT_RAPIDOCR_BUNDLE -ErrorAction SilentlyContinue
    } else {
        $env:CODEPOINT_RAPIDOCR_BUNDLE = [IO.Path]::GetFullPath((Join-Path $BuildRoot 'rapidocr-v6-tiny-a18'))
        & "$PSScriptRoot/prepare_rapidocr.ps1" -Directory $env:CODEPOINT_RAPIDOCR_BUNDLE
    }
    cargo build --release --locked --manifest-path $manifest --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Rust build failed' }
    $native = (Resolve-Path -LiteralPath (Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\release\codepoint.exe')).Path
    $selftest = Start-Process -FilePath $native -ArgumentList '--selftest' -WindowStyle Hidden -Wait -PassThru
    if ($selftest.ExitCode -ne 0) { throw "Self-test failed with exit code $($selftest.ExitCode)" }
    New-Item -ItemType Directory -Path dist -Force | Out-Null
    $portable = "dist/$prefix-Portable-x64.exe"
    Copy-Item -LiteralPath $native -Destination $portable -Force
    Get-Item -LiteralPath $portable | Select-Object FullName, Length
    if (!$PortableOnly) {
        if ($Iscc -eq 'ISCC.exe' -and !(Get-Command $Iscc -CommandType Application -ErrorAction SilentlyContinue)) {
            $Iscc = @(
                "$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe",
                "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
                "${env:ProgramFiles(x86)}\Inno Setup 7\ISCC.exe",
                "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
            ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
            if (-not $Iscc) { throw 'Inno Setup 6/7 (ISCC.exe) was not found.' }
        }
        $compiler = (Get-Command $Iscc -CommandType Application).Source
        & $compiler /Qp "/DAppVersion=$version" "/DOutputPrefix=$prefix" "/DRustExe=$native" 'build/CodePointRust.iss'
        if ($LASTEXITCODE -ne 0) { throw 'Inno Setup build failed' }
        Get-Item -LiteralPath "dist/$prefix-Setup-x64.exe" | Select-Object FullName, Length
    }
} finally {
    $env:CODEPOINT_RAPIDOCR_BUNDLE = $previousBundle
    Pop-Location
}

