# Vouy standalone CLI installer for Windows
# Usage: irm https://vo.uy/install.ps1 | iex
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$site = if ($env:VOUY_SITE) { $env:VOUY_SITE } else { "https://vo.uy" }
if (-not [Environment]::Is64BitOperatingSystem) { throw "Vouy requires 64-bit Windows." }

$version = if ($env:VOUY_VERSION) {
  $env:VOUY_VERSION.Trim()
} else {
  (Invoke-RestMethod "$site/agents/latest.json").version.Trim()
}
if (-not $version) { throw "Could not determine latest Vouy version." }

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("vouy-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null

try {
  $sumsText = Invoke-RestMethod "$site/releases/$version/SHA256SUMS"
  $archive = "vouy-windows-x86_64.zip"
  $zipPath = Join-Path $tmp $archive
  Write-Host "Downloading $archive ($version)..."
  Invoke-WebRequest "$site/releases/$version/$archive" -OutFile $zipPath -UseBasicParsing

  $want = ($sumsText -split "`n" | Where-Object { $_ -match "\s+\*?$archive\s*$" } | Select-Object -First 1)
  if (-not $want) { throw "No checksum published for $archive, so it was not installed." }
  $expected = ($want.Trim() -split '\s+')[0].ToLower()
  $actual = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
  if ($actual -ne $expected) { throw "Checksum mismatch for $archive (expected $expected, got $actual)." }

  $bin = Join-Path $env:LOCALAPPDATA "Programs\vouy\bin"
  New-Item -ItemType Directory -Force -Path $bin | Out-Null
  Expand-Archive -Path $zipPath -DestinationPath $bin -Force

  $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
  if (-not $userPath) { $userPath = "" }
  if (($userPath -split ';') -notcontains $bin) {
    $newPath = if ($userPath) { "$userPath;$bin" } else { $bin }
    [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
    $env:Path = "$env:Path;$bin"
  }

  Write-Host "Installed vouy CLI $version to $bin\vouy.exe"
  Write-Host "Run 'vouy --version' in a new terminal to verify."
} finally {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
}
