# Run dev-tap with TOUCHHLE_DUMP_VIEWS and print the visible buttons from the
# last view dump as landscape window-relative tap coordinates (dev-tap frame).
param([string]$Taps, [int]$Gap = 3, [string]$Out = "hot", [string]$Ipa = "test_ipas\CarEscape1.ipa", [int]$Wait = 8)
$root = "D:\Projects\touchHLE-ios6"
$env:TOUCHHLE_DUMP_VIEWS = "1"
& "$root\dev-tap.ps1" -Ipa $Ipa -Taps $Taps -Wait $Wait -Gap $Gap -Out $Out
$env:TOUCHHLE_DUMP_VIEWS = $null
Get-Content "$root\run_gui.err" | Select-String "panicked|does not respond" -Context 4,1
$l = @(Get-Content "$root\run_gui.err" | Select-String "ui_touch: " | ForEach-Object { $_.Line -replace '^touchHLE::frameworks::uikit::ui_touch: ', '' })
$idx = @(for ($k = 0; $k -lt $l.Count; $k++) { if ($l[$k] -match "UIWindow") { $k } })
if (-not $idx) { "no dump"; return }
$hiddenDepth = 999
foreach ($line in $l[$idx[-1]..($l.Count - 1)]) {
    $depth = ($line.Length - $line.TrimStart().Length) / 2
    if ($depth -le $hiddenDepth) { $hiddenDepth = 999 }
    if ($line -match "HIDDEN" -and $hiddenDepth -eq 999) { $hiddenDepth = $depth; continue }
    if ($hiddenDepth -ne 999) { continue }
    if ($line -match "(0x[0-9a-f]+) (\w*Button) \((-?[\d]+),(-?[\d]+) (\d+)x(\d+)\)(.*)") {
        $x = [int]$matches[3]; $y = [int]$matches[4]; $w = [int]$matches[5]; $h = [int]$matches[6]
        # portrait (x,y) -> landscape: X = 480 - y - h, Y = x; +window chrome (8,31)
        $cx = 480 - $y - $h / 2 + 8; $cy = $x + $w / 2 + 31
        "{0} {1} tap={2:N0},{3:N0} size={4}x{5}{6}" -f $matches[1], $matches[2], $cx, $cy, $h, $w, $matches[7]
    }
}
