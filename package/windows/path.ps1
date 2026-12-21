# Adds a folder to the system PATH, or removes it. NSIS cannot do this safely itself:
# it cuts long values short, which would destroy the rest of the PATH.
param(
    [Parameter(Mandatory)][ValidateSet('add', 'remove')][string]$Action,
    [Parameter(Mandatory)][string]$Directory
)
$ErrorActionPreference = 'Stop'

$key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
    'SYSTEM\CurrentControlSet\Control\Session Manager\Environment', $true)
# Unexpanded, so that entries such as %SystemRoot% stay as they are.
$current = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
$directory = $Directory.TrimEnd('\')
$others = @($current -split ';' | Where-Object { $_.TrimEnd('\') -ne $directory })
$updated = $others -join ';'
if ($Action -eq 'add') {
    $updated = $updated.TrimEnd(';') + ';' + $directory
}
if ($updated -ne $current) {
    $key.SetValue('Path', $updated, $key.GetValueKind('Path'))
}
$key.Close()
