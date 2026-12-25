param([Parameter(Mandatory)][string]$Directory)

$ErrorActionPreference = 'Stop'
$root = (New-Item -ItemType Directory -Path $Directory -Force).FullName
$release = '5.0.0a18'
$sdkName = "RapidOCRLite-SDK-win_amd64-$release.zip"
$models = 'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0'

function Get-PinnedFile([string]$Url, [string]$Name, [string]$Hash) {
    $destination = Join-Path $root $Name
    if ((Test-Path -LiteralPath $destination) -and
        (Get-FileHash -LiteralPath $destination).Hash -eq $Hash) {
        return
    }
    $temporary = "$destination.download"
    try {
        Write-Host "Downloading $Name"
        & curl.exe -fLsS --retry 2 --connect-timeout 10 --max-time 90 $Url -o $temporary
        if ($LASTEXITCODE -ne 0) { throw "Could not download $Name." }
        if ((Get-FileHash -LiteralPath $temporary).Hash -ne $Hash) {
            throw "SHA-256 mismatch for $Name."
        }
        Move-Item -LiteralPath $temporary -Destination $destination -Force
    } finally {
        if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary -Force }
    }
}

$sdkUrl = "https://github.com/RapidAI/RapidOCRLite/releases/download/v$release/$sdkName"
$dictUrl = "$models/paddle/PP-OCRv6/rec/PP-OCRv6_rec_tiny/ppocrv6_tiny_dict.txt"
Get-PinnedFile $sdkUrl 'sdk.zip' 'C36BA79337727CE2CEDBB4DD6127B86B6DCE162B2FB89AA2BFFCF7E150F00CFA'
Get-PinnedFile "$models/onnx/PP-OCRv6/det/PP-OCRv6_det_tiny.onnx" 'det.onnx' 'F42C0FBD294D95EAC1A550E131B277DAC97462C8025FA4B6C3CEC1B7894BD3D5'
Get-PinnedFile "$models/onnx/PP-OCRv6/rec/PP-OCRv6_rec_tiny.onnx" 'rec.onnx' 'E16E242DE5937AD92609223F19BC2AFF3727EE40B095F996907C24749BAD251B'
Get-PinnedFile $dictUrl 'dict.txt' 'C5CBE34EF40C29C4DF07ED012BF96569CB69A2D2A01A07027E9F13CB832BD9CD'

Add-Type -AssemblyName System.IO.Compression.FileSystem
$sdk = [IO.Compression.ZipFile]::OpenRead((Join-Path $root 'sdk.zip'))
try {
    $prefix = "RapidOCRLite-SDK-win_amd64-$release"
    foreach ($name in 'bin/rapidocrlite.dll', 'LICENSE') {
        $entry = $sdk.GetEntry("$prefix/$name")
        if (!$entry) { throw "RapidOCR SDK entry $name is missing." }
        $out = Join-Path $root (Split-Path -Leaf $name)
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $out, $true)
    }
} finally {
    $sdk.Dispose()
}
