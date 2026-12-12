//! Global application logger wired to the CLI verbosity level.

use std::io::Write;
use std::sync::Once;
use std::sync::atomic::{AtomicU8, Ordering};

use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::cli::Verbosity;

static INIT: Once = Once::new();
static LEVEL: AtomicU8 = AtomicU8::new(2); // Verbosity::Info

struct HideoLogger;

static LOGGER: HideoLogger = HideoLogger;

const fn encode_verbosity(v: Verbosity) -> u8 {
    match v {
        Verbosity::Error => 0,
        Verbosity::Warning => 1,
        Verbosity::Info => 2,
        Verbosity::Debug => 3,
    }
}

const fn level_filter(v: Verbosity) -> LevelFilter {
    match v {
        Verbosity::Error => LevelFilter::Error,
        Verbosity::Warning => LevelFilter::Warn,
        Verbosity::Info => LevelFilter::Info,
        Verbosity::Debug => LevelFilter::Debug,
    }
}

const fn level_label(level: Level) -> &'static str {
    match level {
        Level::Error => "error",
        Level::Warn => "warning",
        Level::Info => "info",
        Level::Debug => "debug",
        Level::Trace => "trace",
    }
}

fn is_hideo_target(target: &str) -> bool {
    target == "hideo" || target.starts_with("hideo::")
}

impl Log for HideoLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        if !is_hideo_target(metadata.target()) {
            return false;
        }
        let max = LEVEL.load(Ordering::Relaxed);
        let needed = match metadata.level() {
            Level::Error => 0,
            Level::Warn => 1,
            Level::Info => 2,
            Level::Debug => 3,
            Level::Trace => 4,
        };
        needed <= max
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let _ = writeln!(
                std::io::stderr(),
                "{}: {}",
                level_label(record.level()),
                record.args()
            );
        }
    }

    fn flush(&self) {
        let _ = std::io::stderr().flush();
    }
}

/// Initialise or update the process-wide logger for `verbosity`.
pub fn init(verbosity: Verbosity) {
    LEVEL.store(encode_verbosity(verbosity), Ordering::Relaxed);
    INIT.call_once(|| {
        let _ = log::set_logger(&LOGGER);
    });
    log::set_max_level(level_filter(verbosity));
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn targets_are_filtered_to_hideo() {
        assert!(is_hideo_target("hideo"));
        assert!(is_hideo_target("hideo::build"));
        assert!(is_hideo_target("hideo::diagrams::sekien"));
        assert!(!is_hideo_target("typst"));
        assert!(!is_hideo_target("hideo_other"));
        assert!(!is_hideo_target("hid"));
    }

    #[test]
    fn init_sets_level_filter_and_enabled_checks() {
        init(Verbosity::Debug);
        assert_eq!(log::max_level(), LevelFilter::Debug);
        assert!(
            LOGGER.enabled(
                &Metadata::builder()
                    .level(Level::Debug)
                    .target("hideo::build")
                    .build()
            )
        );
        assert!(
            !LOGGER.enabled(
                &Metadata::builder()
                    .level(Level::Debug)
                    .target("typst::layout")
                    .build()
            )
        );

        init(Verbosity::Warning);
        assert_eq!(log::max_level(), LevelFilter::Warn);
        assert!(
            !LOGGER.enabled(
                &Metadata::builder()
                    .level(Level::Info)
                    .target("hideo::app")
                    .build()
            )
        );
        assert!(
            LOGGER.enabled(
                &Metadata::builder()
                    .level(Level::Warn)
                    .target("hideo::app")
                    .build()
            )
        );

        init(Verbosity::Error);
        assert_eq!(log::max_level(), LevelFilter::Error);
        assert_eq!(level_label(Level::Error), "error");
        assert_eq!(level_label(Level::Warn), "warning");
        assert_eq!(level_label(Level::Info), "info");
        assert_eq!(level_label(Level::Debug), "debug");
        assert_eq!(level_label(Level::Trace), "trace");

        // Restore Info default for any subsequent tests.
        init(Verbosity::Info);
    }
}
