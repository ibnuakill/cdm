param(
    [Parameter(Mandatory = $true)]
    [string]$ExtensionId,

    [string]$ExePath = (Join-Path $PSScriptRoot "..\target\release\cdm-nmhost.exe")
)

$resolvedExe = (Resolve-Path $ExePath -ErrorAction Stop).Path
$manifestPath = Join-Path $PSScriptRoot "com.cdm.nmhost.generated.json"

$manifest = @{
    name            = "com.cdm.nmhost"
    description     = "Central Download Manager (CDM) Native Messaging Host"
    path            = $resolvedExe
    type            = "stdio"
    allowed_origins = @("chrome-extension://$ExtensionId/")
} | ConvertTo-Json -Depth 4

Set-Content -Path $manifestPath -Value $manifest -Encoding UTF8

$regPaths = @(
    "HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.cdm.nmhost",
    "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.cdm.nmhost"
)

foreach ($regPath in $regPaths) {
    New-Item -Path $regPath -Force | Out-Null
    Set-ItemProperty -Path $regPath -Name "(Default)" -Value $manifestPath
    Write-Host "Registered Native Messaging Host at $regPath"
}
