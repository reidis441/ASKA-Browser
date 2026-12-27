# Пересобирает шейдеры (нужен Windows SDK). Готовые .cso лежат в репозитории.
$fxc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\fxc.exe" | Sort-Object FullName | Select-Object -Last 1
$a = Join-Path $PSScriptRoot '..\assets'
& $fxc.FullName /nologo /O3 /T vs_4_0 /E vs /Fo "$a\wall_vs.cso" "$a\wall.hlsl"
& $fxc.FullName /nologo /O3 /T ps_4_0 /E ps /Fo "$a\wall_ps.cso" "$a\wall.hlsl"
