# Build, launch an IPA with taps, and print the first panic/freeze line.
# Usage: .\dev-try.ps1 -Ipa test_ipas\CE5.ipa -Taps "248,188" -Out ce5 [-NoBuild]
param([string]$Ipa, [string]$Taps = "", [string]$Out = "try", [int]$Wait = 15, [int]$Gap = 5, [switch]$NoBuild)
$root = "D:\Projects\touchHLE-ios6"
Set-Location $root
if (-not $NoBuild) {
    Get-Process touchHLE -ErrorAction SilentlyContinue | Stop-Process -Force
    $env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\CMake\bin;$env:PATH"
    $env:CMAKE_POLICY_VERSION_MINIMUM = "3.5"
    $b = cargo build --release --offline 2>&1
    if ($LASTEXITCODE -ne 0) { $b | Select-String "^error" -Context 0,8 | Select -First 3; exit 1 }
}
.\dev-tap.ps1 -Ipa $Ipa -Taps $Taps -Wait $Wait -Gap $Gap -Out $Out
$l = Get-Content "$root\run_gui.err"
$l | Select-String "panicked at|Freeze detector" -Context 0,1 | Select -First 2 | % { $_.Line; $_.Context.PostContext }
$l | Select-String "does not respond|not implemented|Unimplemented|TODO: \[" | Group-Object { ($_.Line -replace '0x[0-9a-f]+','X') } | Sort Count -Desc | Select -First 8 | % { "{0}x {1}" -f $_.Count, $_.Name.Substring(0, [Math]::Min(160, $_.Name.Length)) }
