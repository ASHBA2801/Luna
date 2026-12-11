param(
    [string]$Executable = 'target/debug/luna-ui.exe',
    [string]$Evidence = 'evidence/browser-ui'
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class LunaFixtureWindow {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr window, int id);
    [DllImport("user32.dll")] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, IntPtr title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr window, uint msg, IntPtr length, StringBuilder buffer);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT bounds);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window, int x, int y, int w, int h, bool paint);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);

    public static string Text(IntPtr window) {
        var text = new StringBuilder(16384);
        SendMessage(window, 13, (IntPtr)text.Capacity, text);
        return text.ToString();
    }
    public static RECT Bounds(IntPtr window) { RECT bounds; GetWindowRect(window, out bounds); return bounds; }
    public static bool HasVisibleLabel(IntPtr parent, string value) {
        IntPtr child = IntPtr.Zero;
        while ((child = FindWindowEx(parent, child, "Static", IntPtr.Zero)) != IntPtr.Zero) {
            if (IsWindowVisible(child) && Text(child).Contains(value)) return true;
        }
        return false;
    }
    public static void Click(IntPtr window) {
        RECT r = Bounds(window);
        SetCursorPos((r.Left + r.Right) / 2, (r.Top + r.Bottom) / 2);
        mouse_event(2, 0, 0, 0, UIntPtr.Zero);
        mouse_event(4, 0, 0, 0, UIntPtr.Zero);
    }
}
'@
[void][LunaFixtureWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))

function Wait-For([string]$Check, [scriptblock]$Condition) {
    for ($attempt = 0; $attempt -lt 60; $attempt++) {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 50
    }
    throw "Timed out waiting for $Check"
}

function Control([int]$Id) { [LunaFixtureWindow]::GetDlgItem($window, $Id) }
function Text([int]$Id) { [LunaFixtureWindow]::Text((Control $Id)) }
function Visible([int]$Id) { [LunaFixtureWindow]::IsWindowVisible((Control $Id)) }
function Label([string]$Value) { [LunaFixtureWindow]::HasVisibleLabel($window, $Value) }

function Keys([string]$Keys) {
    if ([LunaFixtureWindow]::GetForegroundWindow() -ne $window) { throw 'Fixture window lost the foreground.' }
    [Windows.Forms.SendKeys]::SendWait($Keys)
    Start-Sleep -Milliseconds 100
}

function Click([int]$Id) {
    if (!(Visible $Id)) { throw "Control $Id is hidden." }
    [LunaFixtureWindow]::Click((Control $Id))
    Start-Sleep -Milliseconds 150
}

function Open-Address([string]$Address) {
    Keys '^l'
    Keys $Address
    Keys '{ENTER}'
}

function Menu-Item([string]$Mnemonic) {
    Click 131
    Keys $Mnemonic
}

