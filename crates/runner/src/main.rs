//! Headless runner.
//!
//! Usage:
//!   live-city list               List scenarios
//!   live-city run <name>         Run one scenario, print metrics as JSON
//!   live-city run-all            Run every scenario; exit 1 if any fails
//!   live-city bands [name...]    Record the bands of scenarios run on several seeds
//!                                (default all of them) in crates/sim/src/scenario_bands.json
//!   live-city bench-routing [N]  Benchmark routing on an N x N grid city (default 316)
//!   live-city bench-day [H] [S]  Time two simulated days with H households (default 43000,
//!                                about 100k people); fail if a day takes over S seconds
//!   live-city new-demo <out> [land] [seed] [days]
//!                                Save a generated demo town (land 0 flat .. 5 coast, default 2
//!                                river valley; seed 7) grown for `days` days (default 50)
//!   live-city layout <file.json> [days] [out]
//!                                Build the town a layout file describes (see lc_sim::layout),
//!                                run `days` live days (default 0), print each day's metrics
//!                                as JSON lines, and save the result to `out` (.livecity or .json)
//!   live-city export-layout <save> <out.json>
//!                                Write the layout of a save (streets, stations, lines,
//!                                policies) as a readable layout file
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
            let o = s.outcome();
            println!("{}", o.to_json());
            match o.failure() {
                None => ExitCode::SUCCESS,
                Some(why) => {
                    eprintln!("FAIL {}: {why}", s.name);
                    ExitCode::FAILURE
                }
            }
        }
        Some("run-all") => {
            let mut failed = 0;
            for s in scenario::all() {
                match s.outcome().failure() {
                    None => println!("ok   {}", s.name),
                    Some(why) => {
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
        Some("bands") => {
            // Records the bands of the named scenarios (default: every
            // scenario on several seeds) in the bands file. Run from the
            // workspace root.
            let names: Vec<&str> = args[1..].iter().map(String::as_str).collect();
            let chosen: Vec<scenario::Scenario> = scenario::all()
                .into_iter()
                .filter(|s| s.seeds > 1 && (names.is_empty() || names.contains(&s.name)))
                .collect();
            if chosen.is_empty() {
                eprintln!("no scenario on several seeds matches {names:?}");
                return ExitCode::from(2);
            }
            let path = scenario::bands::PATH;
            let mut all: scenario::bands::Bands = match std::fs::read_to_string(path) {
                Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
                Err(_) => Default::default(),
            };
            // Bands of scenarios that no longer run on several seeds go.
            let live: Vec<&str> = scenario::all()
                .iter()
                .filter(|s| s.seeds > 1)
                .map(|s| s.name)
                .collect();
            all.retain(|k, _| live.contains(&k.as_str()));
            for s in chosen {
                let o = s.outcome();
                if let Err(why) = &o.verdict {
                    eprintln!("FAIL {}: {why}", s.name);
                }
                println!("recorded {}", s.name);
                all.insert(s.name.to_string(), scenario::bands::of(&o));
            }
            let mut text = serde_json::to_string_pretty(&all).expect("bands serialise");
            text.push('\n');
            if let Err(e) = std::fs::write(path, text) {
                eprintln!("cannot write {path}: {e}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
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
            match saves::write_any(&city, "Demo town", Path::new(out)) {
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
        Some("layout") => {
            let Some(path) = args.get(1) else {
                eprintln!("usage: live-city layout <file.json> [days] [out]");
                return ExitCode::from(2);
            };
            let built = std::fs::read_to_string(path)
                .map_err(|e| format!("{path}: {e}"))
                .and_then(|json| {
                    lc_sim::layout::build_json(&json).map_err(|e| format!("{path}: {e}"))
                });
            let mut city = match built {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            city.record_drives = true;
            println!("{}", saves::day_metrics(&city).to_json().replace('\n', ""));
            let days: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            for _ in 0..days {
                city.live_day(0.1);
                println!("{}", saves::day_metrics(&city).to_json().replace('\n', ""));
            }
            match args.get(3) {
                Some(out) => match saves::write_any(&city, "Layout", Path::new(out)) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(e) => {
                        eprintln!("{e}");
                        ExitCode::FAILURE
                    }
                },
                None => ExitCode::SUCCESS,
            }
        }
        Some("showcase-layouts") => {
            let Some(dir) = args.get(1) else {
                eprintln!("usage: live-city showcase-layouts <dir>");
                return ExitCode::from(2);
            };
            for s in lc_sim::showcase::all() {
                let path = Path::new(dir).join(format!("{}.json", s.id));
                if let Err(e) = saves::write_any(&s.lay_out(), s.name, &path) {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
                println!("{}", path.display());
            }
            ExitCode::SUCCESS
        }
        Some("showcase-saves") => {
            let (Some(from), Some(to)) = (args.get(1), args.get(2)) else {
                eprintln!("usage: live-city showcase-saves <layout dir> <out dir> [id]");
                return ExitCode::from(2);
            };
            match saves::showcases(
                Path::new(from),
                Path::new(to),
                args.get(3).map(|s| s.as_str()),
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("export-layout") => {
            let (Some(path), Some(out)) = (args.get(1), args.get(2)) else {
                eprintln!("usage: live-city export-layout <save> <out.json>");
                return ExitCode::from(2);
            };
            let done = saves::read(Path::new(path))
                .and_then(|city| saves::write_any(&city, "Exported", Path::new(out)));
            match done {
                Ok(()) => ExitCode::SUCCESS,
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
                if let Err(e) = saves::write_any(&city, "Played", Path::new(out)) {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: live-city <list | run <scenario> | run-all | bands [scenario...] | bench-routing [N] | bench-day [H] | new-demo <out> | layout <file.json> [days] [out] | export-layout <save> <out.json> | showcase-layouts <dir> | showcase-saves <layout dir> <out dir> [id] | play <save> [days] [out]>");
            ExitCode::from(2)
        }
    }
}
