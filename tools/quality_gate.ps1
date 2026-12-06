# O portão automático do padrão de qualidade (QUALITY.md do Open Build, parte 1). Roda depois de
# `cargo build --release`; se qualquer etapa falhar, sai com erro e nada é publicado.
# Uso local: .\tools\quality_gate.ps1   (no GitHub: release.yml e quality.yml)
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
[Environment]::CurrentDirectory = $root   # cmd /c usa o diretório do processo, não o do PowerShell
$exe = Join-Path $root 'target\release\open_optimizer.exe'
$list = Join-Path $root 'scripts.txt'
$failed = @()

function Step([string]$name, [scriptblock]$body) {
    Write-Host ""
    Write-Host "=== $name"
    $global:LASTEXITCODE = 0
    $ok = & $body
    if ($global:LASTEXITCODE -ne 0 -or $ok -eq $false) {
        Write-Host "XX ${name}: FALHOU"
        $script:failed += $name
    } else {
        Write-Host "OK $name"
    }
}

Step 'Testes automáticos (cargo test)' {
    cmd /c "cargo test --release --locked 2>&1" | Out-Host
}

# compiling the tests runs build.rs, which moves the .exe aside: build it again (quick) before using it
Step 'Executável atualizado' {
    cmd /c "cargo build --release --locked 2>&1" | Select-Object -Last 1 | Out-Host
    Test-Path $exe
}

Step 'Self-test (o app abre, lê cada ajuste e fecha)' {
    $out = cmd /c "`"$exe`" --self-test 2>&1"
    $out | Select-Object -Last 2 | Out-Host
    [bool]($out -match '^total: \d+ optimizations')
}

Step 'Scripts de PowerShell (sintaxe, comandos e parâmetros)' {
    cmd /c "`"$exe`" --dump-scripts > `"$list`""
    & (Join-Path $PSScriptRoot 'check_scripts.ps1') $list | Out-Host
    $code = $LASTEXITCODE
    Remove-Item $list -ErrorAction SilentlyContinue
    $global:LASTEXITCODE = $code
}

Write-Host ""
if ($failed.Count) {
    Write-Host "Portão de qualidade: $($failed.Count) etapa(s) falharam: $($failed -join '; '). Nada é publicado."
    exit 1
}
Write-Host "Portão de qualidade: tudo passou."
