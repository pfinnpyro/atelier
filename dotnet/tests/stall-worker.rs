fn main() {
    let file = std::env::var_os("ATELIER_INTAKE_STALL_PID").expect("missing test pid path");
    std::fs::write(file, std::process::id().to_string()).expect("write test pid");
    loop {
        std::thread::park();
    }
}