function Save-Window([string]$Name) {
    $r = [LunaFixtureWindow]::Bounds($window)
    $bitmap = [Drawing.Bitmap]::new($r.Right - $r.Left, $r.Bottom - $r.Top)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $dc = $graphics.GetHdc()
        try { $printed = [LunaFixtureWindow]::PrintWindow($window, $dc, 2) }
        finally { $graphics.ReleaseHdc($dc) }
        if (!$printed) { throw 'Windows could not capture the fixture window.' }
        $bitmap.Save((Join-Path $evidencePath "$Name.png"), [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $graphics.Dispose()
        $bitmap.Dispose()
    }
}

$evidencePath = [IO.Path]::GetFullPath((Join-Path (Get-Location) $Evidence))
$null = New-Item -ItemType Directory -Force -Path $evidencePath
$process = [Diagnostics.Process]::Start((Resolve-Path -LiteralPath $Executable).Path)
try {
    Wait-For 'the fixture window' {
        $process.Refresh()
        if ($process.HasExited) { throw "Fixture exited with code $($process.ExitCode)." }
        $process.MainWindowHandle -ne 0
    }
    $window = $process.MainWindowHandle
    [void][LunaFixtureWindow]::SetForegroundWindow($window)
    Wait-For 'the foreground fixture window' { [LunaFixtureWindow]::GetForegroundWindow() -eq $window }
    $dpi = [LunaFixtureWindow]::GetDpiForWindow($window)
    $area = [Windows.Forms.Screen]::FromHandle($window).WorkingArea
    $wide = [Math]::Min([int](860 * $dpi / 96), $area.Width - 24)
    $tall = [Math]::Min([int](590 * $dpi / 96), $area.Height - 24)
    [void][LunaFixtureWindow]::MoveWindow($window, $area.Left + 12, $area.Top + 12, $wide, $tall, $true)
    $os = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    Write-Output "Windows $($os.DisplayVersion) build $($os.CurrentBuild).$($os.UBR), DPI $dpi"

    Wait-For 'the local new tab' { (Label 'Protected reading') -and (Label 'New tab') -and (Visible 128) }
    Save-Window '01-new-tab'
    Open-Address 'luna.test'
    Wait-For 'normalized article' { (Text 125) -eq 'https://luna.test/' -and (Label 'Reading in Luna') }
    Keys '^l'
    Keys 'unused.test'
    Keys '{ESC}'
    Wait-For 'reverted address' { (Text 125) -eq 'https://luna.test/' }
    Click 129
    Wait-For 'linked document' { (Text 125) -eq 'https://luna.test/notes' }
    Keys '%{LEFT}'
    Wait-For 'retained history' { (Text 125) -eq 'https://luna.test/' }
    Keys '^f'
    Keys 'Luna'
    Wait-For 'find results' { Label '1 of 2' }
    Keys '{ENTER}'
    Wait-For 'next match' { Label '2 of 2' }
    Keys '{ESC}'
    Keys '%{RIGHT}'
    Wait-For 'forward retained history' { (Text 125) -eq 'https://luna.test/notes' }
    Menu-Item 'u'
    Wait-For 'unloaded page' { (Visible 135) -and (Text 135) -eq 'Reload to restore' }
    Keys '%{LEFT}'
    Keys '%{RIGHT}'
    Wait-For 'evicted history' { (Text 135) -eq 'Reload to restore' }
    Click 135
    Wait-For 'restored document' { (Visible 129) -and (Text 129) -eq 'Return to the article' }
    Open-Address 'not an address'
    Wait-For 'address guidance' { Label 'Enter an HTTPS address' }

    Open-Address 'luna.test/notes?topic=offline'
    Wait-For 'exact query consent' { (Visible 134) -and (Text 134) -eq 'https://luna.test/notes?topic=offline' }
    Save-Window '02-query-consent'
    Keys '{ESC}'
    Click 136
    Wait-For 'canceled query count' { (Label 'Queries  0') -and !(Label 'topic=offline') }
    Click 136
    Open-Address 'luna.test/notes?topic=offline'
    Click 132
    Click 136
    Wait-For 'single query dispatch' { Label 'Queries  1' }
    Click 136
    Open-Address 'luna.test/redirect'
    Wait-For 'same-origin prompt' { (Text 134) -eq 'https://luna.test/notes' }
    Click 133
    Click 136
    Wait-For 'canceled redirect count' { Label 'Redirect targets  0' }
    Click 136
    Open-Address 'luna.test/cross-origin'
    Wait-For 'cross-origin prompt' { (Text 134) -eq 'https://other.luna.test/notes' }
    Click 132
    Wait-For 'redirect destination' { (Text 125) -eq 'https://other.luna.test/notes' }
    Click 136
    Wait-For 'single redirect target dispatch' { Label 'Redirect targets  1' }
    Click 136

    Open-Address 'luna.test/delay'
    Wait-For 'loading action' { (Text 124) -eq 'Stop' }
    Click 124
    Keys '^t'
    Open-Address 'luna.test/delay'
    Keys '^w'
    Menu-Item 'r'
    Menu-Item 'r'
    Click 136
    Wait-For 'two ignored results' { (Label 'Ignored results  2') -and (Text 125) -eq 'https://other.luna.test/notes' }
    Write-Output 'Fixture counters passed: canceled query 0, approved query 1, canceled redirect 0, approved redirect target 1, discarded late results 2.'
    Save-Window '03-protection'
    Click 136

    Open-Address 'luna.test/failure'
    Wait-For 'failed recovery' { (Label 'could not load') -and (Text 135) -eq 'Retry' }
    Open-Address 'luna.test/unsupported'
    Wait-For 'unsupported recovery' { (Label 'unsupported content') -and (Visible 135) }
    Open-Address 'luna.test/blocked'
    Wait-For 'blocked recovery' { Label 'outside the bundled test pages' }
    Click 135
    Wait-For 'recovered article' { (Text 125) -eq 'https://luna.test/' }
    Menu-Item '5'
    Wait-For 'tab overflow' { (Visible 120) -and (Visible 121) }
    Keys '^+{TAB}'
    Open-Address 'luna.test/notes'
    Keys '^{TAB}'
    Wait-For 'independent neighboring tab' { (Text 125) -eq '' }
    Keys '^+{TAB}'
    Wait-For 'previous tab retains its page' { (Text 125) -eq 'https://luna.test/notes' }
    $scale = $dpi / 96
    $rect = [LunaFixtureWindow]::Bounds($window)
    [void][LunaFixtureWindow]::MoveWindow($window, $rect.Left, $rect.Top, [int](360 * $scale), [int](540 * $scale), $true)
    Wait-For 'narrow toolbar' { (Visible 121) -and (Visible 136) }
    Keys '{F6}'
    Keys '+{F6}'
    Save-Window '04-narrow-overflow'
    Write-Output 'Passed keyboard and pointer fixture checks. Screenshots written to the evidence directory.'
} finally {
    if (!$process.HasExited) {
        [void]$process.CloseMainWindow()
        if (!$process.WaitForExit(3000)) { $process.Kill() }
    }
    $process.Dispose()
}
