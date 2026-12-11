param(
    [string]$Executable = 'target/debug/luna-ui.exe',
    [string]$Evidence = 'evidence/browser-ui',
    [switch]$RealHandoff
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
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
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr window);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, IntPtr process);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out RECT bounds);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out RECT bounds);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr window, int x, int y, int w, int h, bool paint);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);
    [DllImport("oleacc.dll")] public static extern int AccessibleObjectFromWindow(IntPtr window, uint objectId, ref Guid iid, [MarshalAs(UnmanagedType.Interface)] out object accessible);

    public static string Text(IntPtr window) {
        var text = new StringBuilder(16384);
        SendMessage(window, 13, (IntPtr)text.Capacity, text);
        return text.ToString();
    }
    public static string AccessibleName(IntPtr window) {
        Guid iid = new Guid("618736E0-3C3D-11CF-810C-00AA00389B71");
        object accessible;
        if (AccessibleObjectFromWindow(window, unchecked((uint)-4), ref iid, out accessible) != 0 || accessible == null) return "";
        try {
            return (string)accessible.GetType().InvokeMember("accName", System.Reflection.BindingFlags.GetProperty, null, accessible, new object[] { 0 });
        } finally { Marshal.ReleaseComObject(accessible); }
    }
    public static RECT Bounds(IntPtr window) { RECT bounds; GetWindowRect(window, out bounds); return bounds; }
    public static int ClientWidth(IntPtr window) { RECT bounds; GetClientRect(window, out bounds); return bounds.Right; }
    public static void Foreground(IntPtr window) {
        if (SetForegroundWindow(window)) return;
        uint current = GetCurrentThreadId();
        uint foreground = GetWindowThreadProcessId(GetForegroundWindow(), IntPtr.Zero);
        if (foreground == 0 || foreground == current || !AttachThreadInput(current, foreground, true)) return;
        try { BringWindowToTop(window); SetForegroundWindow(window); }
        finally { AttachThreadInput(current, foreground, false); }
    }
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

function Start-Fixture([bool]$AllowHandoffs = $false) {
    $start = [Diagnostics.ProcessStartInfo]::new($executablePath)
    $start.Arguments = '--profile "' + $profilePath + '"'
    if ($AllowHandoffs) { $start.Arguments += ' --official-handoffs' }
    [Diagnostics.Process]::Start($start)
}

function Focus-Fixture($App) {
    Wait-For 'the fixture window' {
        $App.Refresh()
        if ($App.HasExited) { throw "Fixture exited with code $($App.ExitCode)." }
        $App.MainWindowHandle -ne 0
    }
    $handle = $App.MainWindowHandle
    [LunaFixtureWindow]::Foreground($handle)
    Wait-For 'the foreground fixture window' { [LunaFixtureWindow]::GetForegroundWindow() -eq $handle }
    $handle
}

function Close-Fixture($App) {
    if (!$App.HasExited) {
        [void]$App.CloseMainWindow()
        if (!$App.WaitForExit(3000)) { $App.Kill() }
    }
    $App.Dispose()
}

function Name([int]$Id) {
    [Windows.Automation.AutomationElement]::FromHandle((Control $Id)).Current.Name
}

function Focused-Id {
    [Windows.Automation.AutomationElement]::FocusedElement.Current.AutomationId
}

function Fit-Fixture {
    $area = [Windows.Forms.Screen]::FromHandle($window).WorkingArea
    $wide = [Math]::Min([int](860 * $dpi / 96), $area.Width - 24)
    $tall = [Math]::Min([int](590 * $dpi / 96), $area.Height - 24)
    [void][LunaFixtureWindow]::MoveWindow($window, $area.Left + 12, $area.Top + 12, $wide, $tall, $true)
}

