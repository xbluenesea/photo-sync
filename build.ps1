# photo_sync 릴리스 빌드 + 완성된 exe를 Documents\PROGRAM\photo-sync 폴더에 복사
# 사용: powershell -NoProfile -ExecutionPolicy Bypass -File build.ps1
$ErrorActionPreference = "Stop"

$mingw = "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe\mingw64\bin"
$env:PATH = "$mingw;$env:PATH"

$programDir = "C:\Users\BlueNEsea\Documents\PROGRAM"
$projectDir = Join-Path $programDir "photo-sync"
$builtExe = "$projectDir\target\release\photo_sync.exe"
$finalExe = "$projectDir\photo_sync.exe"

Get-Process photo_sync -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build 실패 (code $LASTEXITCODE)" }

New-Item -ItemType Directory -Path $projectDir -Force | Out-Null
Copy-Item $builtExe $finalExe -Force

# 코딩 완료 시 PROGRAM\photo-sync 아래 임의(무작위) 이름의 폴더를 만들어 완성 exe를 보관
$rnd = -join ((48..57) + (97..122) | Get-Random -Count 8 | ForEach-Object { [char]$_ })
$doneDir = Join-Path $projectDir "photo_sync_$rnd"
New-Item -ItemType Directory -Path $doneDir -Force | Out-Null
Copy-Item $builtExe (Join-Path $doneDir "photo_sync.exe") -Force

Write-Output "완료: $finalExe"
Write-Output "보관: $doneDir"
Get-Item $finalExe | Select-Object FullName, Length, LastWriteTime
