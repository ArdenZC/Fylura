[CmdletBinding()]
param(
    [switch]$Child,
    [switch]$CopyPerformanceProfile,
    [switch]$CopyBufferProfile,
    [switch]$BufferBoundary,
    [string]$ConfigPath
)

$ErrorActionPreference = "Stop"

if ($CopyPerformanceProfile -and $CopyBufferProfile) {
    throw "Choose one copy experiment per run"
}

if ($Child) {
    if (-not $ConfigPath -or -not (Test-Path -LiteralPath $ConfigPath)) {
        throw "ordinary-user native smoke configuration is missing"
    }
    $config = Get-Content -LiteralPath $ConfigPath -Raw | ConvertFrom-Json
    $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
    if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw "native filesystem smoke process unexpectedly has an administrator token"
    }

    $env:TEMP = $config.SourceTemp
    $env:TMP = $config.SourceTemp
    $env:ZC_NATIVE_QA_REQUIRE_STANDARD_USER = "1"
    $env:ZC_NATIVE_QA_REQUIRE_CROSS_VOLUME = "1"
    $env:ZC_NATIVE_QA_ARTIFACT_ROOT = $config.EvidenceRoot
    $env:ZEN_CANVAS_NATIVE_QA_SECONDARY_TEMP = $config.SecondaryRoot
    # The repeated 1 GiB, 10k × 4 KiB, 100k and mixed-size A/B profiles take
    # tens of minutes. Run them only in the dedicated on-demand workflow.
    $env:ZC_BUFFER_BOUNDARY = if ($config.BufferBoundary) { "1" } else { "0" }
    if ($config.CopyPerformanceProfile -eq $true) {
        $env:ZC_WINDOWS_NATIVE_COPY_PROFILE = "1"
    } elseif ($config.CopyBufferProfile -eq $true) {
        $env:ZC_WINDOWS_NATIVE_COPY_PROFILE = "buffer"
    } else {
        Remove-Item Env:ZC_WINDOWS_NATIVE_COPY_PROFILE -ErrorAction SilentlyContinue
    }

    $tokenOutput = (& whoami.exe /all 2>&1 | Out-String)
    Set-Content -LiteralPath (Join-Path $config.EvidenceRoot "native-file-hardening-whoami.txt") -Value $tokenOutput -Encoding utf8
    $testLog = Join-Path $config.EvidenceRoot "native-file-hardening-smoke.log"
    $testStdout = Join-Path $config.EvidenceRoot "native-file-hardening-smoke.stdout.tmp"
    $testStderr = Join-Path $config.EvidenceRoot "native-file-hardening-smoke.stderr.tmp"
    $testProcess = Start-Process -FilePath $config.TestExecutable `
        -ArgumentList @("--ignored", "--exact", "native_file_hardening_smoke", "--nocapture", "--test-threads=1") `
        -WorkingDirectory $config.SourceTemp `
        -NoNewWindow -Wait -PassThru `
        -RedirectStandardOutput $testStdout `
        -RedirectStandardError $testStderr
    $stdoutText = if (Test-Path -LiteralPath $testStdout) { Get-Content -LiteralPath $testStdout -Raw } else { "" }
    $stderrText = if (Test-Path -LiteralPath $testStderr) { Get-Content -LiteralPath $testStderr -Raw } else { "" }
    [System.IO.File]::WriteAllText(
        $testLog,
        $stdoutText + [Environment]::NewLine + $stderrText,
        [System.Text.UTF8Encoding]::new($false)
    )
    Remove-Item -LiteralPath $testStdout, $testStderr -Force -ErrorAction SilentlyContinue
    $testExitCode = [int]$testProcess.ExitCode
    Set-Content -LiteralPath (Join-Path $config.EvidenceRoot "native-file-hardening-process-exit.txt") `
        -Value "process_exit_code=$testExitCode" -Encoding ascii
    Write-Host "Native filesystem smoke process exit code: $testExitCode"
    if ($stdoutText) { Write-Host $stdoutText.TrimEnd() }
    if ($stderrText) { Write-Host $stderrText.TrimEnd() }
    exit $testExitCode
}

$repositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$manifestPath = Join-Path $repositoryRoot "src-tauri/Cargo.toml"
# Cargo identifies the exact executable for this feature set, including a
# fresh cache hit or a custom target directory. Never guess by modification time.
$smokeArtifacts = @(cargo test --manifest-path $manifestPath --features "desktop-runtime native-qa" --test native_file_hardening_smoke --no-run --message-format=json-render-diagnostics |
    ForEach-Object {
        $message = $_ | ConvertFrom-Json
        if ($message.reason -eq "compiler-artifact" -and
            $message.target.name -eq "native_file_hardening_smoke" -and
            $message.target.kind -contains "test" -and
            $message.profile.test -eq $true -and
            $message.features -contains "desktop-runtime" -and
            $message.features -contains "native-qa" -and
            $message.executable) {
            $message.executable
        }
    })
