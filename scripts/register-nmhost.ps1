param(
    [Parameter(Mandatory = $true)]
    [string]$ExtensionId,

    [string]$ExePath
)

$scriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Path }
if (-not $ExePath) { $ExePath = Join-Path $scriptDir "..\target\release\cdm-nmhost.exe" }

$resolvedExe = (Resolve-Path $ExePath -ErrorAction Stop).Path
$manifestPath = Join-Path $scriptDir "com.cdm.nmhost.generated.json"

$manifest = @{
    name            = "com.cdm.nmhost"
    description     = "Central Download Manager (CDM) Native Messaging Host"
    path            = $resolvedExe
    type            = "stdio"
    allowed_origins = @("chrome-extension://$ExtensionId/")
} | ConvertTo-Json -Depth 4

# UTF8 tanpa BOM: Chrome gagal parse manifest yang diawali BOM.
[System.IO.File]::WriteAllText($manifestPath, $manifest, (New-Object System.Text.UTF8Encoding($false)))

$regPaths = @(
    "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.cdm.nmhost",
    "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.cdm.nmhost",
    "HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.cdm.nmhost"
)

foreach ($regPath in $regPaths) {
    New-Item -Path $regPath -Force | Out-Null
    Set-ItemProperty -Path $regPath -Name "(Default)" -Value $manifestPath
    Write-Host "Registered Native Messaging Host at $regPath"
}
