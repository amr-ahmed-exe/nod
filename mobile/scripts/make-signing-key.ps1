[CmdletBinding()]
param(
    [string]$Folder = (Join-Path $env:USERPROFILE 'nod-keys\android'),
    [ValidatePattern('^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$')]
    [string]$Repository = 'amr-ahmed-exe/nod',
    [string]$Gh = 'gh',
    [string]$Keytool
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

function Find-Keytool {
    $places = @()
    if ($env:JAVA_HOME) { $places += Join-Path $env:JAVA_HOME 'bin\keytool.exe' }
    $places += @(Get-Command keytool.exe -CommandType Application -ErrorAction SilentlyContinue | ForEach-Object { $_.Source })
    $places += @(Get-Item "$env:ProgramFiles\Android\Android Studio\jbr\bin\keytool.exe", "$env:ProgramFiles\Java\*\bin\keytool.exe", "$env:ProgramFiles\Eclipse Adoptium\*\bin\keytool.exe" -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
    $found = $places | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $found) { throw 'keytool was not found. Install Java (a JRE or JDK), then run this again.' }
    $found
}

function Invoke-Tool([string]$File, [string[]]$Arguments, [string]$Value) {
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $File
    $start.Arguments = ($Arguments | ForEach-Object { '"' + $_ + '"' }) -join ' '
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $encoding = [Console]::InputEncoding
    try {
        [Console]::InputEncoding = New-Object System.Text.ASCIIEncoding
        $process = [System.Diagnostics.Process]::Start($start)
    } finally {
        [Console]::InputEncoding = $encoding
    }
    $output = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    if ($Value) {
        $bytes = [System.Text.Encoding]::ASCII.GetBytes($Value)
        $process.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
    }
    $process.StandardInput.Close()
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) {
        $said = ($errors.Result + $output.Result).Trim()
        throw "$(Split-Path -Leaf $File) $($Arguments[0]) $($Arguments[1]) failed with exit code $($process.ExitCode): $said"
    }
    $output.Result
}

function Limit-ToThisAccount([string]$Path) {
    $account = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
    $access = New-Object System.Security.AccessControl.DirectorySecurity
    $access.SetAccessRuleProtection($true, $false)
    $access.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule($account, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')))
    [System.IO.Directory]::SetAccessControl($Path, $access)
}

$keytoolPath = if ($Keytool) { $Keytool } else { Find-Keytool }
$ghPath = (Get-Command $Gh -CommandType Application | Select-Object -First 1).Source
$store = Join-Path $Folder 'android-signing.p12'
$passwordFile = Join-Path $Folder 'android-signing-password.txt'
$scope = @('--repo', $Repository, '--env', 'release')

$listed = Invoke-Tool $ghPath (@('variable', 'list', '--json', 'name,value') + $scope) | ConvertFrom-Json
$published = @($listed | Where-Object { $_ -and $_.name -eq 'NOD_ANDROID_CERT_SHA256' } | ForEach-Object { $_.value })
$haveStore = Test-Path -LiteralPath $store
$havePassword = Test-Path -LiteralPath $passwordFile

if ($haveStore -ne $havePassword) {
    throw "$Folder has only one of android-signing.p12 and android-signing-password.txt. Restore both from your backup. Nothing was changed."
}
if (-not $haveStore -and $published) {
    throw "$Repository already has an Android signing key, but it is not in $Folder. Copy that folder from your backup. A new key would stop installed apps from updating. Nothing was changed."
}

[void][System.IO.Directory]::CreateDirectory($Folder)
Limit-ToThisAccount $Folder
$certificate = Join-Path $Folder 'certificate.der'
try {
    if ($haveStore) {
        $env:NOD_KEY_PASSWORD = [System.IO.File]::ReadAllText($passwordFile).Trim()
    } else {
        $random = New-Object byte[] 32
        [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($random)
        $env:NOD_KEY_PASSWORD = -join ($random | ForEach-Object { $_.ToString('x2') })
        [System.IO.File]::WriteAllText($passwordFile, $env:NOD_KEY_PASSWORD)
        try {
            [void](Invoke-Tool $keytoolPath @('-genkeypair', '-keystore', $store, '-storetype', 'PKCS12', '-storepass:env', 'NOD_KEY_PASSWORD', '-keypass:env', 'NOD_KEY_PASSWORD', '-alias', 'nod', '-keyalg', 'RSA', '-keysize', '4096', '-validity', '10950', '-dname', 'CN=Nod'))
        } catch {
            Remove-Item -LiteralPath $passwordFile, $store -ErrorAction SilentlyContinue
            throw
        }
    }
    [void](Invoke-Tool $keytoolPath @('-exportcert', '-keystore', $store, '-storetype', 'PKCS12', '-storepass:env', 'NOD_KEY_PASSWORD', '-alias', 'nod', '-file', $certificate))
    $digest = [System.Security.Cryptography.SHA256]::Create().ComputeHash([System.IO.File]::ReadAllBytes($certificate))
    $fingerprint = -join ($digest | ForEach-Object { $_.ToString('x2') })
    if ($published -and $published[0] -ne $fingerprint) {
        throw "The key in $Folder is not the one $Repository publishes with ($($published[0])). Restore the right folder from your backup. Nothing was changed on GitHub."
    }
    [void](Invoke-Tool $ghPath (@('secret', 'set', 'NOD_ANDROID_KEYSTORE_BASE64') + $scope) ([System.Convert]::ToBase64String([System.IO.File]::ReadAllBytes($store))))
    [void](Invoke-Tool $ghPath (@('secret', 'set', 'NOD_ANDROID_KEYSTORE_PASSWORD') + $scope) $env:NOD_KEY_PASSWORD)
    [void](Invoke-Tool $ghPath (@('variable', 'set', 'NOD_ANDROID_CERT_SHA256', '--body', $fingerprint) + $scope))
} finally {
    Remove-Item Env:NOD_KEY_PASSWORD -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $certificate -ErrorAction SilentlyContinue
}

Write-Output "The Android signing key is in $Folder, readable only by your Windows account."
Write-Output "The release environment of $Repository now has its two secrets and its public fingerprint:"
Write-Output $fingerprint
Write-Output 'Back up that folder now, for example in your password manager. Without it, installed apps can never update.'
