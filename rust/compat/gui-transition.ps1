param(
    [Parameter(Mandatory = $true)] [string] $Executable,
    [Parameter(Mandatory = $true)] [string] $PythonReference
)

. (Join-Path $PSScriptRoot 'gui-smoke.ps1') -Executable $Executable -HelpersOnly
$rustExe = $exePath
$pythonExe = (Resolve-Path -LiteralPath $PythonReference).Path
$fixture = Join-Path $PSScriptRoot 'transition.py'

function Fixture {
    & py -3.11 -B $fixture @args
    if ($LASTEXITCODE -ne 0) { throw "Fixture command failed: $args" }
}

function New-Profile($case) {
    $script:run = Fixture new $case
    $script:profile = Join-Path $run 'Local'
    $script:game = Join-Path $run 'jeu fictif É'
    $script:root = $null
    Write-Output "Profile: $run"
}

function Open-Rust {
    $script:exePath = $rustExe
    $script:process = Start-Manager
    $script:root = Main-Window $process
    Confirm-Status 'Cochez les mods à installer ou à désinstaller.'
    Confirm-Status $game
}

function Close-Rust {
    Close-Manager
    if (!$process.WaitForExit(7000)) { throw 'Rust failed to close' }
    $script:root = $null
}

function Assert-Selection($name, $expected) {
    $node = Find-Node $name
    $toggle = $node.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern)
    if ($toggle.Current.ToggleState -ne $expected) {
        throw "Unexpected toggle state for $name"
    }
}

function Invoke-EnabledIndex($name, $index) {
    $condition = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::NameProperty, $name
    )
    $node = Wait-Until "enabled control $name at row $index" {
        $root.FindAll([Windows.Automation.TreeScope]::Descendants, $condition) |
            Where-Object { $_.Current.IsEnabled } | Select-Object -Skip $index -First 1
    }
    $node.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Update-Primary {
    # Detected, Primary, Survivor are displayed in this order.
    Invoke-EnabledIndex 'Mettre à jour…' 1
    Confirm-Status 'Primary'
    Invoke-Node 'Choisir un dossier…'
    Select-NativePath (Join-Path $run 'update-payload')
    Invoke-Node 'Mettre à jour'
}

function Remove-Primary {
    Invoke-EnabledIndex 'Retirer de la liste…' 1
    Confirm-Status 'Ce mod est installé. Le désinstaller et le retirer de la liste ?'
    Invoke-Node 'Désinstaller et retirer'
}

function Check-SeedSelection {
    Assert-Selection 'Primary' 'Off'
    Assert-Selection 'Survivor' 'Off'
    Assert-Selection 'Detected' 'Off'
}

function Child-Windows($parent) {
    # The reference executable uses a PyInstaller launcher and a child process.
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($parent.Id)"
    foreach ($id in @($parent.Id) + @($children | ForEach-Object ProcessId)) {
        $app = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($app) { Process-Windows $app }
    }
}

