//! Headless runner.
//!
//! Usage:
//!   live-city list               List scenarios
//!   live-city run <name>         Run one scenario, print metrics as JSON
//!   live-city run-all            Run every scenario; exit 1 if any fails
//!   live-city bench-routing [N]  Benchmark routing on an N x N grid city (default 316)
//!   live-city bench-day [H] [S]  Time two simulated days with H households (default 43000,
//!                                about 100k people); fail if a day takes over S seconds

mod bench;

use lc_sim::scenario;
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
        _ => {
            eprintln!("usage: live-city <list | run <scenario> | run-all | bench-routing [N] | bench-day [H]>");
            ExitCode::from(2)
        }
    }
}
