# Like dev-tap.ps1, but needs no foreground window: clicks are posted as
# window messages and screenshots use PrintWindow. Works with the display
# asleep/locked-out of focus. Taps are window-relative x,y like dev-tap.
# Usage: .\dev-ptap.ps1 -Ipa test_ipas\CE6.ipa -Taps "248,188;248,234" -Out ce6 [-Wait 15] [-Gap 4]
param([string]$Ipa, [string]$Taps = "", [int]$Wait = 15, [double]$Gap = 4, [string]$Out = "ptap")
$root = "D:\Projects\touchHLE-ios6"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class PT {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  public struct RECT { public int L, T, R, B; }
  public struct POINT { public int X, Y; }
}
"@
Get-Process touchHLE -ErrorAction SilentlyContinue | Stop-Process -Force
$env:RUST_BACKTRACE = "1"
$p = Start-Process -FilePath "$root\target\release\touchHLE.exe" -ArgumentList $Ipa -WorkingDirectory $root `
    -RedirectStandardOutput "$root\run_gui.log" -RedirectStandardError "$root\run_gui.err" -PassThru
Start-Sleep $Wait

function Get-Win { $p.Refresh(); $p.MainWindowHandle }
function Save-Shot($name) {
    if ($p.HasExited) { return }
    $h = Get-Win; $r = New-Object PT+RECT; [PT]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
    [PT]::PrintWindow($h, $dc, 2) | Out-Null
    $g.ReleaseHdc($dc); $g.Dispose(); $bmp.Save("$root\$name.png")
}
$i = 0
foreach ($t in ($Taps -split ";" | Where-Object { $_ })) {
    if ($p.HasExited) { break }
    $h = Get-Win
    $r = New-Object PT+RECT; [PT]::GetWindowRect($h, [ref]$r) | Out-Null
    $o = New-Object PT+POINT; [PT]::ClientToScreen($h, [ref]$o) | Out-Null
    $xy = $t -split ","
    $cx = [int]$xy[0] - ($o.X - $r.L); $cy = [int]$xy[1] - ($o.Y - $r.T)
    $l = [IntPtr](($cy -shl 16) -bor ($cx -band 0xffff))
    [PT]::PostMessage($h, 0x200, [IntPtr]0, $l) | Out-Null
    Start-Sleep -Milliseconds 80
    [PT]::PostMessage($h, 0x201, [IntPtr]1, $l) | Out-Null
    Start-Sleep -Milliseconds 120
    [PT]::PostMessage($h, 0x202, [IntPtr]0, $l) | Out-Null
    Start-Sleep -Milliseconds ([int]($Gap * 1000))
    $i++; Save-Shot "${Out}_$i"
}
if ($i -eq 0) { Save-Shot "${Out}_0" }
"alive=$(-not $p.HasExited) taps=$i"
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
