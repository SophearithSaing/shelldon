#requires -Version 5.1
[CmdletBinding()]
param([switch]$Uninstall)

$ErrorActionPreference = 'Stop'

if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'This installer requires Windows 11 x64.'
}
$os = Get-CimInstance -ClassName Win32_OperatingSystem
if ($os.ProductType -ne 1 -or [int]$os.BuildNumber -lt 22000 -or
    9 -notin (Get-CimInstance -ClassName Win32_Processor).Architecture) {
    throw 'This installer requires Windows 11 x64.'
}

$sourceRoot = Split-Path -Parent $PSScriptRoot
$profileDir = [Environment]::GetFolderPath('UserProfile')
$programs = [Environment]::GetFolderPath('Programs', 'DoNotVerify')
if (-not $profileDir -or -not $programs) {
    throw 'Could not locate the current user profile or Start Menu Programs folder.'
}
$cargoHome = Join-Path $profileDir '.cargo'
if ($env:CARGO_HOME) {
    $cargoHome = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CARGO_HOME)
    if (-not [IO.Path]::IsPathRooted($cargoHome)) {
        throw 'CARGO_HOME must resolve to a filesystem path.'
    }
}
$bin = Join-Path $cargoHome 'bin'
$exe = Join-Path $bin 'shelldon.exe'
$receipt = Join-Path $bin '.shelldon-source-install.sha256'
$link = Join-Path $programs 'Shelldon.lnk'
$shell = New-Object -ComObject WScript.Shell

function Test-RegularFile([string]$Path) {
    try {
        $item = Get-Item -LiteralPath $Path -Force
    } catch [System.Management.Automation.ItemNotFoundException] {
        return $false
    }
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Refusing to modify a non-regular file: $Path"
    }
    return $true
}

function Get-InstalledState {
    # A build-and-copy install never takes ownership of a Cargo-managed binary.
    foreach ($name in '.crates.toml', '.crates2.json') {
        $trackingFile = Join-Path $cargoHome $name
        if ((Test-RegularFile $trackingFile) -and
            (Select-String -LiteralPath $trackingFile -Pattern '"shelldon.exe"' -SimpleMatch -Quiet)) {
            throw "Cargo already manages shelldon.exe in $cargoHome; remove that installation through Cargo first."
        }
    }
    $hashes = @()
    if (Test-RegularFile $receipt) {
        $hashes = [IO.File]::ReadAllLines($receipt)
        if ($hashes.Count -notin 1, 2) {
            throw "Unrecognized installer receipt: $receipt"
        }
        foreach ($line in $hashes) {
            if ($line -notmatch '^[0-9a-f]{64}$') {
                throw "Unrecognized installer receipt: $receipt"
            }
        }
    }
    $hash = $null
    if (Test-RegularFile $exe) {
        $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
        if ($hash -notin $hashes) {
            throw "Refusing to modify shelldon.exe not owned by this installer: $exe"
        }
    }
    return @{ Hash = $hash; HasReceipt = $hashes.Count -gt 0 }
}

function Test-ShelldonShortcut([bool]$HasReceipt) {
    if (-not (Test-RegularFile $link)) { return $false }
    # A valid receipt still establishes ownership after an interrupted removal of the exe.
    if ($HasReceipt) {
        $shortcut = $shell.CreateShortcut($link)
        if ($shortcut.TargetPath -eq $exe -and [string]$shortcut.Arguments -eq '') {
            return $true
        }
    }
    throw "Refusing to modify an unrelated Start Menu shortcut: $link"
}

function Assert-ShelldonClosed {
    foreach ($process in (Get-Process -Name 'shelldon' -ErrorAction SilentlyContinue)) {
        if (-not $process.Path -or $process.Path -eq $exe) {
            throw 'Close Shelldon before installing or uninstalling it.'
        }
    }
}

function Invoke-Toolchain {
    # Rust/Cargo can write progress and diagnostics to stderr even on success.
    $ErrorActionPreference = 'Continue'
    $PSNativeCommandUseErrorActionPreference = $false
    & $rustup.Path run $toolchain @args
    if ($LASTEXITCODE -ne 0) {
        throw "rustup run $toolchain $($args[0]) failed (exit code $LASTEXITCODE)."
    }
}

function Move-InstalledFile([string]$From, [string]$To, [bool]$Replace) {
    if ($Replace) {
        [IO.File]::Replace($From, $To, [NullString]::Value)
    } else {
        [IO.File]::Move($From, $To)
    }
}

function Invoke-WithInstallLock([scriptblock]$Action) {
    # The Start Menu shortcut is shared even when CARGO_HOME or the logon session differs.
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $mutex = [Threading.Mutex]::new($false, "Global\Shelldon.SourceInstaller.$sid")
    $locked = $false
    try {
        try {
            $locked = $mutex.WaitOne([TimeSpan]::FromSeconds(30))
        } catch [Threading.AbandonedMutexException] {
            # An abandoned mutex is already acquired; validate the surviving files as usual.
            $locked = $true
        }
        if (-not $locked) { throw 'Another Shelldon installer is busy. Try again shortly.' }
        & $Action
    } finally {
        try {
            if ($locked) { $mutex.ReleaseMutex() }
        } finally {
            $mutex.Dispose()
        }
    }
}

