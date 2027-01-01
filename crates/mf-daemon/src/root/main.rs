#![forbid(unsafe_code)]

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(folder), None) = (args.next(), args.next()) else {
        eprintln!("Specify a private service directory. Usage: mf-daemon DATA_DIRECTORY");
        return std::process::ExitCode::FAILURE;
    };
    match mf_daemon::root::run(std::path::Path::new(&folder)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "The service stopped. {error}. Check the private directory and whether another service is running."
            );
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("Local sockets are unavailable here. Use a supported Unix host.");
    std::process::ExitCode::FAILURE
}
