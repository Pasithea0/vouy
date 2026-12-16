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

function Get-CheckedUrl($url, $wantSha, $fileName) {
  Write-Host "Downloading $fileName"
  $file = Join-Path $tmp $fileName
  Invoke-WebRequest $url -OutFile $file -UseBasicParsing
  if ($wantSha) {
    $got = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
    if ($got -ne $wantSha.ToLower()) { throw "$fileName did not match its checksum, nothing was installed" }
  }
  return $file
}

function Get-Checked($name) {
  $want = ((Invoke-RestMethod "$site/files/$version/$name.sha256") -split '\s+')[0].ToLower()
  return Get-CheckedUrl "$site/files/$version/$name" $want $name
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
  Write-Host "Installed vouy CLI $version"

  if ($args -notcontains "--cli") {
    $manifest = $null
    try { $manifest = Invoke-RestMethod "$site/latest.json" } catch { $manifest = $null }
    $files = if ($manifest) { $manifest.files } else { $null }
    $previous = if ($manifest) { $manifest.previousFiles } else { $null }
    $zipEntry = if ($files -and $files."$plat-zip") { $files."$plat-zip" } elseif ($previous) { $previous."$plat-zip" } else { $null }
    $exeEntry = if ($files -and $files."$plat") { $files."$plat" } elseif ($previous) { $previous."$plat" } else { $null }

    if ($zipEntry) {
      $appZip = Get-CheckedUrl $zipEntry.url $zipEntry.sha256 "Vouy-$plat.zip"
      $appDir = Join-Path $env:LOCALAPPDATA "Programs\Vouy"
      New-Item -ItemType Directory -Force -Path $appDir | Out-Null
      Get-Process -Name "Vouy" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
      Expand-Archive -Path $appZip -DestinationPath $appDir -Force
      $exePath = Join-Path $appDir "Vouy.exe"
      if (Test-Path $exePath) {
        $ws = New-Object -ComObject WScript.Shell
        foreach ($lnk in @(
          (Join-Path ([Environment]::GetFolderPath("Programs")) "Vouy.lnk"),
          (Join-Path ([Environment]::GetFolderPath("Desktop")) "Vouy.lnk")
        )) {
          $s = $ws.CreateShortcut($lnk)
          $s.TargetPath = $exePath
          $s.WorkingDirectory = $appDir
          $s.Save()
        }
        $desktopVersion = if ($zipEntry.version) { $zipEntry.version } else { $manifest.version }
        Write-Host "Installed Vouy desktop app $desktopVersion to $exePath"
      }
    } elseif ($exeEntry) {
      $setup = Get-CheckedUrl $exeEntry.url $exeEntry.sha256 "VouySetup-$plat.exe"
      Write-Host "Opening the Vouy installer"
      Start-Process -FilePath $setup -Wait
    } else {
      Write-Host "The desktop app build for $plat is not published yet; the vouy command is installed."
    }
  }
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
