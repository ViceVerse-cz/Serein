<#
.SYNOPSIS
Installs or uninstalls Serein for the current Windows user without elevation.
Preserves write permissions for seamless in-app autoupdates.
#>
param(
    [switch]$Uninstall,
    [switch]$Quiet
)

$ErrorActionPreference = 'Stop'
$appName = 'Serein'
$publisher = 'Serein contributors'
$website = 'https://github.com/ViceVerse-cz/Serein'
$installDir = Join-Path $env:LOCALAPPDATA "Programs\$appName"
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$appName"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$appName.lnk"

# Check if Serein is currently running
$running = Get-Process serein -ErrorAction SilentlyContinue
if ($running) {
    if ($Quiet) {
        $running | Stop-Process -Force
    } else {
        throw "Serein is currently running. Please close Serein before running setup."
    }
}

if ($Uninstall) {
    if (Test-Path -LiteralPath $shortcut) {
        Remove-Item -LiteralPath $shortcut -Force
    }
    if (Test-Path -LiteralPath $uninstallKey) {
        Remove-Item -LiteralPath $uninstallKey -Recurse -Force
    }
    foreach ($scheme in @('discord', 'discordapp')) {
        $protocolKey = "HKCU:\Software\Classes\$scheme"
        $commandKey = Join-Path $protocolKey 'shell\open\command'
        # Only remove the registration while it still points at this installation;
        # another client may have claimed the scheme since Serein was installed.
        $expected = '"' + (Join-Path $installDir 'serein.exe') + '" "%1"'
        $current = $null
        if (Test-Path -LiteralPath $commandKey) {
            $current = (Get-ItemProperty -LiteralPath $commandKey -Name '(Default)' -ErrorAction SilentlyContinue).'(Default)'
        }
        if ($current -eq $expected -and (Test-Path -LiteralPath $protocolKey)) {
            Remove-Item -LiteralPath $protocolKey -Recurse -Force
        }
    }
    $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if ((Get-ItemProperty -LiteralPath $runKey -Name $appName -ErrorAction SilentlyContinue)) {
        Remove-ItemProperty -LiteralPath $runKey -Name $appName -Force
    }
    if (Test-Path -LiteralPath $installDir) {
        Remove-Item -LiteralPath $installDir -Recurse -Force
    }
    if (!$Quiet) {
        Write-Host "Serein was successfully uninstalled."
    }
    return
}

# Install
$distDir = $PSScriptRoot
$executable = Join-Path $distDir 'serein.exe'
if (!(Test-Path -LiteralPath $executable)) {
    $candidate = Join-Path (Join-Path $distDir '..\..\dist') 'serein.exe'
    if (Test-Path -LiteralPath $candidate) {
        $distDir = (Resolve-Path (Join-Path $distDir '..\..\dist')).Path
        $executable = $candidate
    } else {
        throw "serein.exe not found in $distDir. Run this script from the release package directory or build the project first."
    }
}

[IO.Directory]::CreateDirectory($installDir) | Out-Null

# Copy payload
Copy-Item -Path "$distDir\*" -Destination $installDir -Recurse -Force
if ($PSCommandPath -and (Test-Path -LiteralPath $PSCommandPath)) {
    Copy-Item -LiteralPath $PSCommandPath -Destination (Join-Path $installDir 'setup.ps1') -Force
}

# Create Start Menu shortcut with AUMID
$notificationScript = Join-Path $installDir 'install-notifications.ps1'
if (Test-Path -LiteralPath $notificationScript) {
    & $notificationScript -Force
}

# Determine version
$version = '0.1.0'
try {
    $versionInfo = (Get-Item -LiteralPath (Join-Path $installDir 'serein.exe')).VersionInfo.ProductVersion
    if ($versionInfo) { $version = $versionInfo }
} catch {}

# Register in Windows Add/Remove Programs
if (!(Test-Path -LiteralPath $uninstallKey)) {
    New-Item -Path $uninstallKey -Force | Out-Null
}

$uninstallCmd = "powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$installDir\setup.ps1`" -Uninstall"
Set-ItemProperty -LiteralPath $uninstallKey -Name 'DisplayName' -Value $appName
Set-ItemProperty -LiteralPath $uninstallKey -Name 'DisplayVersion' -Value $version
Set-ItemProperty -LiteralPath $uninstallKey -Name 'Publisher' -Value $publisher
Set-ItemProperty -LiteralPath $uninstallKey -Name 'DisplayIcon' -Value "$installDir\serein.exe,0"
Set-ItemProperty -LiteralPath $uninstallKey -Name 'InstallLocation' -Value $installDir
Set-ItemProperty -LiteralPath $uninstallKey -Name 'UninstallString' -Value $uninstallCmd
Set-ItemProperty -LiteralPath $uninstallKey -Name 'QuietUninstallString' -Value "$uninstallCmd -Quiet"
Set-ItemProperty -LiteralPath $uninstallKey -Name 'URLInfoAbout' -Value $website
Set-ItemProperty -LiteralPath $uninstallKey -Name 'NoModify' -Value 1 -Type DWord
Set-ItemProperty -LiteralPath $uninstallKey -Name 'NoRepair' -Value 1 -Type DWord

# URL protocol registration: a clicked discord:// or discordapp:// link launches Serein
# with the URL as its first argument. Per-user, matching the per-user install.
$exeQuoted = '"' + (Join-Path $installDir 'serein.exe') + '"'
foreach ($scheme in @('discord', 'discordapp')) {
    $protocolKey = "HKCU:\Software\Classes\$scheme"
    if (!(Test-Path -LiteralPath $protocolKey)) {
        New-Item -Path $protocolKey -Force | Out-Null
    }
    Set-ItemProperty -LiteralPath $protocolKey -Name '(Default)' -Value 'URL:Discord Protocol'
    Set-ItemProperty -LiteralPath $protocolKey -Name 'URL Protocol' -Value ''
    $iconKey = Join-Path $protocolKey 'DefaultIcon'
    if (!(Test-Path -LiteralPath $iconKey)) {
        New-Item -Path $iconKey -Force | Out-Null
    }
    Set-ItemProperty -LiteralPath $iconKey -Name '(Default)' -Value "$exeQuoted,0"
    $commandKey = Join-Path $protocolKey 'shell\open\command'
    if (!(Test-Path -LiteralPath $commandKey)) {
        New-Item -Path $commandKey -Force | Out-Null
    }
    Set-ItemProperty -LiteralPath $commandKey -Name '(Default)' -Value "$exeQuoted `"%1`""
}

if (!$Quiet) {
    Write-Host "Serein $version installed successfully to $installDir"
}
