param([switch]$Install)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$ZigVersion = "0.17.1"
$Root = Split-Path -Parent $PSScriptRoot
$App = Join-Path $Root "app"
$Dist = Join-Path $App "dist"
$Tools = Join-Path $env:LOCALAPPDATA "vouy-build"

function Say($text) { Write-Host "==> $text" -ForegroundColor Cyan }
function Info($text) { Write-Host "    $text" }
function Fail($text) { Write-Host "Error: $text" -ForegroundColor Red; exit 1 }

function Refresh-Path {
    $machine = [Environment]::GetEnvironmentVariable("Path", "Machine")
    $user = [Environment]::GetEnvironmentVariable("Path", "User")
    $env:Path = "$machine;$user;$env:USERPROFILE\.cargo\bin;$Tools\zig-$ZigVersion"
}

function Need-Winget {
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
        Fail "winget is missing. Install App Installer from the Microsoft Store, then run this again."
    }
}

function Winget-Install($id, $extra) {
    Need-Winget
    Say "Installing $id"
    $wargs = @("install", "--exact", "--id", $id, "--silent", "--accept-package-agreements", "--accept-source-agreements") + $extra
    & winget @wargs
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne -1978335189) { Fail "Could not install $id" }
    Refresh-Path
}

function Find-Fxc {
    $kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    if (-not (Test-Path $kits)) { return $null }
    Get-ChildItem $kits -Directory | Sort-Object Name -Descending | ForEach-Object {
        $f = Join-Path $_.FullName "x64\fxc.exe"
        if (Test-Path $f) { return $f }
    } | Select-Object -First 1
}

function Has-VcTools {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path $vswhere)) { return $false }
    $path = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    return [bool]$path
}

function Ensure-BuildTools {
    if ((Has-VcTools) -and (Find-Fxc)) {
        Info "Visual Studio C++ tools and Windows SDK found"
        return
    }
    Winget-Install "Microsoft.VisualStudio.2022.BuildTools" @("--override", "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --add Microsoft.VisualStudio.Component.Windows11SDK.26100 --includeRecommended")
    if (-not (Has-VcTools)) { Fail "The Visual Studio C++ tools did not install. Open Visual Studio Installer and add 'Desktop development with C++'." }
    if (-not (Find-Fxc)) { Fail "fxc.exe is missing. Open Visual Studio Installer and add a Windows 11 SDK." }
}

function Ensure-Rust {
    Refresh-Path
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Winget-Install "Rustlang.Rustup" @()
    }
    & rustup default stable-x86_64-pc-windows-msvc | Out-Null
    Info "Rust $((& rustc --version).Split(' ')[1]) found"
}

function Ensure-Zig {
    Refresh-Path
    $have = Get-Command zig -ErrorAction SilentlyContinue
    if ($have -and ((& zig version) -eq $ZigVersion)) {
        Info "Zig $ZigVersion found"
        return
    }
    $dir = Join-Path $Tools "zig-$ZigVersion"
    if (-not (Test-Path (Join-Path $dir "zig.exe"))) {
        Say "Installing Zig $ZigVersion to $dir"
        $name = "zig-x86_64-windows-$ZigVersion"
        $zip = Join-Path $env:TEMP "$name.zip"
        Invoke-WebRequest "https://ziglang.org/download/$ZigVersion/$name.zip" -OutFile $zip
        $tmp = Join-Path $env:TEMP "vouy-zig"
        if (Test-Path $tmp) { Remove-Item $tmp -Recurse -Force }
        Expand-Archive $zip -DestinationPath $tmp
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        Copy-Item (Join-Path $tmp "$name\*") $dir -Recurse -Force
        Remove-Item $zip, $tmp -Recurse -Force
    }
    $env:Path = "$dir;$env:Path"
    Info "Zig $(& zig version) ready"
}

function Ensure-Nsis {
    $makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
    if (-not (Test-Path $makensis)) { Winget-Install "NSIS.NSIS" @() }
    if (-not (Test-Path $makensis)) { Fail "NSIS did not install, so no installer can be made." }
    return $makensis
}

Say "Checking build tools"
Ensure-BuildTools
Ensure-Rust
Ensure-Zig
$makensis = Ensure-Nsis

Say "Building Vouy for Windows (the first build takes a while)"
Push-Location $App
try {
    & cargo build --release
    if ($LASTEXITCODE -ne 0) { Fail "The build failed. The error is above." }
} finally {
    Pop-Location
}

New-Item -ItemType Directory -Force -Path $Dist | Out-Null
Copy-Item (Join-Path $App "target\release\vouy-app.exe") (Join-Path $Dist "Vouy.exe") -Force
$version = (Select-String -Path (Join-Path $App "Cargo.toml") -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
& $makensis -V2 "-DVERSION=$version" (Join-Path $App "installer\vouy.nsi")
if ($LASTEXITCODE -ne 0) { Fail "The installer could not be made." }

Say "Done"
Info "Program:   $Dist\Vouy.exe"
Info "Installer: $Dist\VouySetup.exe"

if ($Install) {
    Say "Installing"
    Start-Process (Join-Path $Dist "VouySetup.exe") -Wait
    Info "Installed to $env:LOCALAPPDATA\Programs\Vouy"
}
