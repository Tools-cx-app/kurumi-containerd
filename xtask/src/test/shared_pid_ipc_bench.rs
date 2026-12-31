// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};

use super::shared::{Container, build_init, preflight, writable_hierarchy};

struct Mode {
    label: &'static str,
    container: Container,
    samples: Vec<(&'static str, Vec<Duration>)>,
}

impl Mode {
    fn new(label: &'static str, binary: &Path, directory: &Path) -> Result<Self> {
        let mut container = Container::new(binary, directory, &label.replace('/', "-"))?;
        match label {
            "isolated/supervisor" => container.set_default()?,
            "shared-pid-ipc/builtin" => container.set_builtin()?,
            _ => {}
        }
        fs::rename(container.root.join("init"), container.root.join("probe"))?;
        Ok(Self {
            label,
            container,
            samples: Vec::new(),
        })
    }

    fn cycle(&mut self, warmup: bool) -> Result<()> {
        let fixture = &self.container;
        let custom = fixture.config.get("init").is_some();
        let ready = fixture.root.join("ready");
        let mut timings = Vec::new();
        for args in [
            &["start"][..],
            &["run", "/probe", "-l"],
            &["restart"],
            &["stop"],
        ] {
            let operation = args[0];
            let boot = matches!(operation, "start" | "restart");
            if boot && ready.try_exists()? {
                fs::remove_file(&ready)?;
            }
            let started = Instant::now();
            fixture.cli.run(args)?;
            timings.push((operation, started.elapsed()));
            if boot && custom {
                while !ready.try_exists()? {
                    ensure!(
                        started.elapsed() < Duration::from_secs(30),
                        "{}: supervisor did not become ready",
                        fixture.name
                    );
                    thread::sleep(Duration::from_millis(1));
                }
                let label = if operation == "start" {
                    "start to ready"
                } else {
                    "restart to ready"
                };
                timings.push((label, started.elapsed()));
            }
            if boot && warmup {
                let state = fixture.state()?;
                let isolation = fixture.config["isolation"].as_str().unwrap_or("isolated");
                let init = if custom { "custom" } else { "builtin" };
                ensure!(
                    state.isolation == isolation && state.init_system == init,
                    "{state:?}"
                );
            }
        }
        if warmup {
            self.samples = timings
                .into_iter()
                .map(|(op, _)| (op, Vec::new()))
                .collect();
        } else {
            for ((_, values), (_, elapsed)) in self.samples.iter_mut().zip(timings) {
                values.push(elapsed);
            }
        }
        Ok(())
    }

    fn report(&mut self) {
        for (operation, samples) in &mut self.samples {
            samples.sort_unstable();
            let count = samples.len();
            let median =
                (samples[(count - 1) / 2].as_secs_f64() + samples[count / 2].as_secs_f64()) * 500.0;
            let p95 = samples[(count * 95).div_ceil(100) - 1].as_secs_f64() * 1000.0;
            println!(
                "{:26} {operation:18} median={median:8.2} ms  p95={p95:8.2} ms",
                self.label
            );
        }
    }
}

fn measure(modes: &mut [Mode], iterations: usize) -> Result<()> {
    for mode in &mut *modes {
        mode.cycle(true)?;
    }
    for iteration in 0..iterations {
        let offset = iteration % modes.len();
        let (head, tail) = modes.split_at_mut(offset);
        for mode in tail.iter_mut().chain(head) {
            mode.cycle(false)?;
        }
    }
    Ok(())
}

pub(super) fn run(binary: &Path, iterations: usize) -> Result<()> {
    let temp = super::temporary("kurumidroid-shared-bench-")?;
    let directory = temp.path();
    if !preflight(directory)? || !writable_hierarchy()? || !build_init(directory)? {
        return Ok(());
    }
    let mut modes = Vec::new();
    if Path::new("/proc/self/ns/pid").exists() && Path::new("/proc/self/ns/ipc").exists() {
        modes.push(Mode::new("isolated/supervisor", binary, directory)?);
    } else {
        println!("SKIP: isolated baseline requires PID and IPC namespaces");
    }
    modes.push(Mode::new("shared-pid-ipc/supervisor", binary, directory)?);
    modes.push(Mode::new("shared-pid-ipc/builtin", binary, directory)?);
    super::daemon::isolated(|| {
        let mut result = measure(&mut modes, iterations);
        for mode in &modes {
            result = result.and(mode.container.close());
        }
        result
    })?;
    println!("Iterations: {iterations} per mode after one warmup; times include CLI overhead");
    println!("Only supervisor modes have a service readiness marker.");
    println!("{:26} {:18} Median / P95", "Mode/init", "Operation");
    for mode in &mut modes {
        mode.report();
    }
    Ok(())
}
