#!/bin/bash
# A2 探针串行 runner：等 fs-probe2 退出 → 依次跑 menu-probe、dwell-probe。
# 每个探针只运行一次；各自内部有门控（BLOCKED 退出码 3 = 用户忙，如实记录）。
BASE="C:/Users/<user>/AppData/Local/Temp/icondock-interrogate/a2-window-input"

echo "$(date +%T) 等待 fs-probe.exe 退出..."
while tasklist //FI "IMAGENAME eq fs-probe.exe" 2>/dev/null | grep -q "fs-probe.exe"; do
  sleep 15
done
echo "$(date +%T) fs-probe 已结束，启动 menu-probe"
"$BASE/menu-probe/target/debug/menu-probe.exe" > "$BASE/menu-probe-run.log" 2>&1
echo "$(date +%T) menu-probe 退出码=$?，启动 dwell-probe"
"$BASE/dwell-probe/target/debug/dwell-probe.exe" > "$BASE/dwell-probe-run.log" 2>&1
echo "$(date +%T) dwell-probe 退出码=$?，ALL_DONE"
