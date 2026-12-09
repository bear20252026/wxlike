<#
.SYNOPSIS
    WxLike Windows 安装包签名钩子（signtool / SHA-256 / RFC3161 时间戳）。

.DESCRIPTION
    对 Tauri 产出的 NSIS .exe / WiX .msi 执行 Authenticode 签名，并在签名后用
    `signtool verify /pa /v` 校验。脚本只消费 CI secret / 本机 PFX，不内置证书。

    失败策略（fail-closed，禁止静默跳过）：
      - 缺少 WINDOWS_CERT_PFX_BASE64（或 WINDOWS_CERT_PFX_PATH）/ WINDOWS_CERT_PASSWORD
        且未显式 -AllowUnsigned：打印缺失变量并以退出码 3 退出，绝不假装已签名。
      - -AllowUnsigned：显式允许跳过签名，打印警告后退出 0；产物未签名，属发布阻塞
        （SmartScreen 会拦截，企业 AppLocker/WDAC 可能直接拒绝）。

.PARAMETER Path
    待签名的安装包路径（.exe / .msi）。

.PARAMETER DryRun
    只打印将要执行的 signtool 命令，不实际签名（Linux/macOS 评审用；本机无 pwsh 时
    可用静态检查，见 docs/release-signing.md）。

.PARAMETER AllowUnsigned
    显式允许无证书时跳过签名（仅内部测试；发布阻塞）。

.EXAMPLE
    pwsh -File scripts/win-sign.ps1 -Path ui/src-tauri/target/release/bundle/nsis/WxLike_0.4.1_x64-setup.exe
    # 有 secret 时真签；无 secret 时退出码 3。

.EXAMPLE
    pwsh -File scripts/win-sign.ps1 -Path installer.exe -DryRun
    # 只打印命令，不执行。

.EXAMPLE
    pwsh -File scripts/win-sign.ps1 -Path installer.exe -AllowUnsigned
    # 显式跳过（警告 + 发布阻塞），退出 0。

.NOTES
    所需环境变量（CI secrets）：
      WINDOWS_CERT_PFX_BASE64   PFX 证书的 base64（CI 推荐；与 WINDOWS_CERT_PFX_PATH 二选一）
      WINDOWS_CERT_PFX_PATH    本机 PFX 文件路径（本地开发可选）
      WINDOWS_CERT_PASSWORD     PFX 密码
      WINDOWS_TIMESTAMP_URL     RFC3161 时间戳服务器 URL（可选但强烈建议，如
                                http://timestamp.digicert.com；缺失时签名不带时间戳）
    退出码：0 成功 / 显式跳过 / DryRun；2 参数或文件错误；3 缺证书 fail-closed；4 signtool 失败。
#>

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, HelpMessage = "待签名的 .exe/.msi 安装包路径")]
    [string]$Path,

    [switch]$DryRun,

    [switch]$AllowUnsigned
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-EnvOrNull {
    param([string]$Name)
    return [Environment]::GetEnvironmentVariable($Name)
}

function Write-Info {
    param([string]$Message)
    Write-Host "[win-sign] $Message"
}

# 组装 signtool 签名参数（真实运行与 DryRun 共用，保证评审命令与执行命令一致）。
function Build-SignArguments {
    param(
        [string]$PfxPath,
        [string]$Password,
        [string]$TargetPath,
        [string]$TimestampUrl
    )
    $signArgs = @('sign', '/fd', 'sha256')
    if (-not [string]::IsNullOrWhiteSpace($TimestampUrl)) {
        $signArgs += @('/tr', $TimestampUrl, '/td', 'sha256')
    }
    $signArgs += @('/f', $PfxPath)
    if (-not [string]::IsNullOrEmpty($Password)) {
        $signArgs += @('/p', $Password)
    }
    $signArgs += $TargetPath
    return ,$signArgs
}

$pfxBase64     = Get-EnvOrNull 'WINDOWS_CERT_PFX_BASE64'
$pfxPathEnv    = Get-EnvOrNull 'WINDOWS_CERT_PFX_PATH'
$pfxPassword   = Get-EnvOrNull 'WINDOWS_CERT_PASSWORD'
$timestampUrl  = Get-EnvOrNull 'WINDOWS_TIMESTAMP_URL'

