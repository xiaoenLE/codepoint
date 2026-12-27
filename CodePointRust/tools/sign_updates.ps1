param([switch]$Initialize)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'
$public = Join-Path $root 'build/update-public.txt'
$private = Join-Path $env:LOCALAPPDATA 'CodePointBuild\update-signing-key.dpapi'
$scope = [Security.Cryptography.DataProtectionScope]::CurrentUser
$blob = [Security.Cryptography.CngKeyBlobFormat]
if ($Initialize) {
    if ((Test-Path -LiteralPath $public) -or (Test-Path -LiteralPath $private)) {
        throw 'Existing update signing key. Refusing to rotate it.'
    }
    $key = [Security.Cryptography.ECDsaCng]::new(256)
    try {
        $secret = $key.Key.Export($blob::EccPrivateBlob)
        $sealed = [Security.Cryptography.ProtectedData]::Protect($secret,$null,$scope)
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($private))
        [IO.File]::WriteAllBytes($private,$sealed)
        [IO.File]::WriteAllText($public,[Convert]::ToBase64String($key.Key.Export($blob::EccPublicBlob)))
    } finally { $key.Dispose() }
    return
}
$version = [regex]::Match([IO.File]::ReadAllText((Join-Path $root 'Cargo.toml')), '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"').Groups[1].Value
if (!$version) { throw 'Missing release version' }
$secret = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($private),$null,$scope)
$signer = [Security.Cryptography.ECDsaCng]::new([Security.Cryptography.CngKey]::Import($secret,$blob::EccPrivateBlob))
try {
    if ([Convert]::ToBase64String($signer.Key.Export($blob::EccPublicBlob)) -cne [IO.File]::ReadAllText($public).Trim()) {
        throw 'Wrong update signing key'
    }
    $files = [ordered]@{}
    foreach ($kind in 'Portable','Setup','Lite-Portable','Lite-Setup') {
        $name = "CodePoint-$version-$kind-x64.exe"
        $file = Get-Item -LiteralPath (Join-Path $dist $name)
        if ($file.VersionInfo.FileVersion.Trim() -ne $version) { throw "Wrong file version: $name" }
        $files[$name] = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    $data = [ordered]@{tag="v$version"; files=$files} | ConvertTo-Json -Compress
    $bytes = [Text.Encoding]::UTF8.GetBytes($data)
    $sig = $signer.SignData($bytes,[Security.Cryptography.HashAlgorithmName]::SHA256)
    $manifest = [ordered]@{payload=[Convert]::ToBase64String($bytes); signature=[Convert]::ToBase64String($sig)} | ConvertTo-Json -Compress
    $output = Join-Path $dist "CodePoint-$version-update.json"
    [IO.File]::WriteAllText($output,$manifest)
    Get-Item -LiteralPath $output | Select-Object FullName,Length
} finally { $signer.Dispose() }
