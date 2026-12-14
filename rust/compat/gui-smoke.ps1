param(
    [Parameter(Mandatory = $true)]
    [string] $Executable,
    [switch] $HelpersOnly
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SmokeWindow {
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr wp, IntPtr lp);
}
'@
$exePath = (Resolve-Path -LiteralPath $Executable).Path
$workspace = Join-Path $PSScriptRoot ('.runs\gui-smoke-' + [Guid]::NewGuid().ToString('N'))
$game = Join-Path $workspace 'Game'
$mods = Join-Path $workspace 'Sources'
$profile = Join-Path $workspace 'Isolated LocalAppData'
$watch = Join-Path $workspace 'Watched'
$alpha = Join-Path $mods 'Alpha'
$update = Join-Path $mods 'Alpha2'
$rival = Join-Path $mods 'Rival'
$rivalZip = Join-Path $mods 'Rival.zip'
$shared = Join-Path $game 'res\shared.bin'
$extra = Join-Path $game 'res\extra.bin'

function Write-Fixture($path, $value) {
    [IO.Directory]::CreateDirectory((Split-Path -Parent $path)) | Out-Null
    [IO.File]::WriteAllText($path, $value)
}

function Assert-Content($path, $expected) {
    if ([IO.File]::ReadAllText($path) -cne $expected) {
        throw "Unexpected contents of $path"
    }
}

function Assert-Absent($path) {
    if (Test-Path -LiteralPath $path) { throw "File should be absent: $path" }
}

function Wait-Until($description, [scriptblock] $find, $seconds = 14) {
    $end = [DateTime]::UtcNow.AddSeconds($seconds)
    do {
        try {
            $item = & $find
            if ($item) { return $item }
        } catch [System.Windows.Automation.ElementNotAvailableException] {}
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $end)
    throw "Timeout: $description"
}

function Start-Manager {
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $exePath
    $psi.UseShellExecute = $false
    $psi.EnvironmentVariables['LOCALAPPDATA'] = $profile
    $scratch = Join-Path (Split-Path -Parent $profile) 'scratch'
    [IO.Directory]::CreateDirectory($scratch) | Out-Null
    $psi.EnvironmentVariables['TMP'] = $scratch
    $psi.EnvironmentVariables['TEMP'] = $scratch
    $process = [Diagnostics.Process]::Start($psi)
    return $process
}

function Process-Windows($process) {
    [Windows.Automation.AutomationElement]::RootElement.FindAll(
        [Windows.Automation.TreeScope]::Children,
        [Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::ProcessIdProperty, $process.Id
        )
    )
}

function Main-Window($process) {
    Wait-Until "main window for process $($process.Id)" {
        if ($process.HasExited) { throw "Manager exited: $($process.ExitCode)" }
        Process-Windows $process | Where-Object {
            $_.Current.Name -eq 'Battle Mod Manager' -and $_.Current.ClassName -ne '#32770'
        } | Select-Object -First 1
    }
}

function Child-ByName($root, $name) {
    $condition = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::NameProperty, $name
    )
    $root.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition)
}

function Find-Node($name) {
    Wait-Until "control $name" { Child-ByName $script:root $name }
}

function Invoke-Node($name) {
    $node = Wait-Until "enabled control $name" {
        $candidate = Child-ByName $script:root $name
        if ($candidate -and $candidate.Current.IsEnabled) { $candidate }
    }
    # AccessKit exposes selectable buttons (including tabs) as toggles.
    $pattern = $null
    if ($node.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
        $pattern.Invoke()
    } elseif ($node.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) {
        $pattern.Toggle()
    } else {
        throw "Cannot activate control: $name"
    }
}

function Toggle-Node($name) {
    $node = Find-Node $name
    $node.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Toggle()
}

