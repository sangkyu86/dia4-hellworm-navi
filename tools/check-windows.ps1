param(
    [string]$Exe = (Join-Path $PSScriptRoot '..\release\dia4-overlay.exe'),
    [switch]$RequireWin10_22H2
)
$ErrorActionPreference = 'Stop'
$binary = (Resolve-Path -LiteralPath $Exe).Path
$build = [int](Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').CurrentBuildNumber
if ($RequireWin10_22H2 -and ($build -ne 19045 -or ![Environment]::Is64BitOperatingSystem)) {
    throw "Windows 10 22H2 x64 required. Actual build $build"
}
foreach ($manual in @($false, $true)) {
    # Isolate both configuration and logs from the user's live session.
    $root = Join-Path ([IO.Path]::GetTempPath()) ("dia4-check-" + [guid]::NewGuid())
    $dir = Join-Path $root 'com.dia4tools.hellworm'
    [void][IO.Directory]::CreateDirectory($dir)
    $config = @{sanctuary=$false;compatibility=$manual} | ConvertTo-Json -Compress
    [IO.File]::WriteAllText((Join-Path $dir 'display.json'),$config)
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $binary
    $info.Arguments = '--check-windows'
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.EnvironmentVariables['LOCALAPPDATA'] = $root
    $process = [Diagnostics.Process]::Start($info)
    if (!$process.WaitForExit(30000)) { throw "Timeout. Check $dir" }
    $path = Join-Path $dir 'windows-check.log'
    if (!(Test-Path -LiteralPath $path)) { throw "No startup log. Exit code $($process.ExitCode)" }
    $log = [IO.File]::ReadAllText($path)
    Write-Output $log
    $mode = $manual.ToString().ToLowerInvariant()
    $exclude = (!$manual -and $build -ge 19041).ToString().ToLowerInvariant()
    if ($process.ExitCode -ne 0 -or !$log.Contains(" $build)") -or
        !$log.Contains("compatibility=$mode ") -or !$log.Contains("request_exclusion=$exclude") -or
        ($manual -and !$log.Contains('light=true')) -or !$log.Contains('check complete')) {
        throw "Windows check failed. See $path"
    }
    if ($log.Contains('exclusion_warning=true')) { Write-Warning "Capture exclusion failed. See $path" }
}