Invoke-WithInstallLock {
    Assert-ShelldonClosed
    $installed = Get-InstalledState
    $hasShortcut = Test-ShelldonShortcut $installed.HasReceipt
    if ($Uninstall) {
        if ($installed.Hash) { [IO.File]::Delete($exe) }
        if ($hasShortcut) { [IO.File]::Delete($link) }
        if ($installed.HasReceipt) { [IO.File]::Delete($receipt) }
    }
}
if ($Uninstall) {
    Write-Host 'Shelldon is uninstalled. User data was not removed.'
    return
}

$target = 'x86_64-pc-windows-msvc'
$toolchain = "stable-$target"
$rustup = Get-Command rustup.exe -CommandType Application -ErrorAction SilentlyContinue |
    Select-Object -First 1
if (-not $rustup) { throw "Install rustup and the $toolchain toolchain first." }

$previousCargoHome = $env:CARGO_HOME
$previousOutputEncoding = [Console]::OutputEncoding
Push-Location -LiteralPath $sourceRoot
try {
    $env:CARGO_HOME = $cargoHome
    $rust = (Invoke-Toolchain rustc -vV) -join "`n"
    if ($rust -notmatch "(?m)^host: $target$" -or
        $rust -notmatch '(?m)^release: ([0-9]+\.[0-9]+\.[0-9]+)$' -or
        [version]$Matches[1] -lt [version]'1.100.0') {
        throw "Rust 1.100.0 or newer is required on $toolchain."
    }

    Write-Host 'Building Shelldon 0.1.0 from source...'
    # Windows PowerShell decodes native stdout using the console encoding; Cargo emits UTF-8.
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    $artifacts = @(Invoke-Toolchain cargo build --release --locked --target $target --package shelldon@0.1.0 --bin shelldon --message-format=json-render-diagnostics |
        ForEach-Object {
            $message = ConvertFrom-Json -InputObject $_
            if ($message.reason -eq 'compiler-message' -and $message.message.rendered) {
                [Console]::Error.Write($message.message.rendered)
            }
            if ($message.reason -eq 'compiler-artifact' -and $message.target.name -eq 'shelldon' -and
                $message.executable) {
                $message
            }
        })
    if ($artifacts.Count -ne 1 -or -not (Test-RegularFile $artifacts[0].executable)) {
        throw 'Could not locate the Shelldon 0.1.0 release executable.'
    }
    if ($artifacts[0].profile.debug_assertions) {
        throw 'Disable debug assertions in the release profile to build Shelldon without a console.'
    }
    $artifact = $artifacts[0].executable
} finally {
    $env:CARGO_HOME = $previousCargoHome
    Pop-Location
    [Console]::OutputEncoding = $previousOutputEncoding
}

# Stage on the destination volumes so a failed copy cannot truncate the installed files.
[void][IO.Directory]::CreateDirectory($bin)
[void][IO.Directory]::CreateDirectory($programs)
$stage = '.shelldon-' + [guid]::NewGuid().ToString('N')
$stagedExe = Join-Path $bin "$stage.exe"
$stagedReceipt = Join-Path $bin "$stage.sha256"
$stagedLink = Join-Path $programs "$stage.lnk"
try {
    [IO.File]::Copy($artifact, $stagedExe)
    $shortcut = $shell.CreateShortcut($stagedLink)
    $shortcut.TargetPath = $exe
    $shortcut.Arguments = ''
    $shortcut.WorkingDirectory = $profileDir
    $shortcut.IconLocation = "$exe,0"
    $shortcut.Description = 'Shelldon'
    $shortcut.Save()

    $newHash = (Get-FileHash -LiteralPath $stagedExe -Algorithm SHA256).Hash
    Invoke-WithInstallLock {
        Assert-ShelldonClosed
        $installed = Get-InstalledState
        $hasShortcut = Test-ShelldonShortcut $installed.HasReceipt
        $hashes = @($newHash)
        # Keep the old hash too so an interrupted replacement leaves a recognized install.
        if ($installed.Hash -and $installed.Hash -ne $newHash) { $hashes += $installed.Hash }
        [IO.File]::WriteAllLines($stagedReceipt, [string[]]$hashes)
        Move-InstalledFile $stagedReceipt $receipt $installed.HasReceipt
        Move-InstalledFile $stagedExe $exe ([bool]$installed.Hash)
        Move-InstalledFile $stagedLink $link $hasShortcut
    }
} finally {
    Remove-Item -LiteralPath $stagedExe, $stagedReceipt, $stagedLink -Force -ErrorAction SilentlyContinue
}

Write-Host "Installed Shelldon 0.1.0: $exe"
Write-Host "Start Menu shortcut: $link"
