# Installs the latest graphinho release for this machine.
# Usage: irm https://raw.githubusercontent.com/Raphalsk050/Graphinho/main/install.ps1 | iex
$ErrorActionPreference = 'Stop'

$repo = 'Raphalsk050/Graphinho'
$dest = if ($env:GRAPHINHO_INSTALL) { $env:GRAPHINHO_INSTALL } else { Join-Path $env:LOCALAPPDATA 'Programs\graphinho' }
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'aarch64' } else { 'x86_64' }
$url = "https://github.com/$repo/releases/latest/download/graphinho-$arch-pc-windows-msvc.zip"

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("graphinho-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    Write-Host "downloading $url"
    Invoke-WebRequest -Uri $url -OutFile (Join-Path $tmp 'graphinho.zip') -UseBasicParsing
    Expand-Archive -Path (Join-Path $tmp 'graphinho.zip') -DestinationPath $tmp -Force
    New-Item -ItemType Directory -Force $dest | Out-Null
    Copy-Item (Join-Path $tmp 'graphinho.exe') (Join-Path $dest 'graphinho.exe') -Force
} finally {
    Remove-Item -Recurse -Force $tmp
}

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -notcontains $dest) {
    [Environment]::SetEnvironmentVariable('Path', "$userPath;$dest", 'User')
    Write-Host "added $dest to your user PATH (open a new terminal to pick it up)"
}
Write-Host "installed $(& (Join-Path $dest 'graphinho.exe') --version) to $dest"
