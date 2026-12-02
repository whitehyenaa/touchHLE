# Random-walk explorer: each step triggers a view dump (tap on the text bar),
# reads the visible buttons and taps one at random (biased to arrow-sized
# ones, which change scenes). Reports a crash with the last log lines.
# Usage: .\dev-explore.ps1 -Ipa test_ipas\CE1n4.ipa -Setup "248,188;356,263;189,256" -Steps 150
param(
    [string]$Ipa = "test_ipas\CE1n4.ipa",
    [string]$Setup = "248,188;356,263;189,256",
    [int]$Steps = 150,
    [int]$StepMs = 900,
    [string]$Neutral = "150,327",
    [int]$Seed = 1
)
$root = "D:\Projects\touchHLE-ios6"
$env:TOUCHHLE_DUMP_VIEWS = "1"  # the walk reads buttons from these dumps
. "$root\dev-tap.ps1" -Ipa $Ipa -Taps $Setup -Wait 15 -Gap 4 -Out explore -DotSource | Out-Null
$rng = New-Object System.Random $Seed
$err = "$root\run_gui.err"

function Tap($xy) {
    $p.Refresh(); $h = $p.MainWindowHandle
    [TH]::Focus($h) | Out-Null
    $r = New-Object TH+RECT; [TH]::GetWindowRect($h, [ref]$r) | Out-Null
    $x, $y = $xy -split ","
    [TH]::SetCursorPos($r.L + [int]$x, $r.T + [int]$y) | Out-Null
    Start-Sleep -Milliseconds 60
    [TH]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 80
    [TH]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
}

$script:errPos = 0
function NewLog {
    # Only the bytes appended since the last call (the log grows to many MB).
    $fs = [System.IO.File]::Open($err, 'Open', 'Read', 'ReadWrite,Delete')
    try {
        [void]$fs.Seek($script:errPos, 'Begin')
        $text = (New-Object System.IO.StreamReader $fs).ReadToEnd()
        $script:errPos = $fs.Length
    } finally { $fs.Close() }
    $text -split "`n"
}
function VisibleButtons($chunk) {
    $l = @($chunk | Where-Object { $_ -like "*ui_touch: *" } | ForEach-Object { $_.TrimEnd() -replace '^touchHLE::frameworks::uikit::ui_touch: ', '' })
    $idx = @(for ($k = 0; $k -lt $l.Count; $k++) { if ($l[$k] -match "UIWindow") { $k } })
    if (-not $idx) { return @() }
    $hiddenDepth = 999
    foreach ($line in $l[$idx[-1]..($l.Count - 1)]) {
        $depth = ($line.Length - $line.TrimStart().Length) / 2
        if ($depth -le $hiddenDepth) { $hiddenDepth = 999 }
        if ($line -match "HIDDEN|alpha=0\.00" -and $hiddenDepth -eq 999) { $hiddenDepth = $depth; continue }
        if ($hiddenDepth -ne 999) { continue }
        if ($line -match "\w*Button \((-?[\d]+),(-?[\d]+) (\d+)x(\d+)\)") {
            $x = [int]$matches[1]; $y = [int]$matches[2]; $w = [int]$matches[3]; $h = [int]$matches[4]
            $cx = [int]($y + $h / 2 + 8); $cy = [int](320 - $x - $w / 2 + 31)
            if ($cx -lt 10 -or $cx -gt 478 -or $cy -lt 40 -or $cy -gt 345) { continue }
            if ($cx -gt 400) { continue } # tools/inventory bar
            [pscustomobject]@{ X = $cx; Y = $cy; Small = ($w -le 90 -and $h -le 90) }
        }
    }
}

$visited = @{}; $quiet = 0
for ($s = 0; $s -lt $Steps -and -not $p.HasExited; $s++) {
    Tap $Neutral; Start-Sleep -Milliseconds 500
    $chunk = NewLog
    if ($chunk -match "Freeze detector: no frame") { "FROZE (guest) at step $s"; break }
    # A tap always dumps the view tree; no new output twice running = hung host.
    if (-not ($chunk -match "\S")) { $quiet++ } else { $quiet = 0 }
    if ($quiet -ge 2) {
        "HUNG at step $s; attaching cdb"
        Copy-Item $err "$root\hang.err" -Force
        $cdb = (Get-AppxPackage Microsoft.WinDbg* | Select-Object -First 1).InstallLocation + "\amd64\cdb.exe"
        & $cdb -pv -p $p.Id -y "$root\target\release" -c "~*k 50; q" > "$root\hang_stack.txt" 2>&1
        break
    }
    $btns = @(VisibleButtons $chunk)
    if ($btns.Count -eq 0) { Start-Sleep -Milliseconds $StepMs; continue }
    $small = @($btns | Where-Object Small)
    $pool = if ($small.Count -and $rng.NextDouble() -lt 0.7) { $small } else { $btns }
    $b = $pool[$rng.Next($pool.Count)]
    Tap "$($b.X),$($b.Y)"
    Start-Sleep -Milliseconds $StepMs
}
$scenes = @(Select-String -Path $err -Pattern 'SCENE (\w+?)ViewController|NSClassFromString\("Ce\d(\w+)ViewController' | ForEach-Object { ($_.Matches[0].Groups[1].Value + $_.Matches[0].Groups[2].Value) } | Select-Object -Unique)
"steps=$s scenes=$($scenes.Count): $($scenes -join ' ')"
Select-String -Path $err -Pattern "Freeze detector|^  thread " | Select-Object -First 12 | ForEach-Object Line
if ($p.HasExited) {
    "CRASHED exit={0:X8}" -f $p.ExitCode
    Get-Content $err | Select-String "panicked|overflow|STATUS|error" -Context 0, 2 | Select-Object -First 4
    Get-Content $err -Tail 8
} else {
    $p.Refresh(); "alive; ws={0:N0}MB handles={1}" -f ($p.WorkingSet64 / 1MB), $p.HandleCount
    Stop-Process -Id $p.Id -Force
}
