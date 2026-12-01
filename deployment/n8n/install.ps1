[CmdletBinding()]
param(
  [string]$Version = '',
  [switch]$Quiet,
  [switch]$NoLaunch
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Repository = if ($env:NOD_UPDATE_REPO) { $env:NOD_UPDATE_REPO } else { 'amr-ahmed-exe/nod' }
$Asset = 'nod-Setup-x64.exe'
$Checksums = 'SHA256SUMS'

if (-not [Environment]::Is64BitOperatingSystem) {
  throw 'Nod needs a 64-bit Windows computer.'
}

if ($Version) {
  if ($Version.StartsWith('nod-v')) { $Tag = $Version }
  elseif ($Version.StartsWith('v')) { $Tag = 'nod-' + $Version }
  else { $Tag = 'nod-v' + $Version }
} else {
  $Latest = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repository/releases/latest" -Headers @{ 'User-Agent' = 'nod-install' }
  if (-not $Latest.tag_name) { throw "Could not find the latest Nod release in $Repository." }
  $Tag = $Latest.tag_name
}

$Base = "https://github.com/$Repository/releases/download/$Tag"
$Work = Join-Path $env:TEMP ('nod-install-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Work -Force | Out-Null

try {
  $SumsPath = Join-Path $Work $Checksums
  $InstallerPath = Join-Path $Work $Asset
  try {
    Invoke-WebRequest -Uri "$Base/$Checksums" -OutFile $SumsPath -UseBasicParsing -Headers @{ 'User-Agent' = 'nod-install' }
    Invoke-WebRequest -Uri "$Base/$Asset" -OutFile $InstallerPath -UseBasicParsing -Headers @{ 'User-Agent' = 'nod-install' }
  } catch {
    throw "Could not download Nod $Tag from $Base. $($_.Exception.Message)"
  }

  $Line = Get-Content -LiteralPath $SumsPath | Where-Object { $_ -match "  $([Regex]::Escape($Asset))$" } | Select-Object -First 1
  if (-not $Line) { throw "The Nod $Tag checksums do not list $Asset." }
  $Expected = ($Line -split '\s+')[0].ToLowerInvariant()
  if ($Expected -notmatch '^[a-f0-9]{64}$') { throw "The Nod $Tag checksum for $Asset is invalid." }
  $Actual = (Get-FileHash -LiteralPath $InstallerPath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($Actual -ne $Expected) {
    throw "Nod $Tag failed the SHA-256 check for $Asset. Expected $Expected, got $Actual."
  }

  $Installer = Start-Process -FilePath $InstallerPath -ArgumentList '/S' -Wait -PassThru
  if ($Installer.ExitCode -ne 0) {
    throw "The Nod $Tag installer failed with exit code $($Installer.ExitCode)."
  }

  if (-not $NoLaunch) {
    $Executable = Join-Path $env:LOCALAPPDATA 'Programs\nod\nod.exe'
    if (Test-Path -LiteralPath $Executable) {
      Start-Process -FilePath $Executable
    } else {
      throw "Nod $Tag was installed, but $Executable was not found."
    }
  }

  if (-not $Quiet) {
    Write-Host "Nod $Tag is installed."
  }
} finally {
  Remove-Item -LiteralPath $Work -Recurse -Force -ErrorAction SilentlyContinue
}
