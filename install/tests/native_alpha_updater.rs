//! Windows dry-run fixture. Built in the pinned Alpha 0.13.6 core, never inside the new kit.

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let source = std::env::var("KAFKA_APP_TEST_GITHUB").unwrap_or_default();
    let local = source
        .strip_prefix("http://127.0.0.1:")
        .and_then(|port| port.parse::<u16>().ok())
        .is_some_and(|port| port != 0);
    if !local || args != ["--update", "--channel", "alpha"] || !cfg!(feature = "test-hooks") {
        eprintln!("Expected the local Alpha updater test.");
        std::process::exit(1);
    }
    let code = kafka_app_core::win::install::main(&args).expect("the Alpha updater entry point");
    std::process::exit(code);
}
