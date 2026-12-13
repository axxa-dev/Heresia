# Windows SDK packaging for Partner Center. The Store signs accepted submissions.
# Without the reserved identity, explicitly use -TestPackage for an unpack/validation build only.
[CmdletBinding(DefaultParameterSetName='Store')]
param(
    [Parameter(Mandatory)] [string] $Programs,
    [Parameter(Mandatory)] [string] $Output,
    [Parameter(Mandatory)] [ValidateRange(1, 65535)] [int] $Build,
    [Parameter(Mandatory, ParameterSetName='Store')] [ValidateNotNullOrEmpty()] [string] $Identity,
    [Parameter(Mandatory, ParameterSetName='Store')] [ValidateNotNullOrEmpty()] [string] $Publisher,
    [Parameter(Mandatory, ParameterSetName='Store')] [ValidateNotNullOrEmpty()] [string] $PublisherDisplay,
    [Parameter(Mandatory, ParameterSetName='Test')] [switch] $TestPackage
)
$ErrorActionPreference = 'Stop'
if ($TestPackage) {
    $Identity = 'Heresia.Test'
    $Publisher = 'CN=Heresia Test'
    $PublisherDisplay = 'Heresia Test'
} elseif ($Identity -eq 'Heresia.Test' -or $Publisher -eq 'CN=Heresia Test') {
    throw 'Test identity is not valid for Partner Center.'
}
if ($Identity -notmatch '^[a-zA-Z0-9.-]{3,50}$' -or $Publisher -notmatch '^CN=.+' -or
    [string]::IsNullOrWhiteSpace($PublisherDisplay)) { throw 'Invalid package identity.' }
$Output = [IO.Path]::GetFullPath($Output)
if (Test-Path -LiteralPath $Output) { throw 'Choose a new MSIX output path.' }
$programNames = 'heresia.exe', 'heresia-ui.exe', 'heresia-wasm-host.exe', 'heresia-wasm-canvas-host.exe',
    'heresia-native-host.exe', 'heresia-store-fetch.exe', 'heresia-open-key.exe'
$here = $PSScriptRoot
$kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $kit) { throw 'Install the Windows SDK with MakeAppx.' }
$tools = $kit.DirectoryName
$layout = Join-Path ([IO.Path]::GetTempPath()) ('heresia-msix-' + [guid]::NewGuid())
$check = "$layout-unpacked"
New-Item -ItemType Directory "$layout\Assets" | Out-Null
try {
    foreach ($name in $programNames) {
        $program = Join-Path $Programs $name
        if (-not (Test-Path -LiteralPath $program -PathType Leaf)) { throw "Missing program: $name" }
        Copy-Item -LiteralPath $program $layout
    }
    foreach ($name in 'LICENSE', 'NOTICE') { Copy-Item -LiteralPath "$here\..\..\$name" $layout }
    foreach ($name in 'StoreLogo.png', 'Square44x44Logo.png', 'Square150x150Logo.png') {
        Copy-Item -LiteralPath "$here\assets\$name" "$layout\Assets"
    }
    [xml] $manifest = Get-Content -Raw -LiteralPath "$here\AppxManifest.xml"
    $manifest.Package.Identity.SetAttribute('Name', $Identity)
    $manifest.Package.Identity.SetAttribute('Publisher', $Publisher)
    $manifest.Package.Identity.SetAttribute('Version', "0.1.$Build.0")
    $manifest.Package.Properties.PublisherDisplayName = $PublisherDisplay
    $manifest.Save("$layout\AppxManifest.xml")
    $package = "$layout.msix"
    & "$tools\makeappx.exe" pack /h SHA256 /d $layout /p $package
    if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed ($LASTEXITCODE)" }
    & "$tools\makeappx.exe" unpack /p $package /d $check
    if ($LASTEXITCODE -ne 0) { throw "makeappx unpack failed ($LASTEXITCODE)" }
    foreach ($file in Get-ChildItem -LiteralPath $layout -Recurse -File) {
        $relative = [IO.Path]::GetRelativePath($layout, $file.FullName)
        $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
        if ((Get-FileHash -LiteralPath (Join-Path $check $relative) -Algorithm SHA256).Hash -ne $hash) {
            throw "Packed contents differ: $relative"
        }
    }
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Output)) | Out-Null
    [IO.File]::Move($package, $Output)
    Get-FileHash -LiteralPath $Output -Algorithm SHA256
} finally {
    foreach ($temp in $layout, $check, "$layout.msix") {
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
    }
}
