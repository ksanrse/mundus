# install-windows-server.ps1 -- per-user, no-admin installer for the headless
# Mundus Server (mundus-server) on Windows. The server runs as a per-user
# Task Scheduler ONLOGON task; nothing here needs elevation and nothing
# touches another user's files or the Desktop Engine profile.
#
# Usage (from the extracted archive directory):
#   powershell -File install-windows-server.ps1 install <server.zip>  # fresh install
#   powershell -File install-windows-server.ps1 update  <server.zip>  # atomic update, keeps data
#   powershell -File install-windows-server.ps1 enable                # register the ONLOGON task
#   powershell -File install-windows-server.ps1 start                 # start the task now
#   powershell -File install-windows-server.ps1 stop                  # graceful stop via the server CLI
#   powershell -File install-windows-server.ps1 status                # task state + lock file
#   powershell -File install-windows-server.ps1 logs                  # tail the newest server log
#   powershell -File install-windows-server.ps1 uninstall [-Purge]    # remove task+binary; -Purge also wipes config+data
#
# Layout (all per-user, no admin):
#   binary   $env:LOCALAPPDATA\Programs\mundus-server\mundus-server.exe
#   config   $env:APPDATA\mundus-server          (pairing code files live here;
#                                                deliberately NOT $env:APPDATA\mundus --
#                                                case-insensitive collision with the
#                                                Desktop profile $env:APPDATA\Mundus)
#   data     $env:LOCALAPPDATA\mundus-server     (never the Desktop profile)
#   lock     <data>\mundus-server.lock.json
#   logs     <data>\logs                         (the binary writes daily JSON here)
#   task     Task Scheduler "MundusServer", per-user ONLOGON, /RL LIMITED
#
# The archive is built by desktop/scripts/build-server-zip-windows.mjs and
# carries mundus-server.exe and this installer. See docs/windows-server.md.
#
# Test seams (desktop/install-windows-server.test.mjs only; never set them
# outside tests): MUNDUS_SERVER_PROGRAMS_DIR, MUNDUS_SERVER_CONFIG_DIR and
# MUNDUS_SERVER_DATA_DIR override the three base dirs, MUNDUS_SERVER_SCHTASKS_BIN
# overrides schtasks.exe, MUNDUS_SERVER_CLI_BIN overrides the binary used for
# the status/stop CLI calls. With all three dir overrides set the installer
# runs in isolated mode: every path is explicit and the elevated-run refusal
# is skipped (CI runners execute elevated).

