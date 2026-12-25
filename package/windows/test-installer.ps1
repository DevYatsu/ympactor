# Installs, updates and removes Ympactor silently, and checks what each step leaves behind.
# Needs an administrator, and a machine that can be thrown away, such as a CI runner.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'

$first = "$env:ProgramFiles\Ympactor"
$second = 'C:\Ympactor moved'
$classes = 'HKLM:\SOFTWARE\Classes'
$desktopLink = "$env:PUBLIC\Desktop\Ympactor.lnk"
$programs = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs"

function Check([bool]$Condition, [string]$What) {
    if (-not $Condition) { throw "Failed: $What" }
    Write-Host "ok: $What"
}
function Run([string]$File, [string]$Arguments) {
    (Start-Process $File -ArgumentList $Arguments -Wait -PassThru).ExitCode
}
function RawPath {
    $key = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
    (Get-Item $key).GetValue('Path', '', 'DoNotExpandEnvironmentNames')
}
function UninstallKey {
    # The installer is a 32-bit program.
    Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Ympactor' -ErrorAction SilentlyContinue
}
function OpensIpa { (Get-Item "$classes\.ipa" -ErrorAction SilentlyContinue).GetValue('') }

$originalPath = RawPath
New-Item "$classes\.ipa" -Force -Value 'Other.App' | Out-Null

Check ((Run $Setup '/S /PATH=1 /IPA=1') -eq 0) 'installs'
Check (Test-Path "$first\ympactor.exe") 'the app is installed'
Check (Test-Path "$first\plumesign.exe") 'the command line tool is installed'
Check (Test-Path $desktopLink) 'the desktop shortcut exists by default'
Check (Test-Path "$programs\Ympactor\Ympactor.lnk") 'the Start menu shortcut exists'
Check ((RawPath) -eq "$($originalPath.TrimEnd(';'));$first") 'the PATH only gained the folder'
Check ((OpensIpa) -eq 'Ympactor.ipa') '.ipa files open with the app'
$command = (Get-Item "$classes\Ympactor.ipa\shell\open\command").GetValue('')
Check ($command -eq "`"$first\ympactor.exe`" `"%1`"") 'the open command is quoted'
Check ((UninstallKey).InstallLocation -eq $first) 'the app is listed for removal'

$lock = [IO.File]::Open("$first\ympactor.exe", 'Open', 'Read', 'Read')
Check ((Run $Setup '/S') -eq 2) 'refuses to update a running app'
$lock.Close()
Check (Test-Path $desktopLink) 'a refused update changes nothing'

$lock = [IO.File]::Open("$first\ympactor.exe", 'Open', 'Read', 'Read')
$update = Start-Process $Setup -ArgumentList '/S /UPDATE' -PassThru
$null = $update.Handle # Without it, the exit code is not available later.
Start-Sleep 5
Check (-not $update.HasExited) 'an update from the app waits until it has quit'
$lock.Close()
Check ($update.WaitForExit(60000) -and $update.ExitCode -eq 0) 'and then continues'
Check (Test-Path $desktopLink) 'and keeps the shortcuts'
Start-Sleep 5 # The app it started again has to be gone before the next step.

# As if the user had chosen another Start menu folder in the wizard.
Set-ItemProperty (UninstallKey).PSPath StartMenuFolder 'My Tools'
Rename-Item "$programs\Ympactor" 'My Tools'
Check ((Run $Setup "/S /DESKTOP=0 /D=$second") -eq 0) 'updates into another folder'
Check (-not (Test-Path $first)) 'the previous folder is gone'
Check (Test-Path "$second\ympactor.exe") 'the app is in the new folder'
Check (-not (Test-Path $desktopLink)) 'the desktop shortcut was turned off'
Check (Test-Path "$programs\My Tools\Ympactor.lnk") 'the Start menu folder is remembered'
Check (-not (Test-Path "$programs\Ympactor")) 'there is no second Start menu folder'
Check ((RawPath) -eq "$($originalPath.TrimEnd(';'));$second") 'the PATH choice is remembered and points to the new folder'
Check ((OpensIpa) -eq 'Ympactor.ipa') 'the association is remembered'

# "_?=" keeps the uninstaller from continuing in a copy of itself.
Check ((Run "$second\Uninstall.exe" "/S _?=$second") -eq 0) 'uninstalls'
Check (-not (Test-Path "$second\ympactor.exe")) 'the app is gone'
Check (-not (Test-Path "$programs\My Tools")) 'the Start menu folder is gone'
Check ((RawPath) -eq $originalPath.TrimEnd(';')) 'the PATH is as before'
Check ((OpensIpa) -eq 'Other.App') '.ipa files open with the earlier app again'
Check ($null -eq (UninstallKey)) 'the app is no longer listed'

# Versions up to 1.4.0 had another name for the program and the registry key.
$old = 'C:\Old Ympactor'
$oldKey = 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\PlumeImpactor'
New-Item $old -ItemType Directory | Out-Null
Copy-Item "$env:SystemRoot\System32\where.exe" "$old\plumeimpactor.exe"
New-Item $oldKey | Out-Null
Set-ItemProperty $oldKey InstallLocation $old
Set-ItemProperty $oldKey DesktopShortcut 0 -Type DWord
Check ((Run $Setup '/S') -eq 0) 'updates a version with the old name'
Check (Test-Path "$old\ympactor.exe") 'it stays in its folder'
Check (-not (Test-Path "$old\plumeimpactor.exe")) 'the old program is gone'
Check (-not (Test-Path $oldKey)) 'it is not listed twice'
Check ((UninstallKey).InstallLocation -eq $old) 'it is listed under the new name'
Check (-not (Test-Path $desktopLink)) 'its choices are remembered'
