# Launch touchHLE with an IPA, perform taps (window-relative x,y), screenshot.
# Usage: .\dev-tap.ps1 -Ipa test_ipas\CarEscape1.ipa -Taps "95,275" -Wait 8 -Gap 4
param(
    [string]$Ipa = "test_ipas\CarEscape1.ipa",
    [string]$Taps = "",
    [int]$Wait = 8,
    [int]$Gap = 4,
    [string]$Out = "shot",
    [int]$GapMs = -1,  # >=0: fast mode, no per-tap focus/screenshot
    [int]$Slow = 1,  # first N taps use the slow (normal) path even in fast mode
    [string]$Burst = "",  # "x,y": tap once more, then grab 25 frames ~60ms apart
    [switch]$DotSource  # leave the process running for the caller
)
$root = "D:\Projects\touchHLE-ios6"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class TH {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  public static bool Focus(IntPtr h) {
    for (int i = 0; i < 10; i++) {
      // Alt tap lifts the foreground lock so SetForegroundWindow is honoured.
      keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero);
      ShowWindow(h, 9); SetForegroundWindow(h);
      System.Threading.Thread.Sleep(150);
      if (GetForegroundWindow() == h) return true;
    }
    return false;
  }
  public struct RECT { public int L, T, R, B; }
}
"@
Get-Process touchHLE -ErrorAction SilentlyContinue | Stop-Process -Force
$env:RUST_BACKTRACE = "1"
$p = Start-Process -FilePath "$root\target\release\touchHLE.exe" -ArgumentList $Ipa -WorkingDirectory $root `
    -RedirectStandardOutput "$root\run_gui.log" -RedirectStandardError "$root\run_gui.err" -PassThru
Start-Sleep $Wait

function Save-Shot($name) {
    if ($p.HasExited) { return }
    $p.Refresh(); $h = $p.MainWindowHandle
    if (-not [TH]::Focus($h)) { "WARN: could not focus touchHLE; skipping $name"; return }
    Start-Sleep -Milliseconds 300
    $r = New-Object TH+RECT; [TH]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T), ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
    $bmp.Save("$root\$name.png")
}

$i = 0
foreach ($t in ($Taps -split ";" | Where-Object { $_ })) {
    if ($p.HasExited) { break }
    if ($GapMs -ge 0 -and $i -ge $Slow) {
        $xy = $t -split ","
        [TH]::SetCursorPos($r.L + [int]$xy[0], $r.T + [int]$xy[1]) | Out-Null
        [TH]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 30
        [TH]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds $GapMs
        $i++; continue
    }
    $p.Refresh(); $h = $p.MainWindowHandle
    if (-not [TH]::Focus($h)) { "WARN: could not focus touchHLE; tap skipped"; continue }
    $r = New-Object TH+RECT; [TH]::GetWindowRect($h, [ref]$r) | Out-Null
    $xy = $t -split ","
    [TH]::SetCursorPos($r.L + [int]$xy[0], $r.T + [int]$xy[1]) | Out-Null
    Start-Sleep -Milliseconds 200
    [TH]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 120
    [TH]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep $Gap
    $i++; Save-Shot "${Out}_$i"
}
if ($i -eq 0) { Save-Shot "${Out}_0" }
if ($Burst -and -not $p.HasExited) {
    $p.Refresh(); $h = $p.MainWindowHandle; [TH]::Focus($h) | Out-Null
    $r = New-Object TH+RECT; [TH]::GetWindowRect($h, [ref]$r) | Out-Null
    $xy = $Burst -split ","
    [TH]::SetCursorPos($r.L + [int]$xy[0], $r.T + [int]$xy[1]) | Out-Null
    [TH]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40
    [TH]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    $frames = for ($f = 0; $f -lt 25; $f++) {
        $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T), ([System.Drawing.Imaging.PixelFormat]::Format24bppRgb)
        [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
        $bmp; Start-Sleep -Milliseconds 60
    }
    $f = 0; foreach ($b in $frames) { $b.Save("$root\${Out}_b$f.png"); $f++ }
}
if (-not $p.HasExited) { $p.Refresh(); "mem: private={0:N0}MB ws={1:N0}MB handles={2}" -f ($p.PrivateMemorySize64/1MB), ($p.WorkingSet64/1MB), $p.HandleCount }
"alive=$(-not $p.HasExited) taps=$i exit=$(if ($p.HasExited) { '{0:X8}' -f $p.ExitCode })"
if (-not $p.HasExited -and -not $DotSource) { Stop-Process -Id $p.Id -Force }
