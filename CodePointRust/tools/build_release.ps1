param(
    [string]$BuildRoot = 'D:\CodePointBuild',
    [string]$Iscc = 'ISCC.exe'
)
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/build_rust.ps1" -BuildRoot $BuildRoot -Iscc $Iscc
& "$PSScriptRoot/build_rust.ps1" -BuildRoot $BuildRoot -Iscc $Iscc -Lite
& "$PSScriptRoot/sign_updates.ps1"
