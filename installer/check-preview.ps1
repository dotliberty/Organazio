param(
    [Parameter(Mandatory=$true)][string]$Setup,
    [Parameter(Mandatory=$true)][string]$Output,
    [int]$ExistingProcessId = 0
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class OrganazioPreviewProbe {
    public delegate bool EnumCallback(IntPtr hwnd, IntPtr data);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr hwnd, EnumCallback callback, IntPtr data);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Bounds bounds);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int length);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool GetLayeredWindowAttributes(IntPtr hwnd, out uint key, out byte alpha, out uint flags);
    [StructLayout(LayoutKind.Sequential)] public struct Bounds { public int Left, Top, Right, Bottom; }
}
'@
$process = if ($ExistingProcessId) {
    Get-Process -Id $ExistingProcessId
} else {
    Start-Process -FilePath $Setup -ArgumentList '--preview' -PassThru
}
if ($process.Path -ne [IO.Path]::GetFullPath($Setup)) { throw 'Refusing to inspect another executable' }
if (-not $process.WaitForInputIdle(10000)) { throw 'Preview did not become ready' }
# GDI+ may create an internal window before the setup's main window exists.
# Wait only for this process's UI readiness, with a fixed five-second limit.
$deadline = [DateTime]::UtcNow.AddSeconds(5)
do {
    $process.Refresh()
    if ($process.HasExited) { throw 'Preview exited before its main window appeared' }
    $window = $process.MainWindowHandle
    if ($window -ne [IntPtr]::Zero) { break }
    [Threading.Thread]::Sleep(50)
} while ([DateTime]::UtcNow -lt $deadline)
if ($window -eq [IntPtr]::Zero) { throw 'Preview window was not found' }
[uint32]$owner = 0
[void][OrganazioPreviewProbe]::GetWindowThreadProcessId($window, [ref]$owner)
if ($owner -ne $process.Id) { throw 'Refusing to inspect another process window' }
$bounds = New-Object OrganazioPreviewProbe+Bounds
[void][OrganazioPreviewProbe]::GetWindowRect($window, [ref]$bounds)
$bitmap = New-Object System.Drawing.Bitmap ($bounds.Right-$bounds.Left), ($bounds.Bottom-$bounds.Top)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$dc = $graphics.GetHdc()
try {
    if (-not [OrganazioPreviewProbe]::PrintWindow($window, $dc, 0)) { throw 'Preview rendering failed' }
} finally {
    $graphics.ReleaseHdc($dc)
    $graphics.Dispose()
}
try {
    $Output = [System.IO.Path]::GetFullPath($Output)
    [void][System.IO.Directory]::CreateDirectory((Split-Path -Parent $Output))
    [uint32]$key = 0; [byte]$alpha = 0; [uint32]$flags = 0
    if ([OrganazioPreviewProbe]::GetLayeredWindowAttributes($window,[ref]$key,[ref]$alpha,[ref]$flags) -and ($flags -band 1)) {
        $bitmap.MakeTransparent([System.Drawing.Color]::FromArgb(($key -band 255),(($key -shr 8) -band 255),(($key -shr 16) -band 255)))
    }
    $bitmap.Save($Output, [System.Drawing.Imaging.ImageFormat]::Png)
} finally { $bitmap.Dispose() }
$controls = [System.Collections.Generic.List[object]]::new()
$callback = [OrganazioPreviewProbe+EnumCallback]{
    param($hwnd,$data)
    $text = [System.Text.StringBuilder]::new(1024)
    [void][OrganazioPreviewProbe]::GetWindowText($hwnd,$text,$text.Capacity)
    $controlBounds = New-Object OrganazioPreviewProbe+Bounds
    [void][OrganazioPreviewProbe]::GetWindowRect($hwnd,[ref]$controlBounds)
    $controls.Add([pscustomobject]@{
        Id = [OrganazioPreviewProbe]::GetDlgCtrlID($hwnd)
        Text = $text.ToString()
        X = $controlBounds.Left-$bounds.Left
        Y = $controlBounds.Top-$bounds.Top
        Width = $controlBounds.Right-$controlBounds.Left
        Height = $controlBounds.Bottom-$controlBounds.Top
    })
    return $true
}
[void][OrganazioPreviewProbe]::EnumChildWindows($window,$callback,[IntPtr]::Zero)
[pscustomobject]@{ ProcessId=$process.Id; Executable=$process.Path; PreviewImage=$Output; Controls=$controls } | ConvertTo-Json -Depth 4
# Leave the explicitly non-installing preview open for the owner's inspection.
