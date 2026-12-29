# 生成并签名更新清单 latest.json / latest.sig（清单 url 指向安装包）。
# 注意：本文件必须存成带 BOM 的 UTF-8，PowerShell 5.1 会把无 BOM 的中文当 GBK 读坏。
# 编辑时若丢了 BOM，在仓库根目录跑这句补回：
#   printf '\xEF\xBB\xBF' | cat - scripts/release-manifest.ps1 > scripts/_tmp.ps1 && mv scripts/_tmp.ps1 scripts/release-manifest.ps1
# 用法：powershell -ExecutionPolicy Bypass -File scripts\release-manifest.ps1 -PackagePath 安装包.exe -Version 1.2.0 [-OutDir update]
# 前置条件：环境变量 ICONDOCK_SIGNING_KEY 设为 base64 私钥，且 crates/icondock-app/src/update/public_key.txt 是对应公钥。
param(
    [Parameter(Mandatory = $true)]
    [string]$PackagePath,
    [Parameter(Mandatory = $true)]
    [string]$Version,
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot

if (-not (Test-Path -LiteralPath $PackagePath -PathType Leaf)) {
    Write-Error "找不到安装包：$PackagePath"
    exit 1
}
# 版本号会被拼进网址和 JSON，检查格式是为了防止有人往里面塞引号破坏内容。
if ($Version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.\-]+)?$') {
    Write-Error "版本号格式不对：$Version（应为 x.y.z 或 x.y.z-预发布段）"
    exit 1
}
$SigningKey = $env:ICONDOCK_SIGNING_KEY
if ([string]::IsNullOrWhiteSpace($SigningKey)) {
    Write-Error "未设置环境变量 ICONDOCK_SIGNING_KEY（base64 私钥，cargo xtask keygen 生成）"
    exit 1
}

if ([string]::IsNullOrEmpty($OutDir)) {
    # 默认写到 update/：CI 会把生成的文件提交回 main 供客户端下载读取
    $OutDir = Join-Path $RepoRoot 'update'
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$ManifestPath = Join-Path (Resolve-Path $OutDir) 'latest.json'

$Hash = (Get-FileHash -LiteralPath $PackagePath -Algorithm SHA256).Hash.ToLowerInvariant()

# 签名和客户端验签都是逐字节比对，所以 JSON 字节必须次次一样：字段顺序固定、末尾只一个 LF（不能是 CRLF），
# 也不用 ConvertTo-Json（PowerShell 5.1 会加不可控的缩进空格），手工拼最稳。
$Url = "https://github.com/mengqi1436/IconDock/releases/download/v$Version/IconDock-Setup-$Version.exe"
$ReleasePage = "https://github.com/mengqi1436/IconDock/releases/tag/v$Version"
$Lf = [char]10
$Json = '{"version":"' + $Version + '","url":"' + $Url + '","sha256":"' + $Hash + `
    '","release_page":"' + $ReleasePage + '"}' + $Lf

# 写文件必须明确用无 BOM 的 UTF-8：Out-File 默认写 UTF-16，-Encoding utf8 又带 BOM，都会让签名的字节对不上。
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($ManifestPath, $Json, $Utf8NoBom)

$HeadBytes = [System.IO.File]::ReadAllBytes($ManifestPath)[0..2]
if ($HeadBytes[0] -eq 0xEF -and $HeadBytes[1] -eq 0xBB -and $HeadBytes[2] -eq 0xBF) {
    Write-Error "latest.json 开头出现了 UTF-8 BOM，清单字节必须稳定，检查脚本写文件的方式"
    exit 1
}

Write-Host "正在签名 $ManifestPath ..."
& cargo run -q --manifest-path (Join-Path $RepoRoot 'Cargo.toml') -p xtask -- sign $ManifestPath
if ($LASTEXITCODE -ne 0) {
    Write-Error "cargo xtask sign 失败（退出码 $LASTEXITCODE）"
    exit 1
}

# 签完立刻自己验一遍，防止把坏清单发出去
& cargo run -q --manifest-path (Join-Path $RepoRoot 'Cargo.toml') -p xtask -- verify $ManifestPath
if ($LASTEXITCODE -ne 0) {
    Write-Error "cargo xtask verify 自检失败（退出码 $LASTEXITCODE），清单不能发布"
    exit 1
}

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
