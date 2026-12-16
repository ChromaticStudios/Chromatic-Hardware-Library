//! Minimal CHL usage example.

use std::thread;
use std::time::Duration;

use chromatic_hardware::HardwareMonitor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut monitor = HardwareMonitor::new()?;

    // Brief pause so delta-based counters (CPU/GPU utilization) have a baseline and second sample.
    thread::sleep(Duration::from_millis(300));

    let snapshot = monitor.read_all()?;

    println!(
        "CPU: {} ({} cores / {} threads)",
        snapshot.cpu.info.name,
        snapshot.cpu.info.physical_cores,
        snapshot.cpu.info.logical_processors
    );

    for sensor in &snapshot.sensors {
        println!(
            "[{}] {} = {:?} {} ({})",
            sensor.category, sensor.name, sensor.value, sensor.unit, sensor.status
        );
    }

    Ok(())
}
