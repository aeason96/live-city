//! Headless runner.
//!
//! Usage:
//!   live-city list               List scenarios
//!   live-city run <name>         Run one scenario, print metrics as JSON
//!   live-city run-all            Run every scenario; exit 1 if any fails
//!   live-city bench-routing [N]  Benchmark routing on an N x N grid city (default 316)
//!   live-city bench-day [H] [S]  Time two simulated days with H households (default 43000,
//!                                about 100k people); fail if a day takes over S seconds
//!   live-city new-demo <out> [land] [seed] [days]
//!                                Save a generated demo town (land 0 flat .. 5 coast, default 2
//!                                river valley; seed 7) grown for `days` days (default 50)
//!   live-city play <save> [days] [out]
//!                                Load a save (e.g. downloaded from the viewer), run `days` live
//!                                days (default 1), print each day's metrics as JSON lines, and
//!                                save the result to `out` if given

mod bench;
mod saves;

use lc_sim::scenario;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("list") => {
            for s in scenario::all() {
                println!("{:<28} {}", s.name, s.description);
            }
            ExitCode::SUCCESS
        }
        Some("run") => {
            let Some(name) = args.get(1) else {
                eprintln!("usage: live-city run <scenario>");
                return ExitCode::from(2);
            };
            let Some(s) = scenario::find(name) else {
                eprintln!("unknown scenario: {name}");
                return ExitCode::from(2);
            };
            let (metrics, verdict) = s.run();
            println!("{}", metrics.to_json());
            match verdict {
                Ok(()) => ExitCode::SUCCESS,
                Err(why) => {
                    eprintln!("FAIL {}: {why}", s.name);
                    ExitCode::FAILURE
                }
            }
        }
        Some("run-all") => {
            let mut failed = 0;
            for s in scenario::all() {
                match s.run().1 {
                    Ok(()) => println!("ok   {}", s.name),
                    Err(why) => {
                        failed += 1;
                        println!("FAIL {}: {why}", s.name);
                    }
                }
            }
            if failed == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("bench-routing") => {
            let size = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(316);
            bench::routing(size);
            ExitCode::SUCCESS
        }
        Some("bench-day") => {
            let households = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(43_000);
            let budget = args.get(2).and_then(|s| s.parse::<f64>().ok());
            let worst = bench::day(households);
            match budget {
                Some(b) if worst > b => {
                    eprintln!("FAIL: slowest day took {worst:.1} s, budget {b:.1} s");
                    ExitCode::FAILURE
                }
                _ => ExitCode::SUCCESS,
            }
        }
        Some("new-demo") => {
            let Some(out) = args.get(1) else {
                eprintln!("usage: live-city new-demo <out> [land] [seed] [days]");
                return ExitCode::from(2);
            };
            let arg = |i: usize, default: u64| {
                args.get(i).and_then(|s| s.parse().ok()).unwrap_or(default)
            };
            let city = saves::demo(arg(3, 7), arg(2, 2) as usize, arg(4, 50) as u32);
            match saves::write(&city, "Demo town", Path::new(out)) {
                Ok(()) => {
                    println!("{}", saves::day_metrics(&city).to_json());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("play") => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: live-city play <save> [days] [out]");
                return ExitCode::from(2);
            };
            let mut city = match saves::read(Path::new(path)) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let days: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
            for _ in 0..days {
                city.live_day(0.1);
                println!("{}", saves::day_metrics(&city).to_json().replace('\n', ""));
            }
            if let Some(out) = args.get(3) {
                if let Err(e) = saves::write(&city, "Played", Path::new(out)) {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: live-city <list | run <scenario> | run-all | bench-routing [N] | bench-day [H] | new-demo <out> | play <save> [days] [out]>");
            ExitCode::from(2)
        }
    }
}
