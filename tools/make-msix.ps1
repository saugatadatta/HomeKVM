# Makes the Microsoft Store package (.msixupload) from a built HomeKVM.exe and the Store
# images. Used by the release workflow (see STORE.md). Identity values come from the
# IDENTITY_NAME, PUBLISHER and PUBLISHER_DISPLAY_NAME environment variables; without
# them, placeholders are used so the package can still be checked.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Assets,
    [Parameter(Mandatory)] [string] $Version,
    [string] $Out = "store-out"
)
$ErrorActionPreference = "Stop"
$layout = "target/msix"
Remove-Item $layout, $Out -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $layout, $Out | Out-Null
Copy-Item $Assets "$layout/Assets" -Recurse
Copy-Item $Exe "$layout/HomeKVM.exe"
$value = { param($v, $fallback) if ([string]::IsNullOrWhiteSpace($v)) { $fallback } else { $v } }
$manifest = (Get-Content packaging/AppxManifest.xml -Raw).
    Replace('{VERSION}', "$Version.0").
    Replace('{IDENTITY_NAME}', (& $value $env:IDENTITY_NAME 'HomeKVM.Placeholder')).
    Replace('{PUBLISHER}', (& $value $env:PUBLISHER 'CN=HomeKVMPlaceholder')).
    Replace('{PUBLISHER_DISPLAY_NAME}', (& $value $env:PUBLISHER_DISPLAY_NAME 'Saugata Datta'))
Set-Content "$layout/AppxManifest.xml" $manifest -Encoding utf8
$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" |
    Sort-Object FullName -Descending | Select-Object -First 1
& $makeappx.FullName pack /d $layout /p "$Out/HomeKVM-$Version.msix" /o
if ($LASTEXITCODE -ne 0) { throw "makeappx couldn't build the package" }
# Partner Center takes an .msixupload: a zip holding the .msix.
Compress-Archive "$Out/HomeKVM-$Version.msix" "$Out/HomeKVM-$Version.zip" -Force
Move-Item "$Out/HomeKVM-$Version.zip" "$Out/HomeKVM-$Version.msixupload" -Force
Remove-Item "$Out/HomeKVM-$Version.msix"
"Store package: $Out/HomeKVM-$Version.msixupload"
