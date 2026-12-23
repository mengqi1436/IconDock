# 列出一个 PE 文件的导入表，发现以禁用前缀开头的 DLL 就以失败退出。
# 不依赖 dumpbin 之类的工具，本机与 CI 用同一份。
#
# 用法：powershell -File scripts\check-imports.ps1 target\release\IconDock.exe
#
# 这个文件必须保持带 UTF-8 BOM：Windows PowerShell 5.1 把不带 BOM 的文件按系统代码页读，
# 中文字符串会被读坏，脚本无法解析。
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    # IconDock 静态链接了 C 运行库，不该再依赖这些 DLL
    [string[]]$Forbidden = @('VCRUNTIME', 'MSVCP', 'api-ms-win-crt')
)

$ErrorActionPreference = 'Stop'
$bytes = [IO.File]::ReadAllBytes((Resolve-Path $Exe).Path)

function U16([int]$offset) { [BitConverter]::ToUInt16($bytes, $offset) }
function U32([int]$offset) { [BitConverter]::ToUInt32($bytes, $offset) }

$pe = [int](U32 0x3C)
if ((U32 $pe) -ne 0x00004550) { throw "$Exe 不是 PE 文件" }

$optionalHeader = $pe + 24
$magic = U16 $optionalHeader
# 数据目录从可选头的固定偏移开始，PE32 与 PE32+ 不同
$dataDirectories = if ($magic -eq 0x20B) { $optionalHeader + 112 } else { $optionalHeader + 96 }
$importRva = U32 ($dataDirectories + 8)
$importSize = U32 ($dataDirectories + 12)

$sectionCount = U16 ($pe + 6)
$sectionTable = $optionalHeader + (U16 ($pe + 20))

function RvaToOffset([uint32]$rva) {
    for ($i = 0; $i -lt $sectionCount; $i++) {
        $section = $sectionTable + $i * 40
        $virtualAddress = U32 ($section + 12)
        $rawSize = U32 ($section + 16)
        $rawPointer = U32 ($section + 20)
        if ($rva -ge $virtualAddress -and $rva -lt ($virtualAddress + $rawSize)) {
            return [int]($rawPointer + ($rva - $virtualAddress))
        }
    }
    throw "RVA $rva 不在任何节里，文件可能已损坏"
}

$names = @()
if ($importRva -ne 0) {
    $descriptor = RvaToOffset $importRva
    # 每个 IMAGE_IMPORT_DESCRIPTOR 是 20 字节，最后一项全为零
    while ($true) {
        $nameRva = U32 ($descriptor + 12)
        if ($nameRva -eq 0) { break }
        $start = RvaToOffset $nameRva
        $end = $start
        while ($bytes[$end] -ne 0) { $end++ }
        $names += [Text.Encoding]::ASCII.GetString($bytes, $start, $end - $start)
        $descriptor += 20
    }
    # 自检：PE 头记着导入目录的大小，每个描述符 20 字节，末尾还有一个全零的
    $expected = [int]($importSize / 20) - 1
    if ($names.Count -ne $expected) {
        throw "解析出 $($names.Count) 个导入，PE 头里记的是 $expected 个，脚本解析有误"
    }
}
if ($names.Count -eq 0) { throw "$Exe 没有导入表，解析可能有误" }

Write-Output "导入的 DLL（$($names.Count) 个）："
$names | Sort-Object | ForEach-Object { Write-Output "  $_" }

$bad = $names | Where-Object {
    $name = $_
    $Forbidden | Where-Object { $name.StartsWith($_, [StringComparison]::OrdinalIgnoreCase) }
}
if ($bad) {
    Write-Error "产物依赖了不该依赖的 DLL：$($bad -join '、')"
    exit 1
}
Write-Output "核对通过"
