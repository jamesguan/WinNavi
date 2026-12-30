use std::{
    io::{BufRead, BufReader},
    process::Stdio,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetSystemTimes};
use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};

pub(super) fn name() -> String {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .and_then(|k| k.get_value::<String, _>("ProcessorNameString"))
        .unwrap_or_else(|_| "Processor".into())
        .trim()
        .to_owned()
}
pub(super) fn times() -> Option<(u64, u64)> {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    let ticks = |v: FILETIME| (v.dwHighDateTime as u64) << 32 | v.dwLowDateTime as u64;
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}
pub(super) fn usage(old: (u64, u64), new: (u64, u64)) -> Option<f64> {
    let total = new.1.checked_sub(old.1)?;
    let idle = new.0.checked_sub(old.0)?;
    (total > 0).then(|| (100. * (1. - idle as f64 / total as f64)).clamp(0., 100.))
}

pub(super) fn clocks() -> Option<(u32, u32)> {
    use windows_sys::Win32::System::Power::{
        CallNtPowerInformation, ProcessorInformation, PROCESSOR_POWER_INFORMATION,
    };
    let mut cores =
        vec![PROCESSOR_POWER_INFORMATION::default(); thread::available_parallelism().ok()?.get()];
    let bytes = std::mem::size_of_val(cores.as_slice()) as u32;
    // Windows fills one processor-power record per logical processor.
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            std::ptr::null(),
            0,
            cores.as_mut_ptr().cast(),
            bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let average = cores.iter().map(|v| v.CurrentMhz).sum::<u32>() / cores.len() as u32;
    (average > 0).then_some((average, cores[0].MaxMhz))
}

// A provider must explicitly identify a CPU package/die sensor.
// ACPI thermal zones are not a reliable substitute for CPU temperature.
pub(super) fn temperatures() -> mpsc::Receiver<(Instant, f64)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let script = r#"
        $ErrorActionPreference='Stop'
        while ($true) {
            $v = Get-CimInstance -Namespace root/LibreHardwareMonitor -ClassName Sensor -Filter "SensorType='Temperature'" |
              Where-Object { $_.Identifier -match '/(intelcpu|amdcpu|cpu)/' -and $_.Name -match 'CPU Package|Tctl/Tdie|Core \(Tdie\)' -and $null -ne $_.Value } |
              Measure-Object -Property Value -Maximum
            if ($null -eq $v.Maximum) { break }
            [Console]::WriteLine($v.Maximum.ToString([cultureinfo]::InvariantCulture))
            if ([Console]::ReadLine() -ne 'next') { break }
        }"#;
        let Ok(mut child) =
            crate::win_cmd::command(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .stdout(Stdio::piped())
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
        else {
            return;
        };
        use std::io::Write;
        let mut input = child.stdin.take().unwrap();
        for line in BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
        {
            let Ok(temp) = line.trim().parse::<f64>() else {
                break;
            };
            if !(-40.0..=150.0).contains(&temp) || tx.send((Instant::now(), temp)).is_err() {
                break;
            }
            thread::sleep(Duration::from_secs(2));
            if writeln!(input, "next").is_err() {
                break;
            }
        }
        drop(input);
        let _ = child.wait();
    });
    rx
}
