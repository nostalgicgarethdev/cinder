use std::env;
use std::fs;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        usage();
        return ExitCode::from(2);
    };
    match cmd.as_str() {
        "check" => {
            let Some(path) = args.next() else {
                usage();
                return ExitCode::from(2);
            };
            match read_and_compile(&path) {
                Ok(compiled) => {
                    println!("{}", compiled.report);
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("cinder: {message}");
                    ExitCode::from(1)
                }
            }
        }
        "build" => {
            let Some(path) = args.next() else {
                usage();
                return ExitCode::from(2);
            };
            let mut out = None;
            while let Some(flag) = args.next() {
                if flag == "-o" {
                    out = args.next();
                } else {
                    usage();
                    return ExitCode::from(2);
                }
            }
            match read_and_compile(&path) {
                Ok(compiled) => {
                    let dest = out.unwrap_or_else(|| format!("{}.so", compiled.report.name));
                    if let Err(e) = fs::write(&dest, &compiled.elf) {
                        eprintln!("cinder: could not write {dest}: {e}");
                        return ExitCode::from(1);
                    }
                    println!("{}", compiled.report);
                    println!("wrote {dest}");
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("cinder: {message}");
                    ExitCode::from(1)
                }
            }
        }
        "help" | "-h" | "--help" => {
            usage();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("cinder: unknown command `{other}`");
            usage();
            ExitCode::from(2)
        }
    }
}

fn read_and_compile(path: &str) -> Result<cinder::Compiled, String> {
    let src = fs::read_to_string(path).map_err(|e| format!("could not read {path}: {e}"))?;
    cinder::compile(&src).map_err(|e| e.message)
}

fn usage() {
    eprintln!(
        "\
cinder check <file.cin>
cinder build <file.cin> [-o program.so]

check compiles and prints the proof report.
build does that and writes an sBPF v3 ELF."
    );
}
