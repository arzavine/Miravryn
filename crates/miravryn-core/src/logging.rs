use tracing_subscriber::EnvFilter;

use crate::config::LogVerbosity;

/// Initializes structured `tracing` diagnostics to stderr.
///
/// Security policy (`Phase 01 §17`): clipboard text, injected text, and keystrokes are never logged.
pub fn init_tracing(verbosity: LogVerbosity) {
    let default_level = match verbosity {
        LogVerbosity::Verbose => "trace",
        LogVerbosity::Debug => "debug",
        LogVerbosity::Info => "info",
        LogVerbosity::Warn => "warn",
        LogVerbosity::Error => "error",
    };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("miravryn={default_level},{default_level}")));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .without_time()
        .try_init();
}

/// Masks a device serial before emitting human diagnostics when redaction is desired.
pub fn redact_serial(serial: &str) -> String {
    if serial.len() <= 4 {
        return "****".to_owned();
    }
    format!("{}****{}", &serial[..2], &serial[serial.len() - 2..])
}
