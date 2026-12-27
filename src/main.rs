use kernel_core::{Kernel, KernelConfig, Language, RunRequest};
use std::path::PathBuf;
fn safe(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--mlc-worker"] {
        return kernel_core::worker_main();
    }
    let help = concat!(
        "MLC ",
        env!("CARGO_PKG_VERSION"),
        "\n  kernel-core-demo [run] <file>\n  kernel-core-demo eval <python|js|ts|lua> <source>\n  kernel-core-demo demo"
    );
    let mut config = KernelConfig {
        python_executable: std::env::var_os("MLC_PYTHON").map(PathBuf::from),
        ..KernelConfig::default()
    };
    let mut jobs = vec![];
    match args.as_slice() {
        [] => (),
        [cmd] if cmd == "demo" => (),
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{help}");
            return Ok(());
        }
        [cmd, lang, source] if cmd == "eval" => {
            let lang = match lang.as_str() {
                "python" => Language::Python,
                "js" => Language::Js,
                "ts" => Language::Ts,
                "lua" => Language::Lua,
                _ => return Err(help.into()),
            };
            jobs.push(RunRequest::code(lang, source))
        }
        [file] | [_, file] if args.len() == 1 || args[0] == "run" => {
            let path = PathBuf::from(file.replace('\\', "/"));
            let lang = Language::from_path(&path).ok_or(help)?;
            config.base_dir = std::env::current_dir()
                .map_err(|e| e.to_string())?
                .join(path.parent().ok_or(help)?);
            jobs.push(RunRequest::path(lang, path.file_name().ok_or(help)?));
        }
        _ => return Err(help.into()),
    }
    let demo = jobs.is_empty();
    if demo {
        for lang in [Language::Python, Language::Js, Language::Ts, Language::Lua] {
            jobs.push(RunRequest::path(
                lang,
                format!("examples/{}_app/main.{}", lang.as_str(), lang.extension()),
            ));
        }
    }
    let kernel = Kernel::new(config).map_err(|e| e.to_string())?;
    let mut failed = Vec::new();
    for job in jobs {
        let language = job.language.as_str();
        match kernel.run(job) {
            Ok(report) => {
                if demo {
                    println!(
                        "[{}] {:.2} ms | {}",
                        language,
                        report.elapsed.as_secs_f64() * 1000.0,
                        safe(&report.discovered_modules.join(", "))
                    );
                }
                print!("{}", safe(&report.stdout));
                eprint!("{}", safe(&report.stderr));
                if demo {
                    println!();
                }
            }
            Err(error) if demo => {
                eprintln!("[{language}] {}", safe(&error.to_string()));
                failed.push(language);
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    if !failed.is_empty() {
        return Err(format!("Failed demos: {}", failed.join(", ")));
    }
    Ok(())
}
fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", safe(&e));
            std::process::ExitCode::FAILURE
        }
    }
}
