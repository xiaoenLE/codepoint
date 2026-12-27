# Embedded by update.rs. Only local paths, PID, expected SHA-256 and version cross
# the process boundary. Do not close the original instance until ready exists.
$ErrorActionPreference = 'Stop'
$target = $env:CP_TARGET
$folder = [IO.Path]::GetDirectoryName($target)
$stage = $env:CP_STAGE
$payload = [IO.Path]::Combine($stage, 'update.exe')
$backup = [IO.Path]::Combine($stage, 'previous.exe')
$ready = [IO.Path]::Combine($stage, 'ready')
$installed = $env:CP_SETUP -eq '1'
$restart = $false
function Get-CodePointDigest([IO.Stream]$stream) {
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-', '') }
    finally { $algorithm.Dispose() }
}

function Test-CodePointBinary([string]$file) {
    $probe = Start-Process -FilePath $file -ArgumentList '--selftest' -PassThru -WindowStyle Hidden
    if (!$probe.WaitForExit(25000)) {
        $probe.Kill()
        throw '程序自检超时'
    }
    if ($probe.ExitCode -ne 0) { throw '程序自检失败' }
}
function Start-CodePointApp {
    $info = [Diagnostics.ProcessStartInfo]::new($target)
    $info.WorkingDirectory = $folder
    $info.UseShellExecute = $false
    $info.Arguments = $env:CP_ARGS
    foreach ($key in 'CP_ARGS','CP_PID','CP_TARGET','CP_STAGE','CP_SHA256','CP_SETUP','CP_VERSION') {
        $info.EnvironmentVariables.Remove($key)
    }
    $process = [Diagnostics.Process]::Start($info)
    if ($process.WaitForExit(1100) -and $process.ExitCode -ne 0) { throw '新版启动失败' }
}

try {
    $original = [Diagnostics.Process]::GetProcessById([int]$env:CP_PID)
    $guard = [IO.File]::Open($payload,'Open','Read','Read')
    try {
        if ((Get-CodePointDigest $guard) -ne $env:CP_SHA256) { throw '更新文件校验失败' }
        $v = [Diagnostics.FileVersionInfo]::GetVersionInfo($payload)
        if ("$($v.FileMajorPart).$($v.FileMinorPart).$($v.FileBuildPart)" -ne $env:CP_VERSION) { throw '更新文件版本不符' }
        if (!$installed) { Test-CodePointBinary $payload }
        if ($original.HasExited) { throw '已退出更新' }
        [IO.File]::WriteAllText($ready, 'ok')
        if (!$original.WaitForExit(30000)) { throw '请先关闭码点助手后重试' }
        $restart = $true
        if ($installed) {
            [IO.File]::Copy($target, $backup)
            $options = '/VERYSILENT /SUPPRESSMSGBOXES /SP- /NORESTART /NOCLOSEAPPLICATIONS /DIR="' + $folder + '"'
            $setup = Start-Process -FilePath $payload -ArgumentList $options -PassThru -WindowStyle Hidden -Wait
            if ($setup.ExitCode -ne 0) { throw "安装失败，返回码 $($setup.ExitCode)" }
        }
    } finally {
        $guard.Dispose()
    }
    if (!$installed) {
        for ($i=0; $i -lt 10; $i++) {
            try {
                [IO.File]::Replace($payload,$target,$backup)
                break
            } catch {
                if ($i -eq 9 -or [IO.File]::Exists($backup)) { throw }
                Start-Sleep -Milliseconds 350
            }
        }
    }
    if ($installed) { Test-CodePointBinary $target }
    else {
        $stream = [IO.File]::OpenRead($target)
        try {
            if ((Get-CodePointDigest $stream) -ne $env:CP_SHA256) { throw '替换后校验失败' }
        } finally { $stream.Dispose() }
    }
    Start-CodePointApp
    try { [IO.File]::Delete($backup) } catch {}
} catch {
    if (!$restart) { exit 2 }
    $reason = $_.Exception.Message
    try {
        if ([IO.File]::Exists($backup)) {
            if ([IO.File]::Exists($target)) { [IO.File]::Replace($backup,$target,$payload + '.failed') }
            else { [IO.File]::Move($backup,$target) }
        }
        Start-CodePointApp
    } catch {
        $reason += [Environment]::NewLine + "请检查 $target 和备份 $backup"
    }
    Add-Type -AssemblyName System.Windows.Forms
    [void][Windows.Forms.MessageBox]::Show($reason,'码点助手更新失败')
    exit 3
} finally {
    foreach ($path in $payload,$ready,($payload + '.failed')) {
        try { [IO.File]::Delete($path) } catch {}
    }
    try { [IO.Directory]::Delete($stage) } catch {}
}