$evidencePath = [IO.Path]::GetFullPath((Join-Path (Get-Location) $Evidence))
$null = New-Item -ItemType Directory -Force -Path $evidencePath
$executablePath = (Resolve-Path -LiteralPath $Executable).Path
$profilePath = Join-Path $evidencePath ('profile-' + [guid]::NewGuid())
$process = Start-Fixture $RealHandoff.IsPresent
try {
    $window = Focus-Fixture $process
    $dpi = [LunaFixtureWindow]::GetDpiForWindow($window)
    Fit-Fixture
    $os = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    Write-Output "Windows $($os.DisplayVersion) build $($os.CurrentBuild).$($os.UBR), DPI $dpi"

    if ($RealHandoff) {
        Wait-For 'the initialized test shell' { (Visible 138) -and (Label 'New tab') }
        Start-Sleep -Milliseconds 200
        Click 138
        Wait-For 'the official Agents panel' { (Visible 142) -and (Label 'Opens in your default browser') }
        Click 142
        Wait-For 'Windows accepted the fixed official provider handoff' { Label 'Opened in your default browser' }
        Write-Output 'Windows accepted the default-browser handoff for the fixed ChatGPT URL.'
        return
    }

    Wait-For 'the local new tab' { (Label 'Protected reading') -and (Label 'New tab') -and (Visible 128) }
    Wait-For 'visible address label' { Label 'Address' }
    if ((Name 125) -ceq 'Address' -and (Name 130) -ceq 'Reading area') {
        Write-Output 'Verified the address and reader names through UI Automation.'
    } elseif ([LunaFixtureWindow]::AccessibleName((Control 125)) -ceq 'Address' -and
        [LunaFixtureWindow]::AccessibleName((Control 130)) -ceq 'Reading area') {
        Write-Output 'Verified the address and reader names through Windows Active Accessibility.'
    } else {
        Write-Warning 'The Windows accessibility clients did not expose both custom edit names. Verify control announcements with Narrator.'
    }
    Save-Window '01-new-tab'
    Open-Address 'luna.test'
    Wait-For 'normalized article' { (Text 125) -eq 'https://luna.test/' -and (Label 'Reading in Luna') }
    Keys '^l'
    Keys 'unused.test'
    Keys '{ESC}'
    Wait-For 'reverted address' { (Text 125) -eq 'https://luna.test/' }
    Keys '{F6}'
    Wait-For 'keyboard focus in the reader' { (Focused-Id) -eq '130' }
    Keys '{TAB}'
    Wait-For 'keyboard focus on the link' { (Focused-Id) -eq '129' }
    Keys '{ENTER}'
    Wait-For 'keyboard followed the link' { (Text 125) -eq 'https://luna.test/notes' }
    Keys '%{LEFT}'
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
    Open-Address 'luna.test/notes?topic=offline'
    Wait-For 'narrow consent controls' { (Visible 132) -and (Visible 133) -and (Text 134) -eq 'https://luna.test/notes?topic=offline' }
    Click 133
    Wait-For 'narrow consent cancellation' { !(Visible 134) }
    Write-Output 'Passed keyboard and pointer fixture checks. Screenshots written to the evidence directory.'

    if (Test-Path -LiteralPath $profilePath) { throw 'Browsing created a durable profile before an explicit save.' }
    Fit-Fixture
    Open-Address 'luna.test/notes?topic=offline'
    Click 132
    Keys '^d'
    Wait-For 'saved bookmark indicator' { (Text 137) -match 'Saved' }
    Keys '^d'
    Menu-Item 's'
    Wait-For 'reading preference control' { (Visible 140) -and (Text 140) -match 'Off' }
    Click 140
    Wait-For 'changed reading preference' { (Text 140) -match 'On' }
    Keys '{ESC}'
    Wait-For 'Settings focus returns to Menu' { !(Visible 140) -and (Focused-Id) -eq '131' }
    Click 138
    $sideBySide = ([LunaFixtureWindow]::ClientWidth($window) * 96 / $dpi) -ge 790
    Wait-For 'responsive Agents and disabled local research' {
        (Visible 142) -and (Visible 130) -eq $sideBySide -and (Visible 141) -and
        ![LunaFixtureWindow]::IsWindowEnabled((Control 141)) -and (Label 'Test mode previews')
    }
    Keys '{DOWN}'
    Keys '{ENTER}'
    Wait-For 'fixed offline handoff' { Label 'https://chatgpt.com/' }
    Save-Window '05-agents'
    Keys '{ESC}'
    Wait-For 'Agents focus returns to its button' { !(Visible 142) -and (Focused-Id) -eq '138' }

    $preferences = @(Get-Content -LiteralPath (Join-Path $profilePath 'preferences.txt'))
    if ($preferences.Count -ne 3 -or $preferences[0] -cne 'luna-fixture-ui 1' -or
        $preferences[1] -cne 'large-text=on' -or $preferences[2] -cne "https://luna.test/notes?topic=offline`tField notes") {
        throw 'The persisted profile did not contain exactly the selected preference and bookmark.'
    }
    if (@(Get-ChildItem -LiteralPath $profilePath | Where-Object Name -NotIn @('preferences.txt', 'preferences.lock')).Count -ne 0) {
        throw 'Unexpected files in the fixture profile.'
    }
    Close-Fixture $process
    $process = $null
    $process = Start-Fixture
    $window = Focus-Fixture $process
    Fit-Fixture
    Wait-For 'a fresh session without reopened tabs' { (Text 125) -eq '' -and (Label 'New tab') -and !(Visible 120) -and !(Visible 142) }
    Menu-Item 's'
    Wait-For 'persisted reader preference' { (Visible 140) -and (Text 140) -match 'On' }
    Keys '{ESC}'
    Menu-Item 'b'
    Keys '{DOWN}{ENTER}'
    Wait-For 'reloaded bookmark follows the normal query approval' { (Visible 134) -and (Text 134) -eq 'https://luna.test/notes?topic=offline' }
    Click 132
    Wait-For 'bookmark navigation' { (Text 125) -eq 'https://luna.test/notes?topic=offline' }
    Write-Output 'Passed panel focus, offline handoff, and profile restart checks.'

} finally {
    if ($null -ne $process) { Close-Fixture $process }
}
