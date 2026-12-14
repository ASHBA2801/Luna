[CmdletBinding()]
param(
    [string]$NsisPath,
    [string]$WebViewBootstrapper,
    [string]$ReleaseBaseUrl,
    [string]$ManifestUrl = 'https://github.com/ASHBA2801/Luna/releases/latest/download/latest.json',
    [string]$ReleaseNotes = '',
    [switch]$Offline
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$work = Join-Path $root 'target/packaging-tools'
$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $work, $dist | Out-Null

$metadata = cargo metadata --format-version 1 --no-deps --manifest-path (Join-Path $root 'Cargo.toml') | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo metadata.' }
$version = $metadata.packages[0].version
if ($version -notmatch '^\d+\.\d+\.\d+$' -or ($version.Split('.') | Where-Object { [uint32]$_ -gt 65535 })) {
    throw 'Windows packaging requires a stable Cargo version with three parts from 0 through 65535.'
}
if (!$ReleaseBaseUrl) { $ReleaseBaseUrl = "https://github.com/ASHBA2801/Luna/releases/download/v$version" }
foreach ($candidate in @($ReleaseBaseUrl, $ManifestUrl)) {
    $uri = [uri]$candidate
    if (!$uri.IsAbsoluteUri -or $uri.UserInfo -or $uri.Fragment -or
        ($uri.Scheme -ne 'https' -and !($uri.Scheme -eq 'http' -and $uri.Host -eq '127.0.0.1'))) {
        throw 'Release URLs must use HTTPS or HTTP on 127.0.0.1 for a local fixture.'
    }
}
if ($ReleaseBaseUrl.Contains('?')) { throw 'ReleaseBaseUrl must be a directory URL with no query.' }

if (!$NsisPath) {
    $nsis = Get-Command makensis.exe -ErrorAction SilentlyContinue
    if ($nsis) { $NsisPath = $nsis.Source }
    else {
        $candidates = @(Get-ChildItem $work -Filter 'nsis-*' -Directory |
            ForEach-Object { Join-Path $_.FullName 'makensis.exe' }) + @("${env:ProgramFiles(x86)}\NSIS\makensis.exe")
        $NsisPath = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    }
}
if (!$NsisPath) { throw 'Install NSIS or pass -NsisPath to makensis.exe.' }
$NsisPath = (Resolve-Path -LiteralPath $NsisPath).Path

if (!$WebViewBootstrapper) {
    $WebViewBootstrapper = Join-Path $work 'MicrosoftEdgeWebview2Setup.exe'
    if (!(Test-Path -LiteralPath $WebViewBootstrapper)) {
        if ($Offline) { throw 'Pass -WebViewBootstrapper with the Microsoft Evergreen bootstrapper for an offline build.' }
        Invoke-WebRequest -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $WebViewBootstrapper
    }
}
$WebViewBootstrapper = (Resolve-Path -LiteralPath $WebViewBootstrapper).Path
$signature = Get-AuthenticodeSignature -LiteralPath $WebViewBootstrapper
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(?:^|,\s*)O=Microsoft Corporation(?:,|$)') {
    throw 'The WebView2 bootstrapper must have a valid Microsoft signature.'
}

$rc = Get-Command rc.exe -ErrorAction SilentlyContinue
if ($rc) { $resourceCompiler = $rc.Source }
else {
    $resourceCompiler = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\rc.exe" |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending |
        Select-Object -First 1 -ExpandProperty FullName
}
if (!$resourceCompiler) { throw 'Install the Windows SDK or run this script from a Visual Studio Developer PowerShell.' }
$icon = Join-Path $root 'assets/branding/luna.ico'
$resourceFile = Join-Path $work 'luna-version.rc'
$resource = Join-Path $work 'luna-version.res'
$numericVersion = $version.Replace('.', ',') + ',0'
$resourceBody = @"
1 ICON "$($icon.Replace('\', '/'))"
1 VERSIONINFO
 FILEVERSION $numericVersion
 PRODUCTVERSION $numericVersion
 FILEOS 0x40004L
 FILETYPE 0x1L
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904B0"
  BEGIN
   VALUE "CompanyName", "Luna\0"
   VALUE "ProductName", "Luna Interactive Browser\0"
   VALUE "FileDescription", "Luna Interactive Browser\0"
   VALUE "OriginalFilename", "LunaBrowser.exe\0"
   VALUE "FileVersion", "$version\0"
   VALUE "ProductVersion", "$version\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x409, 1200
 END
END
"@
$utf8 = [System.Text.UTF8Encoding]::new($false)
if (!(Test-Path -LiteralPath $resourceFile) -or [IO.File]::ReadAllText($resourceFile) -ne $resourceBody) {
    [IO.File]::WriteAllText($resourceFile, $resourceBody, $utf8)
}
if (!(Test-Path -LiteralPath $resource) -or
    (Get-Item -LiteralPath $resourceFile).LastWriteTimeUtc -gt (Get-Item -LiteralPath $resource).LastWriteTimeUtc -or
    (Get-Item -LiteralPath $icon).LastWriteTimeUtc -gt (Get-Item -LiteralPath $resource).LastWriteTimeUtc) {
    & $resourceCompiler /nologo /fo $resource $resourceFile
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile the Windows icon and version information.' }
}

$oldResource = $env:LUNA_WINDOWS_RESOURCE
$oldFeed = $env:LUNA_COMPILED_UPDATE_URL
try {
    $env:LUNA_WINDOWS_RESOURCE = $resource
    $env:LUNA_COMPILED_UPDATE_URL = $ManifestUrl
    $cargoArgs = @('build', '--locked', '--release', '--target', 'x86_64-pc-windows-msvc', '--bin', 'luna-browser',
        '--manifest-path', (Join-Path $root 'Cargo.toml'))
    if ($Offline) { $cargoArgs += '--offline' }
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw 'Could not build the Luna release executable.' }
} finally {
    $env:LUNA_WINDOWS_RESOURCE = $oldResource
    $env:LUNA_COMPILED_UPDATE_URL = $oldFeed
}

$binary = Join-Path $metadata.target_directory 'x86_64-pc-windows-msvc/release/luna-browser.exe'
$name = "LunaBrowserSetup-$version.exe"
$setup = Join-Path $dist $name
$stagedSetup = Join-Path $work $name
$kib = [Math]::Ceiling((Get-Item -LiteralPath $binary).Length / 1KB) + 256
$nsisArgs = @('/V3', "/DVERSION=$version", "/DOUTPUT=$stagedSetup", "/DAPP_EXE=$binary",
    "/DICON_FILE=$icon", "/DINSTALL_KIB=$kib", "/DWEBVIEW_BOOTSTRAPPER=$WebViewBootstrapper",
    (Join-Path $root 'installer/luna_setup.nsi'))
& $NsisPath @nsisArgs
if ($LASTEXITCODE -ne 0) { throw 'NSIS could not compile the Luna installer.' }

Copy-Item -LiteralPath $stagedSetup -Destination $setup -Force
Copy-Item -LiteralPath $stagedSetup -Destination (Join-Path $dist 'LunaBrowserSetup.exe') -Force
$manifest = [ordered]@{
    version = $version
    exe_url = $ReleaseBaseUrl.TrimEnd('/') + '/' + $name
    sha256 = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
    release_notes = $ReleaseNotes
}
[IO.File]::WriteAllText((Join-Path $dist 'latest.json'), ($manifest | ConvertTo-Json) + [Environment]::NewLine, $utf8)
Write-Output $setup
Write-Output (Join-Path $dist 'latest.json')
