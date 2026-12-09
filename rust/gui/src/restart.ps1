$ErrorActionPreference = 'Stop'
$target = $env:BMM_TARGET
$download = $env:BMM_DOWNLOAD
$stage = [IO.Path]::GetDirectoryName($download)
$backup = [IO.Path]::Combine($stage, 'previous.exe')
$swapped = $false
try {
    $parent = Get-Process -Id $env:BMM_PARENT -ErrorAction SilentlyContinue
    if ($parent -and -not $parent.WaitForExit(60000)) { throw 'Application still running.' }
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $env:BMM_DIGEST) {
        throw 'SHA-256 mismatch.'
    }
    [IO.File]::Replace($download, $target, $backup)
    $swapped = $true
    [Diagnostics.Process]::Start($target) | Out-Null
} catch {
    $reason = $_.Exception.Message
    if ($swapped -and [IO.File]::Exists($backup)) {
        try { [IO.File]::Replace($backup, $target, $download) } catch { $reason += [Environment]::NewLine + $backup }
    }
    Add-Type -AssemblyName System.Windows.Forms
    $message = if ($env:BMM_LANG -eq 'fr') { 'Mise à jour interrompue.' } else { 'Update interrupted.' }
    [Windows.Forms.MessageBox]::Show(($message + [Environment]::NewLine + $reason), 'Battle Mod Manager') | Out-Null
    return
} finally {
    [IO.File]::Delete($download)
    if (-not [IO.File]::Exists($backup)) { [IO.Directory]::Delete($stage) }
}
[IO.File]::Delete($backup)
[IO.Directory]::Delete($stage)
