//! Dedicated Linux parser, battery, cgroups, and `hwmon` tests for `v0.9.0-beta.4`.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::providers::linux::parsers::{
    parse_cgroup_v1_cpu_quota, parse_cgroup_v2_limits, parse_proc_cpuinfo, parse_proc_self_cgroup,
};
use crate::providers::linux::system::{read_linux_battery_in, read_linux_container_limits_in};
use crate::providers::linux::thermal::{
    read_hwmon_fans_and_voltages_in, read_hwmon_power_sensors_in,
};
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

#[test]
fn v090_beta5_cgroup_v2_no_limit_is_none_and_v1_parsers() {
    // Bare-metal host: memory.current exists, but both memory.max and cpu.max are "max".
    assert_eq!(
        parse_cgroup_v2_limits(Some("max"), Some("123456"), Some("max 100000")),
        None
    );

    let (v2, v1_mem, v1_cpu) = parse_proc_self_cgroup(
        "12:memory:/docker/abc123\n5:cpu,cpuacct:/kubepods/pod1\n0::/user.slice\n",
    );
    assert_eq!(v2.as_deref(), Some("user.slice"));
    assert_eq!(v1_mem.as_deref(), Some("docker/abc123"));
    assert_eq!(v1_cpu.as_deref(), Some("kubepods/pod1"));

    assert_eq!(parse_cgroup_v1_cpu_quota(Some("-1"), Some("100000")), None);
    assert_eq!(
        parse_cgroup_v1_cpu_quota(Some("150000\n"), Some("100000\n")),
        Some(1.5)
    );
}

#[test]
fn v090_beta5_linux_dual_battery_separates_energy_and_charge_units_and_zero_cycles() {
    let root = make_temp_dir("chl_bat_mixed");
    let bat0 = root.join("BAT0");
    let bat1 = root.join("BAT1");
    fs::create_dir_all(&bat0).expect("create BAT0");
    fs::create_dir_all(&bat1).expect("create BAT1");

    // BAT0 reports energy (µWh): 40 / 50 = 80%
    fs::write(bat0.join("type"), "Battery\n").expect("write type");
    fs::write(bat0.join("energy_full"), "40000000\n").expect("write energy_full");
    fs::write(bat0.join("energy_full_design"), "50000000\n").expect("write energy_full_design");
    fs::write(bat0.join("cycle_count"), "0\n").expect("write cycle_count");

    // BAT1 reports charge (µAh): 3000 / 5000 = 60% (must NOT be summed with µWh!)
    fs::write(bat1.join("type"), "Battery\n").expect("write type");
    fs::write(bat1.join("charge_full"), "3000000\n").expect("write charge_full");
    fs::write(bat1.join("charge_full_design"), "5000000\n").expect("write charge_full_design");
    fs::write(bat1.join("cycle_count"), "0\n").expect("write cycle_count");

    let info = read_linux_battery_in(&root);
    let _ = fs::remove_dir_all(&root);

    assert_eq!(info.has_battery, Some(true));
    assert_eq!(info.cycle_count, None);
    let health = info.health_percent.expect("health percent");
    // Equal-unit separation averages 80% and 60% -> 70.0% (summing raw µWh+µAh would be ~78.2%).
    assert!((health - 70.0).abs() < 1e-6, "got {health}");
}

#[test]
fn v090_beta6_cgroup_v2_ancestor_walk_and_v1_cpu_preserves_mem_current() {
    // Separate `cpu` and `cpuacct` hierarchies: `cpuacct` after `cpu` must NOT overwrite `v1_cpu`.
    let (_, _, v1_cpu) = parse_proc_self_cgroup("6:cpu:/real/cpu\n5:cpuacct:/wrong/acct\n");
    assert_eq!(v1_cpu.as_deref(), Some("real/cpu"));

    // cgroup v2 nested slice: leaf has memory.max = max, parent holds the real limit.
    let v2_root = make_temp_dir("chl_cg_v2");
    let leaf = v2_root.join("parent/leaf");
    fs::create_dir_all(&leaf).expect("create v2 leaf");
    fs::write(v2_root.join("parent/memory.max"), "2147483648\n").expect("write parent mem.max");
    fs::write(leaf.join("memory.max"), "max\n").expect("write leaf mem.max");
    fs::write(leaf.join("memory.current"), "1048576\n").expect("write leaf mem.current");
    let v2_limits = read_linux_container_limits_in(&v2_root, Some("0::/parent/leaf\n"))
        .expect("v2 ancestor limit");
    let _ = fs::remove_dir_all(&v2_root);
    assert_eq!(v2_limits.memory_limit_bytes, Some(2_147_483_648));
    assert_eq!(v2_limits.memory_current_bytes, Some(1_048_576));

    // cgroup v1: CPU quota set, RAM unlimited -> must preserve memory_current_bytes.
    let v1_root = make_temp_dir("chl_cg_v1");
    let mem_dir = v1_root.join("memory/pod");
    let cpu_dir = v1_root.join("cpu/pod");
    fs::create_dir_all(&mem_dir).expect("create v1 mem");
    fs::create_dir_all(&cpu_dir).expect("create v1 cpu");
    fs::write(
        mem_dir.join("memory.limit_in_bytes"),
        "9223372036854771712\n",
    )
    .expect("write v1 mem limit");
    fs::write(mem_dir.join("memory.usage_in_bytes"), "5242880\n").expect("write v1 mem usage");
    fs::write(cpu_dir.join("cpu.cfs_quota_us"), "200000\n").expect("write v1 quota");
    fs::write(cpu_dir.join("cpu.cfs_period_us"), "100000\n").expect("write v1 period");
    let v1_limits = read_linux_container_limits_in(&v1_root, Some("7:memory:/pod\n6:cpu:/pod\n"))
        .expect("v1 cpu quota limit");
    let _ = fs::remove_dir_all(&v1_root);
    assert_eq!(v1_limits.memory_limit_bytes, None);
    assert_eq!(v1_limits.memory_current_bytes, Some(5_242_880));
    assert_eq!(v1_limits.cpu_quota_cores, Some(2.0));
}

#[test]
fn v100_rc1_linux_hwmon_power_sensors() {
    let root = make_temp_dir("chl_hwmon_pwr");
    let chip = root.join("hwmon3");
    fs::create_dir_all(&chip).expect("create hwmon3");
    fs::write(chip.join("name"), "corsair-psu\n").expect("write name");
    fs::write(chip.join("power1_label"), "power total\n").expect("write power1_label");
    fs::write(chip.join("power1_input"), "312500000\n").expect("write power1_input");
    fs::write(chip.join("power2_label"), "avg rail\n").expect("write power2_label");
    fs::write(chip.join("power2_average"), "45000000\n").expect("write power2_average");

    let power = read_hwmon_power_sensors_in(&root);
    let _ = fs::remove_dir_all(&root);

    assert_eq!(power.len(), 2);
    assert_eq!(power[0].unit, SensorUnit::Watts);
    assert!(power[0].name.contains("corsair-psu"));
    assert!(power[0].name.contains("power total"));
    let w1 = power[0]
        .value
        .as_ref()
        .and_then(|v| v.as_f64())
        .expect("power1 float");
    assert!((w1 - 312.5).abs() < 1e-6);

    let w2 = power[1]
        .value
        .as_ref()
        .and_then(|v| v.as_f64())
        .expect("power2 float");
    assert!((w2 - 45.0).abs() < 1e-6);
}
