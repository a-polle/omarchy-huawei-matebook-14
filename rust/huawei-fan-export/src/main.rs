use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const DEFAULT_EC_IO: &str = "/sys/kernel/debug/ec/ec0/io";
const DEFAULT_THERMAL_ROOT: &str = "/sys/class/thermal";
const DEFAULT_OUT_DIR: &str = "/run/huawei-fan";
const DEFAULT_INTERVAL_MS: u64 = 3000;

const EC_TEMP_OFFSET: u64 = 0x20;
const EC_FANS_OFFSET: u64 = 0xCC;
const MAX_PLAUSIBLE_RPM: u16 = 20_000;
const FIRST_ZONE_TEMP_INDEX: usize = 2;
const EC_FILES: [&str; 3] = ["fan1_input", "fan2_input", "temp1_input"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct EcReading {
    fan1_rpm: u16,
    fan2_rpm: u16,
    temp_millicelsius: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ThermalZone {
    index: usize,
    label: String,
    temp_path: PathBuf,
    crit_millicelsius: Option<i64>,
}

struct Config {
    ec_io: PathBuf,
    thermal_root: PathBuf,
    out_dir: PathBuf,
    interval: Duration,
    once: bool,
}

impl Config {
    fn from_env_and_args() -> Self {
        let once = env::args().skip(1).any(|arg| arg == "--once");
        let ec_io = env::var_os("HUAWEI_EC_IO")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_EC_IO));
        let thermal_root = env::var_os("HUAWEI_THERMAL_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_THERMAL_ROOT));
        let out_dir = env::var_os("HUAWEI_OUT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_OUT_DIR));
        let interval_ms = env::var("HUAWEI_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&ms| ms > 0)
            .unwrap_or(DEFAULT_INTERVAL_MS);

        Self {
            ec_io,
            thermal_root,
            out_dir,
            interval: Duration::from_millis(interval_ms),
            once,
        }
    }
}

fn write_atomic(out_dir: &Path, name: &str, value: &str) -> io::Result<()> {
    let path = out_dir.join(name);
    let tmp = out_dir.join(format!("{name}.new"));
    let mut file = File::create(&tmp)?;
    writeln!(file, "{value}")?;
    drop(file);
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn clear_files<S: AsRef<str>>(out_dir: &Path, names: &[S]) {
    for name in names {
        match fs::remove_file(out_dir.join(name.as_ref())) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                eprintln!("huawei-fan-export: remove {}: {err}", name.as_ref());
            }
        }
    }
}

fn read_int(path: &Path) -> io::Result<i64> {
    let raw = fs::read_to_string(path)?;
    raw.trim()
        .parse::<i64>()
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

fn find_crit_millicelsius(zone_dir: &Path) -> Option<i64> {
    let mut entries: Vec<String> = fs::read_dir(zone_dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("trip_point_") && name.ends_with("_type"))
        .collect();
    entries.sort();

    for name in entries {
        let type_path = zone_dir.join(&name);
        let Ok(kind) = fs::read_to_string(&type_path) else {
            continue;
        };
        if kind.trim() != "critical" {
            continue;
        }
        let temp_name = format!("{}_temp", &name[..name.len() - "_type".len()]);
        if let Ok(crit) = read_int(&zone_dir.join(temp_name)) {
            return Some(crit);
        }
    }
    None
}

fn discover_zones(thermal_root: &Path) -> Vec<ThermalZone> {
    let entries = match fs::read_dir(thermal_root) {
        Ok(entries) => entries,
        Err(err) => {
            eprintln!(
                "huawei-fan-export: cannot scan {}: {err}",
                thermal_root.display()
            );
            return Vec::new();
        }
    };

    let mut named: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("thermal_zone") {
            continue;
        }
        let zone_dir = entry.path();
        let Ok(zone_type) = fs::read_to_string(zone_dir.join("type")) else {
            continue;
        };
        let label = zone_type.trim().to_string();
        if label.starts_with("SEN") {
            named.push((label, zone_dir));
        }
    }

    named.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    named
        .into_iter()
        .enumerate()
        .map(|(offset, (label, zone_dir))| ThermalZone {
            index: FIRST_ZONE_TEMP_INDEX + offset,
            label,
            temp_path: zone_dir.join("temp"),
            crit_millicelsius: find_crit_millicelsius(&zone_dir),
        })
        .collect()
}

fn read_ec_sample(ec: &File) -> io::Result<EcReading> {
    // Read only the 5 bytes we actually use (0x20 CPU temperature and 0xCC..0xD0
    // big-endian fan tachometers). Each byte triggers an ACPI EC transaction, so
    // targeted pread avoids ~251 unnecessary EC interrupts per tick.
    let mut temp_buf = [0u8; 1];
    let mut fans_buf = [0u8; 4];

    ec.read_exact_at(&mut temp_buf, EC_TEMP_OFFSET)?;
    ec.read_exact_at(&mut fans_buf, EC_FANS_OFFSET)?;

    let fan1_rpm = u16::from_be_bytes([fans_buf[0], fans_buf[1]]);
    let fan2_rpm = u16::from_be_bytes([fans_buf[2], fans_buf[3]]);
    if fan1_rpm > MAX_PLAUSIBLE_RPM || fan2_rpm > MAX_PLAUSIBLE_RPM {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("implausible rpm {fan1_rpm}/{fan2_rpm}"),
        ));
    }

    Ok(EcReading {
        fan1_rpm,
        fan2_rpm,
        temp_millicelsius: u32::from(temp_buf[0]) * 1000,
    })
}

