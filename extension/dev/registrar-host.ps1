# Registra (ou remove) o programa de ponte nos navegadores deste usuário, para
# desenvolvimento. Uso: registrar-host.ps1 [-Remover]
param([switch]$Remover)
$ErrorActionPreference = 'Stop'

$nome = 'app.openptl.host'
$pasta = Join-Path $env:LOCALAPPDATA 'OpenPtl-dev'
# Firefox reconhece a extensão pelo ID do manifesto; Chrome e Edge, pelo ID que
# sai da chave pública dele.
$familias = @(
    @{
        Arquivo = "$nome.json"
        Campo   = 'allowed_extensions'
        Valor   = 'openptl@urubucode.github.io'
        Chaves  = @('HKCU:\SOFTWARE\Mozilla\NativeMessagingHosts')
    },
    @{
        Arquivo = "$nome.chrome.json"
        Campo   = 'allowed_origins'
        Valor   = 'chrome-extension://lapokkbbgaogbmnmgglpphoknllgjdhd/'
        Chaves  = @(
            'HKCU:\SOFTWARE\Google\Chrome\NativeMessagingHosts',
            'HKCU:\SOFTWARE\Microsoft\Edge\NativeMessagingHosts'
        )
    }
)

if ($Remover) {
    foreach ($familia in $familias) {
        foreach ($chave in $familia.Chaves) {
            if (Test-Path "$chave\$nome") { Remove-Item "$chave\$nome" }
        }
        $json = Join-Path $pasta $familia.Arquivo
        if (Test-Path $json) { Remove-Item $json }
    }
    Write-Output 'Ponte removida.'
    return
}

$raiz = Split-Path (Split-Path $PSScriptRoot)
$programa = Join-Path $raiz 'target\debug\openptl-native-host.exe'
if (-not (Test-Path $programa)) {
    throw 'Compile antes: cargo build --bin openptl-native-host'
}

New-Item -ItemType Directory -Force $pasta | Out-Null
foreach ($familia in $familias) {
    $manifesto = [ordered]@{
        name        = $nome
        description = 'Ponte entre o navegador e o OpenPtl (desenvolvimento)'
        path        = $programa
        type        = 'stdio'
    }
    $manifesto[$familia.Campo] = @($familia.Valor)
    $json = Join-Path $pasta $familia.Arquivo
    # Sem BOM: o Set-Content do PowerShell 5 grava um, e o JSON deixa de abrir.
    [IO.File]::WriteAllText($json, ($manifesto | ConvertTo-Json))
    foreach ($chave in $familia.Chaves) {
        New-Item -Force "$chave\$nome" | Out-Null
        Set-Item "$chave\$nome" $json
    }
}
Write-Output "Ponte registrada em: $pasta"
