//! `androlinx helper`: starts the shell helper on phones reachable over adb.
//! See the README for why the helper exists.

use std::process::Command;

use anyhow::{bail, Context, Result};

const MAIN: &str = "dev.androlinx.helper.Main";
/// `[M]` keeps pkill and pgrep from matching the shell that runs them.
const PATTERN: &str = "dev.androlinx.helper.[M]ain";

fn adb(serial: &str, shell: &str) -> Result<String> {
    let out = Command::new("adb").args(["-s", serial, "shell", shell]).output().context("running adb")?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Serials of attached, authorized devices.
fn devices() -> Result<Vec<String>> {
    let out = Command::new("adb").arg("devices").output().context("running adb (is it installed?)")?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            match (f.next(), f.next()) {
                (Some(serial), Some("device")) => Some(serial.to_string()),
                _ => None,
            }
        })
        .collect())
}

/// Returns what was done on this device, or `None` if the app is not on it.
fn start_on(serial: &str, restart: bool) -> Result<Option<&'static str>> {
    let apk = adb(serial, "pm path dev.androlinx")?;
    let Some(apk) = apk.lines().find_map(|l| l.strip_prefix("package:")) else { return Ok(None) };
    let running = !adb(serial, &format!("pgrep -f '{PATTERN}'"))?.is_empty();
    if running && !restart {
        return Ok(Some("already running"));
    }
    if running {
        adb(serial, &format!("pkill -f '{PATTERN}'"))?;
    }
    adb(serial, &format!("CLASSPATH='{apk}' setsid app_process / {MAIN} >/dev/null 2>&1 </dev/null &"))?;
    std::thread::sleep(std::time::Duration::from_secs(2));
    if adb(serial, &format!("pgrep -f '{PATTERN}'"))?.is_empty() {
        bail!("helper did not start on {serial}; check: adb -s {serial} logcat -s AndroLinxHelper");
    }
    Ok(Some("started"))
}

pub fn run(serial: Option<String>, restart: bool) -> Result<()> {
    let serials = match serial {
        Some(s) => vec![s],
        None => devices()?,
    };
    if serials.is_empty() {
        bail!("no phone is reachable over adb (enable USB or wireless debugging and connect it)");
    }
    let mut found = false;
    for s in &serials {
        // The same phone can be attached twice (USB and Wi-Fi); the second
        // attempt then simply finds the helper already running.
        match start_on(s, restart && !found)? {
            Some(what) => {
                println!("{s}: helper {what}");
                found = true;
            }
            None => println!("{s}: AndroLinx is not installed"),
        }
    }
    if !found {
        bail!("AndroLinx is not installed on any attached device");
    }
    Ok(())
}
