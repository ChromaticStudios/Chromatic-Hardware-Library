//! Dedicated Linux parser, battery, cgroups, and `hwmon` tests for `v0.9.0-beta.4`.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::providers::linux::parsers::{parse_cgroup_v2_limits, parse_proc_cpuinfo};
use crate::providers::linux::system::read_linux_battery_in;
use crate::providers::linux::thermal::read_hwmon_fans_and_voltages_in;
use crate::types::SensorUnit;

fn make_temp_dir(prefix: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn v090_beta4_empty_proc_cpuinfo_does_not_fabricate_one_core() {
    let parsed = parse_proc_cpuinfo("");
    assert_eq!(parsed.physical_cores, 0);
    assert_eq!(parsed.logical_processors, 0);
    assert_eq!(parsed.packages, 0);
}

#[test]
fn v090_beta4_cgroup_v2_limits_parser() {
    assert_eq!(
        parse_cgroup_v2_limits(Some("max"), None, Some("max 100000")),
        None
    );

    let limits = parse_cgroup_v2_limits(
        Some("2147483648\n"),
        Some("536870912\n"),
        Some("200000 100000\n"),
    )
    .expect("should parse finite cgroup v2 limits");
    assert_eq!(limits.memory_limit_bytes, Some(2 * 1024 * 1024 * 1024));
    assert_eq!(limits.memory_current_bytes, Some(512 * 1024 * 1024));
    assert_eq!(limits.cpu_quota_cores, Some(2.0));
}

#[test]
fn v090_beta4_linux_extended_battery_stats_from_sysfs() {
    let root = make_temp_dir("chl_bat_ext");
    let bat = root.join("BAT0");
    fs::create_dir_all(&bat).expect("create BAT0");
    fs::write(bat.join("type"), "Battery\n").expect("write type");
    fs::write(bat.join("status"), "Discharging\n").expect("write status");
    fs::write(bat.join("power_now"), "15500000\n").expect("write power_now");
    fs::write(bat.join("voltage_now"), "11400000\n").expect("write voltage_now");
    fs::write(bat.join("cycle_count"), "142\n").expect("write cycle_count");
    fs::write(bat.join("energy_full"), "45000000\n").expect("write energy_full");
    fs::write(bat.join("energy_full_design"), "50000000\n").expect("write energy_full_design");

    let info = read_linux_battery_in(&root);
    let _ = fs::remove_dir_all(&root);

    assert_eq!(info.has_battery, Some(true));
    assert_eq!(info.power_watts, Some(15.5));
    assert_eq!(info.voltage_volts, Some(11.4));
    assert_eq!(info.cycle_count, Some(142));
    assert_eq!(info.health_percent, Some(90.0));
}

#[test]
fn v090_beta4_linux_hwmon_chassis_fans_and_voltages() {
    let root = make_temp_dir("chl_hwmon_fv");
    let chip = root.join("hwmon2");
    fs::create_dir_all(&chip).expect("create hwmon2");
    fs::write(chip.join("name"), "nct6798\n").expect("write name");
    fs::write(chip.join("fan1_label"), "Chassis Fan 1\n").expect("write fan1_label");
    fs::write(chip.join("fan1_input"), "1120\n").expect("write fan1_input");
    fs::write(chip.join("in0_label"), "Vcore\n").expect("write in0_label");
    fs::write(chip.join("in0_input"), "1248\n").expect("write in0_input");

    let (fans, volts) = read_hwmon_fans_and_voltages_in(&root);
    let _ = fs::remove_dir_all(&root);

    assert_eq!(fans.len(), 1);
    assert_eq!(fans[0].unit, SensorUnit::Rpm);
    assert_eq!(fans[0].value.as_ref().and_then(|v| v.as_u64()), Some(1120));

    assert_eq!(volts.len(), 1);
    assert_eq!(volts[0].unit, SensorUnit::Volts);
    let v = volts[0]
        .value
        .as_ref()
        .and_then(|val| val.as_f64())
        .expect("voltage float");
    assert!((v - 1.248).abs() < 1e-6);
}