function Open-Details($name) {
    $button = Wait-Until "details for $name" {
        $script:root.FindAll([Windows.Automation.TreeScope]::Descendants,
            [Windows.Automation.PropertyCondition]::new(
                [Windows.Automation.AutomationElement]::NameProperty, $name
            )) | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button } | Select-Object -First 1
    }
    $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Select-NativePath($path) {
    $dialog = Wait-Until "Windows file picker" {
        $script:root.FindFirst(
            [Windows.Automation.TreeScope]::Descendants,
            [Windows.Automation.PropertyCondition]::new(
                [Windows.Automation.AutomationElement]::ClassNameProperty, '#32770'
            )
        )
    }
    $field = Wait-Until "file picker name field" {
        $dialog.FindAll([Windows.Automation.TreeScope]::Descendants,
            [Windows.Automation.PropertyCondition]::new(
                [Windows.Automation.AutomationElement]::ControlTypeProperty,
                [Windows.Automation.ControlType]::Edit
            )
        ) | Where-Object {
            $_.Current.AutomationId -eq '1152' -or
            $_.Current.Name -match '^File name|^Nom du (fichier|dossier)|^Folder|^Dossier'
        } | Select-Object -First 1
    }
    $field.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($path)
    $submit = $dialog.FindFirst(
        [Windows.Automation.TreeScope]::Descendants,
        [Windows.Automation.AndCondition]::new(
            [Windows.Automation.PropertyCondition]::new(
                [Windows.Automation.AutomationElement]::AutomationIdProperty, '1'
            ),
            [Windows.Automation.PropertyCondition]::new(
                [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button
            )
        )
    )
    if (!$submit) { throw 'Cannot find file picker confirmation button' }
    $submit.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Confirm-Status($name) {
    Find-Node $name | Out-Null
}

function Restart-Manager {
    Close-Manager
    if (!$script:process.WaitForExit(7000)) { throw 'Manager failed to close' }
    $script:process = Start-Manager
    $script:root = Main-Window $script:process
}

function Close-Manager {
    if ($script:root) {
        $hwnd = [IntPtr]$script:root.Current.NativeWindowHandle
        $null = [SmokeWindow]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
    }
}

if ($HelpersOnly) { return }

Write-Fixture $shared 'vanilla'
Write-Fixture (Join-Path $alpha 'files\res\shared.bin') 'alpha-v1'
Write-Fixture (Join-Path $alpha 'files\res\extra.bin') 'alpha-only'
Write-Fixture (Join-Path $alpha 'README.fr.md') '# Alpha FR'
Write-Fixture (Join-Path $rival 'README.md') '# Rival ZIP'
Write-Fixture (Join-Path $update 'files\res\shared.bin') 'alpha-v2'
Write-Fixture (Join-Path $rival 'files\res\shared.bin') 'rival'
[IO.Directory]::CreateDirectory((Join-Path $game 'alternate')) | Out-Null
[IO.Directory]::CreateDirectory($watch) | Out-Null
Compress-Archive -LiteralPath $rival -DestinationPath $rivalZip

try {
    $process = Start-Manager
    $root = Main-Window $process
    Invoke-Node 'Choose game folder…'
    Select-NativePath $game
    Confirm-Status $game
    Confirm-Status 'Refresh catalog'
    Invoke-Node 'Language'
    Invoke-Node 'Français'
    Invoke-Node 'Mods locaux'
    Confirm-Status 'Aucun répertoire ajouté.'
    Write-Output 'OK: English launch, native game chooser and French language switching'

    Invoke-Node 'Ajouter un mod…'
    Invoke-Node 'Choisir un dossier…'
    Select-NativePath $alpha
    Confirm-Status 'Remplacement — res/shared.bin'
    Confirm-Status 'Ajout — res/extra.bin'
    Invoke-Node 'Ajouter à la liste'
    Confirm-Status 'Mod ajouté à la liste. Cochez-le puis cliquez sur Installer.'
    Assert-Content $shared 'vanilla'
    Assert-Absent $extra
    Open-Details 'Alpha'
    Confirm-Status 'Alpha FR'
    if ((Find-Node 'Installer').Current.IsEnabled) { throw 'Opening details selected the mod' }
    Invoke-Node 'Fermer la fiche'
    Toggle-Node 'Alpha'
    Confirm-Status 'Inactif dans le gestionnaire'
    Invoke-Node 'Retirer de la liste…'
    Confirm-Status 'Retirer ce mod de la liste ? Aucun fichier du jeu ne sera modifié.'
    Invoke-Node 'Annuler'
    Invoke-Node 'Installer'
    Confirm-Status 'Sélection appliquée. Mods actifs : 1. Fichiers modifiés : 2.'
    Assert-Content $shared 'alpha-v1'
    Assert-Content $extra 'alpha-only'
    Write-Output 'OK: folder preview, catalogue-only add, check and apply'

    Invoke-Node 'Ajouter un mod…'
    Invoke-Node 'Choisir un ZIP…'
    Select-NativePath $rivalZip
    Confirm-Status 'Remplacement — res/shared.bin'
    Invoke-Node 'Changer la cible…'
    Select-NativePath (Join-Path $game 'alternate')
    Confirm-Status 'Ajout — alternate/res/shared.bin'
    Invoke-Node 'Changer la cible…'
    Select-NativePath $game
    Confirm-Status 'Remplacement — res/shared.bin'
    Invoke-Node 'Ajouter à la liste'
    Open-Details 'Rival'
    Confirm-Status 'Rival ZIP'
    Invoke-Node 'Fermer la fiche'
    Toggle-Node 'Rival'
    Confirm-Status 'Ces mods ne peuvent pas être installés ensemble :'
    Confirm-Status 'res/shared.bin : Alpha / Rival'
    if ((Find-Node 'Installer').Current.IsEnabled) { throw 'Install should be disabled on conflicts' }
    Write-Output 'OK: ZIP preview, destination remapping, conflict with an unchecked active mod'

    Toggle-Node 'Alpha'
    Invoke-Node 'Désinstaller'
    Wait-Until 'restoration after uncheck' { !(Test-Path -LiteralPath $extra) } | Out-Null
    Assert-Content $shared 'vanilla'
    Toggle-Node 'Alpha'
    Invoke-Node 'Installer'
    Wait-Until 'reactivation' { Test-Path -LiteralPath $extra } | Out-Null
    Assert-Content $shared 'alpha-v1'
    Invoke-Node 'Mettre à jour…'
    Invoke-Node 'Choisir un dossier…'
    Select-NativePath $update
    Confirm-Status 'Retiré de cette version — res/extra.bin'
    Invoke-Node 'Mettre à jour'
    Confirm-Status 'Mod mis à jour.'
    Assert-Content $shared 'alpha-v2'
    Assert-Absent $extra
    Confirm-Status 'Actif dans le gestionnaire'
    Invoke-Node 'Retirer de la liste…'
    Confirm-Status 'Ce mod est installé. Le désinstaller et le retirer de la liste ?'
    Invoke-Node 'Désinstaller et retirer'
    Confirm-Status 'Mod retiré.'
    Assert-Content $shared 'vanilla'
    Assert-Absent $extra
    Write-Output 'OK: uncheck restores, active update removes obsolete file, removal restores original'

    Invoke-Node 'Ajouter un répertoire de mods…'
    Select-NativePath $watch
    Confirm-Status "Répertoire suivi : $watch"
    Confirm-Status $watch
    Invoke-Node 'Répertoires suivis (1)'
    Wait-Until 'collapsed directories' { !(Child-ByName $root $watch) } | Out-Null
    Invoke-Node 'Répertoires suivis (1)'
    Confirm-Status $watch
    Write-Fixture (Join-Path $watch 'Later\files\res\watched.bin') 'later'
    Confirm-Status 'Later'
    Assert-Absent (Join-Path $game 'res\watched.bin')
    Invoke-Node 'Retirer de la liste…'
    Invoke-Node 'Retirer de la liste'
    Wait-Until 'removed watched mod' { !(Child-ByName $root 'Later') } | Out-Null
    Write-Fixture (Join-Path $watch 'Inactive\files\res\inactive.bin') 'inactive'
    Confirm-Status 'Inactive'
    Invoke-Node 'Arrêter le suivi de ce répertoire…'
    Invoke-Node 'Annuler'
    Confirm-Status $watch
    Invoke-Node 'Arrêter le suivi de ce répertoire…'
    Invoke-Node 'Arrêter le suivi'
    Confirm-Status 'Aucun répertoire ajouté.'
    if (Child-ByName $root 'Inactive') { throw 'Inactive mod still listed' }
    Confirm-Status 'Rival'
    Assert-Content (Join-Path $watch 'Inactive\files\res\inactive.bin') 'inactive'
    Assert-Content (Join-Path $watch 'Later\files\res\watched.bin') 'later'
    Invoke-Node 'Ajouter un répertoire de mods…'
    Select-NativePath $watch
    Confirm-Status 'Later'
    Confirm-Status 'Inactive'
    Assert-Absent (Join-Path $game 'res\watched.bin')
    Write-Output 'OK: stopping and restarting directory tracking restores a removed mod without installing it'
    # A manually copied file matches the mod before the manager activates it.
    Write-Fixture (Join-Path $game 'res\watched.bin') 'later'
    Toggle-Node 'Later'
    Invoke-Node 'Installer'
    Confirm-Status 'Sélection appliquée. Mods actifs : 1. Les fichiers du jeu correspondaient déjà à cette sélection ; aucun fichier modifié.'
    Confirm-Status 'Actif dans le gestionnaire'
    if ((Find-Node 'Installer').Current.IsEnabled -or (Find-Node 'Désinstaller').Current.IsEnabled) { throw 'Actions should require checked mods' }
    Write-Fixture (Join-Path $watch 'Later\files\res\watched.bin') 'startup version'
    Restart-Manager
    Confirm-Status 'Mises à jour locales disponibles'
    Assert-Content (Join-Path $game 'res\watched.bin') 'later'
    Invoke-Node 'Annuler'
    Confirm-Status 'Actualiser le catalogue'
    if (Child-ByName $root $watch) { throw 'Local directory shown under GitHub' }
    Invoke-Node 'Mods locaux'
    Confirm-Status $game
    Confirm-Status $watch
    Confirm-Status 'Later'
    Confirm-Status 'Actif dans le gestionnaire'
    Invoke-Node 'Actualiser la liste'
    Invoke-Node 'Appliquer les mises à jour'
    Confirm-Status 'Mods mis à jour : Later'
    Assert-Content (Join-Path $game 'res\watched.bin') 'startup version'
    Write-Fixture (Join-Path $watch 'Later\files\res\watched.bin') 'refresh version'
    Invoke-Node 'Actualiser la liste'
    Invoke-Node 'Appliquer les mises à jour'
    Wait-Until 'installed bytes refreshed' { [IO.File]::ReadAllText((Join-Path $game 'res\watched.bin')) -eq 'refresh version' } | Out-Null
    Move-Item -LiteralPath (Join-Path $watch 'Later') -Destination (Join-Path $workspace 'Archived Later')
    Invoke-Node 'Actualiser la liste'
    Confirm-Status 'Attention'
    Restart-Manager
    Invoke-Node 'Mods locaux'
    Confirm-Status 'Attention'
    Confirm-Status 'Later'
    Toggle-Node 'Later'
    Invoke-Node 'Désinstaller'
    Confirm-Status 'Sélection appliquée. Mods actifs : 0. Fichiers modifiés : 1.'
    Assert-Content (Join-Path $game 'res\watched.bin') 'later'
    Restart-Manager
    Invoke-Node 'Mods locaux'
    Confirm-Status 'Retirés de la liste : Later'
    if (Child-ByName $root 'Later') { throw 'Inactive mod with missing source was not removed' }
    Toggle-Node 'Rival'
    Invoke-Node 'Installer'
    Wait-Until 'Rival installed' { [IO.File]::ReadAllText($shared) -eq 'rival' } | Out-Null
    Write-Fixture $shared 'manual edit'
    Toggle-Node 'Rival'
    Invoke-Node 'Désinstaller'
    Confirm-Status 'res/shared.bin'
    Invoke-Node 'Annuler'
    Confirm-Status 'Actif dans le gestionnaire'
    Invoke-Node 'Désinstaller'
    Invoke-Node 'Conserver les modifications et désinstaller'
    Confirm-Status 'Inactif dans le gestionnaire'
    Assert-Content $shared 'manual edit'
    Write-Fixture (Join-Path $watch 'LocalCode\files\sample.DLL') 'inert fixture'
    Confirm-Status 'LocalCode'
    Toggle-Node 'LocalCode'
    Invoke-Node 'Installer'
    Confirm-Status 'Contenu exécutable local'
    Confirm-Status 'LocalCode — sample.dll'
    Invoke-Node 'Annuler'
    Assert-Absent (Join-Path $game 'sample.dll')
    Invoke-Node 'Nettoyer le stockage…'
    Invoke-Node 'Nettoyer'
    Wait-Until 'cleanup complete' { $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -like 'Espace libéré :*' } } | Out-Null
    Invoke-Node 'Installer'
    Invoke-Node 'Installer quand même'
    Confirm-Status 'Actif dans le gestionnaire'
    Assert-Content (Join-Path $game 'sample.dll') 'inert fixture'
    Write-Output 'OK: local code warning, cancellation, cache cleanup and explicit installation'
    Invoke-Node 'Langue'
    Invoke-Node 'English'
    Confirm-Status 'Local mods'
    Write-Output 'OK: watched parent detects new mod without activation, language and game persist on restart'
    Write-Output "SHA-256: $((Get-FileHash -LiteralPath $exePath).Hash)"
    Write-Output "Synthetic workspace: $workspace"
} catch {
    Write-Output "Synthetic workspace: $workspace"
    if ($root) {
        Write-Output "Window: $($root.Current.Name) [$($root.Current.ClassName)]"
        $root.FindAll([Windows.Automation.TreeScope]::Children, [Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object {
                Write-Output ("  {0} [enabled={1}, id={2}, type={3}]" -f $_.Current.Name, $_.Current.IsEnabled, $_.Current.AutomationId, $_.Current.ControlType.ProgrammaticName)
            }
    }
    throw
} finally {
    if ($process -and !$process.HasExited) {
        Close-Manager
        if (!$process.WaitForExit(3000)) { $process.Kill() }
    }
}