if ($LASTEXITCODE -ne 0) {
    throw "could not build the native filesystem smoke test (exit $LASTEXITCODE)"
}
if ($smokeArtifacts.Count -ne 1 -or -not (Test-Path -LiteralPath $smokeArtifacts[0] -PathType Leaf)) {
    throw "expected exactly one Cargo test executable for native_file_hardening_smoke"
}
$testExecutable = Get-Item -LiteralPath $smokeArtifacts[0]
if (-not (Test-Path -LiteralPath "D:\")) {
    throw "the Windows native ordinary-user smoke requires an independent D: volume"
}

$qaName = "FyluraQa_" + [Guid]::NewGuid().ToString("N").Substring(0, 10)
$password = ConvertTo-SecureString (([Guid]::NewGuid().ToString("N")) + "aA1!") -AsPlainText -Force
$userCreated = $false
$userSid = $null
$qaRoot = Join-Path "C:\fylura-native-qa" $qaName
$sourceNamespaceRoot = Split-Path -Parent $qaRoot
$sourceTemp = Join-Path $qaRoot "temp"
$secondaryRoot = Join-Path (Join-Path "D:\fylura-native-qa" $qaName) "secondary"
$secondaryUserRoot = Split-Path -Parent $secondaryRoot
$secondaryNamespaceRoot = Split-Path -Parent $secondaryUserRoot
$evidenceRoot = Join-Path $env:RUNNER_TEMP "fylura-native-file-qa-evidence"
$configPath = Join-Path $qaRoot "fylura-native-file-qa-config.json"
$qaExecutable = Join-Path $qaRoot "bin\native_file_hardening_smoke.exe"
$qaScript = Join-Path $qaRoot "run-native-file-smoke.ps1"

try {
    New-LocalUser -Name $qaName -Password $password -PasswordNeverExpires -AccountNeverExpires -Description "Isolated standard-user Fylura filesystem QA" | Out-Null
    $userCreated = $true
    Add-LocalGroupMember -Group "Users" -Member $qaName
    $userSid = (Get-LocalUser -Name $qaName).SID.Value
    $adminSids = @(Get-LocalGroupMember -Group "Administrators" | ForEach-Object { $_.SID.Value })
    if ($adminSids -contains $userSid) {
        throw "isolated QA account was added to Administrators"
    }

    foreach ($path in @($sourceNamespaceRoot, $secondaryNamespaceRoot, $secondaryUserRoot)) {
        New-Item -ItemType Directory -Path $path -Force | Out-Null
        # Ancestors need only list/read metadata and traversal; never grant the
        # disposable account create/modify rights outside its isolated roots.
        $traverseGrant = "*${userSid}:(RX)"
        & icacls.exe $path /grant $traverseGrant | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "could not grant the ordinary QA account traversal through $path"
        }
    }

    foreach ($path in @($qaRoot, $sourceTemp, $secondaryRoot, $evidenceRoot)) {
        New-Item -ItemType Directory -Path $path -Force | Out-Null
        $grant = "*${userSid}:(OI)(CI)F"
        & icacls.exe $path /grant $grant | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "could not grant the ordinary QA account access to $path"
        }
    }
    New-Item -ItemType Directory -Path (Split-Path -Parent $qaExecutable) -Force | Out-Null
    Copy-Item -LiteralPath $testExecutable.FullName -Destination $qaExecutable
    Copy-Item -LiteralPath $PSCommandPath -Destination $qaScript

    $config = [ordered]@{
        TestExecutable = $qaExecutable
        SourceTemp = $sourceTemp
        SecondaryRoot = $secondaryRoot
        EvidenceRoot = $evidenceRoot
        CopyPerformanceProfile = [bool]$CopyPerformanceProfile
        CopyBufferProfile = [bool]$CopyBufferProfile
        BufferBoundary = [bool]$BufferBoundary
    }
    Set-Content -LiteralPath $configPath -Value ($config | ConvertTo-Json -Compress) -Encoding utf8
    & icacls.exe $configPath /grant "*${userSid}:R" | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "could not grant the ordinary QA account access to its test configuration"
    }

    $credential = [Management.Automation.PSCredential]::new("$env:COMPUTERNAME\$qaName", $password)
    $powershell = (Get-Process -Id $PID).Path
    $arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$qaScript`" -Child -ConfigPath `"$configPath`""
    $process = Start-Process -FilePath $powershell -Credential $credential -LoadUserProfile -ArgumentList $arguments -WorkingDirectory $qaRoot -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "ordinary-user native filesystem smoke failed (exit $($process.ExitCode)); see $evidenceRoot"
    }

    $smokeManifestPath = Join-Path $evidenceRoot "native-file-hardening-smoke.json"
    if (-not (Test-Path -LiteralPath $smokeManifestPath)) {
        throw "ordinary-user native filesystem smoke did not write its manifest"
    }
    $smokeManifest = Get-Content -LiteralPath $smokeManifestPath -Raw | ConvertFrom-Json
    if (-not $smokeManifest.cross_volume_exercised -or $smokeManifest.token_is_administrator -or $smokeManifest.token_security_privilege_enabled) {
        throw "native smoke manifest does not prove distinct volumes and a non-admin token without enabled SeSecurityPrivilege"
    }
    $smokeLogPath = Join-Path $evidenceRoot "native-file-hardening-smoke.log"
    if (-not (Test-Path -LiteralPath $smokeLogPath)) {
        throw "native filesystem smoke did not preserve its test log"
    }
    $smokeLog = Get-Content -LiteralPath $smokeLogPath -Raw
    if ($BufferBoundary) {
        foreach ($size in @("0","4","4095","4096","4097","16384","65536","1048576","mixed")) {
            $count = if ($size -eq "mixed") { 256 } else { 128 }
            foreach ($sample in @(1,2)) {
                foreach ($mode in @("fixed","adaptive")) {
                    $marker = "Windows buffer-only entries=$count sample=$sample mode=$mode uniformBytes=$size "
                    if (-not $smokeLog.Contains($marker)) { throw "Missing boundary record: $marker" }
                }
            }
        }
    }
    foreach ($count in @(10000, 100000, 512)) {
        foreach ($sample in @(1, 2)) {
            foreach ($mode in @("fixed", "adaptive")) {
                $marker = "Windows buffer-only entries=$count sample=$sample mode=$mode "
                if ($smokeLog.Contains($marker) -ne ($CopyBufferProfile -and -not $BufferBoundary)) {
                    throw "Unexpected or missing buffer experiment record: $marker"
                }
            }
        }
    }
    $copyProfileMarkers = @(
        "Windows native performance fileCopy1GiB",
        "Windows native performance fileCopy1GiB sample=2",
        "Windows native performance fileCopy1GiB storage=cross_volume",
        "Windows native performance directory100k entries=100000",
        "Windows native performance directory100k sample=2",
        "Windows native performance directory scenario=10k-4k",
        "Windows native performance directory scenario=mixed-size"
    )
    if ($CopyPerformanceProfile) {
        foreach ($marker in $copyProfileMarkers) {
            if (-not $smokeLog.Contains($marker)) {
                throw "copy performance qualification did not execute required profile marker: $marker"
            }
        }
    } else {
        foreach ($marker in $copyProfileMarkers) {
            if ($smokeLog.Contains($marker)) {
                throw "ordinary native smoke unexpectedly ran the expensive copy performance profile"
            }
        }
    }
    Write-Host "Ordinary-user native filesystem evidence: $smokeManifestPath"
}
finally {
    if (Test-Path -LiteralPath $configPath) {
        Remove-Item -LiteralPath $configPath -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $qaRoot) {
        Remove-Item -LiteralPath $qaRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
    $secondaryParent = Split-Path -Parent $secondaryRoot
    if (Test-Path -LiteralPath $secondaryParent) {
        Remove-Item -LiteralPath $secondaryParent -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($userSid) {
        foreach ($path in @($sourceNamespaceRoot, $secondaryNamespaceRoot)) {
            if (Test-Path -LiteralPath $path) {
                & icacls.exe $path /remove:g "*${userSid}"
                $aclCleanupExitCode = $LASTEXITCODE
                if ($aclCleanupExitCode -ne 0) {
                    throw "could not remove the ordinary QA account ACL from $path (icacls exit $aclCleanupExitCode)"
                }
            }
        }
    }
    if ($userCreated) {
        Remove-LocalUser -Name $qaName -ErrorAction SilentlyContinue
        if ($userSid) {
            Get-CimInstance Win32_UserProfile -Filter "SID='$userSid'" -ErrorAction SilentlyContinue |
                Remove-CimInstance -ErrorAction SilentlyContinue
        }
    }
}

exit 0
