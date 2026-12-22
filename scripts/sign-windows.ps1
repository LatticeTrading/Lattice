# Signs what `nsh package --target windows` made with an Authenticode
# certificate, so Windows names the publisher instead of warning:
#
#   $env:WINDOWS_CERTIFICATE = [Convert]::ToBase64String([IO.File]::ReadAllBytes("cert.pfx"))
#   $env:WINDOWS_CERTIFICATE_PASSWORD = "..."
#   scripts\sign-windows.ps1 -Out .nsh\out -Name Lattice
#
# Signs every exe and dll of the app's folder, writes its zips again from
# the signed folder, compiles the installer again (Inno Setup) and signs it.
# Without WINDOWS_CERTIFICATE it leaves the build as it is.

param(
  # `nsh package`'s output directory.
  [Parameter(Mandatory)] [string] $Out,
  # The app's name: its folder, exe, zip and installer script there.
  [Parameter(Mandatory)] [string] $Name
)

$ErrorActionPreference = "Stop"
# Countersigned with the time, so a signature outlives its certificate.
$timestamp = "http://timestamp.digicert.com"

function Report([string] $signed) {
  if ($env:GITHUB_OUTPUT) { "signed=$signed" >> $env:GITHUB_OUTPUT }
}

if (-not $env:WINDOWS_CERTIFICATE) {
  Write-Host "WINDOWS_CERTIFICATE is not set: the build is not code-signed."
  Report "false"
  exit 0
}
if (-not $env:WINDOWS_CERTIFICATE_PASSWORD) { throw "WINDOWS_CERTIFICATE_PASSWORD is not set" }

$Out = (Resolve-Path $Out).Path
$app = Join-Path $Out $Name
if (-not (Test-Path (Join-Path $app "$Name.exe"))) { throw "No $Name.exe in $app" }

# The newest Windows SDK's.
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
  Sort-Object { [version] $_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $signtool) { throw "No signtool.exe: the Windows SDK is needed" }

$temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$pfx = Join-Path $temp "$Name-signing.pfx"
[IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE.Trim()))

function Sign([string[]] $files) {
  & $signtool.FullName sign /fd SHA256 /f $pfx /p $env:WINDOWS_CERTIFICATE_PASSWORD `
    /tr $timestamp /td SHA256 /d $Name @files
  if ($LASTEXITCODE -ne 0) { throw "signtool failed" }
}

try {
  Sign @(Get-ChildItem $app -Recurse -File | Where-Object { $_.Extension -in ".exe", ".dll" } |
    ForEach-Object FullName)

  # The zips hold the folder as it was before: written again, the folder
  # at their top as nsh has it.
  foreach ($zip in Get-ChildItem $Out -File -Filter "$Name*.zip") {
    Remove-Item $zip.FullName
    & "$env:SystemRoot\System32\tar.exe" -a -c -f $zip.FullName -C $Out $Name
    if ($LASTEXITCODE -ne 0) { throw "tar could not write $($zip.Name)" }
  }

  # So does the installer: compiled again from nsh's script, then signed.
  $iss = Join-Path $Out "$Name.iss"
  if (Test-Path $iss) {
    $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    if (-not (Test-Path $iscc)) { throw "No ISCC.exe: Inno Setup 6 is needed" }
    Get-ChildItem $Out -Recurse -File -Filter "$Name-setup.exe" | Remove-Item
    & $iscc /Q "/O$Out" $iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
    Sign @(Join-Path $Out "$Name-setup.exe")
  }
} finally {
  Remove-Item $pfx -Force
}

Report "true"
Write-Host "Signed $Name and its installer."