fn sample_once(
    cfg: &Config,
    ec_handle: &mut Option<File>,
    zones: &[ThermalZone],
    zone_files: &[String],
) {
    let ec_result = (|| -> io::Result<EcReading> {
        if ec_handle.is_none() {
            *ec_handle = Some(File::open(&cfg.ec_io)?);
        }
        let reading = read_ec_sample(ec_handle.as_ref().unwrap())?;
        write_atomic(&cfg.out_dir, "fan1_input", &reading.fan1_rpm.to_string())?;
        write_atomic(&cfg.out_dir, "fan2_input", &reading.fan2_rpm.to_string())?;
        write_atomic(
            &cfg.out_dir,
            "temp1_input",
            &reading.temp_millicelsius.to_string(),
        )?;
        Ok(reading)
    })();

    if let Err(err) = ec_result {
        eprintln!("huawei-fan-export: {err}");
        // Drop cached handle on I/O errors so the next tick reopens ec_sys cleanly.
        if err.kind() != io::ErrorKind::InvalidData {
            *ec_handle = None;
        }
        clear_files(&cfg.out_dir, &EC_FILES);
    }

    let zones_result = (|| -> io::Result<()> {
        for zone in zones {
            let temp = read_int(&zone.temp_path)?;
            write_atomic(
                &cfg.out_dir,
                &format!("temp{}_input", zone.index),
                &temp.to_string(),
            )?;
        }
        Ok(())
    })();

    if let Err(err) = zones_result {
        eprintln!("huawei-fan-export: thermal zones: {err}");
        clear_files(&cfg.out_dir, zone_files);
    }
}

fn run(cfg: &Config) -> io::Result<()> {
    fs::create_dir_all(&cfg.out_dir)?;
    fs::set_permissions(&cfg.out_dir, fs::Permissions::from_mode(0o755))?;
    write_atomic(&cfg.out_dir, "name", "huaweiec")?;
    write_atomic(&cfg.out_dir, "fan1_label", "CPU")?;
    write_atomic(&cfg.out_dir, "fan2_label", "SYS")?;

    let zones = discover_zones(&cfg.thermal_root);
    let mut zone_files = Vec::with_capacity(zones.len());
    for zone in &zones {
        write_atomic(&cfg.out_dir, &format!("temp{}_label", zone.index), &zone.label)?;
        if let Some(crit) = zone.crit_millicelsius {
            write_atomic(
                &cfg.out_dir,
                &format!("temp{}_crit", zone.index),
                &crit.to_string(),
            )?;
        }
        zone_files.push(format!("temp{}_input", zone.index));
    }

    let mut ec_handle: Option<File> = None;
    loop {
        sample_once(cfg, &mut ec_handle, &zones, &zone_files);
        if cfg.once {
            break;
        }
        thread::sleep(cfg.interval);
    }
    Ok(())
}

