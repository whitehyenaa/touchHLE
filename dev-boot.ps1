# Boot each test IPA (optionally with taps) and report the first panic.
param([string[]]$Names = @("CE2", "CE3", "CE4", "CE1n4"), [string]$Taps = "", [int]$Wait = 12, [int]$Gap = 3)
$root = "D:\Projects\touchHLE-ios6"
foreach ($n in $Names) {
    "=== $n"
    & "$root\dev-tap.ps1" -Ipa "test_ipas\$n.ipa" -Taps $Taps -Wait $Wait -Gap $Gap -Out "boot_$n" | Select-Object -Last 1
    Get-Content "$root\run_gui.err" | Select-String "panicked at" -Context 0, 1 | Select-Object -First 1
}
