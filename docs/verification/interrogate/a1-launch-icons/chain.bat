@echo off
rem A1 probe chain: store probe first, then g2 icons probe. Each probe runs its own idle gate.
"C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a1-launch-icons\probe-launch\target\release\probe-launch.exe" store > "C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a1-launch-icons\probe-launch\chain-store.log" 2>&1
"C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a1-launch-icons\g2-icons-probe\target\release\g2probe.exe" > "C:\Users\<user>\AppData\Local\Temp\icondock-interrogate\a1-launch-icons\chain-g2.log" 2>&1
