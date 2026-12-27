# Собирает выпуск в dist: aska.exe и ASKA-Setup.exe
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
# Личные пути этого компьютера не должны попасть в .exe
$home_ = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$cfg = "[target.x86_64-pc-windows-msvc]`nrustflags = ['--remap-path-prefix=$home_=cargo', '--remap-path-prefix=$env:USERPROFILE=home', '--remap-path-prefix=$PWD=aska']"
New-Item -ItemType Directory -Force target | Out-Null
[IO.File]::WriteAllText("$PWD\target\remap.toml", $cfg)
cargo build --config target/remap.toml --release --bin aska --bin aska-setup --features setup
if ($LASTEXITCODE) { throw 'Сборка не удалась' }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\aska.exe dist\aska.exe
Copy-Item target\release\aska-setup.exe dist\ASKA-Setup.exe
Get-ChildItem dist\*.exe | ForEach-Object { '{0}  {1:N2} МБ  {2}' -f $_.Name, ($_.Length / 1MB), (Get-FileHash $_).Hash.ToLower() }
