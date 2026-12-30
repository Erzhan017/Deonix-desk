# Подписывает установщик для автоматического обновления. Запускать на ПК автора:
#   powershell -ExecutionPolicy Bypass -File windows\sign-update.ps1 DeonixDesk-1.2.3-x64.msi
#
# Рядом появится файл .sig, его нужно приложить к тому же релизу на GitHub.
# При первом запуске с параметром -NewKey создаётся ключ. Закрытый ключ шифрует
# Windows, прочитать его может только эта учётная запись. В Git его не добавляйте.
param([string]$Installer, [switch]$NewKey)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Security
$protected = [Security.Cryptography.ProtectedData]
$file = Join-Path $env:USERPROFILE '.deonix\update-key.dat'
$public = Join-Path $PSScriptRoot 'update-key.hex'

if ($NewKey) {
    if (Test-Path -LiteralPath $file) { throw "Ключ уже есть: $file" }
    $rsa = New-Object Security.Cryptography.RSACng 3072
    $secret = [Text.Encoding]::UTF8.GetBytes($rsa.ToXmlString($true))
    New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
    [IO.File]::WriteAllBytes($file, $protected::Protect($secret, $null, 'CurrentUser'))
    Write-Output "Ключ создан: $file"
}
$rsa = New-Object Security.Cryptography.RSACng
$rsa.FromXmlString([Text.Encoding]::UTF8.GetString($protected::Unprotect([IO.File]::ReadAllBytes($file), $null, 'CurrentUser')))
$modulus = -join ($rsa.ExportParameters($false).Modulus | ForEach-Object { $_.ToString('x2') })
if ($NewKey) { [IO.File]::WriteAllText($public, $modulus) }
if (-not $Installer) { return }

if ([IO.File]::ReadAllText($public).Trim() -ne $modulus) { throw 'Программа собрана с другим открытым ключом.' }
$item = Get-Item -LiteralPath $Installer
if ($item.Name -cnotmatch '^DeonixDesk-\d+\.\d+\.\d+-x64\.msi$') { throw 'Неожиданное имя установщика.' }
$sum = (Get-FileHash -Algorithm SHA256 -LiteralPath $item.FullName).Hash.ToLowerInvariant()
$message = [Text.Encoding]::ASCII.GetBytes("$($item.Name) sha256:$sum")
$signature = $rsa.SignData($message, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
[IO.File]::WriteAllText("$($item.FullName).sig", [Convert]::ToBase64String($signature))
Write-Output "Подпись готова: $($item.FullName).sig"
