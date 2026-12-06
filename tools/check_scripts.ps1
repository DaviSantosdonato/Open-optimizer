# Checks every PowerShell script Open Optimizer can run, without running any of them:
#  - the script parses (no syntax errors)
#  - every command it calls exists on this PC
#  - every named parameter exists on that command (or is an unambiguous prefix / alias)
#  - every literal value passed to an enum parameter is one of the allowed values
# Usage:  .\target\debug\open_optimizer.exe --dump-scripts > scripts.txt ; .\tools\check_scripts.ps1 scripts.txt
param([string]$Path)

$text = Get-Content -LiteralPath $Path -Raw -Encoding UTF8
$blocks = [regex]::Split($text, '(?m)^@@@ ') | Where-Object { $_.Trim() }
$problems = 0
$checked = 0
$cmdCache = @{}
foreach ($b in $blocks) {
    $nl = $b.IndexOf("`n")
    $name = $b.Substring(0, $nl).Trim()
    $script = $b.Substring($nl + 1)
    $checked++
    $tokens = $null; $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseInput($script, [ref]$tokens, [ref]$errors)
    foreach ($e in $errors) { "[$name] SINTAXE: $($e.Message)"; $problems++ }
    # functions the script defines itself (OOPwr and the like) are not commands to look up
    $own = @($ast.FindAll({ $args[0] -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $true) | ForEach-Object { $_.Name })
    $cmds = $ast.FindAll({ $args[0] -is [System.Management.Automation.Language.CommandAst] }, $true)
    foreach ($c in $cmds) {
        $cn = $c.GetCommandName()
        if (-not $cn -or $own -contains $cn) { continue }
        if (-not $cmdCache.ContainsKey($cn)) { $cmdCache[$cn] = Get-Command $cn -ErrorAction SilentlyContinue }
        $cmd = $cmdCache[$cn]
        if (-not $cmd) { "[$name] COMANDO NÃO EXISTE: $cn"; $problems++; continue }
        if ($cmd.CommandType -eq 'Application') { continue }
        $params = $cmd.Parameters
        if (-not $params) { continue }
        $els = $c.CommandElements
        for ($i = 1; $i -lt $els.Count; $i++) {
            $el = $els[$i]
            if ($el -isnot [System.Management.Automation.Language.CommandParameterAst]) { continue }
            $pn = $el.ParameterName
            $match = @($params.Keys | Where-Object { $_ -like "$pn*" })
            $alias = @($params.Values | Where-Object { $_.Aliases -contains $pn })
            $exact = $params.Keys | Where-Object { $_ -eq $pn }
            $p = $null
            if ($exact) { $p = $params[$exact] } elseif ($alias.Count -eq 1) { $p = $alias[0] } elseif ($match.Count -eq 1) { $p = $params[$match[0]] }
            # parameters the registry provider adds at run time (dynamic parameters)
            if (-not $p -and @('Set-ItemProperty', 'New-ItemProperty') -contains $cmd.Name -and @('Type', 'PropertyType') -contains $pn) { continue }
            if (-not $p) { "[$name] PARÂMETRO INVÁLIDO: $cn -$pn"; $problems++; continue }
            # literal value for an enum parameter
            $val = $el.Argument
            if (-not $val -and ($i + 1) -lt $els.Count -and $els[$i + 1] -is [System.Management.Automation.Language.StringConstantExpressionAst]) { $val = $els[$i + 1] }
            $t = $p.ParameterType
            if ($t.IsArray) { $t = $t.GetElementType() }
            if ($val -is [System.Management.Automation.Language.StringConstantExpressionAst] -and $t.IsEnum) {
                if (-not ($t.GetEnumNames() -contains $val.Value)) { "[$name] VALOR INVÁLIDO: $cn -$pn $($val.Value) (aceita: $($t.GetEnumNames() -join ', '))"; $problems++ }
            }
        }
    }
}
""
"$checked scripts verificados, $problems problema(s)."
# an empty list means the dump failed, not that everything is fine
if ($checked -eq 0) { "Nenhum script para verificar: o --dump-scripts falhou?"; exit 1 }
if ($problems) { exit 1 }