fn main() {
    let cfg = Config::from_env_and_args();
    if let Err(err) = run(&cfg) {
        eprintln!("huawei-fan-export: fatal: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_ID: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "huawei-fan-export-test-{}-{}-{tag}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_ec_image(path: &Path, temp_c: u8, fan1: u16, fan2: u16) {
        let mut block = [0u8; 256];
        block[EC_TEMP_OFFSET as usize] = temp_c;
        block[EC_FANS_OFFSET as usize..EC_FANS_OFFSET as usize + 2]
            .copy_from_slice(&fan1.to_be_bytes());
        block[EC_FANS_OFFSET as usize + 2..EC_FANS_OFFSET as usize + 4]
            .copy_from_slice(&fan2.to_be_bytes());
        fs::write(path, block).unwrap();
    }

    #[test]
    fn reads_targeted_ec_offsets() {
        let dir = temp_dir("ec-offsets");
        let ec_path = dir.join("ec");
        write_ec_image(&ec_path, 49, 2702, 3003);

        let file = File::open(&ec_path).unwrap();
        let reading = read_ec_sample(&file).unwrap();
        assert_eq!(
            reading,
            EcReading {
                fan1_rpm: 2702,
                fan2_rpm: 3003,
                temp_millicelsius: 49_000,
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_implausible_rpm_and_short_ec() {
        let dir = temp_dir("ec-bad");
        let bad_rpm = dir.join("bad_rpm");
        write_ec_image(&bad_rpm, 50, 25_000, 1200);
        let err = read_ec_sample(&File::open(&bad_rpm).unwrap()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let short_ec = dir.join("short");
        fs::write(&short_ec, [0u8; 64]).unwrap();
        let err = read_ec_sample(&File::open(&short_ec).unwrap()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovers_sorted_sen_zones_and_critical_trip() {
        let dir = temp_dir("zones");
        let z0 = dir.join("thermal_zone0");
        let z1 = dir.join("thermal_zone1");
        let z2 = dir.join("thermal_zone2");
        fs::create_dir_all(&z0).unwrap();
        fs::create_dir_all(&z1).unwrap();
        fs::create_dir_all(&z2).unwrap();

        fs::write(z0.join("type"), "x86_pkg_temp\n").unwrap();
        fs::write(z0.join("temp"), "51000\n").unwrap();

        fs::write(z1.join("type"), "SEN4\n").unwrap();
        fs::write(z1.join("temp"), "31050\n").unwrap();
        fs::write(z1.join("trip_point_0_type"), "passive\n").unwrap();
        fs::write(z1.join("trip_point_0_temp"), "70000\n").unwrap();
        fs::write(z1.join("trip_point_1_type"), "critical\n").unwrap();
        fs::write(z1.join("trip_point_1_temp"), "80050\n").unwrap();

        fs::write(z2.join("type"), "SEN1\n").unwrap();
        fs::write(z2.join("temp"), "45050\n").unwrap();
        fs::write(z2.join("trip_point_0_type"), "critical\n").unwrap();
        fs::write(z2.join("trip_point_0_temp"), "80050\n").unwrap();

        let zones = discover_zones(&dir);
        assert_eq!(zones.len(), 2);
        assert_eq!(zones[0].index, 2);
        assert_eq!(zones[0].label, "SEN1");
        assert_eq!(zones[0].crit_millicelsius, Some(80050));
        assert_eq!(zones[1].index, 3);
        assert_eq!(zones[1].label, "SEN4");
        assert_eq!(zones[1].crit_millicelsius, Some(80050));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_to_end_once_publishes_layout_and_isolates_ec_errors() {
        let dir = temp_dir("e2e");
        let ec_path = dir.join("ec");
        let thermal_root = dir.join("thermal");
        let out_dir = dir.join("out");
        let z1 = thermal_root.join("thermal_zone3");
        fs::create_dir_all(&z1).unwrap();
        fs::write(z1.join("type"), "SEN1\n").unwrap();
        fs::write(z1.join("temp"), "42000\n").unwrap();
        fs::write(z1.join("trip_point_0_type"), "critical\n").unwrap();
        fs::write(z1.join("trip_point_0_temp"), "80050\n").unwrap();
        write_ec_image(&ec_path, 52, 2400, 2600);

        let cfg = Config {
            ec_io: ec_path.clone(),
            thermal_root: thermal_root.clone(),
            out_dir: out_dir.clone(),
            interval: Duration::from_millis(10),
            once: true,
        };
        run(&cfg).unwrap();

        assert_eq!(fs::read_to_string(out_dir.join("name")).unwrap(), "huaweiec\n");
        assert_eq!(fs::read_to_string(out_dir.join("fan1_input")).unwrap(), "2400\n");
        assert_eq!(fs::read_to_string(out_dir.join("fan2_input")).unwrap(), "2600\n");
        assert_eq!(fs::read_to_string(out_dir.join("temp1_input")).unwrap(), "52000\n");
        assert_eq!(fs::read_to_string(out_dir.join("temp2_label")).unwrap(), "SEN1\n");
        assert_eq!(fs::read_to_string(out_dir.join("temp2_crit")).unwrap(), "80050\n");
        assert_eq!(fs::read_to_string(out_dir.join("temp2_input")).unwrap(), "42000\n");
        let mode = fs::metadata(out_dir.join("fan1_input"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o644);

        // Corrupt EC RPM: fan/temp1 inputs must be cleared while SEN1 remains intact.
        write_ec_image(&ec_path, 52, 25_000, 2600);
        run(&cfg).unwrap();
        assert!(!out_dir.join("fan1_input").exists());
        assert!(!out_dir.join("fan2_input").exists());
        assert!(!out_dir.join("temp1_input").exists());
        assert_eq!(fs::read_to_string(out_dir.join("temp2_input")).unwrap(), "42000\n");

        let _ = fs::remove_dir_all(&dir);
    }
}