function Close-NativeWindow($window) {
    $handle = [IntPtr] $window.Current.NativeWindowHandle
    $null = [SmokeWindow]::PostMessage($handle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
}

try {
    New-Profile 'app'
    Fixture check $run seed
    Open-Rust
    Check-SeedSelection
    Update-Primary
    Confirm-Status 'Mod mis à jour.'
    Fixture check $run updated
    Remove-Primary
    Confirm-Status 'Mod retiré.'
    Fixture check $run removed
    Close-Rust
    $exePath = $pythonExe
    $previous = Start-Manager
    $pythonWindow = Wait-Until 'Python window reopened after Rust removal' {
        Child-Windows $previous | Where-Object { $_.Current.Name -like 'PowerBattle*' -and $_.Current.ClassName -eq 'TkTopLevel' } |
            Select-Object -First 1
    }
    Fixture check-lock $run held
    Close-NativeWindow $pythonWindow
    if (!$previous.WaitForExit(7000)) { throw 'Python failed to close' }
    Fixture check $run removed
    Write-Output 'OK: original Python app → Rust active update and removal → Python restart'

    foreach ($case in 'interrupted', 'committed') {
        New-Profile $case
        Fixture check $run $case
        Open-Rust
        Check-SeedSelection
        if ($case -eq 'interrupted') {
            Fixture check $run seed
            Update-Primary
            Confirm-Status 'Mod mis à jour.'
        }
        Fixture check $run updated
        Remove-Primary
        Confirm-Status 'Mod retiré.'
        Fixture check $run removed
        Close-Rust
        Write-Output "OK: $case Python journal handled by Rust; subsequent removal restores original"
    }

    New-Profile 'app'
    Open-Rust
    $target = Join-Path $game 'res\replaced.bin'
    $blocked = [IO.File]::Open($target, 'Open', 'Read', 'ReadWrite')
    try {
        Update-Primary
        Confirm-Status 'Mise à jour impossible'
        Fixture check $run seed
        Close-Rust
    } finally {
        $blocked.Dispose()
    }
    Open-Rust
    Fixture check $run seed
    Update-Primary
    Confirm-Status 'Mod mis à jour.'
    Fixture check $run updated
    Close-Rust
    Write-Output 'OK: Windows denies replacement; rollback preserves v1 and update works after restart'

    New-Profile 'app'
    Fixture external-edit $run
    Open-Rust
    Update-Primary
    Confirm-Status 'Fichier modifié hors du gestionnaire : res/replaced.bin'
    Invoke-Node 'OK'
    Remove-Primary
    Confirm-Status 'Fichier modifié hors du gestionnaire : res/replaced.bin'
    Close-Rust
    Fixture check $run external
    Write-Output 'OK: external bytes protected during update and removal'

    New-Profile 'app'
    $exePath = $pythonExe
    $previous = Start-Manager
    $pythonWindow = Wait-Until 'Python main window' {
        Child-Windows $previous | Where-Object { $_.Current.Name -like 'PowerBattle*' -and $_.Current.ClassName -eq 'TkTopLevel' } |
            Select-Object -First 1
    }
    Fixture check-lock $run held
    $exePath = $rustExe
    $process = Start-Manager
    $root = Main-Window $process
    Confirm-Status 'Cannot open the profile'
    Confirm-Status 'The mod manager is already open for this profile.'
    Fixture check $run seed
    Close-Rust
    Close-NativeWindow $pythonWindow
    if (!$previous.WaitForExit(7000)) { throw 'Python failed to close' }
    Fixture check-lock $run free
    Open-Rust
    Fixture check-lock $run held
    $exePath = $pythonExe
    $previous = Start-Manager
    $notice = 'Le gestionnaire est déjà ouvert.'
    try {
        $pythonDialog = Wait-Until 'Python profile-lock notice' {
            foreach ($window in (Child-Windows $previous)) {
                if (Child-ByName $window $notice) { return $window }
            }
        }
    } catch {
        Child-Windows $previous | ForEach-Object {
            Write-Output ("Python window: {0} [{1}]" -f $_.Current.Name, $_.Current.ClassName)
            $_.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
                ForEach-Object { Write-Output ("  {0} [{1}]" -f $_.Current.Name, $_.Current.ClassName) }
        }
        throw
    }
    $ok = Child-ByName $pythonDialog 'OK'
    $ok.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    if (!$previous.WaitForExit(7000)) { throw 'Python failed to exit after lock notice' }
    Fixture check $run seed
    Close-Rust
    Fixture check-lock $run free
    Write-Output 'OK: the original Python executable and Rust honor the same exclusive lock in both directions'
    Write-Output "SHA-256: $((Get-FileHash -LiteralPath $rustExe).Hash)"
} finally {
    if ($process -and !$process.HasExited) {
        Close-Manager
        if (!$process.WaitForExit(3000)) { $process.Kill() }
    }
    if ($previous -and !$previous.HasExited) {
        Child-Windows $previous | ForEach-Object { Close-NativeWindow $_ }
        $null = $previous.WaitForExit(7000)
    }
}
