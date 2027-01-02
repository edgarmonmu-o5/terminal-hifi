param([ValidateSet("Release","Debug")][string]$Configuration="Release",[switch]$Smoke)
$ErrorActionPreference="Stop"
Set-Location (Resolve-Path "$PSScriptRoot/..")
$root=(Get-Location).Path
$project=Join-Path $root "apps/winui"
$out=Join-Path $root "dist/TerminalHiFi"
$profile=$Configuration.ToLower()
$flags=@()
if($Configuration -eq "Release"){ $flags+= "--release" }
$target=(cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
if($LASTEXITCODE){throw "Cargo metadata"}
$bindings=$null
cargo --config .github/test.toml build --locked -p ffi-c -p player-tui --lib --bin terminal-hifi @flags --message-format=json-render-diagnostics | ForEach-Object {
    $msg=$_ | ConvertFrom-Json
    if ($msg.reason -eq "build-script-executed" -and (Test-Path (Join-Path $msg.out_dir "Native.g.cs"))) {
        $bindings=Join-Path $msg.out_dir "Native.g.cs"
    }
}
if ($LASTEXITCODE -or !$bindings) {throw "No se generaron el motor y sus enlaces"}
Copy-Item $bindings "$project/Native.g.cs" -Force
Copy-Item "$target/$profile/terminal_hifi_core.dll" "$project/terminal_hifi_core.dll" -Force
dotnet publish "$project/TerminalHiFi.csproj" -c $Configuration -p:Platform=x64 -r win-x64 --self-contained true -o $out
if($LASTEXITCODE){throw "Falló la publicación de WinUI"}
# Verify the app index as well as the Windows App SDK runtime indexes.
if(!(Test-Path "$out/TerminalHiFi.pri")){
    $pri=Get-ChildItem "$project/bin","$project/obj" -Recurse -Filter "TerminalHiFi.pri" |
        Where-Object { $_.FullName.Contains("\$Configuration\") } |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if(!$pri){throw "Falta el índice de recursos de la aplicación TerminalHiFi.pri"}
    Copy-Item $pri.FullName $out -Force
}
Copy-Item "$target/$profile/terminal-hifi.exe" $out -Force
Copy-Item "$root/RELEASE.md" "$out/LEEME.md" -Force
if(!(Test-Path "$out/terminal_hifi_core.dll")){throw "Falta la DLL"}
python scripts/package_windows.py $out --notices
if($LASTEXITCODE){throw "No se generaron las licencias"}
if($Smoke){
    $previousHome=$env:THFI_HOME
    $previousTest=$env:THFI_WINUI_TEST
    try {
        $env:THFI_WINUI_TEST="1"
        $env:THFI_HOME=Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
        New-Item -ItemType Directory -Path $env:THFI_HOME | Out-Null
        $start=Get-Date
        $p=Start-Process "$out/TerminalHiFi.exe" -ArgumentList '--smoke-test' -WorkingDirectory $out -PassThru
        if(!$p.WaitForExit(112000)){$p.Kill();throw "La ventana de prueba no respondió"}
        if($p.ExitCode -ne 0 -or !(Test-Path "$env:THFI_HOME/smoke.ok")){
            Get-ChildItem $out -Include "*.pri","*.xbf","*Canvas*.dll" -Recurse |
                Select-Object -First 20 -ExpandProperty FullName | Write-Host
            Get-WinEvent -FilterHashtable @{LogName="Application";StartTime=$start;Level=2} -ErrorAction SilentlyContinue |
                Where-Object Message -Match "TerminalHiFi" | Select-Object -First 2 -ExpandProperty Message | Write-Host
            throw "Error al abrir WinUI ($($p.ExitCode))"
        }
    } finally {
        Get-Content "$env:THFI_HOME/terminal-hifi-startup.log" -ErrorAction SilentlyContinue | Write-Host
        $env:THFI_HOME=$previousHome
        $env:THFI_WINUI_TEST=$previousTest
    }
}
