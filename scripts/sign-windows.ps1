param(
  [Parameter(Mandatory = $true, Position = 0)]
  [string]$Path
)

# Authenticode signing hook for Tauri (bundle.windows.signCommand).
# If no certificate is configured, the script exits successfully and the
# build stays unsigned, so local/CI builds without a certificate keep working.
#
# Configure one of:
#   $env:ZAPRET_UI_CERT_THUMBPRINT = '<SHA1 thumbprint of a code-signing cert>'
#   $env:ZAPRET_UI_PFX_PATH        = 'C:\path\to\cert.pfx'
#   $env:ZAPRET_UI_PFX_PASSWORD    = '<pfx password>' (optional)
#   $env:ZAPRET_UI_TIMESTAMP_URL   = '<RFC3161 timestamp URL>' (optional)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $Path)) {
  Write-Error "[sign-windows] Sign target not found: $Path"
  exit 1
}

$thumb = $env:ZAPRET_UI_CERT_THUMBPRINT
$pfx = $env:ZAPRET_UI_PFX_PATH

if ([string]::IsNullOrWhiteSpace($thumb) -and [string]::IsNullOrWhiteSpace($pfx)) {
  Write-Host "[sign-windows] No code-signing certificate configured; leaving $(Split-Path $Path -Leaf) unsigned."
  exit 0
}

$signtool = $null
$roots = @(
  'C:\Program Files (x86)\Windows Kits\10\bin',
  'C:\Program Files\Windows Kits\10\bin'
)
foreach ($root in $roots) {
  if (Test-Path -LiteralPath $root) {
    $signtool = Get-ChildItem -LiteralPath $root -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
      Where-Object { $_.FullName -match '\\x64\\' } |
      Sort-Object FullName -Descending |
      Select-Object -First 1 -ExpandProperty FullName
    if ($signtool) { break }
  }
}
if (-not $signtool) {
  $cmd = Get-Command 'signtool.exe' -ErrorAction SilentlyContinue
  if ($cmd) { $signtool = $cmd.Source }
}
if (-not $signtool) {
  Write-Error '[sign-windows] signtool.exe not found. Install the Windows SDK or add signtool to PATH.'
  exit 1
}

$timestamp = if ([string]::IsNullOrWhiteSpace($env:ZAPRET_UI_TIMESTAMP_URL)) {
  'http://timestamp.digicert.com'
} else {
  $env:ZAPRET_UI_TIMESTAMP_URL
}

$signArgs = @('sign', '/fd', 'sha256', '/tr', $timestamp, '/td', 'sha256')
if (-not [string]::IsNullOrWhiteSpace($thumb)) {
  $signArgs += @('/sha1', $thumb)
} else {
  $signArgs += @('/f', $pfx)
  if (-not [string]::IsNullOrWhiteSpace($env:ZAPRET_UI_PFX_PASSWORD)) {
    $signArgs += @('/p', $env:ZAPRET_UI_PFX_PASSWORD)
  }
}
$signArgs += $Path

& $signtool @signArgs
if ($LASTEXITCODE -ne 0) {
  Write-Error "[sign-windows] signtool failed with exit code $LASTEXITCODE"
  exit $LASTEXITCODE
}
Write-Host "[sign-windows] Signed $(Split-Path $Path -Leaf)"
