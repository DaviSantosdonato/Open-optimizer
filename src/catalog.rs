//! The optimization catalog. Ids, sections and Windows settings follow the original program's
//! catalog (see MECHANICS.md for the addresses they were read from). Descriptions are our own.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hive {
    Hkcu,
    Hklm,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Dw(u32),
    Sz(&'static str),
    Bin(&'static [u8]),
}

#[derive(Clone, Debug)]
pub enum Op {
    /// Write a registry value.
    Reg(Hive, &'static str, &'static str, Val),
    /// Service start type (2 auto, 3 on demand, 4 disabled).
    Svc(&'static str, u32),
    /// Disable a scheduled task (re-enabled on revert).
    Task(&'static str),
    /// Create a key whose default value is empty (removed on revert if it was new).
    Key(Hive, &'static str),
    /// PowerShell to apply / to revert.
    Ps(&'static str, &'static str),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Restart {
    None,
    Logon,
    Reboot,
}

#[derive(Clone, Debug)]
pub struct Tweak {
    pub id: &'static str,
    pub cat: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub warn: Option<&'static str>,
    pub risk: Risk,
    pub restart: Restart,
    pub ops: Vec<Op>,
}

use Hive::*;
use Op::*;
use Val::*;

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const CDM: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const MM: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const FS: &str = r"SYSTEM\CurrentControlSet\Control\FileSystem";
const GFX: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const SYSPROF: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile";
const GAMES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games";
const POLSYS: &str = r"SOFTWARE\Policies\Microsoft\Windows\System";
const EDGE: &str = r"SOFTWARE\Policies\Microsoft\Edge";
const APPCOMPAT: &str = r"SOFTWARE\Policies\Microsoft\Windows\AppCompat";
const WSEARCH: &str = r"SOFTWARE\Policies\Microsoft\Windows\Windows Search";
const PERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const APPPRIV: &str = r"SOFTWARE\Policies\Microsoft\Windows\AppPrivacy";

const PS_GPU: &str = "$g = Get-CimInstance Win32_VideoController | Where-Object { $_.PNPDeviceID -like 'PCI\\*' } | Sort-Object AdapterRAM -Descending | Select-Object -First 1; if (-not $g) { throw 'Nenhuma placa de vídeo PCI encontrada.' }; $base = \"HKLM:\\SYSTEM\\CurrentControlSet\\Enum\\$($g.PNPDeviceID)\\Device Parameters\\Interrupt Management\"; ";
const PS_AMD: &str = "$root='HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}'; $p=$null; foreach ($k in (Get-ChildItem $root -ErrorAction SilentlyContinue | Where-Object { $_.PSChildName -match '^\\d{4}$' })) { $d = Get-ItemProperty -LiteralPath $k.PSPath -ErrorAction SilentlyContinue; if ($d.MatchingDeviceId -match '(?i)VEN_1002' -or $d.DriverDesc -match '(?i)radeon') { $p = $k.PSPath; break } }; if (-not $p) { throw 'Só vale para placas AMD Radeon.' }; ";
const PS_NAGLE: &str = "foreach ($a in (Get-NetAdapter -Physical | Where-Object Status -eq 'Up')) { $p = 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\' + $a.InterfaceGuid; if (Test-Path -LiteralPath $p) { ";

#[allow(clippy::too_many_arguments)]
fn t(
    id: &'static str,
    cat: &'static str,
    risk: Risk,
    restart: Restart,
    title: &'static str,
    desc: &'static str,
    warn: Option<&'static str>,
    ops: Vec<Op>,
) -> Tweak {
    Tweak { id, cat, title, desc, warn, risk, restart, ops }
}

use Restart::{Logon as LG, None as NR, Reboot as RB};
use Risk::{High as HI, Low as LO, Medium as MD};

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

// Scripts that change something only they can read back (power plan, network card, boot
// settings) print `OO-REVERT:<command>` for each value they change, so undoing brings back
// exactly what was there before, and `OO-ALREADY` when the PC was already set that way.

/// A power plan setting on the plan in use: on AC (and on battery when `dc`).
fn pwr(sub: &str, set: &str, val: u32, dc: bool) -> &'static str {
    let mut s = String::from(r#"function OOPwr($s, $g, $dc) { $l = @(powercfg /qh scheme_current $s $g | Where-Object { $_ -match ':\s*0x[0-9a-fA-F]+\s*$' }); if ($l.Count -lt 2) { throw 'O plano de energia em uso não tem essa opção.' }; $i = if ($dc) { -1 } else { -2 }; [Convert]::ToInt32(($l[$i] -replace '.*0x', '').Trim(), 16) }; $ch = 0; "#);
    let modes: &[(&str, &str)] = if dc { &[("ac", "$false"), ("dc", "$true")] } else { &[("ac", "$false")] };
    for (m, flag) in modes {
        s.push_str(&format!(
            r#"$old = OOPwr '{sub}' '{set}' {flag}; if ($old -ne {val}) {{ powercfg -set{m}valueindex scheme_current {sub} {set} {val} | Out-Null; if ($LASTEXITCODE) {{ throw 'O powercfg não aceitou o valor.' }}; "OO-REVERT:powercfg -set{m}valueindex scheme_current {sub} {set} $old | Out-Null"; $ch++ }}; "#
        ));
    }
    s.push_str(r#"if ($ch) { powercfg -setactive scheme_current | Out-Null; 'OO-REVERT:powercfg -setactive scheme_current | Out-Null' } else { 'OO-ALREADY' }"#);
    leak(s)
}

/// Run `body` for each connected network card. The body counts the cards that have the option
/// in `$n` and the changes in `$ch`; `$nm` is the card's name, quoted for the revert command.
fn nic_each(body: &str) -> &'static str {
    leak(format!(
        r#"$n = 0; $ch = 0; foreach ($a in (Get-NetAdapter -Physical | Where-Object Status -eq 'Up')) {{ $nm = $a.Name -replace "'", "''"; {body} }}; if (-not $n) {{ throw 'A sua placa de rede não tem essa opção (é comum em Wi-Fi e em placas mais simples).' }}; if (-not $ch) {{ 'OO-ALREADY' }}"#
    ))
}

/// An advanced property of the network card (`*EEE`, `*InterruptModeration`...), set to `val`
/// (a PowerShell expression that can read the property as `$p`).
fn nic_adv(kw: &str, val: &str) -> &'static str {
    nic_each(&format!(
        r#"$p = Get-NetAdapterAdvancedProperty -Name $a.Name -RegistryKeyword '{kw}' -ErrorAction SilentlyContinue; if (-not $p) {{ continue }}; $new = {val}; if ($null -eq $new) {{ continue }}; $n++; $old = [string]($p.RegistryValue | Select-Object -First 1); if ($old -ne [string]$new) {{ Set-NetAdapterAdvancedProperty -Name $a.Name -RegistryKeyword '{kw}' -RegistryValue $new; "OO-REVERT:Set-NetAdapterAdvancedProperty -Name '$nm' -RegistryKeyword '{kw}' -RegistryValue '$old' -ErrorAction SilentlyContinue"; $ch++ }}"#
    ))
}

/// Refuses on processors where parking picks the right cores (hybrid Intel, dual-CCD Ryzen X3D).
const PS_NOT_HYBRID: &str = r#"$cpu = [string](Get-CimInstance Win32_Processor | Select-Object -First 1).Name; if ($cpu -match '(?i)(1[2-9]th Gen|Core\(TM\) Ultra|Core Ultra|\b(79|99)[05]0X3D\b)') { throw "Não recomendado para o seu processador ($($cpu.Trim())): nele o Windows usa o estacionamento de núcleos para escolher os núcleos certos." }; "#;

pub fn all() -> Vec<Tweak> {
    vec![
        // ---------------- Privacidade e Telemetria ----------------
        t("disable-telemetry", "privacy", LO, NR, "Desativar telemetria", "Reduz ao mínimo os dados de diagnóstico enviados à Microsoft e esconde os pedidos de feedback.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry", Dw(0)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "DoNotShowFeedbackNotifications", Dw(1)),
        ]),
        t("disable-diagtrack", "privacy", LO, NR, "Desativar serviço DiagTrack", "Desliga o serviço de Experiências do Usuário Conectado, que coleta e envia telemetria em segundo plano.", None, vec![Svc("DiagTrack", 4)]),
        t("disable-activity-history", "privacy", LO, NR, "Desativar Histórico de Atividades", "O Windows para de registrar e enviar a linha do tempo dos apps e arquivos que você abre.", None, vec![
            Reg(Hklm, POLSYS, "EnableActivityFeed", Dw(0)),
            Reg(Hklm, POLSYS, "PublishUserActivities", Dw(0)),
            Reg(Hklm, POLSYS, "UploadUserActivities", Dw(0)),
        ]),
        t("disable-typing-voice-collection", "privacy", LO, NR, "Bloquear coleta de digitação e voz", "Impede que o que você digita, escreve à mão e fala seja usado para treinar o reconhecimento online.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\InputPersonalization", "RestrictImplicitTextCollection", Dw(1)),
            Reg(Hkcu, r"Software\Microsoft\InputPersonalization", "RestrictImplicitInkCollection", Dw(1)),
            Reg(Hkcu, r"Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy", "HasAccepted", Dw(0)),
            Reg(Hkcu, r"Software\Microsoft\Input\TIPC", "Enabled", Dw(0)),
            Reg(Hkcu, r"Software\Microsoft\InputPersonalization\TrainedDataStore", "HarvestContacts", Dw(0)),
            Reg(Hkcu, r"Software\Microsoft\Personalization\Settings", "AcceptedPrivacyPolicy", Dw(0)),
        ]),
        t("disable-web-search", "privacy", LO, LG, "Desativar busca web no Iniciar", "A pesquisa do Iniciar passa a procurar só no PC, sem Bing nem sugestões da internet.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Search", "BingSearchEnabled", Dw(0)),
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Search", "CortanaConsent", Dw(0)),
            Reg(Hklm, WSEARCH, "DisableWebSearch", Dw(1)),
            Reg(Hkcu, r"Software\Policies\Microsoft\Windows\Explorer", "DisableSearchBoxSuggestions", Dw(1)),
        ]),
        t("disable-location", "privacy", LO, NR, "Desativar localização", "Desliga a localização do Windows para todos os apps.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\LocationAndSensors", "DisableLocation", Dw(1)),
        ]),
        t("disable-feedback", "privacy", LO, NR, "Desativar pedidos de feedback", "O Windows para de perguntar o que você acha dele.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Siuf\Rules", "NumberOfSIUFInPeriod", Dw(0)),
        ]),
        t("disable-wpbt", "privacy", LO, RB, "Bloquear binário de firmware no boot (WPBT)", "Impede que a BIOS injete programas do fabricante no Windows a cada inicialização.", None, vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Control\Session Manager", "DisableWpbtExecution", Dw(1)),
        ]),
        t("disable-defender-sample-submission", "privacy", LO, NR, "Parar envio automático de amostras ao Defender", "O antivírus continua protegendo, mas pergunta antes de enviar arquivos seus para análise na nuvem.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows Defender\Spynet", "SubmitSamplesConsent", Dw(2)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows Defender\Spynet", "SpynetReporting", Dw(0)),
        ]),
        t("disable-search-history", "privacy", LO, NR, "Desativar o histórico e a localização na busca", "A pesquisa do Windows deixa de guardar o que você buscou e de usar a sua localização.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\SearchSettings", "IsDeviceSearchHistoryEnabled", Dw(0)),
            Reg(Hklm, WSEARCH, "AllowSearchToUseLocation", Dw(0)),
        ]),
        // ---------------- Jogos ----------------
        t("enable-windowed-game-optimizations", "gaming", LO, NR, "Otimizações para jogos em janela", "Jogos em janela ou sem borda passam a usar o modo de apresentação moderno, com menos latência.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\DirectX\UserGpuPreferences", "DirectXUserGlobalSettings", Sz("SwapEffectUpgradeEnable=1;")),
        ]),
        t("enable-hags", "gaming", MD, RB, "Ativar HAGS", "Agendamento de GPU acelerado por hardware: a placa de vídeo gerencia a própria memória e reduz a latência.", Some("Em placas antigas ou drivers desatualizados pode causar travadas ou tela preta ao gravar a tela."), vec![
            Reg(Hklm, GFX, "HwSchMode", Dw(2)),
        ]),
        t("disable-game-dvr", "gaming", MD, NR, "Desativar Game DVR / Game Bar", "Para a gravação em segundo plano da Game Bar, que consome GPU e disco durante o jogo.", Some("Você perde a gravação de clipes pela Game Bar (Win+Alt+G)."), vec![
            Reg(Hkcu, r"System\GameConfigStore", "GameDVR_Enabled", Dw(0)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR", Dw(0)),
        ]),
        t("disable-gamebar-startup-panel", "gaming", LO, NR, "Desativar o painel de boas-vindas da Game Bar", "Some o painel que aparece ao abrir um jogo pela primeira vez.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\GameBar", "ShowStartupPanel", Dw(0)),
        ]),
        t("enable-game-mode", "gaming", MD, NR, "Ativar Modo Jogo", "O Windows prioriza o jogo aberto e segura atualizações e tarefas de fundo enquanto você joga.", Some("Em alguns PCs com programas de gravação ou streaming abertos, o Modo Jogo pode tirar recursos deles."), vec![
            Reg(Hkcu, r"Software\Microsoft\GameBar", "AutoGameModeEnabled", Dw(1)),
        ]),
        t("disable-xbox-game-services", "gaming", LO, NR, "Xbox sob demanda", "Os serviços do Xbox só ligam quando um jogo pede, em vez de ficarem sempre ativos.", None, vec![
            Svc("XblAuthManager", 3), Svc("XblGameSave", 3), Svc("XboxNetApiSvc", 3), Svc("XboxGipSvc", 3),
        ]),
        t("optimize-games-scheduling", "gaming", MD, NR, "Otimizar prioridade de jogos", "Dá mais prioridade de CPU, GPU e disco para a categoria Jogos do agendador multimídia.", Some("Programas de música ou chamada em segundo plano podem engasgar um pouco enquanto o jogo roda."), vec![
            Reg(Hklm, SYSPROF, "SystemResponsiveness", Dw(10)),
            Reg(Hklm, GAMES, "GPU Priority", Dw(8)),
            Reg(Hklm, GAMES, "Priority", Dw(6)),
            Reg(Hklm, GAMES, "Scheduling Category", Sz("High")),
            Reg(Hklm, GAMES, "SFIO Priority", Sz("High")),
        ]),
        t("disable-fullscreen-optimizations", "gaming", MD, NR, "Desativar otimizações de tela cheia", "Jogos em tela cheia voltam ao modo exclusivo clássico.", Some("Alternar com Alt+Tab fica mais lento e sobreposições (Discord, Game Bar) podem não aparecer."), vec![
            Reg(Hkcu, r"System\GameConfigStore", "GameDVR_FSEBehaviorMode", Dw(2)),
            Reg(Hkcu, r"System\GameConfigStore", "GameDVR_FSEBehavior", Dw(2)),
            Reg(Hkcu, r"System\GameConfigStore", "GameDVR_HonorUserFSEBehaviorMode", Dw(1)),
            Reg(Hkcu, r"System\GameConfigStore", "GameDVR_DXGIHonorFSEWindowsCompatible", Dw(1)),
        ]),
        // ---------------- CPU e Kernel ----------------
        t("remove-forced-hpet", "cpu", LO, RB, "Remover o HPET forçado no boot", "Se a configuração de boot força o relógio de plataforma (HPET), tira essa trava e deixa o Windows escolher o timer mais rápido. Se nada estiver forçado, não há o que mudar.", None, vec![
            Ps(r#"$o = (bcdedit /enum '{current}' | Out-String); if ($LASTEXITCODE) { throw 'Não foi possível ler a configuração de boot.' }; $m = [regex]::Match($o, '(?im)^\s*useplatformclock\s+(\S+)'); if (-not $m.Success) { 'OO-ALREADY' } else { $v = if ($m.Groups[1].Value -match '(?i)^(yes|sim|true|on)$') { 'true' } else { 'false' }; bcdedit /deletevalue useplatformclock | Out-Null; if ($LASTEXITCODE) { throw 'O bcdedit não removeu o useplatformclock.' }; "OO-REVERT:bcdedit /set useplatformclock $v | Out-Null" }"#, ""),
        ]),
        t("disable-epp-power-saving", "cpu", MD, NR, "Priorizar desempenho do processador", "Ajusta a preferência de energia do processador (EPP) para desempenho máximo na tomada.", Some("O processador esquenta mais e o consumo de energia sobe."), vec![
            Ps(pwr("sub_processor", "PERFEPP", 0, false), ""),
        ]),
        t("disable-power-throttling", "cpu", MD, NR, "Desativar Power Throttling", "Impede o Windows de reduzir a velocidade de programas em segundo plano para economizar energia.", Some("Em notebooks a bateria dura menos."), vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Control\Power\PowerThrottling", "PowerThrottlingOff", Dw(1)),
        ]),
        t("disable-core-parking", "cpu", MD, NR, "Desativar Core Parking", "Mantém todos os núcleos acordados, sem o atraso de religar um núcleo estacionado.", Some("Não vale para CPUs híbridas (Intel 12ª geração ou mais nova, Core Ultra) nem Ryzen X3D de dois CCDs: nelas o app recusa o ajuste."), vec![
            Ps(leak(format!("{PS_NOT_HYBRID}{}", pwr("sub_processor", "CPMINCORES", 100, true))), ""),
        ]),
        t("disable-dynamic-tick", "cpu", MD, RB, "Desativar Dynamic Tick", "O timer do sistema passa a bater em intervalo fixo, o que deixa o tempo de resposta mais constante. Requer reiniciar.", Some("Aumenta um pouco o consumo de energia em repouso."), vec![
            Ps(r#"$o = (bcdedit /enum '{current}' | Out-String); if ($LASTEXITCODE) { throw 'Não foi possível ler a configuração de boot.' }; $m = [regex]::Match($o, '(?im)^\s*disabledynamictick\s+(\S+)'); if ($m.Success -and $m.Groups[1].Value -match '(?i)^(yes|sim|true|on)$') { 'OO-ALREADY' } else { bcdedit /set disabledynamictick yes | Out-Null; if ($LASTEXITCODE) { throw 'O bcdedit não gravou o disabledynamictick.' }; if ($m.Success) { 'OO-REVERT:bcdedit /set disabledynamictick no | Out-Null' } else { 'OO-REVERT:bcdedit /deletevalue disabledynamictick | Out-Null' } }"#, ""),
        ]),
        t("disable-cpu-mitigations", "cpu", HI, RB, "Desativar mitigações de CPU (Spectre/Meltdown)", "Recupera um pouco de desempenho de CPU desligando as proteções contra Spectre e Meltdown. Requer reiniciar.", Some("Só ative se você confia em tudo que roda neste PC: sem a proteção, um programa malicioso pode ler memória de outros processos."), vec![
            Reg(Hklm, MM, "FeatureSettingsOverride", Dw(3)),
            Reg(Hklm, MM, "FeatureSettingsOverrideMask", Dw(3)),
        ]),
        t("disable-hvci", "cpu", HI, RB, "Desativar Integridade de Memória (HVCI)", "Desliga a Integridade de Memória do Windows, que custa desempenho em jogos. Requer reiniciar.", Some("Reduz a proteção contra drivers maliciosos. Alguns anti-cheats exigem a opção ligada."), vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity", "Enabled", Dw(0)),
        ]),
        // ---------------- GPU ----------------
        t("disable-mpo", "gpu", MD, RB, "Desativar sobreposição de camadas (MPO)", "Resolve cintilação e travadas em alguns monitores e placas desligando o Multi-Plane Overlay. Requer reiniciar.", Some("Em PCs sem o problema pode aumentar um pouco o uso da GPU no desktop."), vec![
            Reg(Hklm, r"SOFTWARE\Microsoft\Windows\Dwm", "OverlayTestMode", Dw(5)),
        ]),
        t("increase-tdr-delay", "gpu", MD, RB, "Aumentar TdrDelay para 10s", "Dá 10 segundos para a GPU responder antes do Windows reiniciar o driver. Requer reiniciar.", Some("Se a GPU travar de verdade, a tela fica congelada por mais tempo antes de voltar."), vec![
            Reg(Hklm, GFX, "TdrDelay", Dw(10)),
        ]),
        t("gpu-msi-mode", "gpu", HI, RB, "Ativar MSI mode na GPU", "A placa de vídeo passa a usar interrupções por mensagem (MSI), com menos latência. Requer reiniciar.", Some("Se a placa não suportar MSI, o driver pode não iniciar. Tenha um ponto de restauração."), vec![
            Ps(leak(format!("{PS_GPU}{}", r#"$p = Join-Path $base 'MessageSignaledInterruptProperties'; $old = (Get-ItemProperty -LiteralPath $p -ErrorAction SilentlyContinue).MSISupported; if ($old -eq 1) { 'OO-ALREADY' } else { if (-not (Test-Path -LiteralPath $p)) { New-Item -Path $p | Out-Null }; Set-ItemProperty -LiteralPath $p -Name MSISupported -Value 1 -Type DWord; if ($null -eq $old) { "OO-REVERT:Remove-ItemProperty -LiteralPath '$p' -Name MSISupported -ErrorAction SilentlyContinue" } else { "OO-REVERT:Set-ItemProperty -LiteralPath '$p' -Name MSISupported -Value $old -Type DWord" } }"#)), ""),
        ]),
        t("gpu-interrupt-affinity", "gpu", HI, RB, "Fixar interrupções da GPU", "Fixa as interrupções da placa de vídeo em um núcleo dedicado. Requer reiniciar.", Some("Precisa de pelo menos 4 processadores lógicos. Em alguns PCs pode piorar a latência."), vec![
            Ps(leak(format!("{PS_GPU}{}", r#"if ([int]$env:NUMBER_OF_PROCESSORS -lt 4) { throw 'Precisa de pelo menos 4 processadores lógicos.' }; $p = Join-Path $base 'Affinity Policy'; $i = Get-ItemProperty -LiteralPath $p -ErrorAction SilentlyContinue; $oldP = $i.DevicePolicy; $oldA = $i.AssignmentSetOverride; if ($oldP -eq 4 -and (($oldA -join ',') -eq '4,0,0,0,0,0,0,0')) { 'OO-ALREADY' } else { if (-not (Test-Path -LiteralPath $p)) { New-Item -Path $p | Out-Null }; Set-ItemProperty -LiteralPath $p -Name DevicePolicy -Value 4 -Type DWord; Set-ItemProperty -LiteralPath $p -Name AssignmentSetOverride -Value ([byte[]](4,0,0,0,0,0,0,0)) -Type Binary; if ($null -eq $oldP) { "OO-REVERT:Remove-ItemProperty -LiteralPath '$p' -Name DevicePolicy -ErrorAction SilentlyContinue" } else { "OO-REVERT:Set-ItemProperty -LiteralPath '$p' -Name DevicePolicy -Value $oldP -Type DWord" }; if ($null -eq $oldA) { "OO-REVERT:Remove-ItemProperty -LiteralPath '$p' -Name AssignmentSetOverride -ErrorAction SilentlyContinue" } else { "OO-REVERT:Set-ItemProperty -LiteralPath '$p' -Name AssignmentSetOverride -Value ([byte[]]($($oldA -join ','))) -Type Binary" } }"#)), ""),
        ]),
        t("amd-disable-ulps", "gpu", MD, RB, "Desativar o ULPS da Radeon", "Impede a placa AMD de entrar no modo de energia ultrabaixa, que causa travadas ao acordar.", Some("Só vale para placas AMD Radeon. A placa consome um pouco mais em repouso."), vec![
            Ps(leak(format!("{PS_AMD}{}", r#"$old = (Get-ItemProperty -LiteralPath $p -ErrorAction SilentlyContinue).EnableUlps; if ($old -eq 0) { 'OO-ALREADY' } else { Set-ItemProperty -LiteralPath $p -Name EnableUlps -Value 0 -Type DWord; if ($null -eq $old) { "OO-REVERT:Remove-ItemProperty -LiteralPath '$p' -Name EnableUlps -ErrorAction SilentlyContinue" } else { "OO-REVERT:Set-ItemProperty -LiteralPath '$p' -Name EnableUlps -Value $old -Type DWord" } }"#)), ""),
        ]),
        // ---------------- Desempenho e Interface ----------------
        t("disable-startup-delay", "performance", LO, NR, "Remover atraso de inicialização", "Os programas da inicialização abrem logo, sem a espera artificial do Explorer.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize", "StartupDelayInMSec", Dw(0)),
        ]),
        t("reduce-menu-delay", "performance", LO, LG, "Reduzir atraso de menus", "Submenus abrem na hora ao passar o mouse.", None, vec![
            Reg(Hkcu, r"Control Panel\Desktop", "MenuShowDelay", Sz("0")),
        ]),
        t("disable-performance-counters", "performance", MD, NR, "Desativar contadores de desempenho", "Desliga a coleta de contadores de processos que alguns programas leem o tempo todo.", Some("Ferramentas de monitoramento podem deixar de mostrar dados por processo."), vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Services\PerfProc\Performance", "Disable Performance Counters", Dw(1)),
        ]),
        t("disable-paging-executive", "performance", MD, RB, "Manter o núcleo do Windows na RAM", "O kernel e os drivers ficam sempre na memória, nunca no arquivo de paginação.", Some("Com pouca RAM (8 GB ou menos) pode sobrar menos memória para os programas."), vec![
            Reg(Hklm, MM, "DisablePagingExecutive", Dw(1)),
        ]),
        t("visual-effects-performance", "performance", LO, LG, "Efeitos visuais ajustados para desempenho", "Desliga animações e sombras que pesam na interface, mantendo a suavização das fontes.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer\VisualEffects", "VisualFXSetting", Dw(3)),
            Reg(Hkcu, r"Control Panel\Desktop", "UserPreferencesMask", Bin(&[0x90, 0x12, 0x03, 0x80, 0x10, 0x00, 0x00, 0x00])),
            Reg(Hkcu, r"Control Panel\Desktop", "DragFullWindows", Sz("0")),
            Reg(Hkcu, r"Control Panel\Desktop", "FontSmoothing", Sz("2")),
            Reg(Hkcu, r"Control Panel\Desktop\WindowMetrics", "MinAnimate", Sz("0")),
            Reg(Hkcu, ADV, "TaskbarAnimations", Dw(0)),
            Reg(Hkcu, ADV, "ListviewAlphaSelect", Dw(0)),
            Reg(Hkcu, ADV, "ListviewShadow", Dw(0)),
            Reg(Hkcu, r"Software\Microsoft\Windows\DWM", "EnableAeroPeek", Dw(0)),
            Reg(Hkcu, r"Software\Microsoft\Windows\DWM", "AlwaysHibernateThumbnails", Dw(0)),
        ]),
        t("disable-memory-compression", "performance", MD, RB, "Desativar compressão de memória", "Para de comprimir páginas da RAM, poupando CPU. Só vale com 16 GB ou mais.", Some("Com menos de 16 GB de RAM deixaria o PC mais lento."), vec![
            Ps(r#"$r = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory; if ($r -lt 15GB) { throw 'Precisa de 16 GB de RAM ou mais.' }; if (-not (Get-MMAgent).MemoryCompression) { 'OO-ALREADY' } else { Disable-MMAgent -mc; 'OO-REVERT:Enable-MMAgent -mc' }"#, ""),
        ]),
        // ---------------- Rede ----------------
        t("disable-nic-eee", "network", MD, NR, "Desligar o Energy-Efficient Ethernet", "A placa de rede cabeada deixa de economizar energia entre pacotes, o que evita picos de latência.", Some("Consumo um pouco maior. Sem efeito em Wi-Fi."), vec![
            Ps(nic_adv("*EEE", "0"), ""),
        ]),
        t("disable-network-throttling", "network", MD, NR, "Desativar limitação de rede", "Remove o limite que o Windows impõe ao tráfego de rede enquanto toca mídia.", Some("Em PCs fracos, áudio e vídeo podem engasgar durante downloads pesados."), vec![
            Reg(Hklm, SYSPROF, "NetworkThrottlingIndex", Dw(0xFFFF_FFFF)),
        ]),
        t("disable-wu-p2p", "network", LO, NR, "Desativar P2P do Windows Update", "O Windows Update para de usar a sua conexão para enviar atualizações a outros PCs.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization", "DODownloadMode", Dw(0)),
        ]),
        t("disable-ipv6", "network", HI, RB, "Desabilitar IPv6", "Desliga o IPv6 em todas as conexões e deixa só o IPv4.", Some("Alguns provedores, jogos e o Xbox Live dependem de IPv6. Reverta se algo parar de conectar."), vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters", "DisabledComponents", Dw(255)),
        ]),
        t("optimize-tcp-autotuning", "network", LO, NR, "Otimizar TCP Auto-Tuning", "Se o ajuste automático da janela do TCP estiver limitado ou desligado, volta para o normal, o mais rápido para a maioria das conexões. Se já estiver no normal (o padrão), não há o que mudar.", None, vec![
            Ps(r#"$s = Get-NetTCPSetting -SettingName Internet -ErrorAction SilentlyContinue; $old = [string]$s.AutoTuningLevelLocal; if (-not $old) { throw 'Não foi possível ler o ajuste do TCP.' }; if ($old -eq 'Normal') { 'OO-ALREADY' } else { netsh interface tcp set global autotuninglevel=normal | Out-Null; if ($LASTEXITCODE) { throw 'O netsh não aceitou o ajuste.' }; "OO-REVERT:netsh interface tcp set global autotuninglevel=$($old.ToLower()) | Out-Null" }"#, ""),
        ]),
        t("enable-nic-rss", "network", LO, NR, "Ativar Receive Side Scaling (RSS)", "Distribui o processamento da rede entre vários núcleos.", None, vec![
            Ps(nic_each(r#"$r = Get-NetAdapterRss -Name $a.Name -ErrorAction SilentlyContinue; if (-not $r) { continue }; $n++; if (-not $r.Enabled) { Enable-NetAdapterRss -Name $a.Name; "OO-REVERT:Disable-NetAdapterRss -Name '$nm' -ErrorAction SilentlyContinue"; $ch++ }"#), ""),
        ]),
        t("enable-nic-offloads", "network", LO, NR, "Ativar Network Offloads (Checksum/LSO)", "A placa de rede calcula checksums e segmenta pacotes, aliviando a CPU.", None, vec![
            Ps(nic_each(r#"$c = Get-NetAdapterChecksumOffload -Name $a.Name -ErrorAction SilentlyContinue; if ($c) { $n++; $old = [string]$c.TcpIPv4Enabled; if ($old -ne 'RxTxEnabled') { Set-NetAdapterChecksumOffload -Name $a.Name -TcpIPv4Enabled RxTxEnabled; "OO-REVERT:Set-NetAdapterChecksumOffload -Name '$nm' -TcpIPv4Enabled $old -ErrorAction SilentlyContinue"; $ch++ } }; $l = Get-NetAdapterLso -Name $a.Name -ErrorAction SilentlyContinue; if ($l) { $n++; if (-not $l.IPv4Enabled) { Set-NetAdapterLso -Name $a.Name -IPv4Enabled $true; "OO-REVERT:Set-NetAdapterLso -Name '$nm' -IPv4Enabled `$false -ErrorAction SilentlyContinue"; $ch++ } }"#), ""),
        ]),
        t("optimize-nic-receive-buffers", "network", MD, NR, "Otimizar buffers de recebimento da placa de rede", "Aumenta os buffers de recebimento ao máximo que o driver aceita, evitando perda de pacotes.", Some("Usa um pouco mais de memória do sistema."), vec![
            Ps(nic_adv("ReceiveBuffers", "$(if ($p.ValidRegistryValues) { ($p.ValidRegistryValues | ForEach-Object { [int]$_ } | Measure-Object -Maximum).Maximum } else { $p.NumericParameterMaxValue })"), ""),
        ]),
        t("enable-nic-rsc", "network", LO, NR, "Ativar Receive Segment Coalescing (RSC)", "Junta pacotes recebidos em blocos maiores, reduzindo o trabalho da CPU.", None, vec![
            Ps(nic_each(r#"$r = Get-NetAdapterRsc -Name $a.Name -ErrorAction SilentlyContinue; if (-not $r) { continue }; $n++; if (-not $r.IPv4Enabled) { Set-NetAdapterRsc -Name $a.Name -IPv4Enabled $true; "OO-REVERT:Set-NetAdapterRsc -Name '$nm' -IPv4Enabled `$false -ErrorAction SilentlyContinue"; $ch++ }"#), ""),
        ]),
        t("reduce-nic-interrupt-moderation", "network", MD, NR, "Reduzir latência da placa de rede (Interrupt Moderation)", "A placa avisa a CPU a cada pacote em vez de agrupar, o que reduz a latência.", Some("Aumenta o uso de CPU em downloads grandes."), vec![
            Ps(nic_adv("*InterruptModeration", "0"), ""),
        ]),
        t("disable-nic-power-saving", "network", MD, NR, "Desativar economia de energia da placa de rede", "O Windows deixa de desligar a placa de rede para economizar energia.", Some("Em notebooks a bateria dura um pouco menos."), vec![
            Ps(nic_each(r#"$pm = Get-NetAdapterPowerManagement -Name $a.Name -ErrorAction SilentlyContinue; if (-not $pm -or [string]$pm.AllowComputerToTurnOffDevice -eq 'Unsupported') { continue }; $n++; if ([string]$pm.AllowComputerToTurnOffDevice -eq 'Enabled') { $pm.AllowComputerToTurnOffDevice = 'Disabled'; $pm | Set-NetAdapterPowerManagement; "OO-REVERT:`$x = Get-NetAdapterPowerManagement -Name '$nm' -ErrorAction SilentlyContinue; if (`$x) { `$x.AllowComputerToTurnOffDevice = 'Enabled'; `$x | Set-NetAdapterPowerManagement -ErrorAction SilentlyContinue }"; $ch++ }"#), ""),
        ]),
        t("disable-nagle", "network", MD, NR, "Desativar Nagle (TcpAckFrequency + TCPNoDelay)", "Pacotes pequenos saem na hora, sem esperar acumular. Ajuda em jogos online antigos.", Some("Aumenta um pouco o número de pacotes enviados. Jogos modernos já fazem isso sozinhos."), vec![
            Ps(nic_each(r#"$p = 'HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\' + $a.InterfaceGuid; if (-not (Test-Path -LiteralPath $p)) { continue }; $n++; $i = Get-ItemProperty -LiteralPath $p; foreach ($v in 'TcpAckFrequency', 'TCPNoDelay') { $old = $i.$v; if ($old -ne 1) { Set-ItemProperty -LiteralPath $p -Name $v -Value 1 -Type DWord; if ($null -eq $old) { "OO-REVERT:Remove-ItemProperty -LiteralPath '$p' -Name $v -ErrorAction SilentlyContinue" } else { "OO-REVERT:Set-ItemProperty -LiteralPath '$p' -Name $v -Value $old -Type DWord" }; $ch++ } }"#), ""),
        ]),
        t("disable-teredo", "network", LO, NR, "Desativar o Teredo", "Desliga o túnel IPv6 Teredo, que quase ninguém usa e pode atrasar conexões.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\TCPIP\v6Transition", "Teredo_State", Sz("Disabled")),
        ]),
        // ---------------- Armazenamento / SSD ----------------
        t("disable-prefetch", "storage", LO, NR, "Desativar Prefetch", "Para o pré-carregamento de programas no disco, desnecessário em SSD.", None, vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters", "EnablePrefetcher", Dw(0)),
        ]),
        t("disable-ntfs-lastaccess", "storage", LO, NR, "Desativar 'último acesso' NTFS", "O Windows para de gravar a data de último acesso a cada arquivo lido.", None, vec![
            Reg(Hklm, FS, "NtfsDisableLastAccessUpdate", Dw(0x8000_0001)),
        ]),
        t("disable-8dot3-names", "storage", MD, NR, "Desativar nomes curtos 8.3", "Novos arquivos deixam de ganhar um nome curto no estilo DOS.", Some("Programas muito antigos (16 bits) podem não achar arquivos com nomes longos."), vec![
            Reg(Hklm, FS, "NtfsDisable8dot3NameCreation", Dw(1)),
        ]),
        t("optimize-ntfs-memory", "storage", LO, RB, "Ampliar cache de metadados do NTFS", "Reserva mais memória para o cache de pastas e arquivos do NTFS.", None, vec![
            Reg(Hklm, FS, "NtfsMemoryUsage", Dw(2)),
        ]),
        t("enable-ssd-trim", "storage", LO, NR, "Manter o TRIM do SSD ligado", "Garante que o Windows avise o SSD sobre blocos apagados, mantendo a velocidade de escrita.", None, vec![
            Reg(Hklm, FS, "DisableDeleteNotification", Dw(0)),
            Reg(Hklm, FS, "DisableDeleteNotify", Dw(0)),
        ]),
        // ---------------- Serviços ----------------
        t("disable-sysmain", "services", LO, NR, "Desativar SysMain (Superfetch)", "Desliga o serviço que pré-carrega programas na RAM, o que libera disco e memória.", None, vec![Svc("SysMain", 4)]),
        t("disable-remote-registry", "services", LO, NR, "Desativar Registro Remoto", "Ninguém na rede consegue ler o registro deste PC.", None, vec![Svc("RemoteRegistry", 4)]),
        t("disable-wsearch", "services", LO, NR, "Desativar Windows Search", "Desliga o indexador de arquivos. A busca continua, só que mais lenta.", None, vec![Svc("WSearch", 4)]),
        t("disable-wap-push", "services", LO, NR, "Desativar WAP Push Routing", "Desliga um serviço de roteamento de mensagens usado pela telemetria.", None, vec![Svc("dmwappushservice", 4)]),
        // ---------------- Mouse e Teclado ----------------
        t("reduce-input-queue-delay", "input", LO, RB, "Reduzir atraso da fila de entrada", "Diminui a fila de dados do mouse e do teclado para os comandos chegarem mais rápido.", None, vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Services\mouclass\Parameters", "MouseDataQueueSize", Dw(20)),
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Services\kbdclass\Parameters", "KeyboardDataQueueSize", Dw(20)),
        ]),
        t("enable-global-timer-resolution", "input", LO, RB, "Timer de alta resolução para todo o sistema", "Quando um programa pede timer de alta resolução, o pedido vale para o sistema todo.", None, vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Control\Session Manager\kernel", "GlobalTimerResolutionRequests", Dw(1)),
        ]),
        t("disable-mouse-acceleration", "input", MD, LG, "Desativar aceleração do mouse", "O cursor anda sempre a mesma distância para o mesmo movimento, sem aceleração.", Some("Se você está acostumado com a aceleração, a mira vai parecer diferente no começo."), vec![
            Reg(Hkcu, r"Control Panel\Mouse", "MouseSpeed", Sz("0")),
            Reg(Hkcu, r"Control Panel\Mouse", "MouseThreshold1", Sz("0")),
            Reg(Hkcu, r"Control Panel\Mouse", "MouseThreshold2", Sz("0")),
        ]),
        // ---------------- Energia ----------------
        t("disable-pcie-power-saving", "power", MD, NR, "Desativar economia de energia do PCI Express", "Desliga o ASPM do PCI Express, evitando atrasos quando a placa de vídeo ou o SSD acordam.", Some("Consumo maior. Em notebooks a bateria dura menos."), vec![
            Ps(pwr("sub_pciexpress", "aspm", 0, false), ""),
        ]),
        t("disable-usb-selective-suspend", "power", LO, NR, "Desativar suspensão seletiva de USB", "As portas USB não são desligadas para economizar energia, o que evita mouse e headset desconectando.", None, vec![
            Ps(pwr("2a737441-1930-4402-8d77-b2bebba308a3", "48e6b7a6-50f5-4782-a5d4-53bb8f07e226", 0, false), ""),
        ]),
        // ---------------- Explorer e Barra de Tarefas ----------------
        t("show-file-extensions", "explorer", LO, NR, "Mostrar extensões de arquivo", "O Explorador mostra o .exe, .pdf e as outras extensões, o que ajuda a reconhecer arquivos perigosos.", None, vec![Reg(Hkcu, ADV, "HideFileExt", Dw(0))]),
        t("enable-taskbar-end-task", "explorer", LO, NR, "Finalizar Tarefa no menu da barra de tarefas", "Clique direito num app da barra de tarefas ganha a opção Finalizar tarefa.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings", "TaskbarEndTask", Dw(1)),
        ]),
        t("show-hidden-files", "explorer", LO, NR, "Mostrar arquivos e pastas ocultos", "O Explorador passa a exibir arquivos e pastas ocultos.", None, vec![Reg(Hkcu, ADV, "Hidden", Dw(1))]),
        t("always-show-scrollbars", "explorer", LO, NR, "Barras de rolagem sempre visíveis", "As barras de rolagem deixam de sumir quando o mouse sai de cima.", None, vec![
            Reg(Hkcu, r"Control Panel\Accessibility", "DynamicScrollbars", Dw(0)),
        ]),
        t("hide-settings-home-page", "explorer", LO, NR, "Ocultar a página inicial das Configurações", "As Configurações abrem direto em Sistema, sem a página inicial com anúncios.", None, vec![
            Reg(Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer", "SettingsPageVisibility", Sz("hide:home")),
        ]),
        // ---------------- Visual ----------------
        t("classic-context-menu", "visual", MD, LG, "Menu de contexto clássico", "O clique direito volta a mostrar o menu completo do Windows 10, sem o 'Mostrar mais opções'.", Some("Algumas opções novas do menu do Windows 11 deixam de aparecer."), vec![
            Key(Hkcu, r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\InprocServer32"),
        ]),
        t("disable-snap-suggestions", "visual", LO, NR, "Desativar sugestões de Snap Layout", "Some a barra de layouts que aparece ao arrastar uma janela para o topo da tela.", None, vec![Reg(Hkcu, ADV, "EnableSnapBar", Dw(0))]),
        t("disable-transparency", "visual", LO, NR, "Desativar transparência", "Menu Iniciar, barra de tarefas e janelas ficam opacos, o que alivia a GPU.", None, vec![Reg(Hkcu, PERS, "EnableTransparency", Dw(0))]),
        t("dark-mode-apps", "visual", LO, NR, "Modo escuro nos aplicativos", "Os aplicativos que seguem o Windows ficam escuros.", None, vec![Reg(Hkcu, PERS, "AppsUseLightTheme", Dw(0))]),
        t("dark-mode-system", "visual", LO, NR, "Modo escuro no sistema", "Barra de tarefas, menu Iniciar e central de ações ficam escuros.", None, vec![Reg(Hkcu, PERS, "SystemUsesLightTheme", Dw(0))]),
        t("taskbar-align-left", "visual", LO, NR, "Alinhar barra de tarefas à esquerda", "Os ícones da barra de tarefas voltam para o canto esquerdo.", None, vec![Reg(Hkcu, ADV, "TaskbarAl", Dw(0))]),
        t("hide-taskbar-search", "visual", LO, NR, "Ocultar caixa de pesquisa", "Tira a caixa de pesquisa da barra de tarefas. A pesquisa continua no menu Iniciar.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Search", "SearchboxTaskbarMode", Dw(0)),
        ]),
        t("hide-taskview-button", "visual", LO, NR, "Ocultar botão Exibição de Tarefas", "Tira o botão de áreas de trabalho da barra de tarefas.", None, vec![Reg(Hkcu, ADV, "ShowTaskViewButton", Dw(0))]),
        t("compact-explorer", "visual", LO, NR, "Modo compacto no Explorador", "Menos espaço entre os itens do Explorador, mais arquivos na tela.", None, vec![Reg(Hkcu, ADV, "UseCompactMode", Dw(1))]),
        t("show-clock-seconds", "visual", LO, NR, "Mostrar segundos no relógio", "O relógio da barra de tarefas mostra os segundos.", None, vec![Reg(Hkcu, ADV, "ShowSecondsInSystemClock", Dw(1))]),
        t("disable-taskbar-widgets", "visual", LO, NR, "Desativar Widgets da barra", "Tira o botão de Widgets (notícias e clima) da barra de tarefas.", None, vec![Reg(Hkcu, ADV, "TaskbarDa", Dw(0))]),
        t("disable-taskbar-chat", "visual", LO, NR, "Desativar Chat da barra", "Tira o botão de Chat do Teams da barra de tarefas.", None, vec![Reg(Hkcu, ADV, "TaskbarMn", Dw(0))]),
        t("disable-window-animations", "visual", LO, LG, "Desativar animações de janela", "Janelas abrem, minimizam e maximizam sem animação.", None, vec![
            Reg(Hkcu, r"Control Panel\Desktop\WindowMetrics", "MinAnimate", Sz("0")),
        ]),
        t("disable-logon-acrylic-blur", "visual", LO, NR, "Desativar desfoque na tela de login", "A tela de login mostra o papel de parede nítido, sem o efeito de vidro.", None, vec![
            Reg(Hklm, POLSYS, "DisableAcrylicBackgroundOnLogon", Dw(1)),
        ]),
        t("disable-window-snapping", "visual", LO, LG, "Desativar o encaixe automático de janelas", "Arrastar uma janela até a borda não a encaixa mais automaticamente. Vale depois de sair e entrar de novo na conta.", None, vec![
            Reg(Hkcu, r"Control Panel\Desktop", "WindowArrangementActive", Sz("0")),
        ]),
        t("hide-explorer-home-gallery", "visual", LO, NR, "Remover Início e Galeria do Explorador", "O Explorador abre em Este Computador e perde as entradas Início e Galeria.", None, vec![
            Reg(Hkcu, ADV, "LaunchTo", Dw(1)),
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer", "HubMode", Dw(1)),
            Reg(Hkcu, r"Software\Classes\CLSID\{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}", "System.IsPinnedToNameSpaceTree", Dw(0)),
        ]),
        // ---------------- Preferências ----------------
        t("disable-quick-access-history", "preferences", LO, NR, "Desativar histórico do Acesso Rápido", "O Acesso Rápido deixa de mostrar arquivos e pastas usados recentemente.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer", "ShowRecent", Dw(0)),
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer", "ShowFrequent", Dw(0)),
        ]),
        t("enable-long-paths", "preferences", MD, NR, "Habilitar caminhos longos", "Programas compatíveis podem usar caminhos com mais de 260 caracteres.", Some("Programas antigos que não suportam caminhos longos podem falhar ao abrir esses arquivos."), vec![
            Reg(Hklm, FS, "LongPathsEnabled", Dw(1)),
        ]),
        t("disable-windows-ink", "preferences", LO, NR, "Desativar o Windows Ink", "Desliga a área de trabalho do Windows Ink, usada com caneta.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\WindowsInkWorkspace", "AllowWindowsInkWorkspace", Dw(0)),
        ]),
        t("disable-toast-notifications", "preferences", MD, LG, "Desativar notificações do Windows", "Os balões de notificação deixam de aparecer no canto da tela.", Some("Você deixa de ver avisos de apps, e-mails e lembretes."), vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\PushNotifications", "ToastEnabled", Dw(0)),
        ]),
        t("optimize-keyboard-response", "preferences", MD, LG, "Acelerar repetição do teclado", "Atraso mínimo e repetição máxima ao segurar uma tecla.", Some("Quem digita devagar pode repetir letras sem querer."), vec![
            Reg(Hkcu, r"Control Panel\Keyboard", "KeyboardDelay", Sz("0")),
            Reg(Hkcu, r"Control Panel\Keyboard", "KeyboardSpeed", Sz("31")),
        ]),
        t("disable-sticky-keys", "preferences", LO, LG, "Desativar Teclas de Aderência", "Apertar Shift cinco vezes não abre mais o aviso de Teclas de Aderência.", None, vec![
            Reg(Hkcu, r"Control Panel\Accessibility\StickyKeys", "Flags", Sz("506")),
        ]),
        t("numlock-on-startup", "preferences", LO, LG, "Ligar NumLock ao iniciar sessão", "O teclado numérico já começa ligado ao entrar no Windows.", None, vec![
            Reg(Hkcu, r"Control Panel\Keyboard", "InitialKeyboardIndicators", Sz("2")),
        ]),
        t("skip-lock-screen", "preferences", MD, NR, "Pular a tela de bloqueio", "O Windows vai direto para a senha, sem a tela de bloqueio com imagem. Só funciona no Windows Enterprise e Education.", Some("Você deixa de ver notificações e informações na tela de bloqueio."), vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\Personalization", "NoLockScreen", Dw(1)),
        ]),
        t("disable-autoplay", "preferences", LO, NR, "Desativar a Reprodução Automática", "Pendrives e discos não abrem nada sozinhos ao serem conectados.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers", "DisableAutoplay", Dw(1)),
        ]),
        t("disable-filter-keys", "preferences", LO, LG, "Desativar os atalhos de Teclas de Filtragem e Alternância", "Segurar Shift ou NumLock não abre mais avisos de acessibilidade no meio do jogo.", None, vec![
            Reg(Hkcu, r"Control Panel\Accessibility\Keyboard Response", "Flags", Sz("122")),
            Reg(Hkcu, r"Control Panel\Accessibility\ToggleKeys", "Flags", Sz("58")),
        ]),
        // ---------------- Debloat: anúncios e sugestões ----------------
        t("disable-copilot", "debloat-ads", LO, LG, "Desativar o Copilot", "Tira o botão do Copilot da barra de tarefas e bloqueia o assistente por política.", None, vec![
            Reg(Hkcu, r"Software\Policies\Microsoft\Windows\WindowsCopilot", "TurnOffWindowsCopilot", Dw(1)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\WindowsCopilot", "TurnOffWindowsCopilot", Dw(1)),
            Reg(Hkcu, ADV, "ShowCopilotButton", Dw(0)),
        ]),
        t("disable-recall", "debloat-ads", LO, NR, "Desativar o Recall", "Impede o Windows de tirar capturas da tela para a linha do tempo do Recall.", None, vec![
            Reg(Hkcu, r"Software\Policies\Microsoft\Windows\WindowsAI", "DisableAIDataAnalysis", Dw(1)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\WindowsAI", "DisableAIDataAnalysis", Dw(1)),
        ]),
        t("disable-click-to-do", "debloat-ads", LO, NR, "Desativar o Click to Do", "Desliga a sobreposição de IA que analisa o que está na tela.", None, vec![
            Reg(Hkcu, r"Software\Policies\Microsoft\Windows\WindowsAI", "DisableClickToDo", Dw(1)),
        ]),
        t("disable-paint-ai", "debloat-ads", LO, NR, "Desativar a IA do Paint", "Tira Cocreator, Criador de Imagens e Preenchimento Generativo do Paint.", None, vec![
            Reg(Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Paint", "DisableCocreator", Dw(1)),
            Reg(Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Paint", "DisableImageCreator", Dw(1)),
            Reg(Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Paint", "DisableGenerativeFill", Dw(1)),
        ]),
        t("disable-edge-compose", "debloat-ads", LO, NR, "Desativar a escrita com IA do Edge", "Tira o botão de escrever com IA dos campos de texto do Edge.", None, vec![Reg(Hklm, EDGE, "ComposeInlineEnabled", Dw(0))]),
        t("disable-start-recommendations", "debloat-ads", LO, NR, "Tirar recomendações do menu Iniciar", "O Iniciar deixa de recomendar apps e arquivos.", None, vec![
            Reg(Hkcu, ADV, "Start_IrisRecommendations", Dw(0)),
            Reg(Hkcu, ADV, "Start_TrackProgs", Dw(0)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\Explorer", "HideRecommendedSection", Dw(1)),
        ]),
        t("disable-silent-app-install", "debloat-ads", LO, NR, "Bloquear instalação automática de apps", "O Windows para de instalar sozinho jogos e apps patrocinados.", None, vec![
            Reg(Hkcu, CDM, "SilentInstalledAppsEnabled", Dw(0)),
            Reg(Hkcu, CDM, "PreInstalledAppsEnabled", Dw(0)),
            Reg(Hkcu, CDM, "OemPreInstalledAppsEnabled", Dw(0)),
            Reg(Hkcu, CDM, "PreInstalledAppsEverEnabled", Dw(0)),
        ]),
        t("disable-start-suggestions", "debloat-ads", LO, NR, "Tirar sugestões de apps do Iniciar", "Some a propaganda de apps no menu Iniciar.", None, vec![
            Reg(Hkcu, CDM, "SubscribedContent-338388Enabled", Dw(0)),
            Reg(Hkcu, CDM, "SystemPaneSuggestionsEnabled", Dw(0)),
        ]),
        t("disable-lockscreen-ads", "debloat-ads", LO, NR, "Tirar anúncios da tela de bloqueio", "A tela de bloqueio deixa de mostrar dicas e propaganda.", None, vec![
            Reg(Hkcu, CDM, "RotatingLockScreenOverlayEnabled", Dw(0)),
            Reg(Hkcu, CDM, "SubscribedContent-338387Enabled", Dw(0)),
        ]),
        t("disable-windows-tips", "debloat-ads", LO, NR, "Tirar dicas e sugestões do Windows", "O Windows para de mostrar dicas e truques enquanto você usa o PC.", None, vec![
            Reg(Hkcu, CDM, "SubscribedContent-338389Enabled", Dw(0)),
            Reg(Hkcu, CDM, "SoftLandingEnabled", Dw(0)),
        ]),
        t("disable-settings-suggestions", "debloat-ads", LO, NR, "Tirar conteúdo sugerido nas Configurações", "As Configurações deixam de sugerir apps e serviços.", None, vec![
            Reg(Hkcu, CDM, "SubscribedContent-338393Enabled", Dw(0)),
            Reg(Hkcu, CDM, "SubscribedContent-353694Enabled", Dw(0)),
            Reg(Hkcu, CDM, "SubscribedContent-353696Enabled", Dw(0)),
        ]),
        t("disable-explorer-ads", "debloat-ads", LO, NR, "Tirar propaganda do Explorador de Arquivos", "O Explorador para de anunciar o OneDrive e outros serviços.", None, vec![Reg(Hkcu, ADV, "ShowSyncProviderNotifications", Dw(0))]),
        t("disable-account-notifications", "debloat-ads", LO, NR, "Tirar avisos de conta do Iniciar", "Some o lembrete de entrar com conta Microsoft no menu Iniciar.", None, vec![Reg(Hkcu, ADV, "Start_AccountNotifications", Dw(0))]),
        t("disable-edge-discover", "debloat-ads", LO, NR, "Desativar a descoberta do Edge", "O Edge para de mostrar recomendações, Rewards e a apresentação inicial.", None, vec![
            Reg(Hklm, EDGE, "HideFirstRunExperience", Dw(1)),
            Reg(Hklm, EDGE, "ShowRecommendationsEnabled", Dw(0)),
            Reg(Hklm, EDGE, "ShowMicrosoftRewards", Dw(0)),
        ]),
        t("disable-consumer-features", "debloat-ads", LO, NR, "Desativar recursos consumidor do Windows", "Bloqueia por política os apps e conteúdos promocionais da Microsoft.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\CloudContent", "DisableWindowsConsumerFeatures", Dw(1)),
        ]),
        t("disable-device-metadata-network", "debloat-ads", LO, NR, "Bloquear metadados de dispositivo pela rede", "O Windows para de baixar ícones e apps do fabricante ao conectar um dispositivo.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\Device Metadata", "PreventDeviceMetadataFromNetwork", Dw(1)),
        ]),
        t("disable-finish-setup-nag", "debloat-ads", LO, NR, "Desativar o \"Vamos terminar de configurar\"", "Some a tela que insiste em configurar OneDrive, Microsoft 365 e Game Pass.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement", "ScoobeSystemSettingEnabled", Dw(0)),
        ]),
        // ---------------- Debloat: privacidade ----------------
        t("disable-telemetry-tasks", "debloat-privacy", MD, NR, "Desativar tarefas agendadas de telemetria", "Desliga as tarefas agendadas que coletam dados de compatibilidade e uso.", Some("O Windows Update pode demorar mais para oferecer a próxima versão do Windows."), vec![
            Task(r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser"),
            Task(r"\Microsoft\Windows\Application Experience\ProgramDataUpdater"),
            Task(r"\Microsoft\Windows\Application Experience\Microsoft Compatibility Appraiser Exp"),
            Task(r"\Microsoft\Windows\Application Experience\MareBackup"),
            Task(r"\Microsoft\Windows\Customer Experience Improvement Program\Consolidator"),
            Task(r"\Microsoft\Windows\Customer Experience Improvement Program\UsbCeip"),
            Task(r"\Microsoft\Windows\Autochk\Proxy"),
            Task(r"\Microsoft\Windows\Feedback\Siuf\DmClient"),
        ]),
        t("disable-edge-telemetry", "debloat-privacy", LO, NR, "Desativar telemetria do Edge", "O Edge para de enviar dados de navegação para personalizar anúncios e pede para não rastrear.", None, vec![
            Reg(Hklm, EDGE, "PersonalizationReportingEnabled", Dw(0)),
            Reg(Hklm, EDGE, "ConfigureDoNotTrack", Dw(1)),
            Reg(Hklm, EDGE, "UserFeedbackAllowed", Dw(0)),
        ]),
        t("disable-advertising-id", "debloat-privacy", LO, NR, "Desativar ID de publicidade", "Os apps deixam de usar um identificador para mostrar anúncios personalizados.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", Dw(0)),
        ]),
        t("disable-tailored-experiences", "debloat-privacy", LO, NR, "Desativar experiências personalizadas", "A Microsoft deixa de usar seus dados de diagnóstico para dicas e ofertas.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", Dw(0)),
        ]),
        t("disable-cortana", "debloat-privacy", LO, NR, "Desativar Cortana", "Bloqueia a Cortana por política.", None, vec![Reg(Hklm, WSEARCH, "AllowCortana", Dw(0))]),
        t("disable-diagnostic-tasks", "debloat-privacy", LO, NR, "Desativar tarefas de coleta de diagnóstico", "Desliga as tarefas que coletam diagnósticos de energia, disco e rede.", None, vec![
            Task(r"\Microsoft\Windows\Power Efficiency Diagnostics\AnalyzeSystem"),
            Task(r"\Microsoft\Windows\DiskDiagnostic\Microsoft-Windows-DiskDiagnosticDataCollector"),
            Task(r"\Microsoft\Windows\NetTrace\GatherNetworkInfo"),
        ]),
        t("disable-device-census", "debloat-privacy", LO, NR, "Desativar o Device Census", "Desliga a tarefa que envia um inventário do seu hardware.", None, vec![
            Task(r"\Microsoft\Windows\Device Information\Device"),
            Task(r"\Microsoft\Windows\Device Information\Device User"),
        ]),
        t("disable-inventory-collector", "debloat-privacy", LO, NR, "Desativar o inventário de programas", "O Windows para de inventariar e enviar a lista de programas instalados.", None, vec![Reg(Hklm, APPCOMPAT, "DisableInventory", Dw(1))]),
        t("disable-steps-recorder", "debloat-privacy", LO, NR, "Desativar o Gravador de Passos", "Desliga o gravador de passos, que registra cliques e telas.", None, vec![Reg(Hklm, APPCOMPAT, "DisableUAR", Dw(1))]),
        t("disable-cross-device", "debloat-privacy", MD, NR, "Desativar experiências entre dispositivos", "Desliga o compartilhamento de tarefas com o celular e outros PCs.", Some("O Vincular ao Celular e o compartilhamento por proximidade deixam de funcionar."), vec![Reg(Hklm, POLSYS, "EnableCdp", Dw(0))]),
        t("disable-settings-sync", "debloat-privacy", MD, NR, "Desativar a sincronização de configurações", "Tema, senhas e preferências deixam de ser sincronizados com a conta Microsoft.", Some("Num PC novo você terá de refazer suas preferências à mão."), vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\SettingSync", "DisableSettingSync", Dw(2)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\SettingSync", "DisableSettingSyncUserOverride", Dw(1)),
        ]),
        t("disable-app-data-access", "debloat-privacy", MD, NR, "Bloquear dados pessoais para apps da Loja", "Apps da Loja deixam de acessar conta, contatos, calendário, e-mail e tarefas.", Some("Apps de e-mail e calendário da Loja param de funcionar."), vec![
            Reg(Hklm, APPPRIV, "LetAppsAccessAccountInfo", Dw(2)),
            Reg(Hklm, APPPRIV, "LetAppsAccessContacts", Dw(2)),
            Reg(Hklm, APPPRIV, "LetAppsAccessCalendar", Dw(2)),
            Reg(Hklm, APPPRIV, "LetAppsAccessEmail", Dw(2)),
            Reg(Hklm, APPPRIV, "LetAppsAccessTasks", Dw(2)),
            Reg(Hklm, APPPRIV, "LetAppsGetDiagnosticInfo", Dw(2)),
        ]),
        // ---------------- Debloat: programas instalados ----------------
        t("disable-edge-updater", "debloat-apps", MD, NR, "Colocar o atualizador do Edge sob demanda", "Os serviços de atualização do Edge só rodam quando chamados.", Some("O Edge pode demorar mais para receber correções de segurança."), vec![Svc("edgeupdate", 3), Svc("edgeupdatem", 3)]),
        t("disable-office-telemetry", "debloat-apps", LO, NR, "Desativar telemetria do Office", "O Office para de enviar dados de uso.", None, vec![
            Reg(Hkcu, r"Software\Policies\Microsoft\Office\Common\ClientTelemetry", "DisableTelemetry", Dw(1)),
            Reg(Hkcu, r"Software\Policies\Microsoft\Office\Common\ClientTelemetry", "SendTelemetry", Dw(3)),
        ]),
        t("disable-firefox-telemetry", "debloat-apps", LO, NR, "Desativar telemetria do Firefox", "O Firefox para de enviar dados de uso e desliga o agente de navegador padrão.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Mozilla\Firefox", "DisableTelemetry", Dw(1)),
            Reg(Hklm, r"SOFTWARE\Policies\Mozilla\Firefox", "DisableDefaultBrowserAgent", Dw(1)),
        ]),
        t("disable-chrome-telemetry", "debloat-apps", LO, NR, "Desativar telemetria do Chrome", "O Chrome para de enviar estatísticas de uso e relatórios da limpeza.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Google\Chrome", "MetricsReportingEnabled", Dw(0)),
            Reg(Hklm, r"SOFTWARE\Policies\Google\Chrome", "ChromeCleanupReportingEnabled", Dw(0)),
        ]),
        t("disable-nvidia-telemetry", "debloat-apps", LO, NR, "Desativar telemetria da NVIDIA", "O driver NVIDIA para de enviar dados de uso.", None, vec![
            Reg(Hklm, r"SOFTWARE\NVIDIA Corporation\Global\FTS", "EnableRID44231", Dw(0)),
            Reg(Hklm, r"SOFTWARE\NVIDIA Corporation\Global\FTS", "EnableRID64640", Dw(0)),
            Reg(Hklm, r"SOFTWARE\NVIDIA Corporation\Global\FTS", "EnableRID66610", Dw(0)),
        ]),
        t("disable-vs-telemetry", "debloat-apps", LO, NR, "Desativar telemetria do Visual Studio", "O Visual Studio para de enviar dados de uso.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\VisualStudio\Telemetry", "TurnOffSwitch", Dw(1)),
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\VisualStudio\SQM", "OptIn", Dw(0)),
        ]),
        t("disable-powershell-telemetry", "debloat-apps", LO, NR, "Desativar a telemetria do PowerShell 7", "O PowerShell 7 deixa de enviar dados ao iniciar.", None, vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment", "POWERSHELL_TELEMETRY_OPTOUT", Sz("1")),
        ]),
        // ---------------- Debloat: serviços em segundo plano ----------------
        t("disable-error-reporting", "debloat-services", MD, NR, "Desativar Relatório de Erros", "Falhas de programas deixam de ser enviadas à Microsoft.", Some("Desenvolvedores deixam de receber os relatórios que ajudam a corrigir falhas."), vec![
            Reg(Hklm, r"SOFTWARE\Microsoft\Windows\Windows Error Reporting", "Disabled", Dw(1)),
            Svc("WerSvc", 4),
            Task(r"\Microsoft\Windows\Windows Error Reporting\QueueReporting"),
        ]),
        t("disable-compatibility-assistant", "debloat-services", MD, NR, "Desativar o Assistente de Compatibilidade", "Para o serviço que observa programas antigos e sugere ajustes.", Some("Programas antigos com problemas deixam de receber a correção automática."), vec![
            Reg(Hklm, APPCOMPAT, "DisablePCA", Dw(1)),
            Svc("PcaSvc", 4),
        ]),
        t("disable-print-spooler", "debloat-services", MD, NR, "Desativar Serviço de Impressão", "Desliga o spooler de impressão. Só faça se não usa impressora.", Some("Você não vai conseguir imprimir, nem em PDF pela impressora virtual."), vec![Svc("Spooler", 4)]),
        t("disable-fax-service", "debloat-services", LO, NR, "Desativar Serviço de Fax", "Desliga o serviço de fax.", None, vec![Svc("Fax", 4)]),
        t("disable-retail-demo", "debloat-services", LO, NR, "Desativar o Modo Demonstração", "Desliga o serviço de demonstração de lojas.", None, vec![Svc("RetailDemo", 4)]),
        t("disable-maps-broker", "debloat-services", LO, NR, "Desativar o gerenciador de mapas", "Desliga o serviço que baixa mapas offline.", None, vec![Svc("MapsBroker", 4)]),
        t("disable-geolocation-service", "debloat-services", MD, NR, "Desativar o serviço de geolocalização", "Desliga o serviço de localização.", Some("Ajuste automático de fuso horário e apps de clima deixam de saber onde você está."), vec![Svc("lfsvc", 4)]),
        t("disable-smartcard-service", "debloat-services", LO, NR, "Colocar o Smart Card sob demanda", "O serviço de cartão inteligente só liga quando um leitor é usado.", None, vec![Svc("SCardSvr", 3)]),
        t("disable-data-usage-service", "debloat-services", LO, NR, "Colocar o Uso de Dados sob demanda", "O serviço que mede o consumo de dados só liga quando necessário.", None, vec![Svc("DusmSvc", 3)]),
        t("disable-netbios-helper", "debloat-services", MD, NR, "Colocar o auxiliar NetBIOS sob demanda", "O auxiliar NetBIOS só liga quando necessário.", Some("Redes locais antigas podem demorar a mostrar outros computadores."), vec![Svc("lmhosts", 3)]),
        t("disable-file-sharing-server", "debloat-services", MD, NR, "Colocar o compartilhamento de arquivos sob demanda", "O servidor de compartilhamento de pastas só liga quando necessário.", Some("Outros PCs podem demorar para acessar pastas compartilhadas deste PC."), vec![Svc("LanmanServer", 3)]),
        t("disable-sensor-services", "debloat-services", LO, NR, "Desativar serviços de sensores", "Desliga os serviços de sensores (rotação, luz ambiente), inúteis em desktops.", None, vec![Svc("SensorService", 4), Svc("SensrSvc", 4), Svc("SensorDataService", 4)]),
        t("disable-miracast", "debloat-services", LO, NR, "Remover a transmissão Miracast", "Outros aparelhos deixam de projetar a tela neste PC.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\Connect", "AllowProjectionToPC", Dw(0)),
        ]),
        t("disable-media-sharing", "debloat-services", LO, NR, "Desativar compartilhamento de mídia", "Desliga o compartilhamento de músicas e vídeos do Windows Media Player na rede.", None, vec![Svc("WMPNetworkSvc", 4)]),
        t("disable-homegroup", "debloat-services", LO, NR, "Desativar Grupo Doméstico", "Desliga os serviços do antigo Grupo Doméstico.", None, vec![Svc("HomeGroupListener", 4), Svc("HomeGroupProvider", 4)]),
        t("disable-smbv1", "debloat-services", MD, NR, "Desativar o protocolo SMBv1", "Desliga o protocolo de compartilhamento antigo e inseguro SMBv1.", Some("NAS e impressoras muito antigas podem parar de compartilhar arquivos."), vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Services\LanmanServer\Parameters", "SMB1", Dw(0)),
        ]),
        t("optimize-misc-background-services", "debloat-services", LO, NR, "Colocar serviços residuais sob demanda", "Arquivos Offline e Compartilhamento de Internet só ligam quando chamados.", None, vec![Svc("CscService", 3), Svc("SharedAccess", 3)]),
        t("disable-maps-updates", "debloat-services", LO, NR, "Desativar a atualização automática de mapas", "O Windows para de baixar atualizações de mapas offline.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\Maps", "AutoDownloadAndUpdateMapData", Dw(0)),
            Task(r"\Microsoft\Windows\Maps\MapsUpdateTask"),
            Task(r"\Microsoft\Windows\Maps\MapsToastTask"),
        ]),
        t("disable-family-safety-tasks", "debloat-services", MD, NR, "Desativar as tarefas do Controle dos Pais", "Desliga as tarefas de monitoramento da Proteção para a Família.", Some("Se este PC é de uma criança com Controle dos Pais, os limites deixam de funcionar."), vec![
            Task(r"\Microsoft\Windows\Shell\FamilySafetyMonitor"),
            Task(r"\Microsoft\Windows\Shell\FamilySafetyRefreshTask"),
        ]),
        // ---------------- Debloat: Windows Update ----------------
        t("disable-store-auto-updates", "debloat-update", LO, NR, "Desativar atualização automática de apps", "A Microsoft Store para de atualizar apps sozinha.", None, vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\WindowsStore", "AutoDownload", Dw(2)),
        ]),
        t("disable-insider-service", "debloat-update", LO, NR, "Desativar o serviço Windows Insider", "Desliga o serviço do programa Insider.", None, vec![Svc("wisvc", 4)]),
        t("exclude-driver-updates", "debloat-update", MD, NR, "Excluir drivers das atualizações", "O Windows Update deixa de trocar seus drivers sozinho.", Some("Você precisa atualizar drivers à mão, pela página Controladores."), vec![
            Reg(Hklm, r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate", "ExcludeWUDriversInQualityUpdate", Dw(1)),
            Reg(Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\DriverSearching", "SearchOrderConfig", Dw(0)),
        ]),
        // ---------------- Debloat: espaço em disco ----------------
        t("disable-hibernation", "debloat-storage", LO, NR, "Desativar hibernação", "Apaga o arquivo de hibernação e libera alguns GB.", None, vec![
            Ps(r#"$h = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Power' -ErrorAction SilentlyContinue).HibernateEnabled; if ($h -eq 0) { 'OO-ALREADY' } else { powercfg.exe /hibernate off; if ($LASTEXITCODE) { throw 'O powercfg não desligou a hibernação.' }; 'OO-REVERT:powercfg.exe /hibernate on' }"#, ""),
        ]),
        t("storage-sense-disable", "debloat-storage", LO, NR, "Desativar o Assistente de Armazenamento", "O Windows para de apagar arquivos sozinho para liberar espaço.", None, vec![
            Reg(Hkcu, r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy", "01", Dw(0)),
        ]),
        t("reserved-storage-disable", "debloat-storage", MD, NR, "Liberar o Armazenamento Reservado", "Libera os GB que o Windows guarda para atualizações.", Some("Com o disco quase cheio, uma atualização grande pode falhar por falta de espaço."), vec![
            Ps(r#"$s = [string](Get-WindowsReservedStorageState).ReservedStorageState; if ($s -eq 'Disabled') { 'OO-ALREADY' } else { Set-WindowsReservedStorageState -State Disabled; 'OO-REVERT:Set-WindowsReservedStorageState -State Enabled' }"#, ""),
        ]),
        // ---------------- Debloat: sistema ----------------
        t("disable-smartscreen", "debloat", HI, NR, "Desativar o SmartScreen", "O Windows para de verificar na nuvem os programas baixados antes de abrir.", Some("Você perde um aviso importante contra programas maliciosos baixados da internet."), vec![
            Reg(Hklm, POLSYS, "EnableSmartScreen", Dw(0)),
        ]),
        t("disable-modern-standby", "debloat", MD, RB, "Desativar o Modo de Espera Moderno", "O PC volta ao modo de suspensão clássico (S3), que não acorda sozinho na mochila.", Some("Só funciona se a BIOS suportar S3. Alguns notebooks podem perder a suspensão."), vec![
            Reg(Hklm, r"SYSTEM\CurrentControlSet\Control\Power", "PlatformAoAcOverride", Dw(0)),
        ]),
        // ---------------- Debloat: toque e caneta ----------------
        t("disable-tablet-input-service", "debloat-touch", LO, NR, "Desativar teclado de toque e escrita à mão", "Desliga o serviço de teclado virtual e escrita à mão, inútil sem tela de toque.", None, vec![Svc("TabletInputService", 4)]),
        t("disable-cloud-clipboard", "debloat-touch", LO, NR, "Desativar área de transferência na nuvem", "O que você copia deixa de ser sincronizado com outros aparelhos.", None, vec![
            Reg(Hklm, POLSYS, "AllowCrossDeviceClipboard", Dw(0)),
        ]),
    ]
}

pub struct Category {
    pub id: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
}

/// FPS Boost sections, in the original's order.
pub const FPS_CATEGORIES: &[Category] = &[
    Category { id: "privacy", name: "Privacidade e Telemetria", hint: "Dados que o Windows coleta e envia" },
    Category { id: "gaming", name: "Jogos", hint: "Game Bar, Modo Jogo e prioridade" },
    Category { id: "cpu", name: "CPU e Kernel", hint: "Timers, energia do processador e núcleos" },
    Category { id: "gpu", name: "GPU", hint: "Placa de vídeo e interrupções" },
    Category { id: "performance", name: "Desempenho e Interface", hint: "Memória, atrasos e efeitos" },
    Category { id: "network", name: "Rede", hint: "Latência e placa de rede" },
    Category { id: "storage", name: "Armazenamento / SSD", hint: "NTFS, Prefetch e TRIM" },
    Category { id: "services", name: "Serviços", hint: "Serviços pesados em segundo plano" },
    Category { id: "input", name: "Mouse e Teclado", hint: "Fila de entrada e aceleração" },
    Category { id: "explorer", name: "Explorer e Barra de Tarefas", hint: "Arquivos ocultos, extensões e atalhos" },
    Category { id: "power", name: "Energia", hint: "PCI Express e USB" },
];

pub const DEBLOAT_CATEGORIES: &[Category] = &[
    Category { id: "debloat-ads", name: "Anúncios e sugestões", hint: "Copilot, Recall, dicas, propaganda na tela de bloqueio e apps que se instalam sozinhos." },
    Category { id: "debloat-privacy", name: "Privacidade", hint: "Cortana, ID de anúncios, coleta de dados de uso e telemetria do Edge." },
    Category { id: "debloat-apps", name: "Programas instalados", hint: "Telemetria do Office, dos navegadores, da NVIDIA e do Visual Studio." },
    Category { id: "debloat-services", name: "Serviços em segundo plano", hint: "Impressão, fax, sensores, projeção e compartilhamento que ficam ligados sem uso." },
    Category { id: "debloat-update", name: "Windows Update", hint: "Quando o Windows baixa atualizações, drivers e apps da Store." },
    Category { id: "debloat-storage", name: "Espaço em disco", hint: "Hibernação e armazenamento reservado, que ocupam vários GB." },
    Category { id: "debloat", name: "Sistema", hint: "SmartScreen e modo de espera." },
    Category { id: "debloat-touch", name: "Toque e caneta", hint: "Teclado de toque e área de transferência na nuvem." },
];

/// Input Lag stages: the ids shown on the original's Input Lag page.
pub const INPUT_LAG_STAGES: &[(&str, &str, &[&str])] = &[
    ("Periférico", "O tempo entre o movimento do mouse ou a tecla pressionada e o sinal chegar ao Windows.", &["disable-mouse-acceleration"]),
    ("Sistema", "Quanta atenção a CPU dá ao jogo em primeiro plano em vez do que roda no fundo.", &["optimize-games-scheduling", "enable-game-mode", "disable-power-throttling", "disable-core-parking", "disable-dynamic-tick", "gpu-interrupt-affinity", "gpu-msi-mode"]),
    ("Vídeo", "Como o quadro é montado e entregue à tela: camadas extras aqui custam quadros de atraso.", &["enable-hags", "disable-game-dvr", "disable-fullscreen-optimizations", "increase-tdr-delay"]),
    ("Rede", "O atraso que o Windows impõe ao enviar seus comandos para o servidor do jogo.", &["disable-nagle", "disable-network-throttling"]),
];

pub fn category_name(id: &str) -> &'static str {
    FPS_CATEGORIES
        .iter()
        .chain(DEBLOAT_CATEGORIES.iter())
        .find(|c| c.id == id)
        .map(|c| c.name)
        .unwrap_or(match id {
            "visual" => "Visual",
            "preferences" => "Preferências",
            _ => "Outros",
        })
}

/// Built-in Windows apps the Debloat page can remove (id, name, package family prefix).
pub const BLOAT_APPS: &[(&str, &str)] = &[
    ("3D Viewer", "Microsoft.Microsoft3DViewer"),
    ("Bing News", "Microsoft.BingNews"),
    ("Bing Weather", "Microsoft.BingWeather"),
    ("Bing Search", "Microsoft.BingSearch"),
    ("Clipchamp", "Clipchamp.Clipchamp"),
    ("Cortana", "Microsoft.549981C3F5F10"),
    ("Feedback Hub", "Microsoft.WindowsFeedbackHub"),
    ("Email e Calendário", "microsoft.windowscommunicationsapps"),
    ("Mapas", "Microsoft.WindowsMaps"),
    ("Microsoft News", "Microsoft.News"),
    ("Microsoft Solitaire", "Microsoft.MicrosoftSolitaireCollection"),
    ("Dicas da Microsoft", "Microsoft.Getstarted"),
    ("Microsoft To Do", "Microsoft.Todos"),
    ("Portal de Realidade Misturada", "Microsoft.MixedReality.Portal"),
    ("Filmes e TV", "Microsoft.ZuneVideo"),
    ("Groove Música", "Microsoft.ZuneMusic"),
    ("Office Hub", "Microsoft.MicrosoftOfficeHub"),
    ("OneNote para Windows", "Microsoft.Office.OneNote"),
    ("Outlook (novo)", "Microsoft.OutlookForWindows"),
    ("Paint 3D", "Microsoft.MSPaint"),
    ("Pessoas", "Microsoft.People"),
    ("Vincular ao Celular", "Microsoft.YourPhone"),
    ("Power Automate", "Microsoft.PowerAutomateDesktop"),
    ("Assistência Rápida", "MicrosoftCorporationII.QuickAssist"),
    ("Skype", "Microsoft.SkypeApp"),
    ("Sticky Notes", "Microsoft.MicrosoftStickyNotes"),
    ("Teams (pessoal)", "MSTeams"),
    ("Gravador de Voz", "Microsoft.WindowsSoundRecorder"),
    ("Widgets", "MicrosoftWindows.Client.WebExperience"),
    ("Xbox App", "Microsoft.XboxApp"),
    ("Xbox Game Bar", "Microsoft.XboxGamingOverlay"),
    ("Xbox (Gaming App)", "Microsoft.GamingApp"),
    ("Edge Game Assist", "Microsoft.Edge.GameAssist"),
    ("Copilot", "Microsoft.Copilot"),
    ("Microsoft Journal", "Microsoft.MicrosoftJournal"),
    ("Dev Home", "Microsoft.Windows.DevHome"),
    ("Print 3D", "Microsoft.Print3D"),
    ("Power BI", "Microsoft.MicrosoftPowerBIForWindows"),
    ("Sway", "Microsoft.Office.Sway"),
    ("Microsoft 365 Companions", "Microsoft.Microsoft365Companions"),
    ("Network Speed Test", "Microsoft.NetworkSpeedTest"),
    ("Área de Trabalho Remota", "Microsoft.RemoteDesktop"),
    ("Alarmes e Relógio", "Microsoft.WindowsAlarms"),
    ("PC Manager", "Microsoft.MicrosoftPCManager"),
    ("Proteção para a Família", "MicrosoftCorporationII.MicrosoftFamily"),
    ("Dell SupportAssist", "DellInc.DellSupportAssistforPCs"),
    ("Dell Digital Delivery", "DellInc.DellDigitalDelivery"),
    ("HP Smart", "AD2F1837.HPPrinterControl"),
    ("HP Wolf Security", "AD2F1837.HPWolfSecurity"),
    ("Lenovo Vantage", "E046963F.LenovoCompanion"),
    ("Disney+", "Disney.37853FC22B2CE"),
    ("TikTok", "BytedancePte.Ltd.TikTok"),
    ("Instagram", "Facebook.InstagramBeta"),
    ("Facebook", "Facebook.Facebook"),
    ("Candy Crush Saga", "king.com.CandyCrushSaga"),
    ("Candy Crush Friends", "king.com.CandyCrushFriends"),
    ("Bubble Witch 3", "king.com.BubbleWitch3Saga"),
    ("March of Empires", "Gameloft.MarchofEmpires"),
    ("Asphalt 8", "Gameloft.Asphalt8Airborne"),
    ("Netflix", "4DF9E0F8.Netflix"),
    ("Amazon Prime Video", "AmazonVideo.PrimeVideo"),
    ("Hulu", "HuluLLC.HuluPlus"),
    ("LinkedIn", "7EE7776C.LinkedInforWindows"),
    ("Twitter", "9E2F88E3.Twitter"),
    ("Plex", "CAF9E577.Plex"),
];

/// DNS providers offered by the Network page (name, primary, secondary).
pub const DNS_PROVIDERS: &[(&str, &str, &str)] = &[
    ("Cloudflare", "1.1.1.1", "1.0.0.1"),
    ("Cloudflare Security", "1.1.1.2", "1.0.0.2"),
    ("Google", "8.8.8.8", "8.8.4.4"),
    ("Quad9", "9.9.9.9", "149.112.112.112"),
    ("Quad9 Unsecured", "9.9.9.10", "149.112.112.10"),
    ("OpenDNS", "208.67.222.222", "208.67.220.220"),
    ("OpenDNS Family", "208.67.222.123", "208.67.220.123"),
    ("AdGuard", "94.140.14.14", "94.140.15.15"),
    ("AdGuard Unfiltered", "94.140.14.140", "94.140.14.141"),
    ("Control D", "76.76.2.0", "76.76.10.0"),
    ("NextDNS", "45.90.28.0", "45.90.30.0"),
    ("Verisign", "64.6.64.6", "64.6.65.6"),
    ("Neustar", "156.154.70.5", "156.154.71.5"),
    ("Comodo Secure", "8.26.56.26", "8.20.247.20"),
    ("CleanBrowsing", "185.228.168.9", "185.228.169.9"),
    ("DNS.WATCH", "84.200.69.80", "84.200.70.40"),
    ("Level3", "209.244.0.3", "209.244.0.4"),
    ("Yandex", "77.88.8.8", "77.88.8.1"),
    ("Mullvad", "194.242.2.2", "194.242.2.3"),
    ("DNS0.eu", "193.110.81.0", "185.253.5.0"),
    ("Alternate DNS", "76.76.19.19", "76.223.122.150"),
];

#[cfg(test)]
mod dump {
    /// Writes every PowerShell apply script to OO_DUMP_DIR, for checking them without applying.
    #[test]
    fn dump_scripts() {
        let Some(dir) = std::env::var_os("OO_DUMP_DIR") else { return };
        for t in super::all() {
            for (i, op) in t.ops.iter().enumerate() {
                if let super::Op::Ps(apply, _) = op {
                    std::fs::write(std::path::Path::new(&dir).join(format!("{}-{i}.ps1", t.id)), apply).unwrap();
                }
            }
        }
    }
}
