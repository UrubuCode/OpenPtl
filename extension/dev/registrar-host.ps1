# Registra (ou remove) o programa de ponte no Firefox deste usuário, para
# desenvolvimento. Uso: registrar-host.ps1 [-Remover]
param([switch]$Remover)
$ErrorActionPreference = 'Stop'

$nome = 'app.openptl.host'
$chave = "HKCU:\SOFTWARE\Mozilla\NativeMessagingHosts\$nome"
$pasta = Join-Path $env:LOCALAPPDATA 'OpenPtl-dev'
$json = Join-Path $pasta "$nome.json"

if ($Remover) {
    if (Test-Path $chave) { Remove-Item $chave }
    if (Test-Path $json) { Remove-Item $json }
    Write-Output 'Ponte removida.'
    return
}

$raiz = Split-Path (Split-Path $PSScriptRoot)
$programa = Join-Path $raiz 'target\debug\openptl-native-host.exe'
if (-not (Test-Path $programa)) {
    throw 'Compile antes: cargo build --bin openptl-native-host'
}

New-Item -ItemType Directory -Force $pasta | Out-Null
$manifesto = [ordered]@{
    name               = $nome
    description        = 'Ponte entre o navegador e o OpenPtl (desenvolvimento)'
    path               = $programa
    type               = 'stdio'
    allowed_extensions = @('openptl@urubucode.github.io')
} | ConvertTo-Json
# Sem BOM: o Set-Content do PowerShell 5 grava um, e o JSON deixa de abrir.
[IO.File]::WriteAllText($json, $manifesto)
New-Item -Force $chave | Out-Null
Set-Item $chave $json
Write-Output "Ponte registrada: $json"
