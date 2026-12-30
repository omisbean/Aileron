//! Starting with Windows. A normal startup entry can't start a program with admin rights, so this uses a scheduled task.
//! The task starts a copy in Program Files: anything could replace a file elsewhere and get admin rights with it.
use crate::log;
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const TASK: &str = "Aileron";

fn installed() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("ProgramFiles")?).join("Aileron").join("aileron.exe"))
}

fn schtasks(args: &[&str]) -> Option<Output> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let exe = PathBuf::from(env::var_os("SystemRoot")?).join("System32").join("schtasks.exe");
    Command::new(exe).args(args).creation_flags(NO_WINDOW).output().ok()
}

pub fn on() -> bool {
    schtasks(&["/Query", "/TN", TASK]).is_some_and(|o| o.status.success())
}

/// Puts this version in Program Files, unless it runs from there.
fn install() -> Result<PathBuf, String> {
    let to = installed().ok_or("Windows didn't say where programs go.")?;
    let me = env::current_exe().map_err(|e| e.to_string())?;
    if me != to {
        to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::copy(&me, &to)).map_err(|e| format!("Couldn't copy Aileron to Program Files: {e}"))?;
    }
    Ok(to)
}

/// Keeps the installed copy as new as the one the user just opened.
pub fn refresh() {
    let (Some(to), Ok(me)) = (installed(), env::current_exe()) else { return };
    let size = |p: &Path| p.metadata().map(|m| m.len()).ok();
    // Nearly every version has another size, and then nothing has to be read.
    if me != to && to.exists() && (size(&me) != size(&to) || fs::read(&me).ok() != fs::read(&to).ok()) {
        log::write(format!("updating the installed copy: {:?}", install()));
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn task(exe: &Path, user: &str) -> String {
    let (exe, user) = (escape(&exe.display().to_string()), escape(user));
    // Windows' defaults would skip the start on battery and end the program after three days.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="User"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="User"><Exec><Command>"{exe}"</Command><Arguments>--tray</Arguments></Exec></Actions>
</Task>"#
    )
}

pub fn set(on: bool) -> Result<(), String> {
    let done = if on {
        let exe = install()?;
        let user = format!("{}\\{}", env::var("USERDOMAIN").unwrap_or_default(), env::var("USERNAME").unwrap_or_default());
        // In Program Files too, so nothing can swap it before Windows reads it.
        let file = exe.with_file_name("task.xml");
        let utf16: Vec<u8> = std::iter::once(0xfeff).chain(task(&exe, &user).encode_utf16()).flat_map(u16::to_le_bytes).collect();
        fs::write(&file, utf16).map_err(|e| e.to_string())?;
        let done = schtasks(&["/Create", "/TN", TASK, "/F", "/XML", &file.display().to_string()]);
        _ = fs::remove_file(file);
        done
    } else {
        schtasks(&["/Delete", "/TN", TASK, "/F"])
    };
    match done {
        Some(o) if o.status.success() => Ok(()),
        o => {
            log::write(format!("startup task: {:?}", o.map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string())));
            Err("Windows didn't change the startup setting.".into())
        }
    }
}
