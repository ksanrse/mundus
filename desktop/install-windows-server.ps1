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
#   bundle   $env:LOCALAPPDATA\Programs\mundus-server\connectors-bundle
#                                         (official connector packages;
#                                         MUNDUS_CONNECTORS_BUNDLE_DIR is
#                                         pinned in the task action)
#   config   $env:APPDATA\mundus-server  (pairing codes; NOT $env:APPDATA\mundus --
#                                         case-insensitive collision with Desktop %APPDATA%\Mundus)
#   data     $env:LOCALAPPDATA\mundus-server     (never the Desktop profile)
#   lock     <data>\mundus-server.lock.json
#   logs     <data>\logs                         (the binary writes daily JSON here)
#   task     Task Scheduler "MundusServer", per-user ONLOGON, /RL LIMITED
#
# The archive is built by desktop/scripts/build-server-zip-windows.mjs (binary
# + this installer + the connectors-bundle tree); the contract is
# docs/windows-server.md.
#
# Test seams (fixture tests only; never set outside tests): the three
# MUNDUS_SERVER_*_DIR overrides redirect every path, MUNDUS_SERVER_SCHTASKS_BIN
# overrides schtasks.exe, MUNDUS_SERVER_CLI_BIN overrides the CLI binary.
# With all three dir overrides set the installer runs in isolated mode and
# skips the elevated-run refusal (CI runners execute elevated).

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
$BundleName = 'connectors-bundle'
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
$BundlePath = Join-Path $ProgramsDir $BundleName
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
# inherits the hidden console). -EncodedCommand keeps path quoting out of
# schtasks /TR parsing, and --data-dir pins the server to its own data dir
# (the Windows analog of the systemd unit's Environment=MUNDUS_DATA_DIR pin).
function Get-TaskAction {
    $bin = $BinPath.Replace("'", "''")
    $data = $DataDir.Replace("'", "''")
    $bundle = $BundlePath.Replace("'", "''")
    # The bundle env pin rides in the action itself — the Windows analog of
    # the systemd unit's Environment=MUNDUS_CONNECTORS_BUNDLE_DIR. The node
    # resolves the env var first, then <exe_dir>/connectors-bundle.
    $command = "`$env:MUNDUS_CONNECTORS_BUNDLE_DIR = '$bundle'; & '$bin' --data-dir '$data'"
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
        # .NET cryptography and file reads, not cmdlets: some PowerShell builds
        # (CI runners) lack the file-hash cmdlet, and type calls need no module
        # autoload.
        $expected = ([IO.File]::ReadAllText($sidecar)).Trim().Split(' ')[0].ToLower()
        $sha = [Security.Cryptography.SHA512]::Create()
        try {
            $actual = ([BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($ArchivePath)))).Replace('-', '').ToLower()
        } finally {
            $sha.Dispose()
        }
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
    $newBundle = $null
    New-Item -ItemType Directory -Force -Path $stage | Out-Null
    try {
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [System.IO.Compression.ZipFile]::ExtractToDirectory($ArchivePath, $stage)
        foreach ($member in @($BinName, $InstallerName, $BundleName)) {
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

        # The official connector packages bundle: replaced wholesale next to
        # the binary (shipment payload, like the exe — never user data). The
        # server is stopped here, so the brief window without a bundle has no
        # reader.
        $newBundle = Join-Path $ProgramsDir ('.connectors-bundle.new-' + [guid]::NewGuid().ToString('N'))
        Copy-Item -LiteralPath (Join-Path $stage $BundleName) -Destination $newBundle -Recurse
        if (Test-Path -LiteralPath $BundlePath) { Remove-Item -LiteralPath $BundlePath -Recurse -Force }
        Move-Item -LiteralPath $newBundle -Destination $BundlePath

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
        if ($newBundle) { Remove-Item -LiteralPath $newBundle -Recurse -Force -ErrorAction SilentlyContinue }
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
    Say "bundle: $BundlePath"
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
    Remove-Item -LiteralPath $BundlePath -Recurse -Force -ErrorAction SilentlyContinue
    Say "removed $BinPath, $BundlePath and task '$TaskName'"
    if ($WipeData) {
        Clear-ServerDirs
    } else {
        Say "data preserved at $DataDir (config at $ConfigDir); use uninstall -Purge to wipe them"
    }
}

# Refuse elevation for real installs: an elevated install can land in another
# account's profile. With all three MUNDUS_SERVER_*_DIR test overrides set the
# installer is in isolated mode (every path explicit), so the check is skipped
# there; fixture tests need this because CI runners execute elevated.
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