param(
    [Parameter(Position = 0)][string]$Command = '',
    [Parameter(Position = 1)][string]$Archive = '',
    [switch]$Purge
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
# Native non-zero exits are handled through $LASTEXITCODE, never as errors.
$PSNativeCommandUseErrorActionPreference = $false

$TaskName = 'MundusServer'
$BinName = 'mundus-server.exe'
$InstallerName = 'install-windows-server.ps1'
$DesktopLockName = 'engine.lock.json'

function Say([string]$Message) { Write-Output "install-windows-server: $Message" }
function Die([string]$Message) { [Console]::Error.WriteLine("install-windows-server: $Message"); exit 1 }

function Resolve-BaseDir([string]$Override, [string]$EnvVar, [string]$Leaf) {
    if ($Override) { return $Override }
    $root = [Environment]::GetEnvironmentVariable($EnvVar)
    if (-not $root) { Die "$EnvVar is not set; pass the matching MUNDUS_SERVER_* override" }
    return Join-Path $root $Leaf
}

$ProgramsDir = Resolve-BaseDir $env:MUNDUS_SERVER_PROGRAMS_DIR 'LOCALAPPDATA' 'Programs\mundus-server'
$BinPath = Join-Path $ProgramsDir $BinName
$ConfigDir = Resolve-BaseDir $env:MUNDUS_SERVER_CONFIG_DIR 'APPDATA' 'mundus-server'
$DataDir = Resolve-BaseDir $env:MUNDUS_SERVER_DATA_DIR 'LOCALAPPDATA' 'mundus-server'
$LogDir = Join-Path $DataDir 'logs'
$LockFile = Join-Path $DataDir 'mundus-server.lock.json'
$DesktopDataDir = Join-Path ([Environment]::GetEnvironmentVariable('APPDATA')) 'Mundus'
$SchTasks = if ($env:MUNDUS_SERVER_SCHTASKS_BIN) { $env:MUNDUS_SERVER_SCHTASKS_BIN } else { 'schtasks.exe' }
$CliBin = if ($env:MUNDUS_SERVER_CLI_BIN) { $env:MUNDUS_SERVER_CLI_BIN } else { $BinPath }

function Show-Usage {
    Write-Output @'
usage: install-windows-server.ps1 <command> [args]
  install <server.zip>   fresh per-user install (binary + dirs, no task yet)
  update  <server.zip>   atomic binary swap, preserves ark.db and the data dir
  enable                 register the per-user ONLOGON task (no admin)
  start                  run the registered task now
  stop                   graceful stop through the server CLI (never /End)
  status                 task registration + lock file + paths
  logs                   tail the newest file in <data>\logs
  uninstall [-Purge]     remove task + binary; -Purge also wipes config + data
'@
}

# The server must never open the Desktop engine's data dir: refuse a data dir
# that holds the Desktop lock or that is the Desktop dir itself.
function Assert-SafeDataDir {
    if (Test-Path -LiteralPath (Join-Path $DataDir $DesktopLockName)) {
        Die "refusing: $DataDir contains a Desktop $DesktopLockName; the server and the Desktop engine must never open the same data dir"
    }
    if ($DataDir -eq $DesktopDataDir) {
        Die "refusing: the server data dir equals the Desktop data dir $DesktopDataDir"
    }
}

# The task action. A console-subsystem binary started directly by an ONLOGON
# task shows a console window at every logon, so the action runs the binary
# through an inbox hidden PowerShell (-WindowStyle Hidden; a console child
# inherits the hidden console). The command travels as -EncodedCommand so no
# path quoting can break schtasks /TR parsing, and --data-dir pins the server
# to its own data dir -- the Windows analog of the systemd unit's
# Environment=MUNDUS_DATA_DIR pin. No shell wrapper file, no stored
# credentials, no admin.
function Get-TaskAction {
    $bin = $BinPath.Replace("'", "''")
    $data = $DataDir.Replace("'", "''")
    $command = "& '$bin' --data-dir '$data'"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    return "powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand $encoded"
}

function Invoke-SchTasks([string[]]$Arguments) {
    & $SchTasks @Arguments
    if ($LASTEXITCODE -ne 0) { Die "schtasks $($Arguments -join ' ') failed with exit code $LASTEXITCODE" }
}

function Test-TaskRegistered {
    & $SchTasks /Query /TN $TaskName 2>$null | Out-Null
    return $LASTEXITCODE -eq 0
}

# Graceful stop goes through the server's own CLI (loopback control API),
# never schtasks /End, which would TerminateProcess the single SQLite writer.
# Exit 3 (not running) is accepted: the CLI heals a confirmed-stale lock.
function Stop-ServerGracefully {
    & $CliBin stop --data-dir $DataDir 2>$null | Out-Null
    $code = $LASTEXITCODE
    if ($code -ne 0 -and $code -ne 3) { Die "mundus-server stop failed with exit code $code" }
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    while ((Test-Path -LiteralPath $LockFile) -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 100
    }
    if (Test-Path -LiteralPath $LockFile) { Die 'server did not release its lock within 20s of the stop request' }
}

function Install-OrUpdate([string]$ArchivePath, [bool]$IsUpdate) {
    if (-not $ArchivePath) { Die "usage: install-windows-server.ps1 $Command <server.zip>" }
    if (-not (Test-Path -LiteralPath $ArchivePath)) { Die "archive not found: $ArchivePath" }
    if ($IsUpdate -and -not (Test-Path -LiteralPath $BinPath)) {
        Die "mundus-server is not installed at $BinPath; run install first"
    }
    Assert-SafeDataDir
    $sidecar = "$ArchivePath.sha512"
    if (Test-Path -LiteralPath $sidecar) {
        $expected = (Get-Content -LiteralPath $sidecar -Raw).Trim().Split(' ')[0].ToLower()
        $actual = (Get-FileHash -Algorithm SHA512 -LiteralPath $ArchivePath).Hash.ToLower()
        if ($actual -ne $expected) { Die "sha512 mismatch for $ArchivePath (sidecar $sidecar)" }
    }

    New-Item -ItemType Directory -Force -Path $ProgramsDir, $ConfigDir, $DataDir, $LogDir | Out-Null

    # A running server holds its exe file open: stop it gracefully first so
    # the swap below cannot fail on a file lock. The lock file is the
    # running signal; a stale one is healed by the CLI stop itself (exit 3).
    $wasRunning = Test-Path -LiteralPath $LockFile
    if ($wasRunning) { Stop-ServerGracefully }

    # Same-volume staging: the atomic swap below is a rename within one volume.
    $stage = Join-Path $ProgramsDir ('.mundus-server-install-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    try {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [System.IO.Compression.ZipFile]::ExtractToDirectory($ArchivePath, $stage)
        foreach ($member in @($BinName, $InstallerName)) {
            if (-not (Test-Path -LiteralPath (Join-Path $stage $member))) {
                Die "archive is missing required member: $member"
            }
        }

        $oldBin = Join-Path $stage 'old-bin.exe'
        if (Test-Path -LiteralPath $BinPath) { Copy-Item -LiteralPath $BinPath -Destination $oldBin }
        $newBin = Join-Path $ProgramsDir ('.' + $BinName + '.new')
        Copy-Item -LiteralPath (Join-Path $stage $BinName) -Destination $newBin
        try {
            Move-Item -LiteralPath $newBin -Destination $BinPath -Force
        } catch {
            if (Test-Path -LiteralPath $oldBin) { Copy-Item -LiteralPath $oldBin -Destination $BinPath -Force }
            Die "could not swap the binary; rolled back: $_"
        }

        # Re-register so the action pins the current paths, and restart a
        # server that was running before the swap.
        if (Test-TaskRegistered) {
            Invoke-SchTasks @('/Create', '/TN', $TaskName, '/TR', (Get-TaskAction), '/SC', 'ONLOGON', '/RL', 'LIMITED', '/F')
            if ($wasRunning) {
                Invoke-SchTasks @('/Run', '/TN', $TaskName)
                Say 'task restarted on the new binary'
            }
        }
    } finally {
        Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
    Say "installed $BinName to $BinPath"
    Say "data dir $DataDir preserved (ark.db, mundus-device-id.txt survive updates)"
    if (-not (Test-TaskRegistered)) { Say "next: $PSCommandPath enable -- then see docs/windows-server.md for pairing" }
}

function Enable-Task {
    if (-not (Test-Path -LiteralPath $BinPath)) { Die "no binary at $BinPath; run install first" }
    if (Test-TaskRegistered) { Say "already registered; use start to run it now"; return }
    Invoke-SchTasks @('/Create', '/TN', $TaskName, '/TR', (Get-TaskAction), '/SC', 'ONLOGON', '/RL', 'LIMITED', '/F')
    Say "registered per-user ONLOGON task '$TaskName' (runs at every logon, no admin)"
    Say "next: $PSCommandPath start -- then see docs/windows-server.md for pairing"
}

function Start-Task {
    if (-not (Test-TaskRegistered)) { Die "task '$TaskName' is not registered; run enable first" }
    Invoke-SchTasks @('/Run', '/TN', $TaskName)
    Say "started '$TaskName'"
}

function Stop-Task {
    if (-not (Test-Path -LiteralPath $LockFile)) { Say 'server is not running (no lock file)'; return }
    Stop-ServerGracefully
    Say "stopped (graceful; the ONLOGON task '$TaskName' stays registered)"
}

function Show-Status {
    if (Test-TaskRegistered) {
        & $SchTasks /Query /TN $TaskName /FO LIST /V 2>$null | Out-String | Write-Output
    } else {
        Say "task '$TaskName' is not registered"
    }
    if (Test-Path -LiteralPath $LockFile) {
        Say "lock file: $LockFile (server running)"
    } else {
        Say "no lock file at $LockFile (server not running)"
    }
    Say "binary: $BinPath"
    Say "data:   $DataDir"
}

function Show-Logs {
    if (-not (Test-Path -LiteralPath $LogDir)) { Die "no log dir at $LogDir yet" }
    $newest = Get-ChildItem -LiteralPath $LogDir -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $newest) { Die "no log files in $LogDir yet" }
    Say "tailing $($newest.FullName)"
    Get-Content -LiteralPath $newest.FullName -Tail 200
}

# -Purge is limited to the exact server config/data paths: refuse empty
# paths, filesystem roots, the Desktop profiles and reparse points before
# any recursive delete.
function Clear-ServerDirs {
    $desktopLocal = Join-Path ([Environment]::GetEnvironmentVariable('LOCALAPPDATA')) 'Mundus'
    foreach ($dir in @($ConfigDir, $DataDir)) {
        if ([string]::IsNullOrWhiteSpace($dir)) { Die 'refusing -Purge: empty path' }
        if ($dir -eq $DesktopDataDir -or $dir -eq $desktopLocal) { Die "refusing -Purge: $dir is a Desktop profile" }
        $item = Get-Item -LiteralPath $dir -Force -ErrorAction SilentlyContinue
        if ($null -eq $item) { continue }
        if ($null -eq $item.Parent) { Die "refusing -Purge: $dir is a filesystem root" }
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { Die "refusing -Purge: $dir is a reparse point" }
    }
    Remove-Item -LiteralPath $ConfigDir, $DataDir -Recurse -Force -ErrorAction SilentlyContinue
    Say "purged $ConfigDir and $DataDir"
}

function Uninstall-Server([bool]$WipeData) {
    if (Test-Path -LiteralPath $LockFile) { Stop-ServerGracefully }
    if (Test-TaskRegistered) { Invoke-SchTasks @('/Delete', '/TN', $TaskName, '/F') }
    Remove-Item -LiteralPath $BinPath -Force -ErrorAction SilentlyContinue
    Say "removed $BinPath and task '$TaskName'"
    if ($WipeData) {
        Clear-ServerDirs
    } else {
        Say "data preserved at $DataDir (config at $ConfigDir); use uninstall -Purge to wipe them"
    }
}

# Refuse elevation for real installs: everything here is per-user, and an
# elevated install can land in another account's profile. When all three
# documented test seams (the MUNDUS_SERVER_*_DIR overrides) are set the
# installer is in isolated mode — every path is explicit and overridden —
# so the check is skipped there; the fixture tests need this because CI
# runners execute elevated.
$isolated = $env:MUNDUS_SERVER_PROGRAMS_DIR -and $env:MUNDUS_SERVER_CONFIG_DIR -and $env:MUNDUS_SERVER_DATA_DIR
if (-not $isolated) {
    $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
    if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Die 'refusing to run elevated; the server installs per-user, without admin'
    }
}

switch ($Command.ToLowerInvariant()) {
    '' { Show-Usage; exit 0 }
    { $_ -in '-h', '--help', 'help', '-?' } { Show-Usage; exit 0 }
    'install' { Install-OrUpdate $Archive $false }
    'update' { Install-OrUpdate $Archive $true }
    'enable' { Enable-Task }
    'start' { Start-Task }
    'stop' { Stop-Task }
    'status' { Show-Status }
    'logs' { Show-Logs }
    'uninstall' { Uninstall-Server $Purge }
    default { Die "unknown command: $Command (run $PSCommandPath --help)" }
}
