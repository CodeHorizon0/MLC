//! Run after building the release CLI. Measures the entire isolated invocation.
use kernel_core::{Kernel, KernelConfig, Language::*, RunRequest};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let kernel = Kernel::new(KernelConfig::default())?;
    for (language, source) in [
        (Python, "print(6 * 7)"),
        (Js, "console.log(6 * 7)"),
        (Ts, "const n:number=6;console.log(n * 7)"),
        (Lua, "print(6 * 7)"),
    ] {
        let request = RunRequest::code(language, source);
        kernel.run(request.clone())?;
        let mut samples = Vec::with_capacity(50);
        for _ in 0..50 {
            let report = kernel.run(request.clone())?;
            assert_eq!(report.stdout, "42\n");
            samples.push(report.elapsed.as_secs_f64() * 1000.);
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "{}  p50 {:.3} ms  p95 {:.3} ms",
            language.as_str(),
            (samples[24] + samples[25]) / 2.,
            samples[47]
        );
    }
    Ok(())
}
