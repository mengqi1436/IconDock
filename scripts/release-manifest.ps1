# release-manifest.ps1 —— 生成并签名更新清单 latest.json / latest.sig（方案 9.3 / 9.4）。
#
# 本文件必须保存为"UTF-8 带 BOM"编码！
# 原因：本机只有 Windows PowerShell 5.1，它对无 BOM 文件按系统 ANSI 代码页（GBK）解读，
# 文件里的中文注释会被读坏甚至解析失败。用 Write 工具生成文件会丢 BOM，
# 生成后必须用以下命令补回 BOM（在本仓库根目录执行）：
#   printf '\xEF\xBB\xBF' | cat - scripts/release-manifest.ps1 > scripts/_tmp.ps1 && mv scripts/_tmp.ps1 scripts/release-manifest.ps1
# 用 PowerShell 7（pwsh）执行本脚本也兼容（pwsh 对无 BOM 文件默认按 UTF-8 读）。
#
# 用法（在仓库根目录）：
#   powershell -ExecutionPolicy Bypass -File scripts\release-manifest.ps1 ^
#     -PackagePath artifacts\IconDock-Setup-1.2.0.exe -Version 1.2.0 [-OutDir update]
#
# 前置条件：
#   1. 环境变量 ICONDOCK_SIGNING_KEY 已设为 base64 私钥（cargo xtask keygen 生成，
#      生产密钥只存 GitHub Secrets，不落仓库）。
#   2. 仓库里的 crates/icondock-app/src/update/public_key.txt 已替换为与该私钥
#      配对的公钥（应用与 xtask verify 共用这份公钥）。
#
# 做的事：算安装包的 SHA-256 -> 写 latest.json（UTF-8 无 BOM、字段顺序固定
# version/url/sha256/release_page、末尾一个 LF；url 指向 Release 附件的安装包，
# 2026-12-28 起分发只有安装包）-> cargo xtask sign 签名 -> cargo xtask verify 自检。
# 任何一步失败都以非零退出码结束。
param(
    [Parameter(Mandatory = $true)]
    [string]$PackagePath,
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'

# 仓库根（本脚本在 scripts/ 下）
$RepoRoot = Split-Path -Parent $PSScriptRoot

# ---- 参数校验 ------------------------------------------------------------
if (-not (Test-Path -LiteralPath $PackagePath -PathType Leaf)) {
    Write-Error "找不到安装包：$PackagePath"
    exit 1
}
# 版本号必须形如 1.2.0（可带 -beta.1 之类的预发布段）：它会被拼进 URL 与 JSON，
# 校验格式同时杜绝引号注入。
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.\-]+)?$') {
    Write-Error "版本号格式不对：$Version（应为 x.y.z 或 x.y.z-预发布段）"
    exit 1
}
$SigningKey = $env:ICONDOCK_SIGNING_KEY
if ([string]::IsNullOrWhiteSpace($SigningKey)) {
    Write-Error "未设置环境变量 ICONDOCK_SIGNING_KEY（base64 私钥，cargo xtask keygen 生成）"
    exit 1
}

# ---- 输出目录 ------------------------------------------------------------
if ([string]::IsNullOrEmpty($OutDir)) {
    # 默认写到仓库的 update/ 目录：CI 把这两个文件提交回 main（客户端读 raw 链接）
    $OutDir = Join-Path $RepoRoot 'update'
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$ManifestPath = Join-Path (Resolve-Path $OutDir) 'latest.json'

# ---- 计算 SHA-256（小写十六进制） ------------------------------------------
$Hash = (Get-FileHash -LiteralPath $PackagePath -Algorithm SHA256).Hash.ToLowerInvariant()

# ---- 拼 JSON：字段顺序固定 version -> url -> sha256 -> release_page，紧凑格式 ----
# 末尾恰好一个 LF（\n，不是 CRLF）：签名与客户端验的都是原始字节，仓库 .gitattributes
# 规定文本一律 LF，CRLF 会在入库时被转换、导致签名对不上。
# 不用 ConvertTo-Json：5.1 的输出格式（缩进、空格）不可控，固定字节必须手工拼。
$Url = "https://github.com/mengqi1436/IconDock/releases/download/v$Version/IconDock-Setup-$Version.exe"
$ReleasePage = "https://github.com/mengqi1436/IconDock/releases/tag/v$Version"
$Lf = [char]10
$Json = '{"version":"' + $Version + '","url":"' + $Url + '","sha256":"' + $Hash + `
    '","release_page":"' + $ReleasePage + '"}' + $Lf

# ---- 写文件：明确 UTF-8 无 BOM ---------------------------------------------
# 必须用 [IO.File]::WriteAllText 并显式传 UTF8Encoding($false)；
# 不能用 Out-File：5.1 默认 UTF-16，-Encoding utf8 也带 BOM，都会破坏清单字节。
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($ManifestPath, $Json, $Utf8NoBom)

# ---- 字节自检：无 BOM -------------------------------------------------------
$HeadBytes = [System.IO.File]::ReadAllBytes($ManifestPath)[0..2]
if ($HeadBytes[0] -eq 0xEF -and $HeadBytes[1] -eq 0xBB -and $HeadBytes[2] -eq 0xBF) {
    Write-Error "latest.json 开头出现了 UTF-8 BOM，清单字节必须稳定，检查脚本写文件的方式"
    exit 1
}

# ---- 签名（写 latest.sig 到同目录） -----------------------------------------
Write-Host "正在签名 $ManifestPath ..."
& cargo run -q --manifest-path (Join-Path $RepoRoot 'Cargo.toml') -p xtask -- sign $ManifestPath
if ($LASTEXITCODE -ne 0) {
    Write-Error "cargo xtask sign 失败（退出码 $LASTEXITCODE）"
    exit 1
}

# ---- 验签自检：签名之后立刻验证，防止把坏清单发出去 --------------------------
& cargo run -q --manifest-path (Join-Path $RepoRoot 'Cargo.toml') -p xtask -- verify $ManifestPath
if ($LASTEXITCODE -ne 0) {
    Write-Error "cargo xtask verify 自检失败（退出码 $LASTEXITCODE），清单不能发布"
    exit 1
}

# ---- 签名文件自检：单行 base64、无多余行 -------------------------------------
$SignaturePath = Join-Path (Resolve-Path $OutDir) 'latest.sig'
$SignatureLines = @(Get-Content -LiteralPath $SignaturePath)
if ($SignatureLines.Count -ne 1 -or [string]::IsNullOrWhiteSpace($SignatureLines[0])) {
    Write-Error "latest.sig 应为单行 base64，实际 $($SignatureLines.Count) 行"
    exit 1
}

Write-Host "清单生成完成："
Write-Host "  $ManifestPath"
Write-Host "  $SignaturePath"
Write-Host "发布时把这两个文件一起放进仓库 update/ 目录（或作为 Release 附件）。"
exit 0
