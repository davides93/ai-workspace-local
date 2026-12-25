# Downloads a release binary pinned in scripts/ci/release-tools.json and verifies
# its PE header (when configured) and exact SHA-256 digest before returning.
#
# Usage:
#   ./scripts/ci/fetch-verified-binary.ps1 -Tool 'vulkan-sdk-windows' -Destination "$env:RUNNER_TEMP\vulkan-sdk.exe"
param(
  [Parameter(Mandatory = $true)][string]$Tool,
  [Parameter(Mandatory = $true)][string]$Destination,
  [string]$Manifest = (Join-Path $PSScriptRoot 'release-tools.json'),
  [int]$MaxAttempts = 3,
  [int]$MaxTimeSeconds = 900
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $Manifest)) {
  throw "Release tools manifest not found: $Manifest"
}

$manifestObj = Get-Content -Raw -LiteralPath $Manifest | ConvertFrom-Json
$entry = $manifestObj.tools.PSObject.Properties[$Tool].Value
if (-not $entry) {
  throw "Tool '$Tool' not found in manifest $Manifest"
}
if ($entry.kind -ne 'binary') {
  throw "Tool '$Tool' in $Manifest has kind '$($entry.kind)', expected 'binary'"
}

$url = [string]$entry.url
$expectedSha = [string]$entry.sha256
$version = [string]$entry.version
$minBytes = if ($null -ne $entry.min_bytes) { [long]$entry.min_bytes } else { 0 }
$verifyPeMz = [bool]$entry.verify_pe_mz

if (-not ($url -match '^https://')) {
  throw "Tool '$Tool' URL must use https:// (got '$url')"
}
if (-not ($expectedSha -cmatch '^[0-9a-f]{64}$')) {
  throw "Tool '$Tool' sha256 must be a 64-character lowercase hex digest (got '$expectedSha')"
}

$destDir = Split-Path -Parent $Destination
if ($destDir -and -not (Test-Path -LiteralPath $destDir)) {
  New-Item -ItemType Directory -Path $destDir -Force | Out-Null
}

function Test-PeHeader([string]$path) {
  $fs = [IO.File]::OpenRead($path)
  try {
    $buf = New-Object byte[] 2
    $read = $fs.Read($buf, 0, 2)
    return ($read -eq 2 -and $buf[0] -eq 0x4D -and $buf[1] -eq 0x5A)
  } finally {
    $fs.Dispose()
  }
}

$downloaded = $false
for ($try = 1; $try -le $MaxAttempts; $try++) {
  Write-Host "Downloading $Tool ($version) from $url (attempt $try/$MaxAttempts)"
  Remove-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
  & curl.exe --fail --silent --show-error --location --retry 2 --connect-timeout 30 --max-time $MaxTimeSeconds -o $Destination $url
  if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $Destination)) {
    Write-Host "Download failed for $Tool (exit $LASTEXITCODE)"
    if ($try -lt $MaxAttempts) { Start-Sleep -Seconds (5 * $try) }
    continue
  }

  $size = (Get-Item -LiteralPath $Destination).Length
  if ($minBytes -gt 0 -and $size -lt $minBytes) {
    Write-Host "Downloaded file for $Tool is smaller than expected ($size bytes < $minBytes bytes)"
    Remove-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
    if ($try -lt $MaxAttempts) { Start-Sleep -Seconds (5 * $try) }
    continue
  }

  if ($verifyPeMz -and -not (Test-PeHeader $Destination)) {
    Write-Host "Downloaded file for $Tool is not a valid PE executable (missing MZ header)"
    Remove-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
    if ($try -lt $MaxAttempts) { Start-Sleep -Seconds (5 * $try) }
    continue
  }

  $downloaded = $true
  break
}

if (-not $downloaded) {
  throw "Could not download $Tool ($version) from $url after $MaxAttempts attempt(s)"
}

$actualSha = (Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualSha -cne $expectedSha) {
  Remove-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
  throw "SHA-256 mismatch for $Tool ($version): expected $expectedSha, got $actualSha"
}

Write-Host "Verified $Tool ($version) SHA-256: $actualSha"
