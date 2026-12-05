//! Start with Windows. With administrator rights the app registers a scheduled task that runs at
//! logon with the highest privileges, so there is no UAC prompt at every boot. Without them it
//! falls back to the per-user Run key, and opens in limited mode at boot.
//! Either way it is started with `--autostart`: minimized, without the opening animation.

use crate::win;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

/// The command-line flag the boot entry passes.
pub const ARG: &str = "--autostart";
const TASK: &str = "Open Optimizer";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Open Optimizer";

fn exe() -> Result<String, String> {
    std::env::current_exe().map(|p| p.display().to_string()).map_err(|e| e.to_string())
}

fn quote_ps(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Registers the boot entry for this .exe (replacing an older one). Returns a short description
/// of what was done, for the message shown to the person.
pub fn enable() -> Result<String, String> {
    let exe = exe()?;
    if win::is_admin() {
        let script = format!(
            "$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name\n\
             $a = New-ScheduledTaskAction -Execute {exe} -Argument '{ARG}'\n\
             $t = New-ScheduledTaskTrigger -AtLogOn -User $user\n\
             $p = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest\n\
             $s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew\n\
             Register-ScheduledTask -TaskName {task} -Action $a -Trigger $t -Principal $p -Settings $s -Description 'Abre o Open Optimizer minimizado ao entrar no Windows.' -Force | Out-Null",
            exe = quote_ps(&exe),
            task = quote_ps(TASK),
        );
        win::ps(&script)?;
        // one boot entry only
        remove_run_value();
        Ok("tarefa agendada".into())
    } else {
        let key = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY).map_err(|e| e.to_string())?.0;
        key.set_value(RUN_VALUE, &format!("\"{exe}\" {ARG}")).map_err(|e| e.to_string())?;
        Ok("inicialização do usuário".into())
    }
}

/// Removes the boot entry (both kinds).
pub fn disable() -> Result<(), String> {
    remove_run_value();
    if task_exists() {
        if !win::is_admin() {
            return Err("Para desligar, abra o Open Optimizer como administrador.".into());
        }
        win::ps(&format!("Unregister-ScheduledTask -TaskName {} -Confirm:$false", quote_ps(TASK)))?;
    }
    Ok(())
}

/// Whether the boot entry is the per-user Run key (made without administrator rights).
pub fn uses_run_key() -> bool {
    run_value().is_some()
}

fn task_exists() -> bool {
    win::cmd("schtasks.exe", &["/Query", "/TN", TASK]).is_ok()
}

fn run_value() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_READ).ok()?.get_value::<String, _>(RUN_VALUE).ok()
}

fn remove_run_value() {
    if run_value().is_some() {
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_WRITE) {
            let _ = k.delete_value(RUN_VALUE);
        }
    }
}
