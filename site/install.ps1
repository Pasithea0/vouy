# Vouy installer for Windows: irm https://agents.vo.uy/install.ps1 | iex
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$site = if ($env:VOUY_SITE) { $env:VOUY_SITE } else { "https://agents.vo.uy" }

if (-not [Environment]::Is64BitOperatingSystem) { throw "Vouy needs 64-bit Windows" }
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "aarch64" } else { "x86_64" }
if ($arch -ne "x86_64") { Write-Host "No Windows ARM build yet, installing the x64 build (it runs under emulation)."; $arch = "x86_64" }
$plat = "windows-$arch"

$version = (Invoke-RestMethod "$site/files/latest.txt").Trim()
if (-not $version) { throw "No release is published yet" }
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("vouy-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null

function Get-Checked($name) {
  Write-Host "Downloading $name"
  $file = Join-Path $tmp $name
  Invoke-WebRequest "$site/files/$version/$name" -OutFile $file -UseBasicParsing
  $want = ((Invoke-RestMethod "$site/files/$version/$name.sha256") -split '\s+')[0].ToLower()
  $got = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
  if ($got -ne $want) { throw "$name did not match its checksum, nothing was installed" }
  return $file
}

try {
  $cli = Get-Checked "vouy-$plat.zip"
  $bin = Join-Path $env:LOCALAPPDATA "Programs\vouy\bin"
  New-Item -ItemType Directory -Force -Path $bin | Out-Null
  Expand-Archive -Path $cli -DestinationPath $bin -Force
  $path = [Environment]::GetEnvironmentVariable("Path", "User")
  if (-not (($path -split ';') -contains $bin)) {
    [Environment]::SetEnvironmentVariable("Path", (($path, $bin) -ne '' -join ';'), "User")
    Write-Host "Added $bin to your PATH (open a new terminal to use vouy)."
  }
  Write-Host "Installed vouy $version"

  if ($args -notcontains "--cli") {
    $hasSetup = $true
    try { $null = Invoke-WebRequest "$site/files/$version/VouySetup-$plat.exe" -Method Head -UseBasicParsing } catch { $hasSetup = $false }
    if ($hasSetup) {
      $setup = Get-Checked "VouySetup-$plat.exe"
      Write-Host "Opening the Vouy installer"
      Start-Process -FilePath $setup -Wait
    } else {
      Write-Host "The desktop app build for $plat is not published yet; the vouy command is installed."
    }
  }
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