# ---------------------------------------------------------------------------
# DryRun：不检查文件存在、不解码证书，只打印计划命令。
# ---------------------------------------------------------------------------
if ($DryRun) {
    Write-Info "DRY-RUN：只打印命令，不实际签名；以下命令不代表产物已签名。"
    Write-Info "Path=$Path"

    $displayPfx = if (-not [string]::IsNullOrWhiteSpace($pfxBase64)) {
        '<WINDOWS_CERT_PFX_BASE64-decoded-to-temp.pfx>'
    } elseif (-not [string]::IsNullOrWhiteSpace($pfxPathEnv)) {
        $pfxPathEnv
    } else {
        '<WINDOWS_CERT_PFX_BASE64>'
    }
    $displayPassword = if (-not [string]::IsNullOrEmpty($pfxPassword)) { '***' } else { '<WINDOWS_CERT_PASSWORD>' }

    $dryArgs = Build-SignArguments -PfxPath $displayPfx -Password $displayPassword `
        -TargetPath $Path -TimestampUrl $timestampUrl
    Write-Host ("+ signtool " + ($dryArgs -join ' '))
    Write-Host "+ signtool verify /pa /v `"$Path`""
    if ([string]::IsNullOrWhiteSpace($timestampUrl)) {
        Write-Info "未设置 WINDOWS_TIMESTAMP_URL：真实命令不含 /tr（签名将不带 RFC3161 时间戳）。"
    }
    Write-Info "DRY-RUN 结束：未执行签名，也未声称成功。"
    exit 0
}

# ---------------------------------------------------------------------------
# 真实运行：路径校验。
# ---------------------------------------------------------------------------
if (-not (Test-Path -LiteralPath $Path)) {
    Write-Host "::error::[win-sign] 待签名文件不存在: $Path"
    exit 2
}

# ---------------------------------------------------------------------------
# 凭据 fail-closed 闸门（显式 -AllowUnsigned 除外）。
# ---------------------------------------------------------------------------
$hasCert = (-not [string]::IsNullOrWhiteSpace($pfxBase64)) -or `
           (-not [string]::IsNullOrWhiteSpace($pfxPathEnv))
$hasPassword = -not [string]::IsNullOrEmpty($pfxPassword)

if (-not $hasCert -or -not $hasPassword) {
    if ($AllowUnsigned) {
        Write-Warning "[win-sign] ALLOW-UNSIGNED：缺少证书/密码，按显式开关跳过签名；产物未签名（发布阻塞，SmartScreen 会拦截）。"
        exit 0
    }
    Write-Host "::error::[win-sign] fail-closed：缺少 Windows 代码签名证书（WINDOWS_CERT_PFX_BASE64 或 WINDOWS_CERT_PFX_PATH）或 WINDOWS_CERT_PASSWORD。"
    Write-Host "::error::[win-sign] 显式传 -AllowUnsigned 可跳过（仅内部测试，产物未签名，属发布阻塞）。"
    exit 3
}

# ---------------------------------------------------------------------------
# 解码 base64 PFX 到临时文件（CI 推荐路径），随后签名 + 校验，最后清理。
# ---------------------------------------------------------------------------
$tempPfx = $null
try {
    if (-not [string]::IsNullOrWhiteSpace($pfxBase64)) {
        $tempPfx = Join-Path $env:TEMP ("wxlike-sign-{0}.pfx" -f [guid]::NewGuid().ToString('N'))
        [IO.File]::WriteAllBytes($tempPfx, [Convert]::FromBase64String($pfxBase64))
        $pfxToUse = $tempPfx
    } else {
        $pfxToUse = $pfxPathEnv
    }

    $signArgs = Build-SignArguments -PfxPath $pfxToUse -Password $pfxPassword `
        -TargetPath $Path -TimestampUrl $timestampUrl

    $displayArgs = $signArgs | ForEach-Object {
        if ($_ -eq $pfxPassword) { '***' } else { $_ }
    }
    Write-Info ("signtool " + ($displayArgs -join ' '))

    & signtool @signArgs
    if ($LASTEXITCODE -ne 0) {
        Write-Host "::error::[win-sign] signtool sign 失败，exit=$LASTEXITCODE"
        exit 4
    }

    & signtool verify /pa /v $Path
    if ($LASTEXITCODE -ne 0) {
        Write-Host "::error::[win-sign] signtool verify /pa /v 失败，exit=$LASTEXITCODE"
        exit 4
    }

    Write-Info "签名 + 验证完成：$Path"
    exit 0
} finally {
    if ($tempPfx -and (Test-Path -LiteralPath $tempPfx)) {
        Remove-Item -LiteralPath $tempPfx -Force -ErrorAction SilentlyContinue
    }
}
