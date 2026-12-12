<#
.SYNOPSIS
  Installe la derniere version de Pocket Super Agent Station (Windows, mode utilisateur).
.DESCRIPTION
  Recupere la derniere release publiee via l'API publique de GitHub, telecharge
  l'installateur NSIS, verifie son SHA-256 d'apres le fichier SHA256SUMS de la
  release, puis l'installe en silencieux pour l'utilisateur courant (sans droits
  administrateur). Aucun compte, aucune telemetrie.
  Usage : irm https://raw.githubusercontent.com/mnkz/pocket-super-agent-station/main/scripts/install.ps1 | iex
#>
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$repo = 'mnkz/pocket-super-agent-station'
$headers = @{ 'User-Agent' = 'psas-install'; 'Accept' = 'application/vnd.github+json' }

Write-Host 'Recherche de la derniere version...'
$release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -Headers $headers
$setup = $release.assets | Where-Object { $_.name -like '*-setup.exe' } | Select-Object -First 1
$sums = $release.assets | Where-Object { $_.name -eq 'SHA256SUMS' } | Select-Object -First 1
if (-not $setup) { throw "Aucun installateur NSIS dans la release $($release.tag_name)." }
if (-not $sums) { throw "Pas de fichier SHA256SUMS dans la release $($release.tag_name) : installation refusee." }

$dir = Join-Path ([IO.Path]::GetTempPath()) ("psas-install-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
try {
    $exe = Join-Path $dir $setup.name
    Write-Host "Telechargement de $($setup.name) ($($release.tag_name))..."
    Invoke-WebRequest -Uri $setup.browser_download_url -OutFile $exe -Headers @{ 'User-Agent' = 'psas-install' }
    $sumsText = (Invoke-WebRequest -Uri $sums.browser_download_url -Headers @{ 'User-Agent' = 'psas-install' }).Content
    if ($sumsText -is [byte[]]) { $sumsText = [Text.Encoding]::ASCII.GetString($sumsText) }

    $expected = $null
    foreach ($line in ($sumsText -split "`r?`n")) {
        if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+)$' -and $Matches[2].Trim() -eq $setup.name) {
            $expected = $Matches[1].ToLower()
        }
    }
    if (-not $expected) { throw "Somme SHA-256 de $($setup.name) absente de SHA256SUMS." }
    $actual = (Get-FileHash -Path $exe -Algorithm SHA256).Hash.ToLower()
    if ($actual -ne $expected) { throw "SHA-256 different (attendu $expected, obtenu $actual) : installation annulee." }
    Write-Host 'SHA-256 verifie.'

    Write-Host 'Installation (utilisateur courant)...'
    $p = Start-Process -FilePath $exe -ArgumentList '/S', '/currentuser' -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "L'installateur a echoue (code $($p.ExitCode))." }
    Write-Host 'Pocket Super Agent Station est installe. Windows SmartScreen a pu avertir : le binaire n''a pas de certificat Authenticode.'
}
finally {
    Remove-Item -Path $dir -Recurse -Force -ErrorAction SilentlyContinue
}
