# Open Optimizer — mechanics sheet

Source program: Octane Optimizer 1.30.1 (`Octane-Setup.exe`, NSIS installer → `octane.exe`, a Tauri app:
Rust backend + React UI). The UI assets were embedded brotli-compressed in a table at `0x140ebcff8`
(32-byte rows: key ptr/len, data ptr/len) and were read for structure and labels only.

## What is unlocked
The original gates FPS Boost sections, Input Lag, Visual, Preferências, most Debloat sections, full
Cleanup and Quick Optimization behind Pro/Ultra licences and a Supabase login (`upgrade.*` strings,
`LoginPage`). Open Optimizer has no login and no licence: every page and every optimization is free.

## Optimization catalog (159 items)
- Ids and section of each item: catalog builder `sub_140160c01` and the string pool starting at
  `0x140ee5f0a` (each id is followed in code by its section string). Read with a byte scan of
  `lea` pairs (id → category): all 159 mapped.
- Sections: privacy 10, gaming 8, cpu 7, gpu 5, performance 6, network 13, storage 5, services 4,
  input 3, power 2, explorer 5, visual 16, preferences 10, debloat-ads 17, debloat-privacy 12,
  debloat-apps 7, debloat-services 19, debloat-update 3, debloat-storage 3, debloat 2, debloat-touch 2.
- Registry paths / value names / data: same string pool (`0x140edf000`–`0x140ee9000`), e.g.
  `AllowTelemetry=0`, `HwSchMode=2`, `GPU Priority=8`, `Priority=6`, `Scheduling Category=High`,
  `NetworkThrottlingIndex=0xFFFFFFFF`, `DisabledComponents=255`, `NtfsDisableLastAccessUpdate=0x80000001`,
  `MouseDataQueueSize=20`, `KeyboardSpeed=31`, `StickyKeys Flags=506`, `Keyboard Response Flags=122`,
  `ToggleKeys Flags=58`, `TdrDelay` key, `OverlayTestMode`, `FeatureSettingsOverride(Mask)`, services
  (`DiagTrack`, `SysMain`, `WSearch`, Xbox services …), scheduled tasks (Appraiser, Consolidator …),
  PowerShell for NIC settings, `bcdedit` for HPET / dynamic tick, `powercfg` for EPP / ASPM / USB.
- Risk: an item is not "low" exactly when the original has a `notRecommendedIf` text (51 items; rule
  from `TweakRow` UI: warning shown when `risk !== "low"`). Medium vs high split: **estimated**.
- Restart (reboot/logon): 7 items say "Requer reiniciar" in the original text; the rest **estimated**.
- Values not visible as strings (**estimated**): MenuShowDelay "0", SystemResponsiveness 10,
  CPMINCORES 100 (revert 5), EPP 0 (revert 33), GPU affinity mask core 2, Defender
  SubmitSamplesConsent 2, TcpAckFrequency/TCPNoDelay 1.

## Apply / revert rules
- Before every change the previous value is saved (absent → deleted on revert); the history file is
  `%APPDATA%\OpenOptimizer\history.json`. Every entry can be undone; "Desfazer tudo" reverts all.
- Status is read live from the registry/services; PowerShell/task-only items use the history.
- A Windows restore point is created once, before the first optimization (original: "o ponto de
  restauração é criado uma única vez, na primeira otimização"), when running as administrator.
- "Aplicar tudo" applies only low-risk items; items with a trade-off are skipped (original
  `applyAllFlow.skippedNote`).
- Quick Optimization: low-risk items of FPS Boost + Debloat, temp cleanup, working-set trim; stages
  as in the original (`quick.stage.*`).

## Other pages
- DNS providers (21, primary/secondary): string at `0x140ee9300`.
- Cleanup categories (25) and texts: `cleanup.items.*`; files changed in the last hour are kept
  in temp folders (original `held.recent`).
- Bloatware list: package families from the string at `0x140afb198`.
- Hardware readings (XMP, dual channel, PCIe link, ReBAR via nvidia-smi BAR1, HPET, CSM, Secure
  Boot, TPM, BIOS): PowerShell probe strings near `0x140b17ad8`.
- Performance score: **our own formula** (the original computes it in the backend report): share of
  applied items per axis (40 + 60·share), plus memory, disk, startup and hardware readings,
  weighted mean of 10 axes.
- Game saturation: presets shown and saved; actually driving NVIDIA/AMD vibrance is **not
  implemented**.
